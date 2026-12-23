//! Wire protocol shared by server and client.
//!
//! Control messages travel on one bidirectional QUIC stream, each one a
//! big-endian `u32` length followed by a postcard-encoded message. Voice
//! travels in unreliable QUIC datagrams.

pub mod rights;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The product name. Everything user-visible takes it from here.
pub const APP_NAME: &str = "VoxDen";
/// The newest protocol this program speaks.
///
/// Messages of a released protocol never change; `tests/old_protocols.rs` watches over that.
/// New messages go to the end of `ClientMsg` and `ServerMsg` and raise this number.
pub const PROTOCOL: u8 = 12;
/// The oldest one it still speaks, at least that of the version before, so that servers and
/// clients can be updated one after the other.
pub const OLDEST_PROTOCOL: u8 = 2;
pub const DEFAULT_PORT: u16 = 9990;

pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in one 20 ms mono voice frame.
pub const FRAME: usize = 960;

pub const MAX_NICK_CHARS: usize = 32;
pub const MAX_OPUS_BYTES: usize = 1000;
pub const MAX_CHANNEL_NAME_CHARS: usize = 40;
pub const MAX_TOPIC_CHARS: usize = 255;
pub const MAX_DESCRIPTION_CHARS: usize = 8192;
pub const MAX_CHAT_CHARS: usize = 1024;
pub const MAX_AWAY_CHARS: usize = 80;
/// A profile picture as a file. It has to fit into `MAX_CLIENT_MSG`.
pub const MAX_AVATAR_BYTES: usize = 48 * 1024;
/// The address behind the picture of the server.
pub const MAX_LINK_CHARS: usize = 500;
/// What a server accepts from a client, even from one that has not logged in.
pub const MAX_CLIENT_MSG: usize = 64 * 1024;
/// What a client accepts from its server: all channels with their descriptions.
pub const MAX_SERVER_MSG: usize = 16 * 1024 * 1024;

/// A connection closed with this code was ended on purpose: do not come back by yourself.
pub const CLOSE_REMOVED: u32 = 2;

/// Who somebody is, on every server and after every change of the nickname.
pub type Uid = String;
/// One connection; the same person can have several.
pub type UserId = u32;
pub type ChannelId = u32;
pub type GroupId = u32;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    /// 0 = top level. The list is sorted: parents first, then in the order to show.
    pub parent: ChannelId,
    pub name: String,
    pub topic: String,
    pub description: String,
    /// The server sends your own voice back to you, for testing alone.
    pub echo: bool,
    /// New users start here.
    pub default: bool,
    /// Vanishes when the last user leaves.
    pub temporary: bool,
    pub has_password: bool,
    /// 0 = no limit.
    pub max_users: u32,
    pub needed_talk_power: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub uid: Uid,
    pub nick: String,
    pub channel: ChannelId,
    pub muted: bool,
    pub deafened: bool,
    /// Enough power to talk in this channel.
    pub can_talk: bool,
    /// Server groups, without the default group.
    pub groups: Vec<GroupId>,
    /// `None` = the default channel group.
    pub channel_group: Option<GroupId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroupKind {
    /// Counts on the whole server; a user can be in several.
    Server,
    /// Counts in one channel and the channels inside of it; a user is in one.
    Channel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub kind: GroupKind,
    pub name: String,
    /// Everybody without another group is in it.
    pub default: bool,
}

/// What a right is set on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RightsOf {
    Group(GroupId),
    Channel(ChannelId),
    Person(Uid),
    PersonInChannel(Uid, ChannelId),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Value {
    pub value: i32,
    /// Of several server groups the lowest negated value counts instead of the highest.
    pub negate: bool,
    /// Channels and channel groups do not change this value.
    pub skip: bool,
}

