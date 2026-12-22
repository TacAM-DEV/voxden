//! Short tones that tell who comes and goes without looking at the window.

use std::f32::consts::TAU;

use voxden_core::room::Room;
use voxden_proto::{ServerMsg, SAMPLE_RATE};

use crate::lang::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sound {
    /// You are connected to a server, also after a lost connection.
    Connected,
    /// You left the server.
    Disconnected,
    /// The connection broke.
    ConnectionLost,
    /// Connecting failed.
    Error,
    /// Somebody else connected to the server, in another channel.
    UserConnected,
    /// The same, in your channel.
    UserConnectedHere,
    /// Somebody else left the server, from another channel.
    UserDisconnected,
    /// The same, from your channel.
    UserDisconnectedHere,
    /// You were kicked from the server or banned.
    Kicked,
    KickedFromChannel,
    /// You switched to another channel.
    Switched,
    /// Somebody else took you to another channel.
    Moved,
    /// Somebody who was already on the server came into your channel.
    Joined,
    /// Somebody went from your channel to another one.
    Left,
    /// Somebody wrote something to you alone.
    Message,
    ChannelMessage,
    ServerMessage,
    /// Somebody poked you.
    Poked,
    MicrophoneMuted,
    MicrophoneOn,
    SpeakersMuted,
    SpeakersOn,
    /// You talk, but nobody hears it.
    TalkingWhileMuted,
    /// You or somebody in your channel starts talking.
    TalkStart,
    TalkEnd,
}

impl Sound {
    pub const ALL: [Self; 25] = [
        Self::Connected,
        Self::Disconnected,
        Self::ConnectionLost,
        Self::Error,
        Self::UserConnected,
        Self::UserConnectedHere,
        Self::UserDisconnected,
        Self::UserDisconnectedHere,
        Self::Kicked,
        Self::KickedFromChannel,
        Self::Switched,
        Self::Moved,
        Self::Joined,
        Self::Left,
        Self::Message,
        Self::ChannelMessage,
        Self::ServerMessage,
        Self::Poked,
        Self::MicrophoneMuted,
        Self::MicrophoneOn,
        Self::SpeakersMuted,
        Self::SpeakersOn,
        Self::TalkingWhileMuted,
        Self::TalkStart,
        Self::TalkEnd,
    ];

