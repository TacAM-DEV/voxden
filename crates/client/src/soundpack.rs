//! Sound packs: a folder with one sound file per event, made for VoxDen or for TeamSpeak 3.
//!
//! A pack comes from somebody else, so it only names files beside it, and its sounds are cut to
//! a length and brought to the loudness of VoxDen's own tones. What it lacks, the tones replace.

use std::{
    collections::{BTreeSet, HashMap},
    ffi::{OsStr, OsString},
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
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

use crate::{
    lang::{tf, tr},
    sounds::Sound,
    speech,
};

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_INI_BYTES: u64 = 256 * 1024;
const MAX_SECONDS: usize = 5;
/// Texts have names in them, which take their time.
const MAX_SPOKEN_SECONDS: usize = 8;
const MAX_PACKED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PACKED_FILES: usize = 2000;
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

/// The folder of the copy of TeamSpeak 6's sounds.
const TS6: &str = "TeamSpeak 6";
/// TeamSpeak 6 has nearly the files of TeamSpeak 3, but nothing that says what to play when.
/// Clicks for talking are missing there.
const TS6_EVENTS: &str = r#"name = TeamSpeak 6
author = TeamSpeak Systems GmbH
CONNECTION_CONNECTED = play("connected.wav")
CONNECTION_DISCONNECTED = play("disconnected.wav")
CONNECTION_LOST_CONNECTION = play("connection_lost.wav")
SERVER_ERROR = play("error.wav")
CLIENT_CONNECTION_CONNECTED_CURRENT_CHANNEL = play("neutral_connection_connected_currentchannel.wav")
CLIENT_CONNECTION_DISCONNECTED_CURRENT_CHANNEL = play("neutral_connection_disconnected_currentchannel.wav")
CLIENT_SWITCHED_TO_CURRENT_CHANNEL_STAYS = play("neutral_switched_tocurrentchannel.wav")
CLIENT_SWITCHED_FROM_CURRENT_CHANNEL_STAYS = play("neutral_switched_awayfromcurrentchannel.wav")
YOU_SWITCHED_CHANNEL = play("channel_switched.wav")
YOU_WERE_MOVED_TO_DIFFERENT_CHANNEL = play("you_were_moved.wav")
YOU_WERE_KICKED_FROM_SERVER = play("you_kicked_server.wav")
YOU_WERE_KICKED_FROM_CHANNEL = play("you_kicked_channel.wav")
CHAT_RECEIVED_MESSAGE_CLIENT = play("chat_message_inbound.wav")
CHAT_RECEIVED_MESSAGE_CHANNEL = play("chat_message_inbound.wav")
CHAT_RECEIVED_MESSAGE_SERVER = play("chat_message_inbound.wav")
OTHER_RECEIVED_POKE = play("you_were_poked.wav")
SOUND_CAPTURE_MUTED = play("mic_muted.wav")
SOUND_CAPTURE_UNMUTED = play("mic_activated.wav")
SOUND_PLAYBACK_MUTED = play("sound_muted.wav")
SOUND_PLAYBACK_UNMUTED = play("sound_resumed.wav")
SPECIAL_TALKING_WHILE_MUTED = play("stop_talking.wav")
"#;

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
    /// Texts to read aloud, with placeholders for names. Empty if this PC has no voice.
    texts: HashMap<Sound, String>,
    /// Files that cannot be played, and why.
    pub problems: Vec<String>,
}

impl Pack {
    /// 48 kHz mono samples; `None` = VoxDen's own tone.
    pub fn samples(&self, sound: Sound) -> Option<&[f32]> {
        self.sounds.get(&sound).map(Vec::as_slice)
    }

