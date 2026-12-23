//! How other programs on the same PC control the client.
//!
//! The client listens on a random port of 127.0.0.1 and writes port and token into
//! `remote.json` in its configuration folder, which only the same user can read. Both
//! directions are lines of JSON: first the token as a string, then [`Request`]s to the
//! client, and from the client a [`State`] at the start and after every change.
//!
//! The Stream Deck plugin is updated by hand, the client by itself: every client has to work
//! with every plugin since 0.1. So nothing here may be renamed, removed or change its meaning.
//! New fields of [`State`] need `#[serde(default)]`; both sides ignore what they do not know.

use std::{fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};
use voxden_proto::APP_NAME;

/// What a hotkey or another program can make the client do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Works while it is held, all others once per press.
    Talk,
    ToggleMicrophone,
    ToggleSpeakers,
    ToggleTalkMode,
    NextChannel,
    PreviousChannel,
    /// By name, because the numbers belong to one server.
    Channel(String),
    /// Back to the channel the user was in before the current one.
    LastChannel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Press(Action),
    /// Only `Talk` needs it. Closing the connection releases as well.
    Release(Action),
    /// A `voxden://` link that was clicked. Not known to clients up to 0.10.
    Open(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// Connected to a server.
    pub online: bool,
    pub muted: bool,
    pub deafened: bool,
    pub voice_activation: bool,
    /// The microphone is being sent right now.
    pub talking: bool,
    pub channel: Option<String>,
    pub channels: Vec<String>,
    /// Where [`Action::LastChannel`] leads, if anywhere. Missing from clients up to 0.6.
    #[serde(default)]
    pub last_channel: Option<String>,
}

/// Where the running client listens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

impl Endpoint {
    fn path() -> PathBuf {
        config_dir().join("remote.json")
    }

    pub fn load() -> io::Result<Self> {
        Ok(serde_json::from_str(&fs::read_to_string(Self::path())?)?)
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Self::path();
        // A new file, so it never keeps the wider permissions of an old one.
        let _ = fs::remove_file(&path);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        serde_json::to_writer(options.open(path)?, self)?;
        Ok(())
    }
}

/// The client's configuration folder. Created if missing.
pub fn config_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    let dir = base.unwrap_or_else(std::env::temp_dir).join(APP_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the plugin of 0.1 reads. All of it is required there: never change it.
    #[derive(Debug, PartialEq, Deserialize)]
    struct FirstState {
        online: bool,
        muted: bool,
        deafened: bool,
        voice_activation: bool,
        talking: bool,
        channel: Option<String>,
        channels: Vec<String>,
    }

    #[test]
    fn the_first_plugin_understands_this_client() {
        let state = State {
            online: true,
            talking: true,
            channel: Some("Lobby".into()),
            channels: vec!["Lobby".into(), "Game".into()],
            last_channel: Some("Game".into()),
            ..State::default()
        };
        let first: FirstState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        let expected = FirstState {
            online: true,
            muted: false,
            deafened: false,
            voice_activation: false,
            talking: true,
            channel: Some("Lobby".into()),
            channels: vec!["Lobby".into(), "Game".into()],
        };
        assert_eq!(first, expected);
    }

    /// The lines as older plugins send them: never change them, only add new ones.
    #[test]
    fn this_client_understands_every_plugin() {
        let press = |action| Request::Press(action);
        for (line, request) in [
            (r#"{"Press":"Talk"}"#, press(Action::Talk)),
            (r#"{"Release":"Talk"}"#, Request::Release(Action::Talk)),
            (
                r#"{"Press":"ToggleMicrophone"}"#,
                press(Action::ToggleMicrophone),
            ),
            (
                r#"{"Press":"ToggleSpeakers"}"#,
                press(Action::ToggleSpeakers),
            ),
            (
                r#"{"Press":"ToggleTalkMode"}"#,
                press(Action::ToggleTalkMode),
            ),
            (r#"{"Press":"NextChannel"}"#, press(Action::NextChannel)),
            (
                r#"{"Press":"PreviousChannel"}"#,
                press(Action::PreviousChannel),
            ),
            (
                r#"{"Press":{"Channel":"Game"}}"#,
                press(Action::Channel("Game".into())),
            ),
            // Since 0.7.
            (r#"{"Press":"LastChannel"}"#, press(Action::LastChannel)),
        ] {
            assert_eq!(serde_json::from_str::<Request>(line).unwrap(), request);
        }
    }
}
