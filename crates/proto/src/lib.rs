//! Wire protocol shared by server and client.
//!
//! Control messages travel on one bidirectional QUIC stream, each one a
//! big-endian `u32` length followed by a postcard-encoded message. Voice
//! travels in unreliable QUIC datagrams.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The product name. Everything user-visible takes it from here.
pub const APP_NAME: &str = "VoxDen";
/// Bump the number on every incompatible protocol change.
pub const ALPN: &[u8] = b"voxden/2";
pub const DEFAULT_PORT: u16 = 9990;

pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in one 20 ms mono voice frame.
pub const FRAME: usize = 960;

pub const MAX_NICK_CHARS: usize = 32;
pub const MAX_OPUS_BYTES: usize = 1000;
const MAX_CONTROL_BYTES: usize = 256 * 1024;

/// Who somebody is, on every server and after every change of the nickname.
pub type Uid = String;
/// One connection; the same person can have several.
pub type UserId = u32;
pub type ChannelId = u32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    pub name: String,
    /// The server sends your own voice back to you, for testing alone.
    pub echo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub uid: Uid,
    pub nick: String,
    pub channel: ChannelId,
    pub muted: bool,
    pub deafened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello { nick: String, password: String },
    Join { channel: ChannelId },
    SetStatus { muted: bool, deafened: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome {
        your_id: UserId,
        server_name: String,
        channels: Vec<Channel>,
        users: Vec<User>,
    },
    Rejected(RejectReason),
    UserJoined(User),
    UserLeft {
        id: UserId,
    },
    UserMoved {
        id: UserId,
        channel: ChannelId,
    },
    UserStatus {
        id: UserId,
        muted: bool,
        deafened: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum RejectReason {
    #[error("wrong server password")]
    WrongPassword,
    #[error("the server is full")]
    ServerFull,
    #[error("this nickname is not allowed")]
    BadNickname,
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("control message too large ({0} bytes)")]
    TooLarge(usize),
    #[error("malformed control message")]
    Malformed(#[from] postcard::Error),
}

pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(
    w: &mut W,
    msg: &T,
) -> Result<(), FrameError> {
    let body = postcard::to_stdvec(msg)?;
    if body.len() > MAX_CONTROL_BYTES {
        return Err(FrameError::TooLarge(body.len()));
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend_from_slice(&(body.len() as u32).to_be_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await?;
    Ok(())
}

/// Not cancellation safe: run it in its own task, not in a `select!` branch.
pub async fn read_msg<R: AsyncRead + Unpin, T: DeserializeOwned>(
    r: &mut R,
) -> Result<T, FrameError> {
    let len = r.read_u32().await? as usize;
    if len > MAX_CONTROL_BYTES {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    Ok(postcard::from_bytes(&body)?)
}

/// One voice packet. An empty `opus` marks the end of a talk spurt.
///
/// Client to server: `seq (4) | opus`. Server to client: `sender (4) | seq (4) | opus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoicePacket {
    pub sender: UserId,
    pub seq: u32,
    pub opus: Vec<u8>,
}

impl VoicePacket {
    pub fn is_end(&self) -> bool {
        self.opus.is_empty()
    }

    pub fn encode_upstream(seq: u32, opus: &[u8]) -> Vec<u8> {
        [&seq.to_be_bytes()[..], opus].concat()
    }

    /// Checks an upstream packet and puts the sender in front, without decoding the audio.
    pub fn relay(sender: UserId, upstream: &[u8]) -> Option<Vec<u8>> {
        if upstream.len() < 4 || upstream.len() > 4 + MAX_OPUS_BYTES {
            return None;
        }
        Some([&sender.to_be_bytes()[..], upstream].concat())
    }

    pub fn decode_downstream(data: &[u8]) -> Option<Self> {
        if data.len() < 8 || data.len() > 8 + MAX_OPUS_BYTES {
            return None;
        }
        Some(Self {
            sender: u32::from_be_bytes(data[0..4].try_into().ok()?),
            seq: u32::from_be_bytes(data[4..8].try_into().ok()?),
            opus: data[8..].to_vec(),
        })
    }
}

/// The name of a key pair: the hash of its public key (DER, SubjectPublicKeyInfo).
pub fn uid_of(public_key: &[u8]) -> Uid {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, public_key);
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Trims a nickname and removes control characters. `None` if nothing usable is left.
pub fn clean_nick(raw: &str) -> Option<String> {
    let nick: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NICK_CHARS)
        .collect();
    let nick = nick.trim().to_string();
    (!nick.is_empty()).then_some(nick)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_round_trip() {
        let up = VoicePacket::encode_upstream(7, b"abc");
        let down = VoicePacket::relay(42, &up).unwrap();
        let p = VoicePacket::decode_downstream(&down).unwrap();
        assert_eq!((p.sender, p.seq, p.opus.as_slice()), (42, 7, &b"abc"[..]));
        assert!(VoicePacket::relay(1, &[0; 3]).is_none());
        assert!(VoicePacket::relay(1, &[0; 4 + MAX_OPUS_BYTES + 1]).is_none());
    }

    #[test]
    fn nicknames() {
        assert_eq!(clean_nick("  Flo\n "), Some("Flo".into()));
        assert_eq!(clean_nick(" \t "), None);
        assert_eq!(clean_nick(&"x".repeat(99)).unwrap().len(), MAX_NICK_CHARS);
    }

    #[tokio::test]
    async fn oversized_frame_is_refused() {
        let data = u32::MAX.to_be_bytes();
        let r: Result<ClientMsg, _> = read_msg(&mut &data[..]).await;
        assert!(matches!(r, Err(FrameError::TooLarge(_))));
    }
}
