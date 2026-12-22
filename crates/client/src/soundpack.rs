//! Sound packs: a folder with one sound file per event, made for VoxDen or for TeamSpeak 3.
//!
//! A pack comes from somebody else, so it only names files beside it, and its sounds are cut to
//! a length and brought to the loudness of VoxDen's own tones. What it lacks, the tones replace.

use std::{
    collections::HashMap,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, ensure, Context, Result};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error as DecodeError,
    formats::{probe::Hint, TrackType},
    io::MediaSourceStream,
};
use voxden_core::resample::Resampler;
use voxden_proto::SAMPLE_RATE;
use voxden_remote::config_dir;

use crate::sounds::Sound;

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_INI_BYTES: u64 = 256 * 1024;
const MAX_SECONDS: usize = 5;
/// How loud the loud parts of a sound are (RMS), about as VoxDen's own tones.
const LOUDNESS: f32 = 0.035;
/// Short clicks in a quiet sound may not become painful.
const MAX_PEAK: f32 = 0.3;
const MAX_GAIN: f32 = 20.0;
const ENDINGS: [&str; 3] = ["wav", "ogg", "mp3"];
/// The file of a pack made for VoxDen, with `name = …` and `author = …`.
const INFO: &str = "pack.ini";
/// The file of a pack made for TeamSpeak 3, which also says what to play when.
const TS3: &str = "settings.ini";

/// A pack as the settings list it, without its sounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub folder: PathBuf,
    pub name: String,
    pub author: String,
    pub for_ts3: bool,
}

#[derive(Debug)]
pub struct Pack {
    sounds: HashMap<Sound, Vec<f32>>,
    /// Files that cannot be played, and why.
    pub problems: Vec<String>,
}

impl Pack {
    /// 48 kHz mono samples; `None` = VoxDen's own tone.
    pub fn samples(&self, sound: Sound) -> Option<&[f32]> {
        self.sounds.get(&sound).map(Vec::as_slice)
    }
}

/// What plays at the moment.
#[derive(Debug, Clone, Default)]
pub enum Loaded {
    /// VoxDen's own tones.
    #[default]
    Own,
    Loading,
    Pack(Arc<Pack>),
    /// It cannot be used, and why: the own tones play.
    Failed(String),
}

/// Where the user puts packs.
pub fn folder() -> PathBuf {
    config_dir().join("sounds")
}

/// The packs in that folder and those of a TeamSpeak 3 on this PC.
pub fn find() -> Vec<Info> {
    let mut packs = Vec::new();
    for place in std::iter::once(folder()).chain(ts3_folders()) {
        let folders = fs::read_dir(place).into_iter().flatten().flatten();
        let mut found: Vec<Info> = folders.filter_map(|f| info(&f.path()).ok()).collect();
        found.sort_by_key(|p| p.name.to_lowercase());
        packs.extend(found);
    }
    packs
}

fn ts3_folders() -> Vec<PathBuf> {
    let places: &[(&str, &str)] = if cfg!(windows) {
        &[
            ("ProgramFiles", "TeamSpeak 3 Client/sound"),
            ("ProgramFiles(x86)", "TeamSpeak 3 Client/sound"),
            ("LOCALAPPDATA", "TeamSpeak 3 Client/sound"),
            ("LOCALAPPDATA", "Programs/TeamSpeak 3 Client/sound"),
            ("APPDATA", "TS3Client/sound"),
        ]
    } else {
        &[
            ("HOME", ".ts3client/sound"),
            ("HOME", "TeamSpeak3-Client-linux_amd64/sound"),
        ]
    };
    let mut folders: Vec<PathBuf> = places
        .iter()
        .filter_map(|(base, rest)| Some(PathBuf::from(std::env::var_os(base)?).join(rest)))
        .collect();
    if !cfg!(windows) {
        folders.push("/opt/teamspeak3/sound".into());
    }
    folders
}

