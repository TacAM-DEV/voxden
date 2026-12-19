use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use serde::{Deserialize, Serialize};
use voxden_core::net::with_default_port;
use voxden_remote::{config_dir, Action};

use crate::hotkey::{Hotkey, DEFAULT_TALK_KEY};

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
    /// Tones for what happens on the server and for muting.
    pub sounds: bool,
    pub sound_volume: f32,
    /// Clicks when somebody starts and stops talking.
    pub talk_clicks: bool,
    /// Nickname to volume, without those at 100 %.
    pub user_volumes: BTreeMap<String, f32>,
    /// Address to certificate fingerprint of servers the user trusts.
    pub known_servers: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            address: String::new(),
            nick: String::new(),
            input_device: None,
            output_device: None,
            talk_mode: TalkMode::PushToTalk,
            hotkeys: vec![Hotkey {
                action: Action::Talk,
                keys: [DEFAULT_TALK_KEY].into(),
            }],
            threshold_db: -45.0,
            noise_suppression: true,
            volume: 1.0,
            appearance: Appearance::System,
            sounds: true,
            sound_volume: 1.0,
            talk_clicks: false,
            user_volumes: BTreeMap::new(),
            known_servers: BTreeMap::new(),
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

    pub fn user_volume(&self, nick: &str) -> f32 {
        self.user_volumes.get(nick).copied().unwrap_or(1.0)
    }

    pub fn set_user_volume(&mut self, nick: &str, volume: f32) {
        if volume == 1.0 {
            self.user_volumes.remove(nick);
        } else {
            self.user_volumes.insert(nick.into(), volume);
        }
    }

    pub fn trusted(&self, address: &str) -> Option<String> {
        self.known_servers.get(&server_key(address)).cloned()
    }

    pub fn trust(&mut self, address: &str, fingerprint: String) {
        self.known_servers.insert(server_key(address), fingerprint);
    }
}

fn server_key(address: &str) -> String {
    with_default_port(address).to_lowercase()
}