/// What a channel should be like, for creating and changing one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSpec {
    pub parent: ChannelId,
    /// The channel above it on the same level, 0 = first.
    pub after: ChannelId,
    pub name: String,
    pub topic: String,
    pub description: String,
    /// `None` = leave it as it is, empty = no password.
    pub password: Option<String>,
    pub max_users: u32,
    pub needed_talk_power: i32,
    pub temporary: bool,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ban {
    pub id: u32,
    pub nick: String,
    /// Identity, IP address or both.
    pub target: String,
    pub reason: String,
    pub by: String,
    /// Seconds since 1970, 0 = for ever.
    pub until: u64,
}

/// Who a text message is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatTo {
    Server,
    /// The one the sender is in.
    Channel,
    User(UserId),
}

/// One direction of a connection since it began, as the server counted it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Traffic {
    pub packets: u64,
    pub bytes: u64,
    /// Packets that were lost, in hundredths of a percent. [`NOT_MEASURED`] since protocol 8.
    pub loss: u32,
}

/// How many packets of `all` did not arrive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lost {
    pub lost: u64,
    pub all: u64,
}

/// A loss that cannot be known yet, such as from a user who has not talked.
pub const NOT_MEASURED: u32 = u32::MAX;

/// How the members of a group are shown. The values are rights of the group, as in
/// TeamSpeak 3: `i_group_sort_id`, `i_icon_id` and `i_group_show_name_in_tree`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupLook {
    pub id: GroupId,
    /// Lower comes first.
    pub sort: i32,
    /// 0 = none. Up to 999 a picture of the client, otherwise the CRC32 of a file the server
    /// keeps (see [`icon_id`]).
    pub icon: u32,
    /// 0 = not shown, 1 = before the nickname, 2 = after it.
    pub show_name: u8,
}

/// What the server knows about the connection of a user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub connected_seconds: u64,
    /// Since the user talked or did something.
    pub idle_seconds: u64,
    pub ping_ms: u32,
    pub from_user: Traffic,
    pub to_user: Traffic,
    /// Only for those who may see it.
    pub address: Option<String>,
}

/// Somebody the server knows because they have a group or rights of their own, also while
/// they are away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub person: i64,
    pub nick: String,
    /// Server groups.
    pub groups: Vec<GroupId>,
    /// Taken over from TeamSpeak 3 and not yet claimed with a key.
    pub waiting: bool,
    pub online: bool,
}

