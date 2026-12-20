//! What a hotkey can do. Everything that controls the client from outside the window
//! goes through here.

use std::sync::atomic::Ordering::Relaxed;

use voxden_core::room::Room;
use voxden_proto::ChannelId;
use voxden_remote::Action;

use crate::{controller::Shared, settings::TalkMode, sounds::Sound};

/// All that exist once; `Channel` exists per channel.
pub const FIXED: [Action; 6] = [
    Action::Talk,
    Action::ToggleMicrophone,
    Action::ToggleSpeakers,
    Action::ToggleTalkMode,
    Action::NextChannel,
    Action::PreviousChannel,
];

pub fn name(action: &Action) -> String {
    match action {
        Action::Talk => "Push to talk".into(),
        Action::ToggleMicrophone => "Mute microphone".into(),
        Action::ToggleSpeakers => "Mute speakers".into(),
        Action::ToggleTalkMode => "Push to talk / voice activation".into(),
        Action::NextChannel => "Next channel".into(),
        Action::PreviousChannel => "Previous channel".into(),
        Action::Channel(name) => format!("Switch to \"{name}\""),
    }
}

pub fn perform(action: &Action, shared: &Shared) {
    match action {
        Action::Talk => {}
        Action::ToggleMicrophone => {
            let muted = !shared.muted.load(Relaxed);
            shared.set_status(muted, shared.deafened.load(Relaxed));
            shared.play(if muted {
                Sound::MicrophoneMuted
            } else {
                Sound::MicrophoneOn
            });
        }
        Action::ToggleSpeakers => {
            let deafened = !shared.deafened.load(Relaxed);
            shared.set_status(shared.muted.load(Relaxed), deafened);
            shared.play(if deafened {
                Sound::SpeakersMuted
            } else {
                Sound::SpeakersOn
            });
        }
        Action::ToggleTalkMode => {
            let mut settings = shared.settings.lock().unwrap();
            settings.talk_mode = match settings.talk_mode {
                TalkMode::PushToTalk => TalkMode::VoiceActivation,
                TalkMode::VoiceActivation => TalkMode::PushToTalk,
            };
            *shared.new_talk_mode.lock().unwrap() = Some(settings.talk_mode);
        }
        Action::NextChannel | Action::PreviousChannel | Action::Channel(_) => {
            let target = target(action, &shared.room.lock().unwrap());
            if let (Some(id), Some(session)) = (target, &*shared.session.lock().unwrap()) {
                session.join(id);
            }
        }
    }
}

/// The channel to switch to; `None` if there is none or we are already there.
fn target(action: &Action, room: &Room) -> Option<ChannelId> {
    let mine = room.me()?.channel;
    let count = room.channels.len();
    let here = room.channels.iter().position(|c| c.id == mine)?;
    let there = match action {
        Action::NextChannel => (here + 1) % count,
        Action::PreviousChannel => (here + count - 1) % count,
        Action::Channel(name) => room.channels.iter().position(|c| c.name == *name)?,
        _ => return None,
    };
    (there != here).then(|| room.channels[there].id)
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
                uid: "me".into(),
                channel: 10,
                muted: false,
                deafened: false,
            }],
        };
        assert_eq!(target(&Action::NextChannel, &room), Some(20));
        assert_eq!(target(&Action::PreviousChannel, &room), Some(30));
        assert_eq!(target(&Action::Channel("C".into()), &room), Some(30));
        assert_eq!(target(&Action::Channel("A".into()), &room), None);
        assert_eq!(target(&Action::Channel("X".into()), &room), None);
        room.users[0].channel = 30;
        assert_eq!(target(&Action::NextChannel, &room), Some(10));
    }
}
