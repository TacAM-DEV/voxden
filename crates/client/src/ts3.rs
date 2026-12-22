//! Takes over the settings of a TeamSpeak 3 client on the same PC. The installer runs it
//! with `--take-over-ts3`, before VoxDen has settings of its own.

use std::{collections::HashMap, fs, path::Path, path::PathBuf, process::ExitCode};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use voxden_remote::config_dir;

use crate::{
    audio::{device_names, Direction},
    settings::{Settings, TalkMode},
    soundpack, ts3_hotkeys,
};

/// The pack TeamSpeak 3 calls "Sounds deactivated".
const NO_SOUNDS: &str = "nosounds";

/// What a TeamSpeak 3 client knows that VoxDen can use.
#[derive(Debug, Default, PartialEq)]
pub struct Ts3Settings {
    pub nick: Option<String>,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub voice_activation: Option<bool>,
    pub noise_suppression: Option<bool>,
    /// Voice volume in dB.
    pub volume_db: Option<f32>,
    /// Volume of the sounds in dB.
    pub sounds_db: Option<f32>,
    pub sounds_off: bool,
    /// The folder name of the sound pack.
    pub sound_pack: Option<String>,
    pub hotkeys: ts3_hotkeys::Found,
}

/// Where TeamSpeak 3 keeps its settings.
pub fn ts3_database() -> Option<PathBuf> {
    let path = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?).join("TS3Client")
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".ts3client")
    }
    .join("settings.db");
    path.is_file().then_some(path)
}

/// Where TeamSpeak 6 keeps its settings, of which VoxDen reads the hotkeys.
fn ts6_database() -> Option<PathBuf> {
    // Elsewhere the keys have other codes.
    let base = std::env::var_os("APPDATA").filter(|_| cfg!(windows))?;
    let folder = PathBuf::from(base).join("TeamSpeak").join("Default");
    let path = folder.join("settings.db");
    path.is_file().then_some(path)
}

/// TeamSpeak keeps a profile as lines of `key=value`.
fn ini(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect()
}

pub fn read(path: &Path) -> Result<Ts3Settings> {
    // Read only, and not in the way of a TeamSpeak that is running.
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags).context("cannot open the database")?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    let value = |table: &str, key: &str| -> Option<String> {
        let sql = format!("SELECT value FROM \"{table}\" WHERE key = ?1");
        db.query_row(&sql, [key], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .filter(|v| !v.trim().is_empty())
    };
    let profile = |kind: &str| {
        let name = value("Profiles", &format!("Default{kind}Profile"))?;
        value("Profiles", &format!("{kind}/{name}"))
    };

    let mut found = Ts3Settings {
        nick: value("Connecting", "LastUsedServerNickName").map(|n| n.trim().to_string()),
        ..Default::default()
    };
    if let Some(capture) = profile("Capture") {
        let capture = ini(&capture);
        found.input_device = capture.get("DeviceDisplayName").map(|d| d.to_string());
    }
    let capture_name = value("Profiles", "DefaultCaptureProfile");
    let processing =
        capture_name.and_then(|n| value("Profiles", &format!("Capture/{n}/PreProcessing")));
    if let Some(processing) = processing {
        let processing = ini(&processing);
        let flag = |key| processing.get(key).map(|v| *v == "true");
        // Sending all the time is voice activation that never closes.
        let open = flag("continous_transmission").unwrap_or(false);
        found.voice_activation = flag("vad").map(|vad| vad || open);
        found.noise_suppression = flag("denoise");
    }
    if let Some(playback) = profile("Playback") {
        let playback = ini(&playback);
        found.output_device = playback.get("DeviceDisplayName").map(|d| d.to_string());
        let db = |key| playback.get(key).and_then(|v: &&str| v.parse::<f32>().ok());
        found.volume_db = db("VolumeModifier");
        found.sounds_db = db("VolumeFactorWaveDb");
    }
    found.sound_pack = value("Notifications", "SoundPack");
    found.sounds_off = found.sound_pack.as_deref() == Some(NO_SOUNDS);
    let profile = value("Application", "HotkeyProfile");
    found.hotkeys = ts3_hotkeys::read(&db, profile.as_deref());
    Ok(found)
}

/// Copies the sound packs of TeamSpeak 3 to VoxDen and returns the one to use: `chosen`, or
/// else the one TeamSpeak uses, each as its copy. Without TeamSpeak 3 the same for version 6.
pub fn take_sound_packs(chosen: Option<PathBuf>) -> Option<PathBuf> {
    soundpack::copy_from_ts3();
    let has_ts3 = soundpack::of_ts3("default").is_some();
    let ts6 = (!has_ts3).then(soundpack::copy_from_ts6).flatten();
    chosen
        .or_else(sound_pack)
        .map(|pack| soundpack::copy_of(&pack))
        .or(ts6)
}