/// A program that may use the API of the server. The token itself is shown only once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: u32,
    pub name: String,
    /// Its rights are those of this group. `None` = the default group.
    pub group: Option<GroupId>,
    /// Who made it.
    pub by: String,
    /// Seconds since 1970.
    pub created: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        nick: String,
        password: String,
    },
    Join {
        channel: ChannelId,
        password: Option<String>,
    },
    SetStatus {
        muted: bool,
        deafened: bool,
    },
    KickFromChannel {
        user: UserId,
        reason: String,
    },
    KickFromServer {
        user: UserId,
        reason: String,
    },
    Ban {
        user: UserId,
        /// 0 = for ever.
        seconds: u32,
        /// Also the IP address, not only the identity.
        address: bool,
        reason: String,
    },
    GetBans,
    Unban(u32),
    Move {
        user: UserId,
        channel: ChannelId,
    },
    CreateChannel(ChannelSpec),
    EditChannel(ChannelId, ChannelSpec),
    DeleteChannel(ChannelId),
    /// Puts somebody into a group or takes them out. `channel` is 0 for server groups.
    SetMember {
        uid: Uid,
        group: GroupId,
        channel: ChannelId,
        member: bool,
    },
    CreateGroup {
        kind: GroupKind,
        name: String,
        /// Start with the rights of this group.
        like: Option<GroupId>,
    },
    RenameGroup(GroupId, String),
    DeleteGroup(GroupId),
    GetRights(RightsOf),
    /// `None` removes it.
    SetRight(RightsOf, String, Option<Value>),
    UseKey(String),
    CreateKey(GroupId),
    // Since protocol 3.
    Say {
        to: ChatTo,
        text: String,
    },
    Poke {
        user: UserId,
        text: String,
    },
    /// `None` = back again.
    SetAway(Option<String>),
    // Since protocol 4.
    /// The program of the sender, once after logging in.
    About {
        version: String,
        system: String,
    },
    /// A small PNG or JPEG file, `None` removes it.
    SetAvatar(Option<Vec<u8>>),
    GetAvatar(UserId),
    /// Removes the picture of somebody else.
    DeleteAvatar(UserId),
    GetStats(UserId),
    // Since protocol 5.
    GetMembers,
    /// A one-time key that gives its user everything this member has, for somebody who lost
    /// their identity. The member's old identity no longer counts once it is used.
    CreateMemberKey(i64),
    // Since protocol 7.
    /// Puts a member of *Server > Members* into a server group or takes them out, also
    /// while they are away. The server answers with the new list.
    SetMemberGroup {
        person: i64,
        group: GroupId,
        member: bool,
    },
    /// Bans a member by their identity, also while they are away.
    BanMember {
        person: i64,
        /// 0 = for ever.
        seconds: u32,
        reason: String,
    },
    // Since protocol 8.
    GetIcon(u32),
    /// A PNG file for groups, see [`is_icon`]. The server answers with the new list.
    AddIcon(Vec<u8>),
    DeleteIcon(u32),
    // Since protocol 9.
    /// Mutes this person for everybody. Servers since 0.11.1 refuse it: only the API does that.
    MuteUser(UserId),
    UnmuteUser(UserId),
    /// Keeps this person in the channel they are in, also after they connect again.
    LockUser(UserId),
    UnlockUser(UserId),
    GetApiTokens,
    /// The server answers with the token and the new list.
    CreateApiToken {
        name: String,
        group: GroupId,
    },
    DeleteApiToken(u32),
    // Since protocol 10.
    /// Like [`Self::CreateApiToken`], but it ends at `until`, in seconds since 1970.
    CreateApiTokenUntil {
        name: String,
        group: GroupId,
        until: u64,
    },
    // Since protocol 12.
    /// The picture of the server, see [`is_avatar`], `None` keeps the one it has. `link` is the
    /// page behind it, can be empty.
    SetBanner {
        picture: Option<Vec<u8>>,
        link: String,
    },
    DeleteBanner,
    GetBanner,
}

