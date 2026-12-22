//! What a hotkey can do. Everything that controls the client from outside the window
//! goes through here.

use std::sync::atomic::Ordering::Relaxed;

use voxden_core::room::{spacer, Room};
use voxden_proto::{Channel, ChannelId};
use voxden_remote::Action;

use crate::{
    controller::Shared,
    lang::{tf, tr},
    settings::TalkMode,
    sounds::Sound,
};

/// All that exist once; `Channel` exists per channel.
pub const FIXED: [Action; 7] = [
    Action::Talk,
    Action::ToggleMicrophone,
    Action::ToggleSpeakers,
    Action::ToggleTalkMode,
    Action::NextChannel,
    Action::PreviousChannel,
    Action::LastChannel,
];

pub fn name(action: &Action) -> String {
    match action {
        Action::Talk => tr("Push to talk").into(),
        Action::ToggleMicrophone => tr("Mute microphone").into(),
        Action::ToggleSpeakers => tr("Mute speakers").into(),
        Action::ToggleTalkMode => tr("Push to talk / voice activation").into(),
        Action::NextChannel => tr("Next channel").into(),
        Action::PreviousChannel => tr("Previous channel").into(),
        Action::Channel(name) => tf("Switch to \"{name}\"", &[&name]),
        Action::LastChannel => tr("Back to the last channel").into(),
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
            if let Some(id) = target {
                shared.join(id, None);
            }
        }
        Action::LastChannel => {
            let last = shared.last_channel.lock().unwrap().clone();
            let room = shared.room.lock().unwrap();
            let target = last_channel(&room, last.as_ref()).map(|c| c.id);
            drop(room);
            if let Some(id) = target {
                shared.join(id, None);
            }
        }
    }
}

/// The channel to switch to; `None` if there is none or we are already there.
fn target(action: &Action, room: &Room) -> Option<ChannelId> {
    let mine = room.me()?.channel;
    let here = room.channels.iter().position(|c| c.id == mine)?;
    let (before, after) = room.channels.split_at(here);
    // Past those that would stop the walk.
    let is_open = |c: &&Channel| !c.has_password && spacer(c).is_none();
    let mut others = after[1..].iter().chain(before).filter(is_open);
    let there = match action {
        Action::NextChannel => others.next(),
        Action::PreviousChannel => others.next_back(),
        Action::Channel(name) => room.channels.iter().find(|c| c.name == *name),
        _ => None,
    }?;
    (there.id != mine).then_some(there.id)
}

/// Where [`Action::LastChannel`] leads: the channel the user left, unless it is gone or
/// the user is there already. By name if its number changed, as after a reconnect.
pub fn last_channel<'a>(room: &'a Room, last: Option<&(ChannelId, String)>) -> Option<&'a Channel> {
    let (id, name) = last?;
    let named = || room.channels.iter().find(|c| c.name == *name);
    let same = room.channel(*id).filter(|c| c.name == *name);
    let found = same.or_else(named)?;
    let mine = room.me()?.channel;
    (found.id != mine).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::User;

    #[test]
    fn channel_targets() {
        let channel = |id, name: &str| Channel {
            id,
            name: name.into(),
            ..Channel::default()
        };
        let mut room = Room {
            my_id: 1,
            channels: vec![channel(10, "A"), channel(20, "B"), channel(30, "C")],
            users: vec![User {
                id: 1,
                nick: "Me".into(),
                uid: "me".into(),
                channel: 10,
                ..User::default()
            }],
            ..Room::default()
        };
        assert_eq!(target(&Action::NextChannel, &room), Some(20));
        assert_eq!(target(&Action::PreviousChannel, &room), Some(30));
        assert_eq!(target(&Action::Channel("C".into()), &room), Some(30));
        assert_eq!(target(&Action::Channel("A".into()), &room), None);
        assert_eq!(target(&Action::Channel("X".into()), &room), None);
        room.channels[1].has_password = true;
        assert_eq!(target(&Action::NextChannel, &room), Some(30));
        assert_eq!(target(&Action::Channel("B".into()), &room), Some(20));
        room.users[0].channel = 30;
        assert_eq!(target(&Action::NextChannel, &room), Some(10));

        let back = |last: (ChannelId, &str)| {
            let last = (last.0, last.1.to_string());
            last_channel(&room, Some(&last)).map(|c| c.id)
        };
        assert_eq!(back((20, "B")), Some(20), "also behind a password");
        assert_eq!(back((99, "B")), Some(20), "by name after a reconnect");
        assert_eq!(back((20, "X")), None, "gone");
        assert_eq!(back((30, "C")), None, "already there");
        assert_eq!(last_channel(&room, None), None);
    }
}
