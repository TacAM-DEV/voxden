//! What a hotkey can do. Everything that controls the client from outside the window
//! goes through here.

use std::sync::atomic::Ordering::Relaxed;

use serde::{Deserialize, Serialize};
use voxden_core::room::Room;
use voxden_proto::ChannelId;

use crate::{controller::Shared, settings::TalkMode};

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
}

impl Action {
    /// All that exist once; `Channel` exists per channel.
    pub const FIXED: [Self; 6] = [
        Self::Talk,
        Self::ToggleMicrophone,
        Self::ToggleSpeakers,
        Self::ToggleTalkMode,
        Self::NextChannel,
        Self::PreviousChannel,
    ];

    pub fn name(&self) -> String {
        match self {
            Self::Talk => "Push to talk".into(),
            Self::ToggleMicrophone => "Mute microphone".into(),
            Self::ToggleSpeakers => "Mute speakers".into(),
            Self::ToggleTalkMode => "Push to talk / voice activation".into(),
            Self::NextChannel => "Next channel".into(),
            Self::PreviousChannel => "Previous channel".into(),
            Self::Channel(name) => format!("Switch to \"{name}\""),
        }
    }

    pub fn perform(&self, shared: &Shared) {
        match self {
            Self::Talk => {}
            Self::ToggleMicrophone => {
                let deafened = shared.deafened.load(Relaxed);
                shared.set_status(!shared.muted.load(Relaxed), deafened);
            }
            Self::ToggleSpeakers => {
                let muted = shared.muted.load(Relaxed);
                shared.set_status(muted, !shared.deafened.load(Relaxed));
            }
            Self::ToggleTalkMode => {
                let mut settings = shared.settings.lock().unwrap();
                settings.talk_mode = match settings.talk_mode {
                    TalkMode::PushToTalk => TalkMode::VoiceActivation,
                    TalkMode::VoiceActivation => TalkMode::PushToTalk,
                };
                *shared.new_talk_mode.lock().unwrap() = Some(settings.talk_mode);
            }
            Self::NextChannel | Self::PreviousChannel | Self::Channel(_) => {
                let target = self.target(&shared.room.lock().unwrap());
                if let (Some(id), Some(session)) = (target, &*shared.session.lock().unwrap()) {
                    session.join(id);
                }
            }
        }
    }

    /// The channel to switch to; `None` if there is none or we are already there.
    fn target(&self, room: &Room) -> Option<ChannelId> {
        let mine = room.me()?.channel;
        let count = room.channels.len();
        let here = room.channels.iter().position(|c| c.id == mine)?;
        let there = match self {
            Self::NextChannel => (here + 1) % count,
            Self::PreviousChannel => (here + count - 1) % count,
            Self::Channel(name) => room.channels.iter().position(|c| c.name == *name)?,
            _ => return None,
        };
        (there != here).then(|| room.channels[there].id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::{Channel, User};

    #[test]
    fn channel_targets() {
        let channel = |id, name: &str| Channel {
            id,
            name: name.into(),
            echo: false,
        };
        let mut room = Room {
            my_id: 1,
            server_name: String::new(),
            channels: vec![channel(10, "A"), channel(20, "B"), channel(30, "C")],
            users: vec![User {
                id: 1,
                nick: "Me".into(),
                channel: 10,
                muted: false,
                deafened: false,
            }],
        };
        assert_eq!(Action::NextChannel.target(&room), Some(20));
        assert_eq!(Action::PreviousChannel.target(&room), Some(30));
        assert_eq!(Action::Channel("C".into()).target(&room), Some(30));
        assert_eq!(Action::Channel("A".into()).target(&room), None);
        assert_eq!(Action::Channel("X".into()).target(&room), None);
        room.users[0].channel = 30;
        assert_eq!(Action::NextChannel.target(&room), Some(10));
    }
}