impl ClientMsg {
    /// The protocol that brought this message; older servers must not get it.
    pub fn since(&self) -> u8 {
        match self {
            Self::Say { .. } | Self::Poke { .. } | Self::SetAway(_) => 3,
            Self::About { .. }
            | Self::SetAvatar(_)
            | Self::GetAvatar(_)
            | Self::DeleteAvatar(_)
            | Self::GetStats(_) => 4,
            Self::GetMembers | Self::CreateMemberKey(_) => 5,
            Self::SetMemberGroup { .. } | Self::BanMember { .. } => 7,
            Self::GetIcon(_) | Self::AddIcon(_) | Self::DeleteIcon(_) => 8,
            Self::MuteUser(_)
            | Self::UnmuteUser(_)
            | Self::LockUser(_)
            | Self::UnlockUser(_)
            | Self::GetApiTokens
            | Self::CreateApiToken { .. }
            | Self::DeleteApiToken(_) => 9,
            Self::CreateApiTokenUntil { .. } => 10,
            Self::SetBanner { .. } | Self::DeleteBanner | Self::GetBanner => 12,
            _ => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeftWhy {
    Left,
    Kicked { by: String, reason: String },
    Banned { by: String, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome {
        your_id: UserId,
        server_name: String,
        channels: Vec<Channel>,
        groups: Vec<Group>,
        users: Vec<User>,
        my_rights: Vec<(String, i32)>,
    },
    Rejected(RejectReason),
    UserJoined(User),
    UserLeft {
        id: UserId,
        why: LeftWhy,
    },
    UserMoved {
        id: UserId,
        channel: ChannelId,
        /// Who moved them, `None` if they did it themselves.
        by: Option<String>,
        /// Only for a kick out of the channel.
        kicked: Option<String>,
    },
    UserStatus {
        id: UserId,
        muted: bool,
        deafened: bool,
    },
    /// Groups or the right to talk.
    UserChanged(User),
    Channels(Vec<Channel>),
    Groups(Vec<Group>),
    /// What you can do in your channel, without the rights that are 0.
    MyRights(Vec<(String, i32)>),
    Rights(RightsOf, Vec<(String, Value)>),
    Bans(Vec<Ban>),
    NewKey {
        group: String,
        key: String,
    },
    NeedPassword {
        channel: ChannelId,
        wrong: bool,
    },
    /// The answer to a request, for the log.
    Notice {
        good: bool,
        text: String,
    },
    // Since protocol 3.
    /// Also goes back to the sender, as a sign that it arrived.
    Said {
        from: UserId,
        to: ChatTo,
        text: String,
    },
    /// A message of yours was refused.
    NotSaid {
        to: ChatTo,
        why: String,
    },
    Poked {
        from: UserId,
        text: String,
    },
    Away {
        id: UserId,
        text: Option<String>,
    },
    /// This user has an old client, which cannot show messages.
    CannotChat(UserId),
    // Since protocol 4.
    /// What program a user has. `system` is empty if it is not known.
    About {
        id: UserId,
        version: String,
        system: String,
    },
    /// Names the profile picture of a user by its hash, to be fetched when it is needed.
    HasAvatar {
        id: UserId,
        hash: Option<String>,
    },
    Avatar {
        hash: String,
        data: Vec<u8>,
    },
    Stats(UserId, Stats),
    // Since protocol 5.
    Members(Vec<Member>),
    MemberKey {
        nick: String,
        key: String,
    },
    // Since protocol 8.
    /// Of all groups, again after every change.
    GroupLooks(Vec<GroupLook>),
    /// The files the server keeps for groups, again after every change.
    Icons(Vec<u32>),
    Icon {
        id: u32,
        data: Vec<u8>,
    },
    // Since protocol 9.
    /// Who muted this user for everybody, `None` = nobody any more. Whether they can be heard
    /// right now is `User::can_talk`, which older clients understand as well.
    ServerMute {
        id: UserId,
        by: Option<String>,
    },
    /// Who locked this user in their channel, `None` = nobody any more.
    ServerLock {
        id: UserId,
        by: Option<String>,
    },
    /// Whether programs can read what is written in channels, so that users know it.
    ApiReadsChat(bool),
    ApiTokens {
        /// Where the API listens, `None` = it is off.
        address: Option<String>,
        tokens: Vec<ApiToken>,
    },
    NewApiToken {
        name: String,
        token: String,
    },
    /// Comes just before [`Self::Stats`]: how many packets were lost since the connection began,
    /// voice from this user and everything to them.
    LostPackets {
        id: UserId,
        from_user: Lost,
        to_user: Lost,
    },
    // Since protocol 10.
    /// Comes just before [`Self::ApiTokens`]: the numbers of the tokens that end by themselves,
    /// and when, in seconds since 1970. They stay in the list after that.
    ApiTokenEnds(Vec<(u32, u64)>),
    // Since protocol 11.
    /// Comes just before [`Self::ServerMute`] and only to the muted user: why, can be empty.
    MuteReason(String),
    // Since protocol 12.
    /// The hash of the server's picture, `None` if it has none, and the page behind it.
    HasBanner {
        hash: Option<String>,
        link: String,
    },
    Banner {
        hash: String,
        data: Vec<u8>,
    },
}

impl ServerMsg {
    /// The protocol that brought this message; older clients must not get it.
    pub fn since(&self) -> u8 {
        match self {
            Self::Said { .. }
            | Self::NotSaid { .. }
            | Self::Poked { .. }
            | Self::Away { .. }
            | Self::CannotChat(_) => 3,
            Self::About { .. } | Self::HasAvatar { .. } | Self::Avatar { .. } | Self::Stats(..) => {
                4
            }
            Self::Members(_) | Self::MemberKey { .. } => 5,
            Self::GroupLooks(_) | Self::Icons(_) | Self::Icon { .. } => 8,
            Self::ServerMute { .. }
            | Self::ServerLock { .. }
            | Self::ApiReadsChat(_)
            | Self::ApiTokens { .. }
            | Self::NewApiToken { .. }
            | Self::LostPackets { .. } => 9,
            Self::ApiTokenEnds(_) => 10,
            Self::MuteReason(_) => 11,
            Self::HasBanner { .. } | Self::Banner { .. } => 12,
            _ => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum RejectReason {
    #[error("wrong server password")]
    WrongPassword,
    #[error("the server is full")]
    ServerFull,
    #[error("this nickname is not allowed")]
    BadNickname,
    #[error("you are banned from this server{0}")]
    Banned(String),
    // Since protocol 6.
    #[error("too many users from your address are connected already")]
    TooManyFromAddress,
    /// Minutes left.
    #[error("too many wrong passwords from your address: try again in {0} min")]
    LockedOut(u32),
}

impl RejectReason {
    /// What a client of an older protocol understands instead.
    pub fn for_protocol(self, protocol: u8) -> Self {
        match self {
            Self::TooManyFromAddress if protocol < 6 => Self::ServerFull,
            Self::LockedOut(minutes) if protocol < 6 => Self::Banned(format!(
                " for {minutes} min: too many wrong passwords from your address"
            )),
            other => other,
        }
    }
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
    if body.len() > MAX_SERVER_MSG {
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
    limit: usize,
) -> Result<T, FrameError> {
    let len = r.read_u32().await? as usize;
    if len > limit {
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

/// What both sides offer in the TLS handshake (ALPN), the best one first.
pub fn alpn_up_to(newest: u8) -> Vec<Vec<u8>> {
    let versions = (OLDEST_PROTOCOL..=newest).rev();
    versions
        .map(|v| format!("voxden/{v}").into_bytes())
        .collect()
}

/// The protocol that came out of the handshake.
pub fn protocol_of(alpn: &[u8]) -> Option<u8> {
    let version = alpn.strip_prefix(b"voxden/")?;
    std::str::from_utf8(version).ok()?.parse().ok()
}

/// The name of a key pair: the hash of its public key (DER, SubjectPublicKeyInfo).
pub fn uid_of(public_key: &[u8]) -> Uid {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, public_key);
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Trims a nickname and removes control characters. `None` if nothing usable is left.
pub fn clean_nick(raw: &str) -> Option<String> {
    let nick = clean_line(raw, MAX_NICK_CHARS);
    (!nick.is_empty()).then_some(nick)
}

/// One line of text from somebody else: trimmed, without control characters, not too long.
pub fn clean_line(raw: &str, max_chars: usize) -> String {
    let text: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect();
    text.trim().to_string()
}

/// A text message from somebody else as one line. Characters that turn the direction of the
/// text around are dropped, as they can make an address look like another one.
pub fn clean_chat(raw: &str, max_chars: usize) -> String {
    let text: String = raw
        .chars()
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    clean_line(&text, max_chars)
}

/// Whether this is the address of a web page. Others could start programs.
pub fn is_web_link(link: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        let start = link.get(..scheme.len());
        start.is_some_and(|s| s.eq_ignore_ascii_case(scheme)) && link.len() > scheme.len()
    })
}

/// Whether the file looks like a picture that clients show. Nothing is decoded.
pub fn is_avatar(data: &[u8]) -> bool {
    let is_picture = data.starts_with(b"\x89PNG\r\n\x1a\n") || data.starts_with(b"\xff\xd8\xff");
    is_picture && data.len() <= MAX_AVATAR_BYTES
}

/// Icons for groups: small PNG files, as in TeamSpeak 3 normally 16×16 pixels.
pub const MAX_ICON_BYTES: usize = 8 * 1024;
pub const MAX_ICON_SIDE: u32 = 64;
/// Icon numbers below this are pictures every client has.
pub const OWN_ICONS: u32 = 1000;

/// Whether the file is a PNG small enough for an icon. Only its header is read.
pub fn is_icon(data: &[u8]) -> bool {
    let side = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
    };
    let is_png = data.starts_with(b"\x89PNG\r\n\x1a\n") && data.get(12..16) == Some(b"IHDR");
    let fits = |side: Option<u32>| side.is_some_and(|s| (1..=MAX_ICON_SIDE).contains(&s));
    is_png && data.len() <= MAX_ICON_BYTES && fits(side(16)) && fits(side(20))
}

/// The number of an icon file: its CRC32, as TeamSpeak 3 names its icons. Files that would get
/// the number of a client picture get another one.
pub fn icon_id(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    match !crc {
        id if id < OWN_ICONS => id + OWN_ICONS,
        id => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header of a PNG file of this size, without the picture.
    pub fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        data.extend(width.to_be_bytes());
        data.extend(height.to_be_bytes());
        data
    }

    #[test]
    fn icons_are_small_png_files() {
        assert!(is_icon(&png_header(16, 16)));
        assert!(is_icon(&png_header(64, 32)));
        assert!(!is_icon(&png_header(65, 16)), "too wide");
        assert!(!is_icon(&png_header(16, 0)));
        assert!(!is_icon(b"\xff\xd8\xff\xe0"), "a JPEG");
        let mut large = png_header(16, 16);
        large.resize(MAX_ICON_BYTES + 1, 0);
        assert!(!is_icon(&large));
    }

    #[test]
    fn icons_are_numbered_like_in_teamspeak() {
        // The CRC32 of "123456789".
        assert_eq!(icon_id(b"123456789"), 0xCBF4_3926);
        assert!(icon_id(b"") >= OWN_ICONS);
    }

    #[test]
    fn the_largest_picture_fits_into_a_message() {
        let msg = ClientMsg::SetAvatar(Some(vec![255; MAX_AVATAR_BYTES]));
        assert!(postcard::to_stdvec(&msg).unwrap().len() <= MAX_CLIENT_MSG);
        assert!(is_avatar(b"\xff\xd8\xff\xe0"));
        assert!(!is_avatar(b"<svg>"));
        let mut large = vec![0; MAX_AVATAR_BYTES + 1];
        large[..3].copy_from_slice(b"\xff\xd8\xff");
        assert!(!is_avatar(&large));
    }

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
    fn chat_is_one_clean_line() {
        assert_eq!(clean_chat(" a\nb\tc\u{7} ", 99), "a b c");
        assert_eq!(clean_chat("x\u{202e}gpj.exe", 99), "xgpj.exe");
        assert_eq!(clean_chat("Grüße 👋", 99), "Grüße 👋");
        assert_eq!(
            clean_chat(&"ä".repeat(2000), MAX_CHAT_CHARS)
                .chars()
                .count(),
            1024
        );
        assert_eq!(clean_chat(" \n ", 99), "");
    }

    #[test]
    fn older_clients_get_reasons_they_know() {
        let locked = RejectReason::LockedOut(7);
        assert_eq!(locked.clone().for_protocol(6), locked);
        assert_eq!(
            locked.for_protocol(5).to_string(),
            "you are banned from this server for 7 min: too many wrong passwords from your address"
        );
        let many = RejectReason::TooManyFromAddress;
        assert_eq!(many.for_protocol(5), RejectReason::ServerFull);
        let full = RejectReason::ServerFull;
        assert_eq!(full.clone().for_protocol(2), full);
    }

    #[test]
    fn protocol_names() {
        assert_eq!(alpn_up_to(3), [b"voxden/3".to_vec(), b"voxden/2".to_vec()]);
        for version in OLDEST_PROTOCOL..=PROTOCOL {
            assert_eq!(protocol_of(&alpn_up_to(version)[0]), Some(version));
        }
        assert_eq!(protocol_of(b"h3"), None);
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
        let r: Result<ClientMsg, _> = read_msg(&mut &data[..], MAX_CLIENT_MSG).await;
        assert!(matches!(r, Err(FrameError::TooLarge(_))));
    }
}