    /// What to read aloud instead, for some packs made for TeamSpeak.
    pub fn text(&self, sound: Sound) -> Option<&str> {
        self.texts.get(&sound).map(String::as_str)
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

/// The packs in that folder and those of a TeamSpeak 3 on this PC that were not copied, without
/// those whose copy was `deleted`.
pub fn find(deleted: &BTreeSet<String>) -> Vec<Info> {
    find_in(&folder(), &ts3_folders(), deleted)
}

fn find_in(own: &Path, ts3: &[PathBuf], deleted: &BTreeSet<String>) -> Vec<Info> {
    let hidden = |name: OsString| is_in(deleted, &name) || is_for_ts3(&own.join(name));
    let mut packs = Vec::new();
    for place in std::iter::once(own).chain(ts3.iter().map(PathBuf::as_path)) {
        let folders = fs::read_dir(place).into_iter().flatten().flatten();
        let mut found: Vec<Info> = folders
            .filter(|f| place == own || !hidden(f.file_name()))
            .filter_map(|f| info(&f.path()).ok())
            .collect();
        found.sort_by_key(|p| p.name.to_lowercase());
        packs.extend(found);
    }
    packs
}

fn is_in(deleted: &BTreeSet<String>, name: &OsStr) -> bool {
    deleted.contains(&*name.to_string_lossy())
}

/// The folder to delete for the pack in `pack`; `None` if it is not in VoxDen's own folder.
pub fn deletable(pack: &Path) -> Option<PathBuf> {
    deletable_in(&folder(), pack)
}

/// An unpacked `.ts3_soundpack` is deeper inside, but goes as a whole.
fn deletable_in(own: &Path, pack: &Path) -> Option<PathBuf> {
    let inside = pack.strip_prefix(own).ok()?;
    let plain = inside
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    let first = inside.components().next().filter(|_| plain)?;
    Some(own.join(first))
}

fn is_for_ts3(folder: &Path) -> bool {
    info(folder).is_ok_and(|pack| pack.for_ts3)
}

/// Copies the packs of a TeamSpeak 3 on this PC into VoxDen's folder, so that they stay when
/// TeamSpeak is removed. Not those whose copy was `deleted`.
pub fn copy_from_ts3(deleted: &BTreeSet<String>) {
    copy_packs(&ts3_folders(), &folder(), deleted);
}

fn copy_packs(places: &[PathBuf], to: &Path, deleted: &BTreeSet<String>) {
    for place in places {
        let packs = fs::read_dir(place).into_iter().flatten().flatten();
        let packs = packs.filter(|p| !is_in(deleted, &p.file_name()));
        for pack in packs.filter(|p| is_for_ts3(&p.path())) {
            // One that cannot be copied is still played from where it is.
            let _ = copy_pack(&pack.path(), &to.join(pack.file_name()), None);
        }
    }
}

/// For a PC with TeamSpeak 6 only: copies its sounds the same way and returns the copy.
pub fn copy_from_ts6() -> Option<PathBuf> {
    copy_ts6(&ts6_folders(), &folder())
}

/// Where that copy is or will be, if there are sounds to copy.
pub fn of_ts6() -> Option<PathBuf> {
    let there = ts6_folders().iter().any(|p| p.is_dir());
    there.then(|| folder().join(TS6))
}

fn copy_ts6(places: &[PathBuf], to: &Path) -> Option<PathBuf> {
    let from = places.iter().find(|p| p.is_dir())?;
    let copy = to.join(TS6);
    // It is there already if the settings were lost.
    let _ = copy_pack(from, &copy, Some(TS6_EVENTS));
    is_for_ts3(&copy).then_some(copy)
}

fn ts6_folders() -> Vec<PathBuf> {
    const SOUNDS: &str = "html/client_ui/sound/default";
    if !cfg!(windows) {
        return vec![Path::new("/opt/teamspeak").join(SOUNDS)];
    }
    let places = [
        ("ProgramFiles", "TeamSpeak"),
        ("LOCALAPPDATA", "Programs/TeamSpeak"),
    ];
    let base = |(base, rest)| Some(PathBuf::from(std::env::var_os(base)?).join(rest));
    let folders = places.into_iter().filter_map(base);
    folders.map(|f| f.join(SOUNDS)).collect()
}

/// Only its sounds and the file that describes them, or `events` as that file. Never over a
/// folder that is there.
fn copy_pack(from: &Path, to: &Path, events: Option<&str>) -> Result<()> {
    ensure!(!to.exists(), tr("there is a pack already"));
    // Under another name first, so that half a pack never looks like a whole one.
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    if part.exists() {
        fs::remove_dir_all(&part)?;
    }
    let copy = || {
        copy_files(from, &part)?;
        if let Some(events) = events {
            fs::write(part.join(TS3), events)?;
        }
        Ok(fs::rename(&part, to)?)
    };
    let copied = copy();
    if copied.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    copied
}

fn copy_files(from: &Path, to: &Path) -> Result<()> {
    let (mut bytes, mut files) = (0, 0);
    let mut folders = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((from, to)) = folders.pop() {
        fs::create_dir_all(&to)?;
        for entry in fs::read_dir(&from)? {
            let entry = entry?;
            files += 1;
            ensure!(files <= MAX_PACKED_FILES, tr("too many files in it"));
            let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
            if kind.is_dir() {
                folders.push((entry.path(), target));
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
            let size = entry.metadata()?.len();
            let wanted = ENDINGS.contains(&ending) || name == TS3;
            if !kind.is_file() || !wanted || size > MAX_FILE_BYTES {
                continue;
            }
            bytes += size;
            ensure!(bytes <= MAX_PACKED_BYTES, tr("it is too big"));
            // Not `fs::copy`: a file that is read-only there should not be here.
            fs::write(target, fs::read(entry.path())?)?;
        }
    }
    Ok(())
}

/// The copy of `pack` if it is one of TeamSpeak's folder and was copied, or else itself.
pub fn copy_of(pack: &Path) -> PathBuf {
    copy_in(&ts3_folders(), &folder(), pack)
}

fn copy_in(places: &[PathBuf], own: &Path, pack: &Path) -> PathBuf {
    let of_ts3 = pack.parent().is_some_and(|p| places.iter().any(|f| f == p));
    let copy = pack.file_name().map(|name| own.join(name));
    copy.filter(|copy| of_ts3 && is_for_ts3(copy))
        .unwrap_or_else(|| pack.to_path_buf())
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

/// The pack in the folder `name` of a TeamSpeak 3 on this PC.
pub fn of_ts3(name: &str) -> Option<PathBuf> {
    named_in(&ts3_folders(), name)
}

fn named_in(places: &[PathBuf], name: &str) -> Option<PathBuf> {
    if name.is_empty() || name == ".." || name.contains(['/', '\\', ':']) {
        return None;
    }
    let mut packs = places.iter().filter_map(|p| info(&p.join(name)).ok());
    packs.next().map(|pack| pack.folder)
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
    let any = Sound::ALL
        .into_iter()
        .any(|sound| wanted(folder, ts3.as_ref(), sound).is_some());
    ensure!(any, tr("there are no sounds for VoxDen in this folder"));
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
    load_for(folder, speech::available)
}

fn load_for(folder: &Path, can_speak: impl Fn() -> bool) -> Result<Pack> {
    ensure!(folder.is_dir(), tr("its folder is gone"));
    let info = info(folder)?;
    let ts3 = info.for_ts3.then(|| read_ini(&info.folder.join(TS3)));
    let ts3 = ts3.flatten();
    let mut pack = Pack {
        sounds: HashMap::new(),
        texts: HashMap::new(),
        problems: Vec::new(),
    };
    for sound in Sound::ALL {
        let path = match wanted(&info.folder, ts3.as_ref(), sound) {
            Some(Source::File(path)) => path,
            Some(Source::Text(text)) => {
                pack.texts.insert(sound, text);
                continue;
            }
            None => continue,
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
    if !pack.texts.is_empty() && !can_speak() {
        pack.texts.clear();
        let missing = if cfg!(windows) {
            tr("Windows has no voice to read its texts aloud")
        } else {
            tr("install espeak-ng to have its texts read aloud")
        };
        pack.problems.push(missing.into());
    }
    ensure!(
        !pack.sounds.is_empty() || !pack.texts.is_empty(),
        tf(
            "none of its sounds can be played ({})",
            &[&(pack.problems.join(", "))]
        )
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

enum Source {
    File(PathBuf),
    Text(String),
}

/// What the pack has for `sound`.
fn wanted(folder: &Path, ts3: Option<&HashMap<String, String>>, sound: Sound) -> Option<Source> {
    if let Some(ini) = ts3 {
        let source = |key: &&str| {
            let value = ini.get(*key)?;
            if let Some(text) = argument(value, "say") {
                return (!text.trim().is_empty()).then(|| Source::Text(text.into()));
            }
            // VoxDen does not tell friends and blocked users apart here.
            let name = argument(value, "play")?.replace("${clientType}", "neutral");
            existing(folder, &name)
                .or_else(|| of_teamspeak(&name))
                .map(Source::File)
        };
        return sound.ts3_events().iter().find_map(source);
    }
    let named = |sound: Sound| {
        let name = sound.file_name();
        let mut files = ENDINGS.iter().map(|ending| format!("{name}.{ending}"));
        files.find_map(|file| existing(folder, &file))
    };
    named(sound)
        .or_else(|| named(sound.base()))
        .map(Source::File)
}

/// The `…` in `play("…")`, a file, or `say("…")`, a text to read aloud.
fn argument<'a>(value: &'a str, function: &str) -> Option<&'a str> {
    let rest = value.trim().strip_prefix(function)?.trim_start();
    let rest = rest.strip_prefix('(')?.trim_start().strip_prefix('"')?;
    Some(rest.split_once('"')?.0)
}

/// `../default/x.wav` means a pack that comes with TeamSpeak, wherever this one is.
fn of_teamspeak(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let name = name.strip_prefix("../").filter(|n| n.contains('/'))?;
    ts3_folders().iter().find_map(|f| existing(f, name))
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
    // Old packs are in the encoding of Western Windows.
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| e.as_bytes().iter().map(|b| char::from(*b)).collect());
    let lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    let pairs = lines
        .filter(|l| !l.starts_with(['#', ';', '[']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_uppercase(), v.trim().to_string()));
    Some(pairs.collect())
}

fn read(path: &Path) -> Result<Vec<f32>> {
    let size = fs::metadata(path)?.len();
    ensure!(size <= MAX_FILE_BYTES, tr("bigger than 2 MB"));
    let mut samples = decode(fs::read(path)?, path, MAX_SECONDS)?;
    even_out(&mut samples)?;
    Ok(samples)
}

/// `text` read aloud, as loud as the other sounds. Takes a moment.
pub fn speak(text: &str) -> Result<Vec<f32>> {
    let data = speech::speak(text)?;
    let mut samples = decode(data, Path::new("speech.wav"), MAX_SPOKEN_SECONDS)?;
    without_silence(&mut samples);
    even_out(&mut samples)?;
    Ok(samples)
}

/// Voices add up to a second of silence, in which the next sound would be left out.
fn without_silence(samples: &mut Vec<f32>) {
    let least = samples.iter().fold(0.0f32, |m, s| m.max(s.abs())) / 100.0;
    let margin = SAMPLE_RATE as usize / 20;
    let loud = |s: &f32| s.abs() > least;
    if let Some(last) = samples.iter().rposition(loud) {
        samples.truncate(last + margin);
    }
    if let Some(first) = samples.iter().position(loud) {
        samples.drain(..first.saturating_sub(margin));
    }
}

/// Unpacks a `.ts3_soundpack` or another ZIP file with a pack into a new folder in `to`.
/// Only its sounds and the file that describes them; returns the folder.
pub fn unpack(file: &Path, to: &Path) -> Result<PathBuf> {
    let mut zip = fs::File::open(file)
        .map_err(anyhow::Error::from)
        .and_then(|f| Ok(zip::ZipArchive::new(f)?))
        .context(tr("this is not a sound pack"))?;
    ensure!(zip.len() <= MAX_PACKED_FILES, tr("too many files in it"));
    let names: Vec<String> = (0..zip.len())
        .map(|i| Ok(zip.by_index_raw(i)?.name()?.replace('\\', "/")))
        .collect::<Result<_>>()?;
    let split = |name: &str| -> (String, String) {
        let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
        (folder.into(), file.to_lowercase())
    };
    let is_sound = |file: &str| {
        let ending = file.rsplit_once('.').map_or("", |(_, e)| e);
        ENDINGS.contains(&ending)
    };
    // The folder of the pack: where it is described, or else where the first sound is.
    let place = |wanted: &dyn Fn(&str) -> bool| {
        let mut all = names.iter().map(|n| split(n));
        all.find(|(_, file)| wanted(file)).map(|(folder, _)| folder)
    };
    let inside = place(&|f| f == TS3)
        .or_else(|| place(&|f| f == INFO))
        .or_else(|| place(&is_sound))
        .context(tr("there are no sounds in this file"))?;

    fs::create_dir_all(to)?;
    let own = inside.rsplit('/').next().filter(|n| !n.is_empty());
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let name = folder_name(own.unwrap_or(&stem));
    let mut folder = to.join(&name);
    let mut number = 2;
    // Never into the folder of another pack.
    while let Err(e) = fs::create_dir(&folder) {
        ensure!(e.kind() == std::io::ErrorKind::AlreadyExists, e);
        folder = to.join(format!("{name} ({number})"));
        number += 1;
    }
    let mut left = MAX_PACKED_BYTES;
    let mut write = || -> Result<()> {
        for (i, name) in names.iter().enumerate() {
            let rest = match inside.as_str() {
                "" => Some(name.as_str()),
                inside => name.strip_prefix(inside).and_then(|n| n.strip_prefix('/')),
            };
            let Some(rest) = rest.filter(|r| !r.is_empty() && !r.ends_with('/')) else {
                continue;
            };
            let (_, file) = split(rest);
            if !(is_sound(&file) || rest == file && (file == TS3 || file == INFO)) {
                continue;
            }
            let plain = |part: &str| !part.is_empty() && part == folder_name(part);
            // Sizes in the file can be wrong, so count what really comes out.
            let mut data = Vec::new();
            zip.by_index(i)?.take(left + 1).read_to_end(&mut data)?;
            let size = data.len() as u64;
            ensure!(size <= left, tr("it is too big"));
            left -= size;
            if size > MAX_FILE_BYTES || !rest.split('/').all(plain) {
                continue;
            }
            let path = folder.join(rest);
            fs::create_dir_all(path.parent().unwrap_or(&folder))?;
            fs::write(path, data)?;
        }
        info(&folder).map(drop)
    };
    if let Err(e) = write() {
        // Made just now, so there is nothing else in it.
        let _ = fs::remove_dir_all(&folder);
        return Err(e);
    }
    Ok(folder)
}

/// `name` as one that is allowed everywhere, also on Windows.
fn folder_name(name: &str) -> String {
    let allowed = |c: char| c.is_alphanumeric() || " -_.,()[]{}$&+'!#@~".contains(c);
    let name: String = name
        .chars()
        .map(|c| if allowed(c) { c } else { '_' })
        .take(80)
        .collect();
    let name = name.trim_start().trim_end_matches(['.', ' ']);
    let device = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    let numbered = |kind| {
        device
            .strip_prefix(kind)
            .is_some_and(|n: &str| n.chars().count() == 1)
    };
    let special = ["", "CON", "PRN", "AUX", "NUL"].contains(&device.as_str());
    if special || numbered("COM") || numbered("LPT") {
        format!("_{name}")
    } else {
        name.into()
    }
}

/// To 48 kHz mono, at most this long.
fn decode(data: Vec<u8>, path: &Path, seconds: usize) -> Result<Vec<f32>> {
    let unknown = tr("not a WAV, OGG or MP3 file that VoxDen can play");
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

    let most = seconds * SAMPLE_RATE as usize;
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
        ensure!(
            (8000..=192_000).contains(&rate),
            tf("{rate} Hz is not usual", &[&rate])
        );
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
        bail!(tr("empty"));
    }
    samples.truncate(most);
    Ok(samples)
}

/// Brings a sound to the loudness of the others, with soft ends.
fn even_out(samples: &mut [f32]) -> Result<()> {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    ensure!(peak > 0.0001, tr("silent"));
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

        // Texts in the encoding of Western Windows.
        let texts = b"CONNECTION_CONNECTED = say(\"Sch\xf6n, ${servername}\")";
        write(dir.path(), &[("texts/settings.ini", texts)]);
        let folder = dir.path().join("texts");
        let pack = load_for(&folder, || true).unwrap();
        assert_eq!(
            pack.text(Sound::Connected),
            Some("Sch\u{f6}n, ${servername}")
        );
        assert!(pack.text(Sound::Disconnected).is_none());
        assert!(load_for(&folder, || false).is_err(), "nothing to hear");
    }

    #[test]
    fn finds_the_pack_of_teamspeak() {
        let dir = tempfile::tempdir().unwrap();
        let ini = br#"CONNECTION_CONNECTED = play("hi.wav")"#;
        let tone = wav(48_000, 1, 0.2, 0.5);
        let files: &[(&str, &[u8])] = &[
            ("b/default/settings.ini", ini),
            ("b/default/hi.wav", &tone),
            ("b/nosounds/settings.ini", b"name = Sounds deactivated"),
        ];
        write(dir.path(), files);
        let places = ["a", "b"].map(|p| dir.path().join(p));
        let found = |name| named_in(&places, name);
        assert_eq!(found("default"), Some(dir.path().join("b/default")));
        for none in ["nosounds", "missing", "", "..", "../b/default"] {
            assert_eq!(found(none), None, "{none}");
        }
    }

    #[test]
    fn copies_the_sounds_of_teamspeak_6() {
        let dir = tempfile::tempdir().unwrap();
        let tone = wav(48_000, 1, 0.2, 0.5);
        let files: &[(&str, &[u8])] = &[
            ("ts6/connected.wav", &tone),
            ("ts6/neutral_switched_tocurrentchannel.wav", &tone),
            ("ts6/client_joined.wav", &tone),
        ];
        write(dir.path(), files);
        let (ts6, own) = (dir.path().join("ts6"), dir.path().join("own"));
        assert_eq!(copy_ts6(&[dir.path().join("missing")], &own), None);
        let places = [dir.path().join("missing"), ts6.clone()];
        let copy = copy_ts6(&places, &own).unwrap();
        fs::remove_file(ts6.join("connected.wav")).unwrap();
        assert_eq!(copy_ts6(&places, &own), Some(copy.clone()));
        assert_eq!(info(&copy).unwrap().name, "TeamSpeak 6");
        let pack = load(&copy).unwrap();
        assert!(pack.samples(Sound::Connected).is_some());
        assert!(pack.samples(Sound::Joined).is_some());
        assert!(pack.samples(Sound::Left).is_none());
        assert!(pack.problems.is_empty());
    }

    #[test]
    fn copies_the_packs_of_teamspeak() {
        let dir = tempfile::tempdir().unwrap();
        let ini = br#"CONNECTION_CONNECTED = play("hi.wav")"#;
        let next = br#"CONNECTION_CONNECTED = play("../default/hi.wav")"#;
        let tone = wav(48_000, 1, 0.2, 0.5);
        let files: &[(&str, &[u8])] = &[
            ("ts3/default/settings.ini", ini),
            ("ts3/default/hi.wav", &tone),
            ("ts3/default/sub/other.wav", &tone),
            ("ts3/default/run.exe", b"no sound"),
            ("ts3/next/settings.ini", next),
            ("ts3/mine/settings.ini", ini),
            ("ts3/mine/hi.wav", &tone),
            ("ts3/nosounds/settings.ini", b"name = Sounds deactivated"),
            ("own/mine/hello.txt", b"of the user"),
        ];
        write(dir.path(), files);
        let (ts3, own) = (dir.path().join("ts3"), dir.path().join("own"));
        let places = [dir.path().join("missing"), ts3.clone()];
        copy_packs(&places, &own, &BTreeSet::new());
        assert!(own.join("default/sub/other.wav").is_file());
        assert!(!own.join("default/run.exe").exists());
        assert!(!own.join("nosounds").exists());
        // The folder of the user stays as it is, so that pack is used from TeamSpeak.
        assert!(!own.join("mine/hi.wav").exists());
        let copy = |name: &str| copy_in(&places, &own, &ts3.join(name));
        assert_eq!(copy("default"), own.join("default"));
        assert_eq!(copy("mine"), ts3.join("mine"));
        let elsewhere = dir.path().join("elsewhere/default");
        assert_eq!(copy_in(&places, &own, &elsewhere), elsewhere);
        let mut listed: Vec<_> = find_in(&own, &places, &BTreeSet::new())
            .into_iter()
            .map(|p| p.folder)
            .collect();
        listed.sort();
        let all = [own.join("default"), own.join("next"), ts3.join("mine")];
        assert_eq!(listed, all);

        // TeamSpeak is removed: the copies play on, a pack that was not copied does not.
        fs::remove_dir_all(&ts3).unwrap();
        for name in ["default", "next"] {
            let pack = load(&own.join(name)).unwrap();
            assert!(pack.samples(Sound::Connected).is_some(), "{name}");
        }
        assert!(load(&ts3.join("mine")).is_err());
    }

    #[test]
    fn deletes_only_own_packs() {
        let own = Path::new("/me/sounds");
        let folder = |pack: &str| deletable_in(own, Path::new(pack));
        assert_eq!(folder("/me/sounds/a"), Some(own.join("a")));
        assert_eq!(folder("/me/sounds/a/sound/b"), Some(own.join("a")));
        for other in [
            "/me/sounds",
            "/me",
            "/ts3/a",
            "/me/sounds2/a",
            "/me/sounds/../x",
        ] {
            assert_eq!(folder(other), None, "{other}");
        }
    }

    #[test]
    fn deleted_packs_of_teamspeak_stay_away() {
        let dir = tempfile::tempdir().unwrap();
        let ini = br#"CONNECTION_CONNECTED = play("hi.wav")"#;
        let tone = wav(48_000, 1, 0.2, 0.5);
        let files: &[(&str, &[u8])] = &[
            ("ts3/a/settings.ini", ini),
            ("ts3/a/hi.wav", &tone),
            ("ts3/b/settings.ini", ini),
            ("ts3/b/hi.wav", &tone),
        ];
        write(dir.path(), files);
        let (places, own) = ([dir.path().join("ts3")], dir.path().join("own"));
        let deleted = BTreeSet::from(["a".to_string()]);
        let listed = |deleted: &BTreeSet<String>| -> Vec<PathBuf> {
            let packs = find_in(&own, &places, deleted);
            packs.into_iter().map(|p| p.folder).collect()
        };
        assert_eq!(listed(&deleted), [places[0].join("b")]);
        copy_packs(&places, &own, &deleted);
        assert!(!own.join("a").exists());
        assert_eq!(listed(&deleted), [own.join("b")]);
        // Taken over again on purpose.
        copy_packs(&places, &own, &BTreeSet::new());
        assert_eq!(listed(&deleted), [own.join("a"), own.join("b")]);
    }

    fn pack_file(path: &Path, files: &[(&str, &[u8])]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in files {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn unpacks() {
        let dir = tempfile::tempdir().unwrap();
        let (file, to) = (dir.path().join("p.ts3_soundpack"), dir.path().join("packs"));
        let tone = wav(22_050, 1, 0.2, 0.5);
        let ini = br#"CONNECTION_CONNECTED = play("a/hi.wav")"#;
        pack_file(
            &file,
            &[
                ("package.ini", b"Name = X"),
                ("sound/Bells/a/hi.wav", &tone),
                ("sound/Bells/settings.ini", ini),
                ("sound/Bells/run.exe", b"no"),
                ("sound/Bells/../../../out.wav", &tone),
                ("sound/Bells/C:/out.wav", &tone),
                ("plugins/x.dll", b"no"),
            ],
        );
        let folder = unpack(&file, &to).unwrap();
        assert_eq!(folder, to.join("Bells"));
        assert!(load(&folder).unwrap().samples(Sound::Connected).is_some());
        let mut found: Vec<_> = fs::read_dir(&folder).unwrap().flatten().collect();
        found.sort_by_key(|f| f.file_name());
        let found: Vec<_> = found.iter().map(|f| f.file_name()).collect();
        assert_eq!(found, ["a", "settings.ini"]);
        assert!(!dir.path().join("out.wav").exists());
        assert_eq!(unpack(&file, &to).unwrap(), to.join("Bells (2)"));

        // An own pack without any folder is called like the file.
        pack_file(
            &file,
            &[("connected.wav", &tone), ("pack.ini", b"name = Y")],
        );
        assert_eq!(unpack(&file, &to).unwrap(), to.join("p"));

        // Nothing stays behind when it fails.
        pack_file(&file, &[("sound/Other/connected.txt", b"x")]);
        assert!(unpack(&file, &to).is_err());
        pack_file(&file, &[("sound/Other/settings.ini", b"x = 1")]);
        assert!(unpack(&file, &to).is_err());
        assert!(!to.join("Other").exists());
        fs::write(&file, b"no zip").unwrap();
        assert!(unpack(&file, &to).is_err());
    }

    #[test]
    fn folder_names() {
        for (name, safe) in [
            ("Ger_TTS_all", "Ger_TTS_all"),
            ("a:b*c", "a_b_c"),
            ("..", "_"),
            ("con", "_con"),
            ("COM1.x", "_COM1.x"),
            ("end. ", "end"),
        ] {
            assert_eq!(folder_name(name), safe, "{name}");
        }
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
            let mut samples = decode(wav(48_000, 1, 0.5, level), path, MAX_SECONDS).unwrap();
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
    fn cuts_silence_off() {
        let mut samples = vec![0.0; 48_000];
        samples[20_000..30_000].fill(0.5);
        without_silence(&mut samples);
        assert_eq!(samples.len(), 10_000 + 2 * 2400 - 1);
        without_silence(&mut Vec::new());
        let mut silent = vec![0.0; 10];
        without_silence(&mut silent);
        assert_eq!(silent.len(), 10);
    }

    #[test]
    fn long_and_broken_files() {
        let path = Path::new("x.wav");
        let long = decode(wav(8_000, 1, 9.0, 0.5), path, MAX_SECONDS).unwrap();
        assert_eq!(long.len(), MAX_SECONDS * SAMPLE_RATE as usize);
        let mut cut = wav(48_000, 1, 1.0, 0.5);
        cut.truncate(20_000);
        let _ = decode(cut, path, MAX_SECONDS);
        assert!(decode(b"RIFF".to_vec(), path, MAX_SECONDS).is_err());
        assert!(decode(Vec::new(), path, MAX_SECONDS).is_err());
    }

    /// What VoxDen makes of real packs: `VOXDEN_PACKS=folder cargo test -p voxden real_packs --
    /// --ignored --nocapture`, with the packs as folders or files in it.
    #[test]
    #[ignore = "needs sound packs"]
    fn real_packs() {
        let place = std::env::var_os("VOXDEN_PACKS").expect("VOXDEN_PACKS is not set");
        let mut folders: Vec<_> = fs::read_dir(place).unwrap().flatten().collect();
        folders.sort_by_key(|f| f.file_name());
        for folder in folders {
            println!("== {}", folder.path().display());
            let place = tempfile::tempdir().unwrap();
            let folder = match folder.path() {
                file if file.is_file() => unpack(&file, place.path()).unwrap(),
                folder => folder,
            };
            let start = std::time::Instant::now();
            let pack = match load(&folder) {
                Ok(pack) => pack,
                Err(e) => {
                    println!("   {e:#}");
                    continue;
                }
            };
            println!("   {:?} in {:?}", info(&folder).unwrap(), start.elapsed());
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
                    None => match pack.text(sound) {
                        Some(text) => {
                            let start = std::time::Instant::now();
                            let spoken = speak(text).unwrap();
                            println!(
                                "   {:24} {text:?}: {:.2} s, loudness {:.3}, made in {:?}",
                                sound.file_name(),
                                spoken.len() as f32 / SAMPLE_RATE as f32,
                                loudness(&spoken),
                                start.elapsed()
                            );
                        }
                        None => println!("   {:24} own tone", sound.file_name()),
                    },
                }
            }
        }
    }
}
