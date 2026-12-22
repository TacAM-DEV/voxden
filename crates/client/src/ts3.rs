//! Takes over the settings of a TeamSpeak 3 client on the same PC. The installer runs it
//! with `--take-over-ts3`, before VoxDen has settings of its own.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::Path,
    path::PathBuf,
    process::ExitCode,
};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use voxden_remote::config_dir;

use crate::{
    actions,
    audio::{device_names, Direction},
    hotkey::names,
    lang::{tf, tr},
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

/// What the user wants to take over, as the setup asks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parts {
    pub settings: bool,
    pub hotkeys: bool,
    pub sounds: bool,
}

impl Parts {
    /// From a list such as `settings,sounds` or `none`. Anything else, such as no list or the
    /// marker of an older setup, means everything.
    fn from_list(list: &str) -> Self {
        let mut parts = Self {
            settings: false,
            hotkeys: false,
            sounds: false,
        };
        for part in list.trim().split(',') {
            match part {
                "settings" => parts.settings = true,
                "hotkeys" => parts.hotkeys = true,
                "sounds" => parts.sounds = true,
                "none" => {}
                _ => {
                    return Self {
                        settings: true,
                        hotkeys: true,
                        sounds: true,
                    }
                }
            }
        }
        parts
    }
}

/// One setting that was taken over.
#[derive(Debug, PartialEq)]
pub struct Taken {
    what: &'static str,
    value: String,
}

