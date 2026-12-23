use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use voxden_core::net::with_default_port;
use voxden_proto::{Uid, User};
use voxden_remote::{config_dir, Action};

use crate::{
    hotkey::{Hotkey, DEFAULT_TALK_KEY},
    lang::Language,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TalkMode {
    PushToTalk,
    VoiceActivation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    /// Light or dark like the operating system.
    System,
    Light,
    Dark,
}

/// A server to connect to with one click. Without the server password: that is never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub address: String,
    pub nick: String,
}

/// Saved as JSON. The server password is never stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub address: String,
    pub nick: String,
    /// `None` = the system default.
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub talk_mode: TalkMode,
    pub hotkeys: Vec<Hotkey>,
    pub threshold_db: f32,
    pub noise_suppression: bool,
    pub volume: f32,
    pub appearance: Appearance,
    pub language: Language,
    /// Look for a new version of the program at the start.
    pub check_updates: bool,
    /// Tones for what happens on the server and for muting.
    pub sounds: bool,
    /// Also for users who connect or disconnect in other channels: too much on a full server.
    pub sounds_elsewhere: bool,
    pub sound_volume: f32,
    /// The folder of the sound pack, `None` = VoxDen's own tones.
    pub sound_pack: Option<PathBuf>,
    /// Whether the packs of TeamSpeak 3 were taken over once, so they never replace a choice.
    pub sound_pack_decided: bool,
    /// Folder names of the packs of TeamSpeak 3 whose copy the user deleted: they are neither
    /// listed nor copied again.
    pub deleted_packs: BTreeSet<String>,
    /// Clicks when somebody starts and stops talking.
    pub talk_clicks: bool,
    /// Identity to volume, without those at 100 %.
    pub volumes: BTreeMap<Uid, f32>,
    /// The same by nickname, from 0.1.0. Used until the volume of that user is changed.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub user_volumes: BTreeMap<String, f32>,
    /// Users blocked only for us, by identity, with the nickname they had for the list.
    pub blocked: BTreeMap<Uid, String>,
    pub bookmarks: Vec<Bookmark>,
    /// Address to certificate fingerprint of servers the user trusts.
    pub known_servers: BTreeMap<String, String>,
    /// Addresses of servers whose descriptions load their pictures without asking.
    pub pictures_from: BTreeSet<String>,
    /// The user backed up the identity at least once; until then VoxDen reminds of it.
    pub identity_backed_up: bool,
    /// The close button hides the window in the tray instead of ending VoxDen.
    pub close_to_tray: bool,
    /// Minimizing hides the window in the tray instead of the taskbar.
    pub minimize_to_tray: bool,
    /// The rights of groups as TeamSpeak 3 shows them.
    pub ts3_rights: bool,
    /// Whether links open VoxDen was set up or decided once, so never again without asking.
    pub links_decided: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            address: String::new(),
            nick: String::new(),
            input_device: None,
            output_device: None,
            talk_mode: TalkMode::VoiceActivation,
            hotkeys: vec![Hotkey {
                action: Action::Talk,
                keys: [DEFAULT_TALK_KEY].into(),
            }],
            threshold_db: -45.0,
            noise_suppression: true,
            volume: 1.0,
            appearance: Appearance::System,
            language: Language::System,
            check_updates: true,
            sounds: true,
            sounds_elsewhere: false,
            sound_volume: 1.0,
            sound_pack: None,
            sound_pack_decided: false,
            deleted_packs: BTreeSet::new(),
            talk_clicks: false,
            volumes: BTreeMap::new(),
            user_volumes: BTreeMap::new(),
            blocked: BTreeMap::new(),
            bookmarks: Vec::new(),
            known_servers: BTreeMap::new(),
            pictures_from: BTreeSet::new(),
            identity_backed_up: false,
            close_to_tray: false,
            minimize_to_tray: false,
            ts3_rights: false,
            links_decided: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = config_dir().join("settings.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            // Keep the broken file: it holds the trusted fingerprints.
            let _ = fs::rename(&path, path.with_extension("broken.json"));
            Self::default()
        })
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = config_dir().join("settings.json");
        // Write to a second file first, so a crash cannot leave half a file.
        let temp = path.with_extension("tmp");
        fs::write(&temp, serde_json::to_string_pretty(self)?)?;
        fs::rename(temp, path)?;
        Ok(())
    }

    /// Lets `take` choose the first pack, once. It gets the one the user chose already, if any,
    /// as that may have moved.
    pub fn decide_sound_pack(&mut self, take: impl FnOnce(Option<PathBuf>) -> Option<PathBuf>) {
        if !std::mem::replace(&mut self.sound_pack_decided, true) {
            self.sound_pack = take(self.sound_pack.take());
        }
    }

    pub fn keys(&self, action: &Action) -> Option<&BTreeSet<u16>> {
        let hotkey = self.hotkeys.iter().find(|h| h.action == *action)?;
        (!hotkey.keys.is_empty()).then_some(&hotkey.keys)
    }

    pub fn set_keys(&mut self, action: Action, keys: BTreeSet<u16>) {
        match self.hotkeys.iter_mut().find(|h| h.action == action) {
            Some(hotkey) => hotkey.keys = keys,
            None => self.hotkeys.push(Hotkey { action, keys }),
        }
    }

    pub fn user_volume(&self, user: &User) -> f32 {
        let known = self.volumes.get(&user.uid);
        let volume = known.or_else(|| self.user_volumes.get(&user.nick));
        volume.copied().unwrap_or(1.0)
    }

    pub fn set_user_volume(&mut self, user: &User, volume: f32) {
        self.user_volumes.remove(&user.nick);
        if volume == 1.0 {
            self.volumes.remove(&user.uid);
        } else {
            self.volumes.insert(user.uid.clone(), volume);
        }
    }

    pub fn is_blocked(&self, uid: &str) -> bool {
        self.blocked.contains_key(uid)
    }

    pub fn set_blocked(&mut self, user: &User, blocked: bool) {
        if blocked {
            self.blocked.insert(user.uid.clone(), user.nick.clone());
        } else {
            self.blocked.remove(&user.uid);
        }
    }

    /// Whether there is a bookmark for this address and nickname.
    pub fn has_bookmark(&self, address: &str, nick: &str) -> bool {
        let key = server_key(address.trim());
        let same = |b: &&Bookmark| server_key(b.address.trim()) == key && b.nick == nick;
        self.bookmarks.iter().any(|b| same(&b))
    }

    /// Adds it, or renames the one for the same address and nickname.
    pub fn add_bookmark(&mut self, bookmark: Bookmark) {
        let key = server_key(bookmark.address.trim());
        let same = |b: &Bookmark| server_key(b.address.trim()) == key && b.nick == bookmark.nick;
        match self.bookmarks.iter_mut().find(|b| same(b)) {
            Some(old) => *old = bookmark,
            None => self.bookmarks.push(bookmark),
        }
    }

    /// The nickname to use on this server: that of its bookmark, or the last one.
    pub fn nick_for(&self, address: &str) -> &str {
        let key = server_key(address);
        let mut here = self.bookmarks.iter();
        let found = here.find(|b| server_key(b.address.trim()) == key);
        found.map_or(&self.nick, |b| &b.nick)
    }

    pub fn trusted(&self, address: &str) -> Option<String> {
        self.known_servers.get(&server_key(address)).cloned()
    }

    pub fn trust(&mut self, address: &str, fingerprint: String) {
        self.known_servers.insert(server_key(address), fingerprint);
    }
}

