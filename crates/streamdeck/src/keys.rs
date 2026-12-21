//! What the keys do and how they look.

use base64::{prelude::BASE64_STANDARD, Engine};
use serde_json::Value;
use voxden_remote::{Action, State};

const PREFIX: &str = "io.github.tacam-dev.voxden.";

/// A key as the user set it up.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Fixed(Action),
    /// `None` until a channel is chosen.
    Channel(Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    svg: &'static str,
    /// The action cannot work at the moment.
    dim: bool,
    pub title: Option<String>,
}

macro_rules! svg {
    ($name:literal) => {
        include_str!(concat!("../../../streamdeck/images/", $name, ".svg"))
    };
}

impl Key {
    pub fn new(uuid: &str, settings: &Value) -> Option<Self> {
        Some(Self::Fixed(match uuid.strip_prefix(PREFIX)? {
            "talk" => Action::Talk,
            "microphone" => Action::ToggleMicrophone,
            "speakers" => Action::ToggleSpeakers,
            "talk-mode" => Action::ToggleTalkMode,
            "next-channel" => Action::NextChannel,
            "previous-channel" => Action::PreviousChannel,
            "last-channel" => Action::LastChannel,
            "channel" => {
                let name = settings["channel"].as_str().map(str::trim);
                let name = name.filter(|n| !n.is_empty());
                return Some(Self::Channel(name.map(Into::into)));
            }
            _ => return None,
        }))
    }

    pub fn action(&self) -> Option<Action> {
        match self {
            Self::Fixed(action) => Some(action.clone()),
            Self::Channel(name) => name.clone().map(Action::Channel),
        }
    }

    /// `state` is `None` while the client is not running.
    pub fn look(&self, state: Option<&State>) -> Look {
        let action = self.action();
        let possible = action.as_ref().is_some_and(|a| is_possible(a, state));
        let is = |check: fn(&State) -> bool| state.is_some_and(check);
        let mut title = None;
        let svg = match &action {
            Some(Action::Talk) if is(|s| s.talking) => svg!("talking"),
            Some(Action::Talk) => svg!("talk"),
            Some(Action::ToggleMicrophone) if is(|s| s.muted) => svg!("microphone-off"),
            Some(Action::ToggleMicrophone) => svg!("microphone"),
            Some(Action::ToggleSpeakers) if is(|s| s.deafened) => svg!("speakers-off"),
            Some(Action::ToggleSpeakers) => svg!("speakers"),
            Some(Action::ToggleTalkMode) if is(|s| s.voice_activation) => svg!("voice-activation"),
            Some(Action::ToggleTalkMode) => svg!("push-to-talk"),
            Some(Action::NextChannel) => svg!("next"),
            Some(Action::PreviousChannel) => svg!("previous"),
            Some(Action::LastChannel) => svg!("back"),
            Some(Action::Channel(name)) => {
                title = Some(name.clone());
                let here = state.and_then(|s| s.channel.as_ref()) == Some(name);
                if here {
                    svg!("channel-here")
                } else {
                    svg!("channel")
                }
            }
            None => {
                title = Some(String::new());
                svg!("channel")
            }
        };
        Look {
            svg,
            dim: !possible,
            title,
        }
    }
}

/// Whether pressing the key would do something.
pub fn is_possible(action: &Action, state: Option<&State>) -> bool {
    let Some(state) = state else {
        return false;
    };
    match action {
        // These also work for the next connection.
        Action::ToggleMicrophone | Action::ToggleSpeakers | Action::ToggleTalkMode => true,
        Action::Talk | Action::NextChannel | Action::PreviousChannel => state.online,
        Action::Channel(name) => state.channels.contains(name),
        Action::LastChannel => state.last_channel.is_some(),
    }
}

impl Look {
    /// As a data URL.
    pub fn image(&self) -> String {
        let svg = if self.dim {
            self.svg
                .replace("<g id=\"icon\">", "<g id=\"icon\" opacity=\"0.3\">")
        } else {
            self.svg.into()
        };
        format!("data:image/svg+xml;base64,{}", BASE64_STANDARD.encode(svg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_action_of_the_manifest_is_known() {
        let manifest = include_str!("../../../streamdeck/manifest.json");
        let manifest: Value = serde_json::from_str(manifest).unwrap();
        let actions = manifest["Actions"].as_array().unwrap();
        assert_eq!(actions.len(), 8);
        for action in actions {
            let uuid = action["UUID"].as_str().unwrap();
            let key = Key::new(uuid, &json!({ "channel": "A" })).expect(uuid);
            // All images have the group that gets dimmed.
            let mut look = key.look(None);
            assert!(look.dim);
            let dimmed = look.image();
            look.dim = false;
            assert_ne!(look.image(), dimmed);
        }
    }

    #[test]
    fn channel_key() {
        let uuid = "io.github.tacam-dev.voxden.channel";
        let key = Key::new(uuid, &json!({ "channel": " Game " })).unwrap();
        assert_eq!(key.action(), Some(Action::Channel("Game".into())));
        let mut state = State {
            online: true,
            channel: Some("Lobby".into()),
            channels: vec!["Lobby".into(), "Game".into()],
            ..State::default()
        };
        let away = key.look(Some(&state));
        assert!(!away.dim);
        state.channel = Some("Game".into());
        assert_ne!(key.look(Some(&state)), away);
        state.channels.pop();
        assert!(key.look(Some(&state)).dim);
        assert_eq!(Key::new(uuid, &json!({})).unwrap().action(), None);
    }

    #[test]
    fn last_channel_key() {
        let key = Key::new("io.github.tacam-dev.voxden.last-channel", &json!({})).unwrap();
        assert_eq!(key.action(), Some(Action::LastChannel));
        let mut state = State {
            online: true,
            ..State::default()
        };
        // Nowhere to go back to yet, or a client up to 0.6.
        assert!(key.look(Some(&state)).dim);
        state.last_channel = Some("Lobby".into());
        assert!(!key.look(Some(&state)).dim);
    }
}