fn taken(what: &'static str, value: impl Into<String>) -> Taken {
    let value = value.into();
    Taken { what, value }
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

/// The TeamSpeak to take over from: its version and its settings.
pub fn source() -> Option<(u8, PathBuf)> {
    let ts3 = ts3_database().map(|path| (3, path));
    ts3.or_else(|| ts6_database().map(|path| (6, path)))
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
    let db = Connection::open_with_flags(path, flags).context(tr("cannot open the database"))?;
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
    take_sound_packs_but(chosen, &mut BTreeSet::new())
}

/// The same without the packs the user `deleted`. Only the one to use comes back.
fn take_sound_packs_but(
    chosen: Option<PathBuf>,
    deleted: &mut BTreeSet<String>,
) -> Option<PathBuf> {
    let chosen = chosen.or_else(sound_pack);
    if let Some(name) = chosen.as_ref().and_then(|pack| pack.file_name()) {
        deleted.remove(&*name.to_string_lossy());
    }
    soundpack::copy_from_ts3(deleted);
    let has_ts3 = soundpack::of_ts3("default").is_some();
    let ts6 = (!has_ts3).then(soundpack::copy_from_ts6).flatten();
    chosen.map(|pack| soundpack::copy_of(&pack)).or(ts6)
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

/// How much quieter VoxDen makes the sounds of TeamSpeak 3 when it brings all packs to the same
/// loudness: measured with the 79 files of its default pack. Without it, sounds taken over from
/// TeamSpeak would be turned down twice.
const EVENED_OUT_DB: f32 = 13.0;

/// From dB to the factor VoxDen's sliders use (0 to 200 %).
fn factor(db: f32) -> f32 {
    (10f32.powf(db / 20.0) * 100.0).round() / 100.0
}

/// Puts what was found into the settings, without sounds and hotkeys. A device is only taken if
/// this PC has one of that name. Returns what was taken over, for the report.
pub fn apply(
    found: &Ts3Settings,
    settings: &mut Settings,
    inputs: &[String],
    outputs: &[String],
) -> Vec<Taken> {
    let mut log = Vec::new();
    if let Some(nick) = found.nick.as_ref().filter(|n| !n.is_empty()) {
        settings.nick = nick.clone();
        log.push(taken("nickname", nick));
    }
    if let Some(device) = found.input_device.as_ref().filter(|d| inputs.contains(d)) {
        settings.input_device = Some(device.clone());
        log.push(taken("microphone", device));
    }
    if let Some(device) = found.output_device.as_ref().filter(|d| outputs.contains(d)) {
        settings.output_device = Some(device.clone());
        log.push(taken("speakers", device));
    }
    if let Some(vad) = found.voice_activation {
        let (mode, name) = match vad {
            true => (TalkMode::VoiceActivation, tr("voice activation")),
            false => (TalkMode::PushToTalk, tr("push to talk")),
        };
        settings.talk_mode = mode;
        log.push(taken("talk mode", name));
    }
    if let Some(on) = found.noise_suppression {
        settings.noise_suppression = on;
        log.push(taken(
            "noise suppression",
            if on { tr("on") } else { tr("off") },
        ));
    }
    if let Some(db) = found.volume_db {
        settings.volume = factor(db).clamp(0.0, 2.0);
        log.push(taken("volume", percent(settings.volume)));
    }
    log
}

fn percent(factor: f32) -> String {
    format!("{:.0} %", factor * 100.0)
}

/// The same for whether there are sounds and how loud they are.
fn apply_sounds(found: &Ts3Settings, settings: &mut Settings) -> Option<Taken> {
    if found.sounds_off {
        settings.sounds = false;
        return Some(taken("sounds", tr("off")));
    }
    settings.sounds = true;
    settings.sound_volume = factor(found.sounds_db? + EVENED_OUT_DB).clamp(0.05, 2.0);
    Some(taken("sound volume", percent(settings.sound_volume)))
}

/// What the report says first; the setup shows it on its last page.
fn summary(version: u8, log: &[Taken], hotkeys: &[String], others: usize) -> String {
    let mut text = String::new();
    if !log.is_empty() {
        let names: Vec<&str> = log.iter().map(|t| t.what).collect();
        text += &format!(
            "Taken over from TeamSpeak {version}: {}.\n",
            names.join(", ")
        );
    }
    if !hotkeys.is_empty() {
        text += &format!("Hotkeys: {}.\n", hotkeys.join(", "));
    }
    if others > 0 {
        text += &format!("Hotkeys left out: {others}. Choose more in the settings of VoxDen.\n");
    }
    if text.is_empty() {
        text += "Nothing taken over from TeamSpeak.\n";
    }
    text
}

/// `voxden --take-over-ts3`, all or the parts in `list`. Writes what it did to `ts3-settings.txt` in the configuration
/// folder, as the installer shows no output.
pub fn run(list: &str) -> ExitCode {
    let report = config_dir().join("ts3-settings.txt");
    let (text, code) = match take_over(Parts::from_list(list)) {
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
    let list = std::env::current_exe()
        .ok()
        .and_then(|program| fs::read_to_string(program.parent()?.join(MARKER)).ok());
    if let Some(list) = list {
        if !config_dir().join("settings.json").exists() {
            let _ = take_over(Parts::from_list(&list));
        }
    }
}

/// Written by the setup next to the program, with the parts to take over.
const MARKER: &str = "take-over-ts3";

fn take_over(parts: Parts) -> Result<String> {
    if config_dir().join("settings.json").exists() {
        return Ok("VoxDen has settings already; they stay as they are.\n".into());
    }
    let (version, path) = source().context(tr("no TeamSpeak settings found"))?;
    let found = read(&path).with_context(|| tf("cannot read {}", &[&path.display()]))?;
    let mut settings = Settings::default();
    let mut log = Vec::new();
    if parts.settings {
        let inputs = device_names(Direction::Input);
        let outputs = device_names(Direction::Output);
        log = apply(&found, &mut settings, &inputs, &outputs);
    }
    // The codes of the keys are those of Windows only there.
    let (hotkeys, others) = match parts.hotkeys && cfg!(windows) {
        true => ts3_hotkeys::apply(&found.hotkeys, &mut settings),
        false => Default::default(),
    };
    if parts.sounds {
        log.extend(apply_sounds(&found, &mut settings));
        settings.decide_sound_pack(take_sound_packs);
        let pack = settings.sound_pack.as_deref();
        if let Some(pack) = pack.and_then(|p| soundpack::info(p).ok()) {
            log.push(taken("sound pack", pack.name));
        }
    } else {
        // Else the first start would take them.
        settings.sound_pack_decided = true;
    }
    settings.save()?;
    let mut text = summary(version, &log, &hotkeys, others);
    text += &format!("\nFrom {}:\n", path.display());
    for Taken { what, value } in &log {
        text += &format!("- {what}: {value}\n");
    }
    for hotkey in &hotkeys {
        text += &format!("- hotkey: {hotkey}\n");
    }
    text += if cfg!(windows) {
        "Bookmarks and identities are not taken over.\n"
    } else {
        "Hotkeys, bookmarks and identities are not taken over.\n"
    };
    Ok(text)
}

/// What a VoxDen that has settings can take over, for the user to choose from.
pub struct Offer {
    pub version: u8,
    pub chosen: Parts,
    /// What each part would change; `None` if this TeamSpeak has nothing of that kind.
    pub settings: Option<Vec<String>>,
    pub hotkeys: Option<Vec<String>>,
    pub sounds: Option<Vec<String>>,
    found: Ts3Settings,
    inputs: Vec<String>,
    outputs: Vec<String>,
}

impl Offer {
    pub fn look(now: &Settings, inputs: &[String], outputs: &[String]) -> Result<Self> {
        let (version, path) = source().context(tr("no TeamSpeak settings found"))?;
        let found = read(&path).with_context(|| tf("cannot read {}", &[&path.display()]))?;
        let mut new = now.clone();
        apply(&found, &mut new, inputs, outputs);
        let settings = (version == 3).then(|| changes(now, &new));

        let mut new = now.clone();
        let others = ts3_hotkeys::apply(&found.hotkeys, &mut new).1;
        let mut lines = changes(now, &new);
        if others > 0 && !lines.is_empty() {
            lines.push(tf("Left out: {others} more", &[&others]));
        }
        let hotkeys = cfg!(windows).then_some(lines);

        let mut new = now.clone();
        apply_sounds(&found, &mut new);
        // Nothing is copied yet.
        let pack = match version {
            3 => sound_pack().map(|pack| soundpack::copy_of(&pack)),
            _ => soundpack::of_ts6(),
        };
        new.sound_pack = pack.or(new.sound_pack);
        let there = version == 3 || soundpack::of_ts6().is_some();
        let sounds = there.then(|| changes(now, &new));

        let any = |lines: &Option<Vec<String>>| lines.as_ref().is_some_and(|l| !l.is_empty());
        Ok(Self {
            version,
            chosen: Parts {
                settings: any(&settings),
                hotkeys: any(&hotkeys),
                sounds: any(&sounds),
            },
            settings,
            hotkeys,
            sounds,
            found,
            inputs: inputs.to_vec(),
            outputs: outputs.to_vec(),
        })
    }

    /// Takes over the chosen parts. Copies the sounds of TeamSpeak.
    pub fn take(&self, settings: &mut Settings) {
        if self.chosen.settings {
            apply(&self.found, settings, &self.inputs, &self.outputs);
        }
        if self.chosen.hotkeys {
            ts3_hotkeys::apply(&self.found.hotkeys, settings);
        }
        if self.chosen.sounds {
            apply_sounds(&self.found, settings);
            let pack = take_sound_packs_but(None, &mut settings.deleted_packs);
            settings.sound_pack = pack.or(settings.sound_pack.take());
        }
    }
}

/// What is different in `new`, one line each with what it is now.
fn changes(now: &Settings, new: &Settings) -> Vec<String> {
    let device = |d: &Option<String>| d.clone().unwrap_or(tr("system default").into());
    let switch = |on: bool| if on { tr("on") } else { tr("off") }.to_string();
    let mode = |s: &Settings| match s.talk_mode {
        TalkMode::VoiceActivation => tr("voice activation").to_string(),
        TalkMode::PushToTalk => tr("push to talk").to_string(),
    };
    let pack = |s: &Settings| match &s.sound_pack {
        None => tr("own tones").to_string(),
        Some(folder) => soundpack::info(folder).map_or_else(
            |_| {
                let name = folder.file_name().unwrap_or_default();
                name.to_string_lossy().into_owned()
            },
            |pack| pack.name,
        ),
    };
    let mut lines = Vec::new();
    let mut compare = |what: &str, now: String, new: String| {
        if now != new {
            let now = if now.is_empty() { tr("none") } else { &now };
            let new = if new.is_empty() { tr("none") } else { &new };
            lines.push(tf("{what}: {new} (now {now})", &[&what, &new, &now]));
        }
    };
    compare(tr("Nickname"), now.nick.clone(), new.nick.clone());
    compare(
        tr("Microphone"),
        device(&now.input_device),
        device(&new.input_device),
    );
    compare(
        tr("Speakers"),
        device(&now.output_device),
        device(&new.output_device),
    );
    compare(tr("Talk mode"), mode(now), mode(new));
    compare(
        tr("Noise suppression"),
        switch(now.noise_suppression),
        switch(new.noise_suppression),
    );
    compare(tr("Volume"), percent(now.volume), percent(new.volume));
    for action in &actions::FIXED {
        let keys = |s: &Settings| s.keys(action).map(names).unwrap_or_default();
        compare(&actions::name(action), keys(now), keys(new));
    }
    compare(tr("Sounds"), switch(now.sounds), switch(new.sounds));
    compare(tr("Sound pack"), pack(now), pack(new));
    compare(
        tr("Volume of the sounds"),
        percent(now.sound_volume),
        percent(new.sound_volume),
    );
    lines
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
        assert_eq!(settings.sound_volume, 1.0);
        assert!(taken.iter().all(|t| !t.value.contains("secret")));
        assert_eq!(taken.len(), 5);
        let sounds = apply_sounds(&found, &mut settings).unwrap();
        assert_eq!(settings.sound_volume, 0.63);
        assert_eq!(sounds.value, "63 %");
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
        assert!(settings.sounds);
        apply_sounds(&found, &mut settings);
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
    fn takes_only_the_chosen_parts() {
        let parts = |settings, hotkeys, sounds| Parts {
            settings,
            hotkeys,
            sounds,
        };
        let all = parts(true, true, true);
        assert_eq!(Parts::from_list(""), all);
        // The marker of an older setup.
        assert_eq!(Parts::from_list("VoxDen takes over the settings\r\n"), all);
        assert_eq!(Parts::from_list("none\r\n"), parts(false, false, false));
        let some = Parts::from_list("settings,sounds\r\n");
        assert_eq!(some, parts(true, false, true));
    }

    #[test]
    fn says_what_would_change() {
        let file = database(&[("Application", "HotkeyProfile", "mine")]);
        ts3_hotkeys::tests::insert(&Connection::open(file.path()).unwrap());
        let found = read(file.path()).unwrap();
        let mut now = Settings {
            sounds: false,
            ..Settings::default()
        };
        // Of the user, and TeamSpeak has the same for the next channel.
        now.set_keys(
            voxden_remote::Action::LastChannel,
            [crate::keys::CTRL, 121].into(),
        );
        let mut new = now.clone();
        ts3_hotkeys::apply(&found.hotkeys, &mut new);
        let lines = changes(&now, &new);
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert_eq!(lines[0], "Push to talk: Mouse 5 (now Mouse 4)");
        assert_eq!(lines[1], "Mute microphone: Ctrl + Shift + F9 (now none)");
        assert_eq!(lines[4], "Back to the last channel: none (now Ctrl + F10)");

        let mut new = now.clone();
        apply_sounds(&found, &mut new);
        assert_eq!(changes(&now, &new), ["Sounds: on (now off)"]);
        assert!(changes(&now, &now).is_empty());
    }

    #[test]
    fn says_in_short_what_it_did() {
        let log = [taken("nickname", "Alice"), taken("volume", "50 %")];
        assert_eq!(
            summary(3, &log, &["Mute speakers = ^".into()], 2),
            "Taken over from TeamSpeak 3: nickname, volume.\nHotkeys: Mute speakers = ^.\n\
             Hotkeys left out: 2. Choose more in the settings of VoxDen.\n"
        );
        assert!(summary(6, &[], &[], 0).starts_with("Nothing"));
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