/// The sound pack that TeamSpeak 3 uses on this PC, or the one it comes with. `None` if there is
/// no TeamSpeak 3 or if it plays no sounds.
fn sound_pack() -> Option<PathBuf> {
    let found = ts3_database().and_then(|path| read(&path).ok());
    let found = found.unwrap_or_default();
    if found.sounds_off {
        return None;
    }
    let chosen = found.sound_pack.and_then(|name| soundpack::of_ts3(&name));
    chosen.or_else(|| soundpack::of_ts3("default"))
}

/// From dB to the factor VoxDen's sliders use (0 to 200 %).
fn factor(db: f32) -> f32 {
    (10f32.powf(db / 20.0) * 100.0).round() / 100.0
}

/// Puts what was found into the settings. A device is only taken if this PC has one of that
/// name. Returns what was taken over, for the log.
pub fn apply(
    found: &Ts3Settings,
    settings: &mut Settings,
    inputs: &[String],
    outputs: &[String],
) -> Vec<String> {
    let mut taken = Vec::new();
    if let Some(nick) = found.nick.as_ref().filter(|n| !n.is_empty()) {
        settings.nick = nick.clone();
        taken.push(format!("nickname: {nick}"));
    }
    if let Some(device) = found.input_device.as_ref().filter(|d| inputs.contains(d)) {
        settings.input_device = Some(device.clone());
        taken.push(format!("microphone: {device}"));
    }
    if let Some(device) = found.output_device.as_ref().filter(|d| outputs.contains(d)) {
        settings.output_device = Some(device.clone());
        taken.push(format!("speakers: {device}"));
    }
    if let Some(vad) = found.voice_activation {
        settings.talk_mode = if vad {
            TalkMode::VoiceActivation
        } else {
            TalkMode::PushToTalk
        };
        taken.push(format!("talk mode: {:?}", settings.talk_mode));
    }
    if let Some(on) = found.noise_suppression {
        settings.noise_suppression = on;
        taken.push(format!(
            "noise suppression: {}",
            if on { "on" } else { "off" }
        ));
    }
    if let Some(db) = found.volume_db {
        settings.volume = factor(db).clamp(0.0, 2.0);
        taken.push(format!("volume: {:.0} %", settings.volume * 100.0));
    }
    if found.sounds_off {
        settings.sounds = false;
        taken.push("sounds: off".into());
    } else if let Some(db) = found.sounds_db {
        settings.sound_volume = factor(db).clamp(0.05, 2.0);
        taken.push(format!(
            "sound volume: {:.0} %",
            settings.sound_volume * 100.0
        ));
    }
    taken
}

/// `voxden --take-over-ts3`. Writes what it did to `ts3-settings.txt` in the configuration
/// folder, as the installer shows no output.
pub fn run() -> ExitCode {
    let report = config_dir().join("ts3-settings.txt");
    let (text, code) = match take_over() {
        Ok(text) => (text, ExitCode::SUCCESS),
        Err(e) => (format!("Nothing taken over: {e:#}\n"), ExitCode::FAILURE),
    };
    let _ = fs::write(report, report_bytes(&text));
    print!("{text}");
    code
}

/// On Windows UTF-16 with BOM and Windows line ends, which the installer and Notepad read.
fn report_bytes(text: &str) -> Vec<u8> {
    if cfg!(windows) {
        let text = text.replace('\n', "\r\n");
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    } else {
        text.as_bytes().to_vec()
    }
}

/// A VoxDen installed for all users takes over the settings of each user at their first
/// start, as the setup ran with the rights of an administrator, who may be somebody else.
pub fn take_over_if_asked() {
    let asked = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.join(MARKER)))
        .is_some_and(|marker| marker.exists());
    if asked && !config_dir().join("settings.json").exists() {
        let _ = take_over();
    }
}

/// Written by the setup next to the program.
const MARKER: &str = "take-over-ts3";