/// Reads what the pack in `folder` is called. An error if there is nothing to play in it.
pub fn info(folder: &Path) -> Result<Info> {
    let folder = &inner(folder);
    let ts3 = read_ini(&folder.join(TS3)).filter(|ini| ini.keys().any(|k| k.contains('_')));
    let for_ts3 = ts3.is_some();
    let about = ts3
        .clone()
        .or_else(|| read_ini(&folder.join(INFO)))
        .unwrap_or_default();
    // A pack of texts to read aloud often still has the clicks for talking: not worth a choice.
    let speaks = |ini: &HashMap<_, String>| ini.values().any(|v| v.starts_with("say"));
    let has_texts = ts3.as_ref().is_some_and(speaks);
    let any = Sound::ALL
        .into_iter()
        .filter(|sound| !has_texts || !matches!(sound, Sound::TalkStart | Sound::TalkEnd))
        .any(|sound| wanted(folder, ts3.as_ref(), sound).is_some());
    ensure!(any, "there are no sounds for VoxDen in this folder");
    let text = |key: &str| {
        let value = about.get(key).map(|v| v.trim_matches('"').trim());
        let value = value.unwrap_or_default().chars();
        value
            .filter(|c| !c.is_control())
            .take(60)
            .collect::<String>()
    };
    let name = Some(text("NAME")).filter(|n| !n.is_empty());
    let own = || folder.file_name().unwrap_or_default().to_string_lossy();
    Ok(Info {
        folder: folder.clone(),
        name: name.unwrap_or_else(|| own().into_owned()),
        author: text("AUTHOR"),
        for_ts3,
    })
}

/// Reads all sounds of the pack. Takes a moment, so not in the thread of the window.
pub fn load(folder: &Path) -> Result<Pack> {
    let info = info(folder)?;
    let ts3 = info.for_ts3.then(|| read_ini(&info.folder.join(TS3)));
    let ts3 = ts3.flatten();
    let mut pack = Pack {
        sounds: HashMap::new(),
        problems: Vec::new(),
    };
    for sound in Sound::ALL {
        let Some(path) = wanted(&info.folder, ts3.as_ref(), sound) else {
            continue;
        };
        match read(&path) {
            Ok(samples) => {
                pack.sounds.insert(sound, samples);
            }
            Err(e) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                let problem = format!("{file}: {e:#}");
                if !pack.problems.contains(&problem) {
                    pack.problems.push(problem);
                }
            }
        }
    }
    ensure!(
        !pack.sounds.is_empty(),
        "none of its sounds can be played ({})",
        pack.problems.join(", ")
    );
    Ok(pack)
}

/// An unpacked `.ts3_soundpack` has the pack itself in `sound/NAME`.
fn inner(folder: &Path) -> PathBuf {
    let inside = fs::read_dir(folder.join("sound")).into_iter().flatten();
    let mut packs = inside.flatten().map(|f| f.path());
    let pack = packs.find(|f| f.join(TS3).is_file());
    pack.filter(|_| !folder.join(TS3).is_file())
        .unwrap_or_else(|| folder.to_path_buf())
}

/// The file for `sound`, if the pack has one.
fn wanted(folder: &Path, ts3: Option<&HashMap<String, String>>, sound: Sound) -> Option<PathBuf> {
    if let Some(ini) = ts3 {
        let file = |key: &&str| {
            let name = played(ini.get(*key)?)?;
            existing(folder, &name)
        };
        return sound.ts3_events().iter().find_map(file);
    }
    let named = |sound: Sound| {
        let name = sound.file_name();
        let mut files = ENDINGS.iter().map(|ending| format!("{name}.{ending}"));
        files.find_map(|file| existing(folder, &file))
    };
    named(sound).or_else(|| named(sound.base()))
}

/// The file in `play("…")`. TeamSpeak can also read texts aloud (`say`); VoxDen cannot.
fn played(value: &str) -> Option<String> {
    let rest = value.trim().strip_prefix("play")?.trim_start();
    let rest = rest.strip_prefix('(')?.trim_start().strip_prefix('"')?;
    let (file, _) = rest.split_once('"')?;
    // VoxDen does not tell friends and blocked users apart here.
    Some(file.replace("${clientType}", "neutral"))
}