/// The same for all ways to write the address of a server.
pub fn server_key(address: &str) -> String {
    with_default_port(address).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_users_just_talk_and_others_keep_their_mode() {
        assert_eq!(Settings::default().talk_mode, TalkMode::VoiceActivation);
        let saved = Settings {
            talk_mode: TalkMode::PushToTalk,
            ..Settings::default()
        };
        let text = serde_json::to_string(&saved).unwrap();
        let loaded: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(loaded.talk_mode, TalkMode::PushToTalk);
    }

    #[test]
    fn volumes_follow_the_identity() {
        let user = |uid: &str, nick: &str| User {
            id: 1,
            uid: uid.into(),
            nick: nick.into(),
            ..User::default()
        };
        let mut settings = Settings::default();
        settings.set_user_volume(&user("a", "Ann"), 0.5);
        assert_eq!(settings.user_volume(&user("a", "Renamed")), 0.5);
        assert_eq!(settings.user_volume(&user("b", "Ann")), 1.0);

        // Saved by 0.1.0.
        settings.user_volumes.insert("Ben".into(), 1.5);
        assert_eq!(settings.user_volume(&user("c", "Ben")), 1.5);
        settings.set_user_volume(&user("c", "Ben"), 1.0);
        assert_eq!(settings.user_volume(&user("c", "Ben")), 1.0);
    }

    #[test]
    fn the_first_sound_pack_is_decided_once() {
        let ts3 = |chosen: Option<PathBuf>| chosen.or_else(|| Some("ts3".into()));
        let mut settings = Settings::default();
        settings.decide_sound_pack(ts3);
        assert_eq!(settings.sound_pack, Some("ts3".into()));
        // The user went back to the own tones.
        settings.sound_pack = None;
        settings.decide_sound_pack(ts3);
        assert_eq!(settings.sound_pack, None);

        // Settings of 0.11.0 with a pack.
        let mut settings: Settings = serde_json::from_str(r#"{"sound_pack":"mine"}"#).unwrap();
        settings.decide_sound_pack(ts3);
        assert_eq!(settings.sound_pack, Some("mine".into()));
    }

    #[test]
    fn bookmarks() {
        let bookmark = |name: &str, address: &str, nick: &str| Bookmark {
            name: name.into(),
            address: address.into(),
            nick: nick.into(),
        };
        let mut settings = Settings::default();
        settings.add_bookmark(bookmark("Night Owls", "tac.am", "Ann"));
        settings.add_bookmark(bookmark("Owls as Ben", "tac.am", "Ben"));
        // The same server written with the default port and other letters: renamed.
        settings.add_bookmark(bookmark("Owls", "TAC.am:9990", "Ann"));
        assert_eq!(settings.bookmarks.len(), 2);
        assert_eq!(settings.bookmarks[0].name, "Owls");
        assert!(settings.has_bookmark(" tac.am ", "Ben"));
        assert!(!settings.has_bookmark("tac.am", "Cid"));
        settings.nick = "Dan".into();
        assert_eq!(settings.nick_for("tac.am:9990"), "Ann");
        assert_eq!(settings.nick_for("example.org"), "Dan");
        // Settings from before have none.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.bookmarks.is_empty());
    }

    #[test]
    fn blocks_follow_the_identity() {
        let user = |uid: &str, nick: &str| User {
            uid: uid.into(),
            nick: nick.into(),
            ..User::default()
        };
        let mut settings = Settings::default();
        settings.set_blocked(&user("a", "Ann"), true);
        assert!(settings.is_blocked("a"));
        assert!(!settings.is_blocked("b"), "another one with the same name");
        // Kept and read back, also by a settings file without the field.
        let text = serde_json::to_string(&settings).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(read.blocked.get("a").map(String::as_str), Some("Ann"));
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.blocked.is_empty());
        settings.set_blocked(&user("a", "Renamed"), false);
        assert!(!settings.is_blocked("a"));
    }
}