    /// What happened, for the settings.
    pub fn title(self) -> &'static str {
        match self {
            Self::Connected => tr("You are connected"),
            Self::Disconnected => tr("You disconnected"),
            Self::ConnectionLost => tr("Connection lost"),
            Self::Error => tr("Connecting failed"),
            Self::UserConnected => tr("Somebody connected"),
            Self::UserConnectedHere => tr("Somebody connected, into your channel"),
            Self::UserDisconnected => tr("Somebody disconnected"),
            Self::UserDisconnectedHere => tr("Somebody disconnected, from your channel"),
            Self::Kicked => tr("You were kicked from the server"),
            Self::KickedFromChannel => tr("You were kicked from the channel"),
            Self::Switched => tr("You switched the channel"),
            Self::Moved => tr("Somebody moved you"),
            Self::Joined => tr("Somebody came into your channel"),
            Self::Left => tr("Somebody left your channel"),
            Self::Message => tr("New private message"),
            Self::ChannelMessage => tr("New message in your channel"),
            Self::ServerMessage => tr("New message to the whole server"),
            Self::Poked => tr("Somebody poked you"),
            Self::MicrophoneMuted => tr("Microphone muted"),
            Self::MicrophoneOn => tr("Microphone on"),
            Self::SpeakersMuted => tr("Speakers muted"),
            Self::SpeakersOn => tr("Speakers on"),
            Self::TalkingWhileMuted => tr("You talk while muted"),
            Self::TalkStart => tr("Somebody starts talking"),
            Self::TalkEnd => tr("Somebody stops talking"),
        }
    }

    /// Its file in a sound pack, without the ending. Do not change: packs use it.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
            Self::ConnectionLost => "connection-lost",
            Self::Error => "error",
            Self::UserConnected => "user-connected",
            Self::UserConnectedHere => "user-connected-here",
            Self::UserDisconnected => "user-disconnected",
            Self::UserDisconnectedHere => "user-disconnected-here",
            Self::Kicked => "kicked",
            Self::KickedFromChannel => "kicked-from-channel",
            Self::Switched => "switched",
            Self::Moved => "moved",
            Self::Joined => "joined",
            Self::Left => "left",
            Self::Message => "message",
            Self::ChannelMessage => "channel-message",
            Self::ServerMessage => "server-message",
            Self::Poked => "poked",
            Self::MicrophoneMuted => "microphone-muted",
            Self::MicrophoneOn => "microphone-on",
            Self::SpeakersMuted => "speakers-muted",
            Self::SpeakersOn => "speakers-on",
            Self::TalkingWhileMuted => "talking-while-muted",
            Self::TalkStart => "talk-start",
            Self::TalkEnd => "talk-end",
        }
    }

    /// The events in the `settings.ini` of a TeamSpeak 3 sound pack that mean the same, the
    /// best one first.
    pub fn ts3_events(self) -> &'static [&'static str] {
        match self {
            Self::Connected => &["CONNECTION_CONNECTED"],
            Self::Disconnected => &["CONNECTION_DISCONNECTED"],
            Self::ConnectionLost => &["CONNECTION_LOST_CONNECTION"],
            Self::Error => &["SERVER_ERROR"],
            Self::UserConnected => &["CLIENT_CONNECTION_CONNECTED_SERVER"],
            Self::UserConnectedHere => &[
                "CLIENT_CONNECTION_CONNECTED_CURRENT_CHANNEL",
                "CLIENT_CONNECTION_CONNECTED_SERVER",
            ],
            Self::UserDisconnected => &["CLIENT_CONNECTION_DISCONNECTED_SERVER"],
            Self::UserDisconnectedHere => &[
                "CLIENT_CONNECTION_DISCONNECTED_CURRENT_CHANNEL",
                "CLIENT_CONNECTION_DISCONNECTED_SERVER",
            ],
            Self::Kicked => &["YOU_WERE_KICKED_FROM_SERVER"],
            Self::KickedFromChannel => &["YOU_WERE_KICKED_FROM_CHANNEL"],
            Self::Switched => &["YOU_SWITCHED_CHANNEL"],
            Self::Moved => &["YOU_WERE_MOVED_TO_DIFFERENT_CHANNEL"],
            Self::Joined => &[
                "CLIENT_SWITCHED_TO_CURRENT_CHANNEL_STAYS",
                "CLIENT_SWITCHED_TO_CURRENT_CHANNEL_APPEARS",
            ],
            Self::Left => &[
                "CLIENT_SWITCHED_FROM_CURRENT_CHANNEL_STAYS",
                "CLIENT_SWITCHED_FROM_CURRENT_CHANNEL_DISAPPEARS",
            ],
            Self::Message => &["CHAT_RECEIVED_MESSAGE_CLIENT"],
            Self::ChannelMessage => &["CHAT_RECEIVED_MESSAGE_CHANNEL"],
            Self::ServerMessage => &["CHAT_RECEIVED_MESSAGE_SERVER"],
            Self::Poked => &["OTHER_RECEIVED_POKE"],
            Self::MicrophoneMuted => &["SOUND_CAPTURE_MUTED"],
            Self::MicrophoneOn => &["SOUND_CAPTURE_UNMUTED"],
            Self::SpeakersMuted => &["SOUND_PLAYBACK_MUTED"],
            Self::SpeakersOn => &["SOUND_PLAYBACK_UNMUTED"],
            Self::TalkingWhileMuted => &["SPECIAL_TALKING_WHILE_MUTED"],
            Self::TalkStart => &["SPECIAL_MIC_CLICK_OTHER_ON", "SPECIAL_MIC_CLICK_SELF_ON"],
            Self::TalkEnd => &["SPECIAL_MIC_CLICK_OTHER_OFF", "SPECIAL_MIC_CLICK_SELF_OFF"],
        }
    }

    /// A more general event, whose sound also fits if there is none for this one.
    pub fn base(self) -> Self {
        match self {
            Self::UserConnectedHere => Self::UserConnected,
            Self::UserDisconnectedHere => Self::UserDisconnected,
            Self::KickedFromChannel => Self::Kicked,
            Self::Moved => Self::Switched,
            Self::ChannelMessage | Self::ServerMessage => Self::Message,
            other => other,
        }
    }

    /// The sound for a message that is about to be applied to `room`.
    pub fn for_message(room: &Room, msg: &ServerMsg) -> Option<Self> {
        let mine = room.me()?.channel;
        let channel_of = |id| room.users.iter().find(|u| u.id == id).map(|u| u.channel);
        let (from, to) = match msg {
            ServerMsg::UserMoved { id, kicked, by, .. } if *id == room.my_id => {
                return Some(match (kicked, by) {
                    (Some(_), _) => Self::KickedFromChannel,
                    (None, Some(_)) => Self::Moved,
                    (None, None) => Self::Switched,
                })
            }
            ServerMsg::UserMoved { id, channel, .. } => (channel_of(*id), Some(*channel)),
            ServerMsg::UserJoined(user) if user.channel == mine => {
                return Some(Self::UserConnectedHere)
            }
            ServerMsg::UserJoined(_) => return Some(Self::UserConnected),
            ServerMsg::UserLeft { id, .. } if channel_of(*id) == Some(mine) => {
                return Some(Self::UserDisconnectedHere)
            }
            ServerMsg::UserLeft { .. } => return Some(Self::UserDisconnected),
            // Who muted us comes first, then `UserChanged` with whether we can be heard, which
            // also changes when a program lets us talk for a while.
            ServerMsg::ServerMute { id, by } if *id == room.my_id => {
                let was_muted = room.server_mutes.contains_key(id);
                let me = room.me()?;
                return match by {
                    // When connecting: there is no change to come.
                    Some(_) if !was_muted && !me.can_talk => Some(Self::MicrophoneMuted),
                    // Still silent if the user is muted here too.
                    None if was_muted && !me.can_talk && !me.muted => Some(Self::MicrophoneOn),
                    _ => None,
                };
            }
            ServerMsg::UserChanged(user) if user.id == room.my_id => {
                let changed = user.can_talk != room.me()?.can_talk;
                if !changed || !room.server_mutes.contains_key(&user.id) {
                    return None;
                }
                return match user.can_talk {
                    false => Some(Self::MicrophoneMuted),
                    true => (!user.muted).then_some(Self::MicrophoneOn),
                };
            }
            _ => return None,
        };
        match (from == Some(mine), to == Some(mine)) {
            (false, true) => Some(Self::Joined),
            (true, false) => Some(Self::Left),
            _ => None,
        }
    }

    /// Answers to what the user does and bad news replace a sound that is still playing.
    /// The others are skipped then, so that many changes at once do not pile up.
    pub fn is_urgent(self) -> bool {
        !matches!(
            self.base(),
            Self::UserConnected
                | Self::UserDisconnected
                | Self::Switched
                | Self::Joined
                | Self::Left
                | Self::Message
                | Self::TalkStart
                | Self::TalkEnd
        )
    }

    /// 48 kHz mono samples.
    pub fn samples(self) -> Vec<f32> {
        let notes: &[f32] = match self.base() {
            Self::Connected => &[220.0, 293.7, 440.0],
            Self::Disconnected => &[440.0, 293.7, 220.0],
            Self::ConnectionLost => &[293.7, 207.7, 146.8],
            Self::Error => &[164.8, 164.8],
            Self::Kicked => &[329.6, 220.0, 146.8, 146.8],
            Self::UserConnected => &[329.6, 329.6],
            Self::UserDisconnected => &[196.0, 196.0],
            Self::Switched => &[293.7, 440.0],
            Self::Joined => &[329.6],
            Self::Left => &[196.0],
            Self::Message => &[349.2, 392.0],
            Self::Poked => &[392.0, 293.7, 392.0, 293.7],
            Self::MicrophoneMuted => &[261.6, 174.6],
            Self::MicrophoneOn => &[174.6, 261.6],
            Self::SpeakersMuted => &[246.9, 164.8],
            Self::SpeakersOn => &[164.8, 246.9],
            Self::TalkingWhileMuted => &[440.0, 440.0, 440.0],
            Self::TalkStart => &[440.0],
            Self::TalkEnd => &[329.6],
            // These are never a base.
            Self::UserConnectedHere
            | Self::UserDisconnectedHere
            | Self::KickedFromChannel
            | Self::Moved
            | Self::ChannelMessage
            | Self::ServerMessage => &[],
        };
        const NOTE_SECONDS: f32 = 0.09;
        const LOUDNESS: f32 = 0.08;
        let (fade_seconds, decay) = match self {
            Self::TalkStart | Self::TalkEnd => (0.05, 60.0),
            _ => (0.18, 16.0),
        };
        let rate = SAMPLE_RATE as f32;
        let seconds = NOTE_SECONDS * notes.len() as f32 + fade_seconds;
        let sample = |i: usize| {
            let now = i as f32 / rate;
            let note = |(n, hz): (usize, &f32)| {
                let t = now - n as f32 * NOTE_SECONDS;
                if t < 0.0 {
                    return 0.0;
                }
                // A soft start, then it rings out.
                let level = (t / 0.012).min(1.0) * (-t * decay).exp();
                level * ((t * hz * TAU).sin() + 0.12 * (t * hz * 2.0 * TAU).sin())
            };
            let end = ((seconds - now) / 0.02).min(1.0);
            LOUDNESS * end * notes.iter().enumerate().map(note).sum::<f32>()
        };
        (0..(seconds * rate) as usize).map(sample).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::{LeftWhy, User};

    #[test]
    fn changes_in_other_channels_are_silent() {
        let user = |id, channel| User {
            id,
            nick: id.to_string(),
            uid: id.to_string(),
            channel,
            ..User::default()
        };
        let room = Room {
            my_id: 1,
            users: vec![user(1, 10), user(2, 10), user(3, 20)],
            ..Room::default()
        };
        let sound = |msg| Sound::for_message(&room, &msg);
        let moved = |id, channel| ServerMsg::UserMoved {
            id,
            channel,
            by: None,
            kicked: None,
        };
        assert_eq!(sound(moved(1, 20)), Some(Sound::Switched));
        let kicked = ServerMsg::UserMoved {
            id: 1,
            channel: 20,
            by: Some("2".into()),
            kicked: Some(String::new()),
        };
        assert_eq!(sound(kicked), Some(Sound::KickedFromChannel));
        assert_eq!(sound(moved(2, 20)), Some(Sound::Left));
        assert_eq!(sound(moved(3, 10)), Some(Sound::Joined));
        assert_eq!(sound(moved(3, 30)), None);
        let by_somebody = ServerMsg::UserMoved {
            id: 1,
            channel: 20,
            by: Some("2".into()),
            kicked: None,
        };
        assert_eq!(sound(by_somebody), Some(Sound::Moved));
        for (channel, want) in [(10, Sound::UserConnectedHere), (20, Sound::UserConnected)] {
            let connected = ServerMsg::UserJoined(user(4, channel));
            assert_eq!(sound(connected), Some(want));
        }
        for (id, want) in [
            (2, Sound::UserDisconnectedHere),
            (3, Sound::UserDisconnected),
        ] {
            let left = ServerMsg::UserLeft {
                id,
                why: LeftWhy::Left,
            };
            assert_eq!(sound(left), Some(want));
        }
    }

    #[test]
    fn muted_for_everybody_sounds_like_muting() {
        let me = |can_talk, muted| User {
            id: 1,
            can_talk,
            muted,
            ..User::default()
        };
        let mute = |by: Option<&str>| ServerMsg::ServerMute {
            id: 1,
            by: by.map(Into::into),
        };
        let talk = |can_talk| ServerMsg::UserChanged(me(can_talk, false));
        let mut room = Room {
            my_id: 1,
            users: vec![me(true, false)],
            ..Room::default()
        };
        let sounds = |room: &mut Room, messages: Vec<ServerMsg>| {
            let mut heard = Vec::new();
            for msg in messages {
                heard.extend(Sound::for_message(room, &msg));
                room.apply(msg);
            }
            heard
        };
        let (off, on) = (Sound::MicrophoneMuted, Sound::MicrophoneOn);
        assert_eq!(sounds(&mut room, vec![mute(None)]), []);
        // Muted, once more for longer, released for a while, which ends, and lifted.
        let muting = vec![mute(Some("Cup")), talk(false)];
        assert_eq!(sounds(&mut room, muting), [off]);
        assert_eq!(sounds(&mut room, vec![mute(Some("Ben"))]), []);
        assert_eq!(sounds(&mut room, vec![talk(true)]), [on]);
        assert_eq!(sounds(&mut room, vec![talk(false)]), [off]);
        assert_eq!(sounds(&mut room, vec![mute(None), talk(true)]), [on]);
        // Lifted during a release: nothing changes.
        let released = vec![mute(Some("Cup")), talk(false), talk(true)];
        assert_eq!(sounds(&mut room, released), [off, on]);
        assert_eq!(sounds(&mut room, vec![mute(None)]), []);
        // A channel where only some may talk.
        assert_eq!(sounds(&mut room, vec![talk(false), talk(true)]), []);

        // Muted since before connecting, and the own microphone is off too.
        room.users = vec![me(false, true)];
        assert_eq!(sounds(&mut room, vec![mute(Some("Cup"))]), [off]);
        let changed = ServerMsg::UserChanged(me(true, true));
        assert_eq!(sounds(&mut room, vec![mute(None), changed]), []);
    }

    #[test]
    fn short_quiet_and_without_clicks() {
        let all: Vec<Sound> = Sound::ALL.into_iter().filter(|s| s.base() == *s).collect();
        for (i, sound) in all.iter().copied().enumerate() {
            let samples = sound.samples();
            let same = |other: &Sound| other.samples() == samples;
            assert!(!all[i + 1..].iter().any(same), "{sound:?} is not unique");
            assert!(samples.len() < SAMPLE_RATE as usize * 3 / 5);
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.03..0.12).contains(&peak), "{sound:?}: {peak}");
            assert!(samples[0].abs() < 0.001 && samples.last().unwrap().abs() < 0.001);
        }
    }
}