/// The file with this name in the pack, or in one next to it (`../default/connected.wav`), as
/// some packs for TeamSpeak do. Nothing else: a path to another computer, for example, would
/// make Windows sign in there.
fn existing(folder: &Path, name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let (mut path, name) = match name.strip_prefix("../") {
        Some(rest) if rest.contains('/') => (folder.parent()?.to_path_buf(), rest),
        Some(_) => return None,
        None => (folder.to_path_buf(), name.as_str()),
    };
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains([':', '\0']) {
            return None;
        }
        let exact = path.join(part);
        path = if exact.exists() {
            exact
        } else {
            // Made on Windows, where upper and lower case do not matter.
            let mut entries = fs::read_dir(&path).ok()?.flatten();
            let same = |e: &fs::DirEntry| e.file_name().eq_ignore_ascii_case(part);
            entries.find(same)?.path()
        };
    }
    path.is_file().then_some(path)
}

/// `KEY = value` lines, the keys in capitals. Sections do not matter: no key is in two of them.
fn read_ini(path: &Path) -> Option<HashMap<String, String>> {
    if fs::metadata(path).ok()?.len() > MAX_INI_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    let pairs = lines
        .filter(|l| !l.starts_with(['#', ';', '[']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_uppercase(), v.trim().to_string()));
    Some(pairs.collect())
}

fn read(path: &Path) -> Result<Vec<f32>> {
    let size = fs::metadata(path)?.len();
    ensure!(size <= MAX_FILE_BYTES, "bigger than 2 MB");
    let mut samples = decode(fs::read(path)?, path)?;
    even_out(&mut samples)?;
    Ok(samples)
}

/// To 48 kHz mono, at most [`MAX_SECONDS`].
fn decode(data: Vec<u8>, path: &Path) -> Result<Vec<f32>> {
    let unknown = "not a WAV, OGG or MP3 file that VoxDen can play";
    let mut hint = Hint::new();
    if let Some(ending) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ending);
    }
    let source = MediaSourceStream::new(Box::new(Cursor::new(data)), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&hint, source, Default::default(), Default::default())
        .ok()
        .context(unknown)?;
    let track = format.default_track(TrackType::Audio).context(unknown)?;
    let id = track.id;
    let codec = track.codec_params.as_ref().and_then(|c| c.audio());
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec.context(unknown)?, &AudioDecoderOptions::default())
        .ok()
        .context(unknown)?;

    let most = MAX_SECONDS * SAMPLE_RATE as usize;
    let mut samples = Vec::new();
    let mut resampler: Option<(u32, Resampler)> = None;
    let mut interleaved = Vec::<f32>::new();
    while samples.len() < most {
        // A file that breaks off plays as far as it goes.
        let Ok(Some(packet)) = format.next_packet() else {
            break;
        };
        if packet.track_id != id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(DecodeError::DecodeError(_) | DecodeError::IoError(_)) => continue,
            Err(_) => break,
        };
        let (rate, channels) = (decoded.spec().rate(), decoded.spec().channels().count());
        ensure!((8000..=192_000).contains(&rate), "{rate} Hz is not usual");
        ensure!(channels > 0, unknown);
        decoded.copy_to_vec_interleaved(&mut interleaved);
        if resampler.as_ref().is_none_or(|(hz, _)| *hz != rate) {
            resampler = Some((rate, Resampler::new(rate, SAMPLE_RATE)));
        }
        if let Some((_, resampler)) = &mut resampler {
            for frame in interleaved.chunks_exact(channels) {
                let mono = frame.iter().sum::<f32>() / channels as f32;
                let mono = if mono.is_finite() { mono } else { 0.0 };
                resampler.push(mono, |s| samples.push(s));
            }
        }
    }
    if samples.is_empty() {
        bail!("empty");
    }
    samples.truncate(most);
    Ok(samples)
}

/// Brings a sound to the loudness of the others, with soft ends.
fn even_out(samples: &mut [f32]) -> Result<()> {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    ensure!(peak > 0.0001, "silent");
    let gain = (LOUDNESS / loudness(samples))
        .min(MAX_PEAK / peak)
        .min(MAX_GAIN);
    // A cut must not click; short enough to keep the start of a word.
    let soft = (SAMPLE_RATE as usize / 100).min(samples.len() / 4).max(1);
    let len = samples.len();
    for (i, s) in samples.iter_mut().enumerate() {
        let edge = (i as f32 / (soft as f32 / 5.0)).min((len - 1 - i) as f32 / soft as f32);
        *s *= gain * edge.min(1.0);
    }
    Ok(())
}

