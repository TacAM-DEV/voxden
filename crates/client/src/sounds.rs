//! Short tones that tell who comes and goes without looking at the window.

use std::f32::consts::TAU;

use voxden_core::room::Room;
use voxden_proto::{ServerMsg, SAMPLE_RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// You are connected to a server, also after a lost connection.
    Connected,
    /// You left the server.
    Disconnected,
    /// The connection broke.
    ConnectionLost,
    /// Connecting failed.
    Error,
    /// Somebody else connected to the server, in whatever channel.
    UserConnected,
    /// Somebody else left the server, from whatever channel.
    UserDisconnected,
    /// You switched to another channel.
    Switched,
    /// Somebody who was already on the server came into your channel.
    Joined,
    /// Somebody went from your channel to another one.
    Left,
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
    /// The sound for a message that is about to be applied to `room`.
    pub fn for_message(room: &Room, msg: &ServerMsg) -> Option<Self> {
        let mine = room.me()?.channel;
        let channel_of = |id| room.users.iter().find(|u| u.id == id).map(|u| u.channel);
        let (from, to) = match msg {
            ServerMsg::UserMoved { id, .. } if *id == room.my_id => return Some(Self::Switched),
            ServerMsg::UserMoved { id, channel } => (channel_of(*id), Some(*channel)),
            ServerMsg::UserJoined(_) => return Some(Self::UserConnected),
            ServerMsg::UserLeft { .. } => return Some(Self::UserDisconnected),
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
            self,
            Self::UserConnected
                | Self::UserDisconnected
                | Self::Switched
                | Self::Joined
                | Self::Left
                | Self::TalkStart
                | Self::TalkEnd
        )
    }

    /// 48 kHz mono samples.
    pub fn samples(self) -> Vec<f32> {
        let notes: &[f32] = match self {
            Self::Connected => &[440.0, 587.3, 880.0],
            Self::Disconnected => &[880.0, 587.3, 440.0],
            Self::ConnectionLost => &[440.0, 311.1, 220.0],
            Self::Error => &[220.0, 220.0],
            Self::UserDisconnected => &[392.0, 392.0],
            Self::MicrophoneMuted => &[523.3, 349.2],
            Self::MicrophoneOn => &[349.2, 523.3],
            Self::SpeakersMuted => &[392.0, 261.6],
            Self::SpeakersOn => &[261.6, 392.0],
            Self::TalkingWhileMuted => &[987.8, 987.8, 987.8],
            Self::TalkStart => &[1175.0],
            Self::TalkEnd => &[784.0],
            Self::UserConnected => &[659.3, 659.3],
            Self::Switched => &[587.3, 880.0],
            Self::Joined => &[659.3],
            Self::Left => &[392.0],
        };
        const NOTE_SECONDS: f32 = 0.09;
        const LOUDNESS: f32 = 0.15;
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
                // A fast start without a click, then it rings out.
                let level = (t / 0.004).min(1.0) * (-t * decay).exp();
                level * ((t * hz * TAU).sin() + 0.25 * (t * hz * 2.0 * TAU).sin())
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
    use voxden_proto::User;

    #[test]
    fn changes_in_other_channels_are_silent() {
        let user = |id, channel| User {
            id,
            nick: id.to_string(),
            channel,
            muted: false,
            deafened: false,
        };
        let room = Room {
            my_id: 1,
            users: vec![user(1, 10), user(2, 10), user(3, 20)],
            ..Room::default()
        };
        let sound = |msg| Sound::for_message(&room, &msg);
        let moved = |id, channel| ServerMsg::UserMoved { id, channel };
        assert_eq!(sound(moved(1, 20)), Some(Sound::Switched));
        assert_eq!(sound(moved(2, 20)), Some(Sound::Left));
        assert_eq!(sound(moved(3, 10)), Some(Sound::Joined));
        assert_eq!(sound(moved(3, 30)), None);
        for channel in [10, 20] {
            let connected = ServerMsg::UserJoined(user(4, channel));
            assert_eq!(sound(connected), Some(Sound::UserConnected));
        }
        for id in [2, 3] {
            let left = ServerMsg::UserLeft { id };
            assert_eq!(sound(left), Some(Sound::UserDisconnected));
        }
    }

    #[test]
    fn short_quiet_and_without_clicks() {
        use Sound::*;
        let all = [
            Connected,
            Disconnected,
            ConnectionLost,
            Error,
            UserConnected,
            UserDisconnected,
            Switched,
            Joined,
            Left,
            MicrophoneMuted,
            MicrophoneOn,
            SpeakersMuted,
            SpeakersOn,
            TalkingWhileMuted,
            TalkStart,
            TalkEnd,
        ];
        for (i, sound) in all.into_iter().enumerate() {
            let samples = sound.samples();
            let same = |other: &Sound| other.samples() == samples;
            assert!(!all[i + 1..].iter().any(same), "{sound:?} is not unique");
            assert!(samples.len() < SAMPLE_RATE as usize / 2);
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.05..0.3).contains(&peak), "{sound:?}: {peak}");
            assert!(samples[0].abs() < 0.001 && samples.last().unwrap().abs() < 0.001);
        }
    }
}