fn take_over() -> Result<String> {
    if config_dir().join("settings.json").exists() {
        return Ok("VoxDen has settings already; they stay as they are.\n".into());
    }
    let ts3 = ts3_database();
    let version = if ts3.is_some() { 3 } else { 6 };
    let path = ts3.or_else(ts6_database);
    let path = path.context("no TeamSpeak settings found")?;
    let found = read(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut settings = Settings::default();
    let inputs = device_names(Direction::Input);
    let outputs = device_names(Direction::Output);
    let mut taken = apply(&found, &mut settings, &inputs, &outputs);
    // The codes of the keys are those of Windows only there.
    if cfg!(windows) {
        taken.extend(ts3_hotkeys::apply(&found.hotkeys, &mut settings));
    }
    settings.decide_sound_pack(take_sound_packs);
    let pack = settings.sound_pack.as_deref();
    if let Some(pack) = pack.and_then(|p| soundpack::info(p).ok()) {
        taken.push(format!("sound pack: {}", pack.name));
    }
    settings.save()?;
    let mut text = format!(
        "Taken over from TeamSpeak {version} ({}):\n",
        path.display()
    );
    for line in &taken {
        text += &format!("- {line}\n");
    }
    text += if cfg!(windows) {
        "Bookmarks and identities are not taken over.\n"
    } else {
        "Hotkeys, bookmarks and identities are not taken over.\n"
    };
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database(rows: &[(&str, &str, &str)]) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = Connection::open(file.path()).unwrap();
        for table in ["Profiles", "Connecting", "Notifications", "Application"] {
            let sql = format!("CREATE TABLE {table} (timestamp INTEGER, key TEXT, value TEXT)");
            db.execute(&sql, []).unwrap();
        }
        for (table, key, value) in rows {
            let sql = format!("INSERT INTO {table} VALUES (0, ?1, ?2)");
            db.execute(&sql, [key, value]).unwrap();
        }
        file
    }

    fn like_a_real_client() -> tempfile::NamedTempFile {
        database(&[
            ("Profiles", "DefaultCaptureProfile", "Standard"),
            ("Profiles", "DefaultPlaybackProfile", "Standard"),
            (
                "Profiles",
                "Capture/Standard",
                "Mode=\nDeviceDisplayName=Mikrofon (2- USB Mic)\nDevice={0.0.1.00000000}.{x}",
            ),
            (
                "Profiles",
                "Capture/Standard/PreProcessing",
                "denoise=true\nvad=true\ncontinous_transmission=false\nvoiceactivation_level=-10",
            ),
            (
                "Profiles",
                "Playback/Standard",
                "VolumeFactorWaveDb=-17\nDeviceDisplayName=Lautsprecher (Headset)\nVolumeModifier=-6",
            ),
            ("Connecting", "LastUsedServerNickName", "Alice"),
            ("Connecting", "LastUsedServerPassword_UNENCRYPTED", "secret"),
            ("Notifications", "SoundPack", "default_speech"),
        ])
    }

    #[test]
    fn reads_what_voxden_can_use() {
        let file = like_a_real_client();
        let found = read(file.path()).unwrap();
        assert_eq!(
            found,
            Ts3Settings {
                nick: Some("Alice".into()),
                input_device: Some("Mikrofon (2- USB Mic)".into()),
                output_device: Some("Lautsprecher (Headset)".into()),
                voice_activation: Some(true),
                noise_suppression: Some(true),
                volume_db: Some(-6.0),
                sounds_db: Some(-17.0),
                sounds_off: false,
                sound_pack: Some("default_speech".into()),
                hotkeys: Default::default(),
            }
        );
    }

    #[test]
    fn puts_it_into_the_settings() {
        let found = read(like_a_real_client().path()).unwrap();
        let mut settings = Settings::default();
        let inputs = vec!["Mikrofon (2- USB Mic)".to_string()];
        let taken = apply(&found, &mut settings, &inputs, &[]);
        assert_eq!(settings.nick, "Alice");
        assert_eq!(
            settings.input_device.as_deref(),
            Some("Mikrofon (2- USB Mic)")
        );
        // Not on this PC: stays at the system default.
        assert_eq!(settings.output_device, None);
        assert_eq!(settings.talk_mode, TalkMode::VoiceActivation);
        assert!(settings.noise_suppression);
        assert_eq!(settings.volume, 0.5);
        assert_eq!(settings.sound_volume, 0.14);
        assert!(taken.iter().all(|line| !line.contains("secret")));
        assert_eq!(taken.len(), 6);
    }

    #[test]
    fn push_to_talk_and_no_sounds() {
        let file = database(&[
            ("Profiles", "DefaultCaptureProfile", "Mine"),
            (
                "Profiles",
                "Capture/Mine/PreProcessing",
                "vad=false\ndenoise=false",
            ),
            ("Notifications", "SoundPack", "nosounds"),
        ]);
        let found = read(file.path()).unwrap();
        let mut settings = Settings {
            talk_mode: TalkMode::VoiceActivation,
            ..Settings::default()
        };
        apply(&found, &mut settings, &[], &[]);
        assert_eq!(settings.talk_mode, TalkMode::PushToTalk);
        assert!(!settings.noise_suppression);
        assert!(!settings.sounds);
        assert_eq!(settings.nick, "");
    }

    #[test]
    fn finds_the_hotkeys_of_the_active_profile() {
        let file = database(&[("Application", "HotkeyProfile", "mine")]);
        ts3_hotkeys::tests::insert(&Connection::open(file.path()).unwrap());
        assert_eq!(read(file.path()).unwrap().hotkeys.hotkeys.len(), 5);
    }

    #[test]
    fn an_empty_database_changes_nothing() {
        let found = read(database(&[]).path()).unwrap();
        assert_eq!(found, Ts3Settings::default());
        let mut settings = Settings::default();
        assert!(apply(&found, &mut settings, &[], &[]).is_empty());
        assert_eq!(settings, Settings::default());
    }
}