/// The RMS of the loud parts, so that pauses and a long end do not count.
fn loudness(samples: &[f32]) -> f32 {
    let power = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
    let parts: Vec<f32> = samples
        .chunks(SAMPLE_RATE as usize / 20)
        .map(power)
        .collect();
    let most = parts.iter().copied().fold(0.0, f32::max);
    let loud: Vec<f32> = parts.into_iter().filter(|p| *p >= most / 10.0).collect();
    (loud.iter().sum::<f32>() / loud.len().max(1) as f32)
        .sqrt()
        .max(1e-6)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 16 bit WAV with a tone.
    fn wav(rate: u32, channels: u16, seconds: f32, level: f32) -> Vec<u8> {
        let frames = (rate as f32 * seconds) as u32;
        let size = frames * u32::from(channels) * 2;
        let mut data = b"RIFF".to_vec();
        data.extend((36 + size).to_le_bytes());
        data.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        data.extend(channels.to_le_bytes());
        data.extend(rate.to_le_bytes());
        data.extend((rate * u32::from(channels) * 2).to_le_bytes());
        data.extend((channels * 2).to_le_bytes());
        data.extend(b"\x10\0data");
        data.extend(size.to_le_bytes());
        for i in 0..frames {
            let s = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * level;
            for _ in 0..channels {
                data.extend(((s * 32767.0) as i16).to_le_bytes());
            }
        }
        data
    }

    fn write(folder: &Path, files: &[(&str, &[u8])]) {
        for (name, data) in files {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
    }

    #[test]
    fn own_pack() {
        let dir = tempfile::tempdir().unwrap();
        let tone = wav(44_100, 2, 0.5, 0.5);
        write(
            dir.path(),
            &[
                ("pack.ini", b"name = Bells\r\nauthor = Ann\r\n"),
                ("connected.wav", &tone),
                ("Switched.WAV", &tone),
                ("poked.ogg", b"no sound at all"),
            ],
        );
        let about = info(dir.path()).unwrap();
        assert_eq!((&*about.name, &*about.author), ("Bells", "Ann"));
        assert!(!about.for_ts3);
        let pack = load(dir.path()).unwrap();
        let length = pack.samples(Sound::Connected).unwrap().len();
        assert!((23_900..24_100).contains(&length), "{length}");
        assert!(pack.samples(Sound::Moved).is_some(), "as switched");
        assert!(pack.samples(Sound::Joined).is_none());
        assert!(pack.samples(Sound::Poked).is_none());
        assert_eq!(pack.problems.len(), 1);
        assert!(pack.problems[0].starts_with("poked.ogg: not a WAV"));
    }

    #[test]
    fn teamspeak_pack() {
        let dir = tempfile::tempdir().unwrap();
        let tone = wav(22_050, 1, 0.2, 0.5);
        let ini = br#"[info]
name     = Test "Pack"
[soundfiles]
# comment = no
CONNECTION_CONNECTED = play("../default/connected.wav")
connection_disconnected=play( "bye.wav" )
CONNECTION_LOST_CONNECTION = say("Connection lost")
CLIENT_CONNECTION_CONNECTED_SERVER =
CLIENT_CONNECTION_CONNECTED_CURRENT_CHANNEL = play("${clientType}_in.wav")
YOU_WERE_KICKED_FROM_SERVER = play("missing.wav")
"#;
        write(
            dir.path(),
            &[
                ("default/connected.wav", &tone),
                ("mine/sound/x/settings.ini", ini),
                ("mine/sound/x/bye.wav", &tone),
                ("mine/sound/x/neutral_in.wav", &tone),
            ],
        );
        // As an unpacked .ts3_soundpack; the pack next to it is not there.
        let pack = load(&dir.path().join("mine")).unwrap();
        assert!(pack.samples(Sound::Connected).is_none());
        assert!(pack.samples(Sound::Disconnected).is_some());

        fs::rename(dir.path().join("mine/sound/x"), dir.path().join("x")).unwrap();
        let about = info(&dir.path().join("x")).unwrap();
        assert_eq!(about.name, "Test \"Pack");
        assert!(about.for_ts3);
        let pack = load(&dir.path().join("x")).unwrap();
        let has = |sound| pack.samples(sound).is_some();
        assert!(has(Sound::Connected) && has(Sound::Disconnected));
        assert!(!has(Sound::ConnectionLost), "a text to read aloud");
        assert!(has(Sound::UserConnectedHere));
        assert!(!has(Sound::UserConnected), "it would say the wrong channel");
        assert!(!has(Sound::Kicked));

        let texts =
            b"CONNECTION_CONNECTED = say(\"Hi\")\nSPECIAL_MIC_CLICK_OTHER_ON = play(\"on.wav\")";
        write(
            dir.path(),
            &[("texts/settings.ini", texts), ("texts/on.wav", &tone)],
        );
        assert!(info(&dir.path().join("texts")).is_err());
    }

    #[test]
    fn stays_in_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                ("a/x.wav", b"x"),
                ("b/y.wav", b"y"),
                ("z.wav", b"z"),
                ("a/c/d.wav", b"d"),
            ],
        );
        let pack = dir.path().join("a");
        for good in ["x.wav", "X.WAV", "c/d.wav", r"c\d.wav", "../b/y.wav"] {
            assert!(existing(&pack, good).is_some(), "{good}");
        }
        let full = dir.path().join("z.wav").to_string_lossy().into_owned();
        for bad in [
            "",
            "c",
            "../z.wav",
            "../../a/x.wav",
            "../a/../z.wav",
            "c/../../z.wav",
            r"\\server\share\x.wav",
            "//server/share/x.wav",
            r"C:\x.wav",
            "C:x.wav",
            &full,
        ] {
            assert!(existing(&pack, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn all_sounds_are_equally_loud() {
        let path = Path::new("x.wav");
        for level in [0.05, 0.3, 1.0] {
            let mut samples = decode(wav(48_000, 1, 0.5, level), path).unwrap();
            even_out(&mut samples).unwrap();
            let loud = loudness(&samples);
            assert!((loud / LOUDNESS - 1.0).abs() < 0.1, "{level}: {loud}");
            assert_eq!((samples[0], *samples.last().unwrap()), (0.0, 0.0));
        }
        let mut silent = vec![0.0; 1000];
        assert!(even_out(&mut silent).is_err());
        // VoxDen's own tones, for comparison.
        for sound in Sound::ALL {
            let own = loudness(&sound.samples());
            assert!((LOUDNESS / 3.0..LOUDNESS * 1.6).contains(&own), "{own}");
        }
    }

    #[test]
    fn long_and_broken_files() {
        let path = Path::new("x.wav");
        let long = decode(wav(8_000, 1, 9.0, 0.5), path).unwrap();
        assert_eq!(long.len(), MAX_SECONDS * SAMPLE_RATE as usize);
        let mut cut = wav(48_000, 1, 1.0, 0.5);
        cut.truncate(20_000);
        let _ = decode(cut, path);
        assert!(decode(b"RIFF".to_vec(), path).is_err());
        assert!(decode(Vec::new(), path).is_err());
    }

    /// What VoxDen makes of real packs: `VOXDEN_PACKS=folder cargo test -p voxden real_packs --
    /// --ignored --nocapture`, with the packs as folders in it.
    #[test]
    #[ignore = "needs sound packs"]
    fn real_packs() {
        let place = std::env::var_os("VOXDEN_PACKS").expect("VOXDEN_PACKS is not set");
        let mut folders: Vec<_> = fs::read_dir(place).unwrap().flatten().collect();
        folders.sort_by_key(|f| f.file_name());
        for folder in folders {
            println!("== {}", folder.path().display());
            let start = std::time::Instant::now();
            let pack = match load(&folder.path()) {
                Ok(pack) => pack,
                Err(e) => {
                    println!("   {e:#}");
                    continue;
                }
            };
            println!(
                "   {:?} in {:?}",
                info(&folder.path()).unwrap(),
                start.elapsed()
            );
            println!("   problems: {:?}", pack.problems);
            for sound in Sound::ALL {
                match pack.samples(sound) {
                    Some(s) => println!(
                        "   {:24} {:.2} s, loudness {:.3}, peak {:.2}",
                        sound.file_name(),
                        s.len() as f32 / SAMPLE_RATE as f32,
                        loudness(s),
                        s.iter().fold(0.0f32, |m, s| m.max(s.abs()))
                    ),
                    None => println!("   {:24} own tone", sound.file_name()),
                }
            }
        }
    }
}
