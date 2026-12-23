//! Who is connected and what they ask for. Every request is checked here; what the
//! client shows or hides is only for comfort.

use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use anyhow::Result;
use quinn::{Connection, VarInt};
use tokio::sync::{broadcast, mpsc};
use tracing::{error, info, warn};
use voxden_proto::{
    clean_chat, clean_line, clean_nick, is_avatar, is_icon, is_web_link, rights, ApiToken, Ban,
    Channel, ChannelId, ChannelSpec, ChatTo, ClientMsg, Group, GroupId, GroupKind, GroupLook,
    LeftWhy, Lost, Member, RejectReason, RightsOf, ServerMsg, Stats, Traffic, Uid, User, UserId,
    Value, VoicePacket, CLOSE_REMOVED, MAX_AWAY_CHARS, MAX_CHANNEL_NAME_CHARS, MAX_CHAT_CHARS,
    MAX_DESCRIPTION_CHARS, MAX_LINK_CHARS, MAX_TOPIC_CHARS, NOT_MEASURED,
};

use crate::{
    api::{self, ApiEvent},
    rights::{On, PersonId},
    store::{self, is_password, now, KeyFor, Lock, Mute, NewChannel, Store},
    Config, RateLimit,
};

/// A client that is this many control messages behind is dropped.
const CONTROL_QUEUE: usize = 256;
const MAX_CHANNELS: usize = 1000;
const MAX_GROUPS: usize = 200;
const MAX_REASON_CHARS: usize = 200;
const MAX_ABOUT_CHARS: usize = 32;
const MAX_TOKENS: usize = 50;
const MAX_MUTES: usize = 1000;
const MAX_LOCKS: usize = 1000;
/// Events a program may be behind before it gets a new snapshot instead.
const EVENT_QUEUE: usize = 1024;

/// Wrong server passwords from one address before it has to wait.
const WRONG_PASSWORDS: u32 = 10;
/// The time in which they count, and then the wait.
const LOCKOUT: Duration = Duration::from_secs(10 * 60);
/// Addresses with wrong passwords that are remembered at most; the oldest go first.
pub const MAX_REMEMBERED: usize = 4096;

/// Where a connection comes from, for the limits per address. An IPv6 user usually has a
/// whole /64 network and can change the address inside it at will.
pub fn network_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let bits = u128::from(v6) & !((1u128 << 64) - 1);
            IpAddr::V6(bits.into())
        }
        v4 => v4,
    }
}

/// Wrong server passwords from one address.
struct Failures {
    count: u32,
    first: Instant,
    locked_until: Option<Instant>,
}

impl Failures {
    fn forgotten_at(&self) -> Instant {
        self.locked_until.unwrap_or(self.first + LOCKOUT)
    }
}

/// Addresses that sent wrong server passwords, by `network_of`.
#[derive(Default)]
struct Lockout(HashMap<IpAddr, Failures>);

impl Lockout {
    /// Minutes until `network` may try a password again, if it has to wait.
    fn locked(&self, network: IpAddr, now: Instant) -> Option<u32> {
        let until = self.0.get(&network)?.locked_until?;
        let left = until.checked_duration_since(now).filter(|d| !d.is_zero())?;
        Some(left.as_secs().div_ceil(60).max(1) as u32)
    }

    fn wrong_password(&mut self, network: IpAddr, now: Instant) {
        self.0.retain(|_, f| f.forgotten_at() > now);
        if self.0.len() >= MAX_REMEMBERED && !self.0.contains_key(&network) {
            let oldest = self.0.iter().min_by_key(|(_, f)| f.first);
            if let Some(oldest) = oldest.map(|(ip, _)| *ip) {
                self.0.remove(&oldest);
            }
        }
        let fresh = || Failures {
            count: 0,
            first: now,
            locked_until: None,
        };
        let failures = self.0.entry(network).or_insert_with(fresh);
        if failures.forgotten_at() <= now {
            *failures = fresh();
        }
        failures.count += 1;
        if failures.count >= WRONG_PASSWORDS && failures.locked_until.is_none() {
            failures.locked_until = Some(now + LOCKOUT);
            warn!(%network, "{WRONG_PASSWORDS} wrong passwords: no logins from there for 10 min");
        }
    }
}

/// Counts the gaps between the numbers of voice packets.
#[derive(Default)]
struct VoiceCount {
    next: Option<u32>,
    received: u64,
    lost: u64,
}

impl VoiceCount {
    fn packet(&mut self, seq: u32) {
        self.received += 1;
        let ahead = self.next.map_or(0, |next| seq.wrapping_sub(next));
        match ahead {
            // A larger jump is a new start, not a loss.
            0..=500 => self.lost += u64::from(ahead),
            // Only late: it was counted as lost before.
            _ if ahead > u32::MAX - 500 => {
                self.lost = self.lost.saturating_sub(1);
                return;
            }
            _ => {}
        }
        self.next = Some(seq.wrapping_add(1));
    }
}

/// In hundredths of a percent.
fn loss(lost: u64, all: u64) -> u32 {
    if all == 0 {
        return 0;
    }
    (lost.min(all) * 10_000 / all) as u32
}

struct Client {
    user: User,
    ip: IpAddr,
    conn: Connection,
    control: mpsc::Sender<ServerMsg>,
    /// What this client was told last.
    rights: Vec<(String, i32)>,
    protocol: u8,
    away: Option<String>,
    /// Against floods of messages and pokes. Nobody is thrown out for it.
    chat_limit: RateLimit,
    poke_limit: RateLimit,
    avatar_limit: RateLimit,
    /// Version and system, empty until the client tells them.
    about: (String, String),
    since: Instant,
    /// When the user talked or did something.
    active: Instant,
    voice: VoiceCount,
}

impl Client {
    fn about(&self) -> ServerMsg {
        let (version, system) = self.about.clone();
        ServerMsg::About {
            id: self.user.id,
            version,
            system,
        }
    }

    fn can_chat(&self) -> bool {
        self.protocol >= 3
    }

    fn send(&self, msg: ServerMsg) {
        if msg.since() > self.protocol {
            return;
        }
        if self.control.try_send(msg).is_err() {
            // Its own task notices the closed connection and cleans up.
            self.conn.close(VarInt::from_u32(1), b"too slow");
        }
    }
}

pub struct Hub {
    pub name: String,
    pub password: String,
    pub max_users: usize,
    pub max_users_per_address: usize,
    state: Mutex<State>,
}

pub struct State {
    next_id: UserId,
    clients: HashMap<UserId, Client>,
    lockout: Lockout,
    store: Store,
    /// What the clients were told last.
    channels: Vec<Channel>,
    groups: Vec<Group>,
    looks: Vec<GroupLook>,
    icons: Vec<u32>,
    /// Hash and link.
    banner: Option<(String, String)>,
    mutes: BTreeMap<Uid, Mute>,
    locks: BTreeMap<Uid, Lock>,
    api_reads_chat: bool,
    /// The numbers of those that have not ended, to notice when one does.
    valid_tokens: Vec<u32>,
    /// Muted people who may talk until then. Not stored: after a restart they are muted.
    released: HashMap<Uid, Instant>,
    /// Where the API listens.
    api: Option<String>,
    pub events: broadcast::Sender<ApiEvent>,
}

/// Why a request was refused, for the user. `Done` = the answer was sent already.
#[derive(Debug)]
pub enum Refusal {
    Text(String),
    Done,
}

impl From<&str> for Refusal {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(e: anyhow::Error) -> Self {
        error!("request failed: {e:#}");
        Self::Text("the server could not do that, see its log".into())
    }
}

pub type Answer = Result<(), Refusal>;

pub const NO_RIGHT: &str = "you do not have the right to do that";

fn allow(ok: bool) -> Answer {
    if ok {
        Ok(())
    } else {
        Err(NO_RIGHT.into())
    }
}

/// For actions against others: without any power also those are safe who ask for none.
fn beats(power: i32, needed: i32) -> Answer {
    allow(power > 0 && power >= needed)
}

impl State {
    fn broadcast(&self, msg: ServerMsg) {
        self.tell_api(|| api::event(self, &msg));
        for client in self.clients.values() {
            client.send(msg.clone());
        }
    }

    /// Nothing is put together when nobody listens.
    fn tell_api(&self, event: impl FnOnce() -> Option<ApiEvent>) {
        if self.events.receiver_count() > 0 {
            if let Some(event) = event() {
                let _ = self.events.send(event);
            }
        }
    }

    fn person(&self, id: UserId) -> Option<PersonId> {
        self.store.person(&self.actor(id).ok()?.uid)
    }

    /// Who asks for something: a connected user or a program with a token. Never use it for
    /// the target of a request, as there is no connection behind a token.
    fn actor(&self, id: UserId) -> Result<&User, Refusal> {
        let token = || {
            let found = self.store.tokens.iter().find(|t| t.user.id == id);
            found.filter(|t| !t.is_over())
        };
        match self.clients.get(&id) {
            Some(client) => Ok(&client.user),
            None => token().map(|t| &t.user).ok_or(Refusal::Done),
        }
    }

    /// Whether nobody may hear this person right now.
    fn is_silenced(&self, uid: &Uid) -> bool {
        let muted = self.store.mutes.get(uid).is_some_and(|m| !m.is_over());
        muted && self.released_for(uid).is_none()
    }

    /// How long a muted person may still talk.
    pub fn released_for(&self, uid: &Uid) -> Option<Duration> {
        let until = self.released.get(uid)?;
        let left = until.checked_duration_since(Instant::now());
        left.filter(|d| !d.is_zero())
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn users(&self) -> impl Iterator<Item = &User> {
        self.clients.values().map(|c| &c.user)
    }

    pub fn away(&self, id: UserId) -> Option<&String> {
        self.clients.get(&id)?.away.as_ref()
    }

    pub fn connected_seconds(&self, id: UserId) -> u64 {
        let client = self.clients.get(&id);
        client.map_or(0, |c| c.since.elapsed().as_secs())
    }

    /// Whether `id` may read what is written in this channel over the API.
    pub fn may_read(&self, id: UserId, channel: ChannelId) -> bool {
        self.right(id, Some(channel), "b_api_channel_textmessage_read") != 0
    }

    fn may_mute(&self, id: UserId, uid: &Uid) -> Answer {
        let person = self.store.person(uid);
        let needed = "i_client_needed_mute_power";
        let needed = self.store.rules.of(person, None, needed);
        beats(self.right(id, None, "i_client_mute_power"), needed)
    }

    /// By identity, so that connecting again does not help and it can be done in advance.
    /// `seconds` 0 = until it is lifted.
    pub fn mute(&mut self, id: UserId, uid: &Uid, reason: &str, seconds: u32) -> Answer {
        self.may_mute(id, uid)?;
        // First of all, so that whoever was muted before is silent even if storing fails.
        self.released.remove(uid);
        let old = self.store.mutes.get(uid);
        if old.is_none() && self.store.mutes.len() >= MAX_MUTES {
            return Err("there are too many muted users".into());
        }
        let online = self.users().find(|u| u.uid == *uid).map(|u| &u.nick);
        let known = self.store.person(uid).map(|p| &self.store.people[&p].nick);
        let nick = online.or(known).or(old.map(|m| &m.nick));
        let mute = Mute {
            nick: nick.cloned().unwrap_or_default(),
            by: self.actor(id)?.nick.clone(),
            reason: clean_line(reason, MAX_REASON_CHARS),
            until: match seconds {
                0 => 0,
                s => now() + u64::from(s),
            },
        };
        if old != Some(&mute) {
            self.store
                .change(|tx| store::set_mute(tx, uid, Some(&mute)))?;
            info!(by = %mute.by, nick = %mute.nick, %uid, "muted for everybody");
        }
        Ok(())
    }

    pub fn unmute(&mut self, id: UserId, uid: &Uid) -> Answer {
        self.may_mute(id, uid)?;
        self.store.change(|tx| store::set_mute(tx, uid, None))?;
        self.released.remove(uid);
        info!(by = %self.actor(id)?.nick, %uid, "no longer muted");
        Ok(())
    }

    /// Lets a muted person talk for a while, `None` = end it now. The mute comes back by
    /// itself, whatever happens to the program that asked for it.
    pub fn release(&mut self, id: UserId, uid: &Uid, time: Option<Duration>) -> Answer {
        self.may_mute(id, uid)?;
        if !self.store.mutes.contains_key(uid) {
            return Err("this user is not muted".into());
        }
        match time {
            Some(time) => self.released.insert(uid.clone(), Instant::now() + time),
            None => self.released.remove(uid),
        };
        info!(by = %self.actor(id)?.nick, %uid, ?time, "released");
        Ok(())
    }

    fn may_lock(&self, id: UserId, uid: &Uid) -> Answer {
        let person = self.store.person(uid);
        let needed = self
            .store
            .rules
            .of(person, None, "i_client_needed_move_power");
        beats(self.right(id, None, "i_client_move_power"), needed)
    }

    /// The channel this person cannot leave.
    fn locked_in(&self, uid: &Uid) -> Option<ChannelId> {
        let lock = self.store.locks.get(uid);
        lock.filter(|l| !l.is_over()).map(|l| l.channel)
    }

    /// Nobody gets a locked person out by another way than lifting the lock.
    fn may_leave(&self, user: UserId, to: ChannelId) -> Answer {
        match self.locked_in(&self.user(user)?.uid) {
            Some(channel) if channel != to => Err(LOCKED.into()),
            _ => Ok(()),
        }
    }

    /// Brings somebody into a channel and keeps them there. By identity, so that connecting
    /// again leads back into it and it can be done in advance. Needs what moving them needs.
    /// `seconds` 0 = until it is lifted.
    pub fn lock(&mut self, id: UserId, uid: &Uid, channel: ChannelId, seconds: u32) -> Answer {
        self.may_lock(id, uid)?;
        let target = self.channel(channel)?.clone();
        let outside = self.users().filter(|u| u.uid == *uid);
        let outside = outside.filter(|u| u.channel != channel);
        let outside: Vec<UserId> = outside.map(|u| u.id).collect();
        let online = self.users().find(|u| u.uid == *uid).map(|u| &u.nick);
        if online.is_none() || !outside.is_empty() {
            self.may_enter(id, &target)?;
        }
        let old = self.store.locks.get(uid);
        if old.is_none() && self.store.locks.len() >= MAX_LOCKS {
            return Err("there are too many locked users".into());
        }
        let known = self.store.person(uid).map(|p| &self.store.people[&p].nick);
        let nick = online.or(known).or(old.map(|l| &l.nick));
        let lock = Lock {
            channel,
            nick: nick.cloned().unwrap_or_default(),
            by: self.actor(id)?.nick.clone(),
            until: match seconds {
                0 => 0,
                s => now() + u64::from(s),
            },
        };
        if old != Some(&lock) {
            self.store
                .change(|tx| store::set_lock(tx, uid, Some(&lock)))?;
            info!(by = %lock.by, nick = %lock.nick, %uid, channel = %target.name, "locked");
        }
        for user in outside {
            self.relocate(user, channel, Some(lock.by.clone()), None);
        }
        Ok(())
    }

    pub fn unlock(&mut self, id: UserId, uid: &Uid) -> Answer {
        self.may_lock(id, uid)?;
        self.store.change(|tx| store::set_lock(tx, uid, None))?;
        info!(by = %self.actor(id)?.nick, %uid, "no longer locked");
        Ok(())
    }

    fn server_lock(&self, user: &User) -> ServerMsg {
        let by = self.locks.get(&user.uid).map(|l| l.by.clone());
        ServerMsg::ServerLock { id: user.id, by }
    }

    /// Ends what was only for a while. Voice does not wait for this.
    fn tick(&mut self) {
        let now = Instant::now();
        let before = self.released.len();
        self.released.retain(|_, until| *until > now);
        let mut changed = self.released.len() != before;
        let mutes = self.store.mutes.iter().filter(|(_, m)| m.is_over());
        let mutes: Vec<Uid> = mutes.map(|(uid, _)| uid.clone()).collect();
        let locks = self.store.locks.iter().filter(|(_, l)| l.is_over());
        let locks: Vec<Uid> = locks.map(|(uid, _)| uid.clone()).collect();
        if !mutes.is_empty() || !locks.is_empty() {
            let result = self.store.change(|tx| {
                mutes
                    .iter()
                    .try_for_each(|uid| store::set_mute(tx, uid, None))?;
                locks
                    .iter()
                    .try_for_each(|uid| store::set_lock(tx, uid, None))
            });
            match result {
                Ok(()) => changed = true,
                Err(e) => error!("cannot end a mute or a lock: {e:#}"),
            }
        }
        let valid = self.find_valid_tokens();
        if self.valid_tokens != valid {
            let before = std::mem::replace(&mut self.valid_tokens, valid);
            let ended = |t: &&store::TokenRow| before.contains(&t.id) && t.is_over();
            for token in self.store.tokens.iter().filter(ended) {
                info!(name = %token.user.nick, "API token ended");
            }
            changed = true;
        }
        if changed {
            self.sync();
        }
    }

    fn find_valid_tokens(&self) -> Vec<u32> {
        let valid = self.store.tokens.iter().filter(|t| !t.is_over());
        valid.map(|t| t.id).collect()
    }

    fn send_api_tokens(&self, to: UserId) {
        let ends = self.store.tokens.iter().filter(|t| t.until != 0);
        let ends = ends.map(|t| (t.id, t.until)).collect();
        self.clients[&to].send(ServerMsg::ApiTokenEnds(ends));
        self.clients[&to].send(self.api_tokens());
    }

    fn api_tokens(&self) -> ServerMsg {
        let tokens = self.store.tokens.iter().map(|t| {
            let groups = self.store.rules.server_groups.get(&t.person);
            ApiToken {
                id: t.id,
                name: t.user.nick.clone(),
                group: groups.and_then(|g| g.first().copied()),
                by: t.by.clone(),
                created: t.created,
            }
        });
        ServerMsg::ApiTokens {
            address: self.api.clone(),
            tokens: tokens.collect(),
        }
    }

    /// `until` 0 = until it is revoked.
    fn create_api_token(&mut self, id: UserId, name: &str, group: GroupId, until: u64) -> Answer {
        self.has(id, None, "b_api_token_manage")?;
        let name = clean_nick(name).ok_or("the token needs a name")?;
        if self.store.tokens.len() >= MAX_TOKENS {
            return Err("there are too many tokens".into());
        }
        if until != 0 && until <= store::now() {
            return Err("the token would have ended already".into());
        }
        let found = self.group(group)?;
        if found.kind != GroupKind::Server {
            return Err("tokens are for server groups only".into());
        }
        // Everybody has the rights of the default group anyway.
        let group = (!found.default).then_some(group);
        if let Some(group) = group {
            // A token must not give more than its maker could give by hand.
            let needed = On::Group(group);
            let needed = self
                .store
                .rules
                .needed(needed, "i_group_needed_member_add_power");
            beats(self.right(id, None, "i_group_member_add_power"), needed)?;
        }
        let by = self.user(id)?.nick.clone();
        let token = self
            .store
            .change(|tx| store::new_token(tx, &name, group, &by, until))?;
        info!(%by, %name, "API token made");
        self.clients[&id].send(ServerMsg::NewApiToken { name, token });
        self.send_api_tokens(id);
        Ok(())
    }

    fn delete_api_token(&mut self, id: UserId, token: u32) -> Answer {
        self.has(id, None, "b_api_token_manage")?;
        let found = self.store.tokens.iter().find(|t| t.id == token).cloned();
        if let Some(found) = found {
            self.store.change(|tx| store::delete_token(tx, &found))?;
            let by = &self.user(id)?.nick;
            info!(%by, name = %found.user.nick, "API token revoked");
        }
        self.send_api_tokens(id);
        Ok(())
    }

    /// Where the API listens from now on, `None` = it is off.
    pub fn set_api(&mut self, address: Option<String>) {
        self.api = address;
        self.sync();
    }

    /// Whether a program could read channels, for the users to know.
    fn does_api_read_chat(&self) -> bool {
        let name = "b_api_channel_textmessage_read";
        let rules = &self.store.rules;
        let reads = |person| {
            let mut channels = self.store.channels.iter();
            channels.any(|c| rules.of(Some(person), Some(c.id), name) != 0)
        };
        let mut tokens = self.store.tokens.iter().filter(|t| !t.is_over());
        self.api.is_some() && tokens.any(|t| reads(t.person))
    }

    fn server_mute(&self, user: &User) -> ServerMsg {
        let by = self.mutes.get(&user.uid).map(|m| m.by.clone());
        ServerMsg::ServerMute { id: user.id, by }
    }

    /// Only for the muted user, as it can be about them alone. Goes before [`Self::server_mute`].
    fn mute_reason(&self, user: &User) -> Option<ServerMsg> {
        let mute = self.mutes.get(&user.uid)?;
        Some(ServerMsg::MuteReason(mute.reason.clone()))
    }

    /// The value of a right for a connected user, in a channel or on the whole server.
    fn right(&self, id: UserId, channel: Option<ChannelId>, name: &str) -> i32 {
        self.store.rules.of(self.person(id), channel, name)
    }

    fn has(&self, id: UserId, channel: Option<ChannelId>, name: &str) -> Answer {
        allow(self.right(id, channel, name) != 0)
    }

    /// Somebody who is connected.
    pub fn user(&self, id: UserId) -> Result<&User, Refusal> {
        let client = self.clients.get(&id);
        client
            .map(|c| &c.user)
            .ok_or_else(|| "this user has left".into())
    }

    pub fn channel(&self, id: ChannelId) -> Result<&Channel, Refusal> {
        self.store
            .channel(id)
            .ok_or_else(|| "this channel is gone".into())
    }

    fn group(&self, id: GroupId) -> Result<&Group, Refusal> {
        self.store
            .group(id)
            .ok_or_else(|| "this group is gone".into())
    }

    fn users_in(&self, channel: ChannelId) -> usize {
        let users = self.clients.values();
        users.filter(|c| c.user.channel == channel).count()
    }

    /// Whether `id` beats `target` with a pair of rights such as kick and needed kick.
    fn beats_user(&self, id: UserId, target: UserId, power: &str, needed: &str) -> Answer {
        let channel = Some(self.user(target)?.channel);
        beats(
            self.right(id, channel, power),
            self.right(target, channel, needed),
        )
    }

    /// For messages and pokes. As in TeamSpeak 3, equal is enough, so without any numbers
    /// everybody can reach everybody, and -1 is for those who cannot reach anybody.
    fn may_reach(&self, id: UserId, target: UserId, power: &str, needed: &str) -> Answer {
        if id == target {
            return Err("that is you".into());
        }
        let channel = Some(self.user(target)?.channel);
        if !self.clients[&target].can_chat() {
            return Err("this user has an old version that cannot show messages".into());
        }
        let power = self.right(id, channel, power);
        allow(power >= 0 && power >= self.right(target, channel, needed))
    }

    fn say(&mut self, id: UserId, to: ChatTo, text: &str) -> Answer {
        let text = clean_chat(text, MAX_CHAT_CHARS);
        if text.is_empty() {
            return Ok(());
        }
        let channel = self.user(id)?.channel;
        match to {
            ChatTo::Server => self.has(id, None, "b_client_server_textmessage_send")?,
            ChatTo::Channel => self.has(id, Some(channel), "b_client_channel_textmessage_send")?,
            ChatTo::User(user) => self.may_reach(
                id,
                user,
                "i_client_private_textmessage_power",
                "i_client_needed_private_textmessage_power",
            )?,
        }
        let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
        if !client.chat_limit.allow() {
            return Err(TOO_FAST.into());
        }
        if to == ChatTo::Channel {
            self.tell_api(|| Some(api::message(self.user(id).ok()?, channel, &text)));
        }
        let msg = ServerMsg::Said { from: id, to, text };
        for client in self.clients.values().filter(|c| match to {
            ChatTo::Server => true,
            ChatTo::Channel => c.user.channel == channel,
            ChatTo::User(user) => [id, user].contains(&c.user.id),
        }) {
            client.send(msg.clone());
        }
        Ok(())
    }

    fn stats(&self, id: UserId, target: UserId) -> Answer {
        let at = Some(self.user(target)?.channel);
        let may = |name| id == target || self.right(id, at, name) != 0;
        if !may("b_client_info_view") {
            // Clients ask again and again, so do not fill their log.
            return Err(Refusal::Done);
        }
        let client = &self.clients[&target];
        let conn = client.conn.stats();
        let voice = &client.voice;
        let stats = Stats {
            connected_seconds: client.since.elapsed().as_secs(),
            idle_seconds: client.active.elapsed().as_secs(),
            ping_ms: conn.path.rtt.as_millis() as u32,
            from_user: Traffic {
                packets: conn.udp_rx.datagrams,
                bytes: conn.udp_rx.bytes,
                loss: match voice.received + voice.lost {
                    // Old clients would show the number.
                    0 if self.clients[&id].protocol >= 8 => NOT_MEASURED,
                    all => loss(voice.lost, all),
                },
            },
            to_user: Traffic {
                packets: conn.udp_tx.datagrams,
                bytes: conn.udp_tx.bytes,
                loss: loss(conn.path.lost_packets, conn.path.sent_packets),
            },
            address: may("b_client_remoteaddress_view").then(|| client.ip.to_string()),
        };
        let lost = ServerMsg::LostPackets {
            id: target,
            from_user: Lost {
                lost: voice.lost,
                all: voice.received + voice.lost,
            },
            to_user: Lost {
                lost: conn.path.lost_packets,
                all: conn.path.sent_packets,
            },
        };
        self.clients[&id].send(lost);
        self.clients[&id].send(ServerMsg::Stats(target, stats));
        Err(Refusal::Done)
    }

    fn set_avatar(&mut self, uid: &Uid, data: Option<&[u8]>) -> Answer {
        if !self.store.set_avatar(uid, data)? {
            return Err("the server has no room for more pictures".into());
        }
        let hash = self.store.avatars.get(uid);
        // The same person can be connected several times.
        for client in self.clients.values().filter(|c| c.user.uid == *uid) {
            self.broadcast(ServerMsg::HasAvatar {
                id: client.user.id,
                hash: hash.cloned(),
            });
        }
        Ok(())
    }

    fn has_banner(&self) -> ServerMsg {
        let (hash, link) = self.banner.clone().unzip();
        let link = link.unwrap_or_default();
        ServerMsg::HasBanner { hash, link }
    }

    /// Tells everybody what is different since the last time. Called after every change.
    pub fn sync(&mut self) {
        self.drop_empty_channels();
        if self.channels != self.store.channels {
            self.channels = self.store.channels.clone();
            // Users first, so nobody is ever shown in a channel that is gone.
            let lost: Vec<UserId> = self
                .clients
                .values()
                .filter(|c| self.store.channel(c.user.channel).is_none())
                .map(|c| c.user.id)
                .collect();
            for id in lost {
                self.relocate(id, self.store.default_channel, None, None);
            }
            self.broadcast(ServerMsg::Channels(self.channels.clone()));
        }
        if self.groups != self.store.groups {
            self.groups = self.store.groups.clone();
            self.broadcast(ServerMsg::Groups(self.groups.clone()));
        }
        let looks = self.store.looks();
        if self.looks != looks {
            self.looks = looks;
            self.broadcast(ServerMsg::GroupLooks(self.looks.clone()));
        }
        let icons: Vec<u32> = self.store.icons.iter().copied().collect();
        if self.icons != icons {
            self.icons = icons;
            self.broadcast(ServerMsg::Icons(self.icons.clone()));
        }
        if self.banner != self.store.banner {
            self.banner = self.store.banner.clone();
            self.broadcast(self.has_banner());
        }
        let reads = self.does_api_read_chat();
        if self.api_reads_chat != reads {
            self.api_reads_chat = reads;
            self.broadcast(ServerMsg::ApiReadsChat(reads));
        }
        if self.mutes != self.store.mutes {
            let old = std::mem::replace(&mut self.mutes, self.store.mutes.clone());
            for user in self.users() {
                if old.get(&user.uid) != self.mutes.get(&user.uid) {
                    if let Some(reason) = self.mute_reason(user) {
                        self.clients[&user.id].send(reason);
                    }
                    self.broadcast(self.server_mute(user));
                }
            }
            self.tell_api(|| Some(api::mutes_changed(self)));
        }
        if self.locks != self.store.locks {
            let old = std::mem::replace(&mut self.locks, self.store.locks.clone());
            for user in self.users() {
                if old.get(&user.uid) != self.locks.get(&user.uid) {
                    self.broadcast(self.server_lock(user));
                }
            }
            self.tell_api(|| Some(api::locks_changed(self)));
        }
        let ids: Vec<UserId> = self.clients.keys().copied().collect();
        for id in ids {
            let fresh = self.describe(&self.clients[&id].user);
            let rights = self.rights_of(id);
            let client = self.clients.get_mut(&id).expect("from the list");
            if client.rights != rights {
                client.rights = rights.clone();
                client.send(ServerMsg::MyRights(rights));
            }
            if client.user != fresh {
                client.user = fresh.clone();
                self.broadcast(ServerMsg::UserChanged(fresh));
            }
        }
    }

    /// The user with what follows from the groups and the channel.
    fn describe(&self, user: &User) -> User {
        let rules = &self.store.rules;
        let person = self.store.person(&user.uid);
        let power = rules.of(person, Some(user.channel), "i_client_talk_power");
        let needed = rules.needed(On::Channel(user.channel), "i_client_needed_talk_power");
        User {
            can_talk: power >= needed && !self.is_silenced(&user.uid),
            groups: person
                .and_then(|p| rules.server_groups.get(&p).cloned())
                .unwrap_or_default(),
            channel_group: rules
                .own_channel_group(person, user.channel)
                .filter(|g| *g != rules.default_channel_group),
            ..user.clone()
        }
    }

    fn rights_of(&self, id: UserId) -> Vec<(String, i32)> {
        let channel = self.clients.get(&id).map(|c| c.user.channel);
        rights::KNOWN
            .iter()
            .map(|(name, _)| (name.to_string(), self.right(id, channel, name)))
            .filter(|(_, value)| *value != 0)
            .collect()
    }

    fn drop_empty_channels(&mut self) {
        loop {
            let empty = self.store.channels.iter().find(|c| {
                let is_leaf = self.store.channels.iter().all(|other| other.parent != c.id);
                c.temporary && is_leaf && self.users_in(c.id) == 0
            });
            let Some(id) = empty.map(|c| c.id) else {
                return;
            };
            if let Err(e) = self.store.change(|tx| store::delete_channel(tx, id)) {
                error!("cannot remove an empty channel: {e:#}");
                return;
            }
        }
    }

    fn relocate(
        &mut self,
        id: UserId,
        channel: ChannelId,
        by: Option<String>,
        kicked: Option<String>,
    ) {
        if let Some(client) = self.clients.get_mut(&id) {
            client.user.channel = channel;
            self.broadcast(ServerMsg::UserMoved {
                id,
                channel,
                by,
                kicked,
            });
        }
    }

    /// The rules for being in a channel that hold for joining and for being moved.
    fn may_enter(&self, id: UserId, channel: &Channel) -> Answer {
        let at = Some(channel.id);
        self.has(
            id,
            at,
            if channel.temporary {
                "b_channel_join_temporary"
            } else {
                "b_channel_join_permanent"
            },
        )?;
        let needed = On::Channel(channel.id);
        let needed = self
            .store
            .rules
            .needed(needed, "i_channel_needed_join_power");
        allow(self.right(id, at, "i_channel_join_power") >= needed)?;
        let full =
            channel.max_users != 0 && self.users_in(channel.id) >= channel.max_users as usize;
        if full && self.right(id, at, "b_channel_join_ignore_maxclients") == 0 {
            return Err("this channel is full".into());
        }
        Ok(())
    }

    fn remove(&mut self, id: UserId, why: LeftWhy) {
        let Some(client) = self.clients.remove(&id) else {
            return;
        };
        info!(id, nick = %client.user.nick, ?why, "left");
        let text = match &why {
            LeftWhy::Left => String::new(),
            LeftWhy::Kicked { by, reason } => format!("{by} kicked you{}", because(reason)),
            LeftWhy::Banned { by, reason } => format!("{by} banned you{}", because(reason)),
        };
        let code = VarInt::from_u32(if why == LeftWhy::Left {
            0
        } else {
            CLOSE_REMOVED
        });
        client.conn.close(code, text.as_bytes());
        self.tell_api(|| Some(api::left(self, &client.user, &why)));
        self.broadcast(ServerMsg::UserLeft { id, why });
        self.sync();
    }

    fn on(&self, target: &RightsOf) -> Result<On, Refusal> {
        let person = |uid: &Uid| {
            let found = self.store.person(uid);
            found.ok_or_else(|| Refusal::from("this user has no rights of their own"))
        };
        Ok(match target {
            RightsOf::Group(g) => On::Group(self.group(*g)?.id),
            RightsOf::Channel(c) => On::Channel(self.channel(*c)?.id),
            RightsOf::Person(uid) => On::Person(person(uid)?),
            RightsOf::PersonInChannel(uid, c) => {
                On::PersonInChannel(person(uid)?, self.channel(*c)?.id)
            }
        })
    }

    fn may_see_rights(&self, id: UserId, target: &RightsOf) -> Answer {
        let name = match target {
            RightsOf::Group(g) => match self.group(*g)?.kind {
                GroupKind::Server => "b_virtualserver_servergroup_permission_list",
                GroupKind::Channel => "b_virtualserver_channelgroup_permission_list",
            },
            RightsOf::Channel(_) => "b_virtualserver_channel_permission_list",
            _ => "b_virtualserver_client_permission_list",
        };
        self.has(id, None, name)
    }

    fn send_rights(&self, id: UserId, target: RightsOf) -> Answer {
        self.may_see_rights(id, &target)?;
        // Nothing is stored yet about somebody without rights.
        let values = self.on(&target).ok();
        let values = values.and_then(|on| self.store.rules.values.get(&on));
        let mut list: Vec<(String, Value)> = values
            .into_iter()
            .flatten()
            .map(|(n, v)| (n.clone(), *v))
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0));
        self.clients[&id].send(ServerMsg::Rights(target, list));
        Ok(())
    }

    /// The same conditions as in TeamSpeak 3 for giving `name` the value `new`.
    fn may_set_right(
        &self,
        id: UserId,
        target: &RightsOf,
        name: &str,
        new: Option<Value>,
    ) -> Answer {
        let rules = &self.store.rules;
        let channel = match target {
            RightsOf::Channel(c) | RightsOf::PersonInChannel(_, c) => Some(*c),
            _ => None,
        };
        let mine = |name: &str| self.right(id, channel, name);
        match target {
            RightsOf::Group(g) => beats(
                mine("i_group_modify_power"),
                rules.needed(On::Group(*g), "i_group_needed_modify_power"),
            )?,
            RightsOf::Channel(c) => beats(
                mine("i_channel_permission_modify_power"),
                rules.needed(On::Channel(*c), "i_channel_needed_permission_modify_power"),
            )?,
            RightsOf::Person(uid) | RightsOf::PersonInChannel(uid, _) => {
                let needed = "i_client_needed_permission_modify_power";
                let needed = rules.of(self.store.person(uid), channel, needed);
                beats(mine("i_client_permission_modify_power"), needed)?
            }
        }
        let grant = mine(&rights::grant_of(name));
        let power = mine("i_permission_modify_power");
        if grant == 0 || power < grant {
            return Err("you cannot hand out this right".into());
        }
        let limit = match name {
            "i_group_modify_power" => Some(mine("i_group_modify_power")),
            "i_permission_modify_power" => Some(power),
            _ if rights::is_grant(name) => Some(grant),
            _ => None,
        };
        match (limit, new) {
            (Some(limit), Some(new)) if new.value > limit => {
                Err("you cannot hand out more than you have".into())
            }
            _ => Ok(()),
        }
    }

    /// Whether somebody may put `target` into this group or take them out.
    /// `target` is `None` for a member taken over from TeamSpeak 3 who has no identity yet.
    fn may_set_member(
        &self,
        id: UserId,
        target: Option<&Uid>,
        person: Option<PersonId>,
        group: GroupId,
        channel: Option<ChannelId>,
        member: bool,
    ) -> Answer {
        let (power, needed) = if member {
            (
                "i_group_member_add_power",
                "i_group_needed_member_add_power",
            )
        } else {
            (
                "i_group_member_remove_power",
                "i_group_needed_member_remove_power",
            )
        };
        let rules = &self.store.rules;
        beats(
            self.right(id, channel, power),
            rules.needed(On::Group(group), needed),
        )?;
        if target == Some(&self.user(id)?.uid) {
            return Ok(());
        }
        let needed = "i_client_needed_permission_modify_power";
        let needed = rules.of(person, channel, needed);
        let power = self.right(id, channel, "i_client_permission_modify_power");
        // Channel admins have no power over people, but most people ask for none.
        allow(power >= needed)
    }

    fn check_spec(&self, spec: &mut ChannelSpec) -> Answer {
        spec.name = clean_line(&spec.name, MAX_CHANNEL_NAME_CHARS);
        spec.topic = clean_line(&spec.topic, MAX_TOPIC_CHARS);
        spec.description = spec
            .description
            .chars()
            .take(MAX_DESCRIPTION_CHARS)
            .collect();
        if spec.name.is_empty() {
            return Err("the channel needs a name".into());
        }
        if spec.parent != 0 {
            self.channel(spec.parent)?;
        }
        Ok(())
    }

    pub fn create_channel(
        &mut self,
        id: UserId,
        mut spec: ChannelSpec,
    ) -> Result<ChannelId, Refusal> {
        self.check_spec(&mut spec)?;
        if self.store.channels.len() >= MAX_CHANNELS {
            return Err("there are too many channels".into());
        }
        if spec.temporary && self.locked_in(&self.actor(id)?.uid).is_some() {
            // Whoever creates one gets into it.
            return Err(LOCKED_YOURSELF.into());
        }
        let at = (spec.parent != 0).then_some(spec.parent);
        let password = spec.password.as_deref().unwrap_or_default().to_string();
        let kind = if spec.temporary {
            "b_channel_create_temporary"
        } else {
            "b_channel_create_permanent"
        };
        for (wanted, name) in [
            (true, kind),
            (at.is_some(), "b_channel_create_child"),
            (!password.is_empty(), "b_channel_create_with_password"),
            (!spec.topic.is_empty(), "b_channel_create_with_topic"),
            (
                !spec.description.is_empty(),
                "b_channel_create_with_description",
            ),
            (spec.max_users != 0, "b_channel_create_with_maxclients"),
            (
                spec.needed_talk_power != 0,
                "b_channel_create_with_needed_talk_power",
            ),
            (spec.default, "b_channel_modify_make_default"),
        ] {
            if wanted {
                self.has(id, at, name)?;
            }
        }
        if spec.default && (spec.temporary || !password.is_empty()) {
            return Err(DEFAULT_IS_OPEN.into());
        }
        let parent_is_temporary = at.is_some() && self.channel(spec.parent)?.temporary;
        if parent_is_temporary && !spec.temporary {
            return Err("a permanent channel cannot be inside a temporary one".into());
        }
        let user = self.actor(id)?.clone();
        let admins = self.store.channel_admin_group;
        let channel = self.store.change(|tx| {
            let channel = store::new_channel(
                tx,
                &NewChannel {
                    parent: spec.parent,
                    sort: 0,
                    name: &spec.name,
                    topic: &spec.topic,
                    description: &spec.description,
                    max_users: spec.max_users,
                    echo: false,
                    temporary: spec.temporary,
                },
            )?;
            store::sort_channel(tx, channel, spec.after)?;
            store::set_password(tx, channel, &password)?;
            set_talk_power(tx, channel, spec.needed_talk_power)?;
            if spec.default {
                store::set_setting(tx, "default_channel", channel)?;
            }
            let person = store::person_for(tx, &user.uid, &user.nick)?;
            store::set_member(tx, person, admins, channel, true)?;
            Ok(channel)
        })?;
        info!(by = %user.nick, name = %spec.name, "channel created");
        if spec.temporary {
            // It would vanish at once. The others learn about the channel first.
            self.channels = self.store.channels.clone();
            self.broadcast(ServerMsg::Channels(self.channels.clone()));
            self.relocate(id, channel, None, None);
        }
        Ok(channel)
    }

    /// The channel above this one on the same level, 0 = it is the first.
    pub fn above(&self, channel: &Channel) -> ChannelId {
        let siblings = self.store.channels.iter();
        let siblings = siblings.filter(|c| c.parent == channel.parent);
        let above = siblings.map(|c| c.id).take_while(|c| *c != channel.id);
        above.last().unwrap_or(0)
    }

    fn edit_channel(&mut self, id: UserId, channel: ChannelId, mut spec: ChannelSpec) -> Answer {
        self.check_spec(&mut spec)?;
        let old = self.channel(channel)?.clone();
        let at = Some(channel);
        let needed = On::Channel(channel);
        let needed = self
            .store
            .rules
            .needed(needed, "i_channel_needed_modify_power");
        allow(self.right(id, at, "i_channel_modify_power") >= needed)?;
        let is_moved = spec.parent != old.parent;
        let is_sorted = is_moved || spec.after != self.above(&old);
        let password = spec.password.clone();
        for (wanted, name) in [
            (spec.name != old.name, "b_channel_modify_name"),
            (spec.topic != old.topic, "b_channel_modify_topic"),
            (
                spec.description != old.description,
                "b_channel_modify_description",
            ),
            (password.is_some(), "b_channel_modify_password"),
            (
                spec.max_users != old.max_users,
                "b_channel_modify_maxclients",
            ),
            (
                spec.needed_talk_power != old.needed_talk_power,
                "b_channel_modify_needed_talk_power",
            ),
            (is_moved, "b_channel_modify_parent"),
            (is_sorted, "b_channel_modify_sortorder"),
            (
                spec.temporary && !old.temporary,
                "b_channel_modify_make_temporary",
            ),
            (
                !spec.temporary && old.temporary,
                "b_channel_modify_make_permanent",
            ),
            (
                spec.default && !old.default,
                "b_channel_modify_make_default",
            ),
        ] {
            if wanted {
                self.has(id, at, name)?;
            }
        }
        let locked = match &password {
            Some(p) => !p.is_empty(),
            None => old.has_password,
        };
        if (spec.default || old.default) && (locked || spec.temporary) {
            return Err(DEFAULT_IS_OPEN.into());
        }
        let mut up = spec.parent;
        while up != 0 {
            let parent = self.channel(up)?;
            if up == channel {
                return Err("a channel cannot be inside itself".into());
            }
            if parent.temporary && !spec.temporary {
                return Err("a permanent channel cannot be inside a temporary one".into());
            }
            up = parent.parent;
        }
        let permanent_child = |c: &Channel| c.parent == channel && !c.temporary;
        if spec.temporary && self.store.channels.iter().any(permanent_child) {
            return Err("there are permanent channels inside of it".into());
        }
        self.store.change(|tx| {
            tx.execute(
                "UPDATE channels SET parent = ?2, name = ?3, topic = ?4, description = ?5,
                 max_users = ?6, temporary = ?7 WHERE id = ?1",
                rusqlite::params![
                    channel,
                    spec.parent,
                    spec.name,
                    spec.topic,
                    spec.description,
                    spec.max_users,
                    spec.temporary
                ],
            )?;
            if is_sorted {
                store::sort_channel(tx, channel, spec.after)?;
            }
            if let Some(password) = &password {
                store::set_password(tx, channel, password)?;
            }
            if spec.needed_talk_power != old.needed_talk_power {
                set_talk_power(tx, channel, spec.needed_talk_power)?;
            }
            if spec.default {
                store::set_setting(tx, "default_channel", channel)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    fn delete_channel(&mut self, id: UserId, channel: ChannelId) -> Answer {
        self.channel(channel)?;
        let mut all = vec![channel];
        // Parents come before their children in the list.
        for c in &self.store.channels {
            if all.contains(&c.parent) {
                all.push(c.id);
            }
        }
        for c in &all {
            let c = self.channel(*c)?;
            if c.default {
                return Err("new users start in this channel, choose another one first".into());
            }
            let at = Some(c.id);
            self.has(
                id,
                at,
                if c.temporary {
                    "b_channel_delete_temporary"
                } else {
                    "b_channel_delete_permanent"
                },
            )?;
            let needed = On::Channel(c.id);
            let needed = self
                .store
                .rules
                .needed(needed, "i_channel_needed_delete_power");
            allow(self.right(id, at, "i_channel_delete_power") >= needed)?;
            if self.users_in(c.id) > 0 && self.right(id, at, "b_channel_delete_flag_force") == 0 {
                return Err("there are users in this channel".into());
            }
        }
        self.store.change(|tx| store::delete_channel(tx, channel))?;
        Ok(())
    }

    fn set_member(
        &mut self,
        id: UserId,
        uid: Uid,
        group: GroupId,
        channel: ChannelId,
        member: bool,
    ) -> Answer {
        let found = self.group(group)?;
        let at = match found.kind {
            GroupKind::Server => None,
            GroupKind::Channel => Some(self.channel(channel)?.id),
        };
        let is_default = found.default;
        let person = self.store.person(&uid);
        let online = self.clients.values().find(|c| c.user.uid == uid);
        let nick = match (online, person) {
            (Some(client), _) => client.user.nick.clone(),
            (None, Some(person)) => self.store.people[&person].nick.clone(),
            (None, None) => return Err("this user has left".into()),
        };
        if let Some(channel) = at {
            // Choosing one channel group ends the one before.
            let old = self.store.rules.channel_group(person, channel);
            if old != group {
                self.may_set_member(id, Some(&uid), person, old, at, false)?;
            }
        } else if is_default {
            return Err("everybody without another group is in this one".into());
        }
        self.may_set_member(id, Some(&uid), person, group, at, member)?;
        self.store.change(|tx| {
            let person = store::person_for(tx, &uid, &nick)?;
            // Being in the default channel group is the same as having none.
            store::set_member(tx, person, group, at.unwrap_or(0), member && !is_default)
        })?;
        Ok(())
    }

    /// A server group of somebody in *Server > Members*, also while they are away.
    fn set_member_group(
        &mut self,
        id: UserId,
        person: PersonId,
        group: GroupId,
        member: bool,
    ) -> Answer {
        let found = self.group(group)?;
        if found.kind != GroupKind::Server {
            return Err("only server groups can be changed here".into());
        }
        let uid = match self.store.people.get(&person) {
            Some(p) => p.uid.clone(),
            None => return Err("this member is gone".into()),
        };
        if let Some(uid) = uid {
            return self.set_member(id, uid, group, 0, member);
        }
        // Taken over from TeamSpeak 3 and not claimed yet: there is no identity to go by.
        if found.default {
            return Err("everybody without another group is in this one".into());
        }
        self.may_set_member(id, None, Some(person), group, None, member)?;
        self.store
            .change(|tx| store::set_member(tx, person, group, 0, member))?;
        Ok(())
    }

    fn create_group(
        &mut self,
        id: UserId,
        kind: GroupKind,
        name: &str,
        like: Option<GroupId>,
    ) -> Answer {
        self.has(
            id,
            None,
            match kind {
                GroupKind::Server => "b_virtualserver_servergroup_create",
                GroupKind::Channel => "b_virtualserver_channelgroup_create",
            },
        )?;
        let name = self.group_name(name, kind, None)?;
        if self.store.groups.len() >= MAX_GROUPS {
            return Err("there are too many groups".into());
        }
        let power = self.right(id, None, "i_group_modify_power");
        let mut values = HashMap::new();
        if let Some(like) = like {
            let on = On::Group(self.group(like)?.id);
            let rules = &self.store.rules;
            // A copy of a group out of reach would be a way around its protection.
            beats(power, rules.needed(on, "i_group_needed_modify_power"))?;
            let add = rules.needed(on, "i_group_needed_member_add_power");
            beats(self.right(id, None, "i_group_member_add_power"), add)?;
            values = rules.values.get(&on).cloned().unwrap_or_default();
        }
        for (needed, own) in [
            ("i_group_needed_modify_power", "i_group_modify_power"),
            (
                "i_group_needed_member_add_power",
                "i_group_member_add_power",
            ),
            (
                "i_group_needed_member_remove_power",
                "i_group_member_remove_power",
            ),
        ] {
            let value = self.right(id, None, own);
            let value = Value {
                value,
                ..Value::default()
            };
            values.entry(needed.to_string()).or_insert(value);
        }
        self.store.change(|tx| {
            let group = store::new_group(tx, kind, &name)?;
            values
                .iter()
                .try_for_each(|(n, v)| store::set_right(tx, On::Group(group), n, Some(*v)))
        })?;
        Ok(())
    }

    fn group_name(
        &self,
        name: &str,
        kind: GroupKind,
        but: Option<GroupId>,
    ) -> Result<String, Refusal> {
        let name = clean_line(name, MAX_CHANNEL_NAME_CHARS);
        let same = |g: &Group| g.name == name && g.kind == kind && Some(g.id) != but;
        if name.is_empty() {
            Err("the group needs a name".into())
        } else if self.store.groups.iter().any(same) {
            Err("there is a group with this name already".into())
        } else {
            Ok(name)
        }
    }

    fn may_change_group(&self, id: UserId, group: GroupId) -> Answer {
        let needed = On::Group(self.group(group)?.id);
        let needed = self
            .store
            .rules
            .needed(needed, "i_group_needed_modify_power");
        beats(self.right(id, None, "i_group_modify_power"), needed)
    }

    fn delete_group(&mut self, id: UserId, group: GroupId) -> Answer {
        let found = self.group(group)?.clone();
        self.has(
            id,
            None,
            match found.kind {
                GroupKind::Server => "b_virtualserver_servergroup_delete",
                GroupKind::Channel => "b_virtualserver_channelgroup_delete",
            },
        )?;
        self.may_change_group(id, group)?;
        if found.default || group == self.store.channel_admin_group {
            return Err("the server needs this group".into());
        }
        self.store.change(|tx| store::delete_group(tx, group))?;
        Ok(())
    }

    fn set_right(
        &mut self,
        id: UserId,
        target: RightsOf,
        name: &str,
        value: Option<Value>,
    ) -> Answer {
        // Imported rights VoxDen does nothing with can be removed, but not added.
        let on = self.on(&target).ok();
        let exists = on.is_some_and(|on| self.store.rules.on(on, name).is_some());
        if !exists && !rights::is_known(name) {
            return Err("there is no such right".into());
        }
        self.may_set_right(id, &target, name, value)?;
        let nick = |uid: &Uid| {
            let found = self.clients.values().find(|c| c.user.uid == *uid);
            found.map(|c| c.user.nick.clone())
        };
        let new_person = match (&target, on) {
            (RightsOf::Person(uid) | RightsOf::PersonInChannel(uid, _), None) => {
                Some((uid.clone(), nick(uid).ok_or("this user has left")?))
            }
            _ => None,
        };
        if on.is_none() && new_person.is_none() {
            return Err("this is gone".into());
        }
        self.store.change(|tx| {
            let on = match (&target, &new_person) {
                (RightsOf::PersonInChannel(_, c), Some((uid, nick))) => {
                    On::PersonInChannel(store::person_for(tx, uid, nick)?, *c)
                }
                (_, Some((uid, nick))) => On::Person(store::person_for(tx, uid, nick)?),
                (_, None) => on.expect("checked above"),
            };
            store::set_right(tx, on, name, value)
        })?;
        if self.may_see_rights(id, &target).is_ok() {
            self.send_rights(id, target)?;
        }
        Ok(())
    }

    fn ban(
        &mut self,
        id: UserId,
        target: UserId,
        seconds: u32,
        address: bool,
        reason: String,
    ) -> Answer {
        let at = Some(self.user(target)?.channel);
        self.has(id, at, "b_client_ban_create")?;
        self.beats_user(
            id,
            target,
            "i_client_ban_power",
            "i_client_needed_ban_power",
        )?;
        self.may_ban_for(id, at, seconds)?;
        let (user, ip) = {
            let client = &self.clients[&target];
            (client.user.clone(), client.ip)
        };
        let ip = address.then(|| ip.to_string());
        self.add_ban(id, &user.uid, ip, &user.nick, reason, seconds)
    }

    /// Bans a member of *Server > Members* by their identity, also while they are away.
    fn ban_member(&mut self, id: UserId, person: PersonId, seconds: u32, reason: String) -> Answer {
        self.has(id, None, "b_client_ban_create")?;
        let Some(found) = self.store.people.get(&person) else {
            return Err("this member is gone".into());
        };
        let Some(uid) = found.uid.clone() else {
            return Err("this member has no identity yet, so there is nothing to ban".into());
        };
        let nick = found.nick.clone();
        if uid == self.user(id)?.uid {
            return Err("that is you".into());
        }
        let needed = self
            .store
            .rules
            .of(Some(person), None, "i_client_needed_ban_power");
        beats(self.right(id, None, "i_client_ban_power"), needed)?;
        let rules = &self.store.rules;
        if rules.of(Some(person), None, "b_client_ignore_bans") != 0 {
            // The ban would be stored and do nothing.
            return Err("this member's groups let them in despite bans".into());
        }
        self.may_ban_for(id, None, seconds)?;
        self.add_ban(id, &uid, None, &nick, reason, seconds)
    }

    fn may_ban_for(&self, id: UserId, at: Option<ChannelId>, seconds: u32) -> Answer {
        let longest = self.right(id, at, "i_client_ban_max_bantime");
        if longest != -1 && (seconds == 0 || i64::from(seconds) > i64::from(longest)) {
            return Err(Refusal::Text(format!(
                "you can ban for {longest} seconds at most"
            )));
        }
        Ok(())
    }

    /// Stores the ban and sends away everybody with that identity.
    fn add_ban(
        &mut self,
        id: UserId,
        uid: &Uid,
        ip: Option<String>,
        nick: &str,
        reason: String,
        seconds: u32,
    ) -> Answer {
        let by = self.user(id)?.nick.clone();
        let until = match seconds {
            0 => 0,
            s => now() + u64::from(s),
        };
        self.store.change(|tx| {
            tx.execute(
                "INSERT INTO bans (uid, ip, nick, reason, by, until)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![uid, ip, nick, reason, by, until as i64],
            )?;
            Ok(())
        })?;
        // All connections of the same person. Others at the same address may be innocent.
        let gone = self.clients.values().filter(|c| c.user.uid == *uid);
        let gone: Vec<UserId> = gone.map(|c| c.user.id).collect();
        for target in gone {
            let (by, reason) = (by.clone(), reason.clone());
            self.remove(target, LeftWhy::Banned { by, reason });
        }
        Ok(())
    }

    fn notice(&self, id: UserId, good: bool, text: String) {
        if let Some(client) = self.clients.get(&id) {
            client.send(ServerMsg::Notice { good, text });
        }
    }

    /// The API passes on only what does not answer to a connection.
    pub fn act(&mut self, id: UserId, msg: ClientMsg, password_ok: bool) -> Answer {
        // Removed while this was on its way?
        self.actor(id)?;
        match msg {
            ClientMsg::Hello { .. } => {}
            ClientMsg::Join { channel, .. } => {
                if self.user(id)?.channel == channel {
                    return Ok(());
                }
                let target = self.channel(channel)?.clone();
                self.may_leave(id, channel)
                    .map_err(|_| Refusal::from(LOCKED_YOURSELF))?;
                self.may_enter(id, &target)?;
                let ignores = self.right(id, Some(channel), "b_channel_join_ignore_password") != 0;
                if target.has_password && !password_ok && !ignores {
                    return Err("wrong channel password".into());
                }
                self.relocate(id, channel, None, None);
            }
            ClientMsg::SetStatus { muted, deafened } => {
                let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                if (client.user.muted, client.user.deafened) == (muted, deafened) {
                    return Ok(());
                }
                client.user.muted = muted;
                client.user.deafened = deafened;
                self.broadcast(ServerMsg::UserStatus {
                    id,
                    muted,
                    deafened,
                });
                // Nobody's rights depend on it.
                return Err(Refusal::Done);
            }
            ClientMsg::Say { to, text } => {
                match self.say(id, to, &text) {
                    Err(Refusal::Text(why)) => {
                        self.clients[&id].send(ServerMsg::NotSaid { to, why });
                    }
                    other => other?,
                }
                return Err(Refusal::Done);
            }
            ClientMsg::Poke { user, text } => {
                self.may_reach(
                    id,
                    user,
                    "i_client_poke_power",
                    "i_client_needed_poke_power",
                )?;
                let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                if !client.poke_limit.allow() {
                    return Err(TOO_FAST.into());
                }
                let text = clean_chat(&text, MAX_REASON_CHARS);
                self.clients[&user].send(ServerMsg::Poked { from: id, text });
                let nick = self.user(user)?.nick.clone();
                self.notice(id, true, format!("You poked \"{nick}\""));
                return Err(Refusal::Done);
            }
            ClientMsg::SetAway(text) => {
                let text = text.map(|t| clean_chat(&t, MAX_AWAY_CHARS));
                let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                if client.away != text {
                    client.away = text.clone();
                    self.broadcast(ServerMsg::Away { id, text });
                }
                return Err(Refusal::Done);
            }
            ClientMsg::About { version, system } => {
                let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                // Once is enough.
                if client.about.0.is_empty() {
                    let clean = |text: &str| clean_chat(text, MAX_ABOUT_CHARS);
                    client.about = (clean(&version), clean(&system));
                    let about = client.about();
                    self.broadcast(about);
                }
                return Err(Refusal::Done);
            }
            ClientMsg::SetAvatar(data) => {
                let user = self.user(id)?.clone();
                if let Some(data) = &data {
                    let largest = self.right(id, None, "i_client_max_avatar_filesize");
                    if largest == 0 {
                        return Err(NO_RIGHT.into());
                    }
                    if largest > 0 && data.len() > largest as usize {
                        return Err(Refusal::Text(format!(
                            "your picture can have {largest} bytes at most"
                        )));
                    }
                    if !is_avatar(data) {
                        return Err("this is not a picture the server takes".into());
                    }
                    let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                    if !client.avatar_limit.allow() {
                        return Err(TOO_FAST.into());
                    }
                }
                self.set_avatar(&user.uid, data.as_deref())?;
                return Err(Refusal::Done);
            }
            ClientMsg::DeleteAvatar(user) => {
                let at = Some(self.user(user)?.channel);
                self.has(id, at, "b_client_avatar_delete_other")?;
                let user = self.user(user)?.clone();
                self.set_avatar(&user.uid, None)?;
                let by = self.user(id)?.nick.clone();
                info!(%by, nick = %user.nick, "picture removed");
                if user.id != id {
                    let text = format!("{by} removed your profile picture");
                    self.notice(user.id, false, text);
                }
                return Err(Refusal::Done);
            }
            ClientMsg::GetAvatar(user) => {
                let uid = &self.user(user)?.uid;
                if let Some((hash, data)) = self.store.avatar(uid)? {
                    self.clients[&id].send(ServerMsg::Avatar { hash, data });
                }
                return Err(Refusal::Done);
            }
            ClientMsg::SetBanner { picture, link } => {
                self.has(id, None, "b_virtualserver_modify_hostbanner")?;
                let link = clean_chat(&link, MAX_LINK_CHARS);
                if !link.is_empty() && !is_web_link(&link) {
                    return Err("the address has to begin with https:// or http://".into());
                }
                if let Some(data) = &picture {
                    if !is_avatar(data) {
                        return Err("this is not a picture the server takes".into());
                    }
                    let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                    if !client.avatar_limit.allow() {
                        return Err(TOO_FAST.into());
                    }
                }
                if !self.store.set_banner(picture.as_deref(), &link)? {
                    return Err("the server has no picture yet".into());
                }
                info!(by = %self.user(id)?.nick, "picture of the server changed");
            }
            ClientMsg::DeleteBanner => {
                self.has(id, None, "b_virtualserver_modify_hostbanner")?;
                self.store.delete_banner()?;
                info!(by = %self.user(id)?.nick, "picture of the server removed");
            }
            ClientMsg::GetBanner => {
                if let Some((hash, data)) = self.store.banner_file()? {
                    self.clients[&id].send(ServerMsg::Banner { hash, data });
                }
                return Err(Refusal::Done);
            }
            ClientMsg::GetIcon(icon) => {
                if let Some(data) = self.store.icon(icon)? {
                    self.clients[&id].send(ServerMsg::Icon { id: icon, data });
                }
                return Err(Refusal::Done);
            }
            ClientMsg::AddIcon(data) => {
                self.has(id, None, "b_icon_manage")?;
                let largest = self.right(id, None, "i_max_icon_filesize");
                if largest >= 0 && data.len() > largest as usize {
                    return Err(Refusal::Text(format!(
                        "icons can have {largest} bytes at most"
                    )));
                }
                if !is_icon(&data) {
                    return Err("icons are PNG files of 64×64 pixels or less".into());
                }
                let client = self.clients.get_mut(&id).ok_or(Refusal::Done)?;
                if !client.avatar_limit.allow() {
                    return Err(TOO_FAST.into());
                }
                if self.store.add_icon(&data)?.is_none() {
                    return Err("the server has no room for more icons".into());
                }
            }
            ClientMsg::DeleteIcon(icon) => {
                self.has(id, None, "b_icon_manage")?;
                self.store.delete_icon(icon)?;
            }
            // Clients of 0.10 and 0.11 have it in their menu.
            ClientMsg::MuteUser(_) => {
                return Err("only programs can mute users for everybody, over the API".into());
            }
            ClientMsg::UnmuteUser(user) => {
                let uid = self.user(user)?.uid.clone();
                self.unmute(id, &uid)?;
            }
            ClientMsg::LockUser(user) => {
                if user == id {
                    return Err("that is you".into());
                }
                let user = self.user(user)?.clone();
                self.lock(id, &user.uid, user.channel, 0)?;
            }
            ClientMsg::UnlockUser(user) => {
                let uid = self.user(user)?.uid.clone();
                self.unlock(id, &uid)?;
            }
            ClientMsg::GetApiTokens => {
                self.has(id, None, "b_api_token_manage")?;
                self.send_api_tokens(id);
                return Err(Refusal::Done);
            }
            ClientMsg::CreateApiToken { name, group } => {
                self.create_api_token(id, &name, group, 0)?
            }
            ClientMsg::CreateApiTokenUntil { name, group, until } => {
                self.create_api_token(id, &name, group, until)?
            }
            ClientMsg::DeleteApiToken(token) => self.delete_api_token(id, token)?,
            ClientMsg::GetStats(user) => self.stats(id, user)?,
            ClientMsg::GetMembers => {
                self.send_members(id)?;
                return Err(Refusal::Done);
            }
            ClientMsg::CreateMemberKey(person) => {
                self.create_member_key(id, person)?;
                return Err(Refusal::Done);
            }
            ClientMsg::SetMemberGroup {
                person,
                group,
                member,
            } => {
                self.set_member_group(id, person, group, member)?;
                // The window shows the list, which the change does not send by itself.
                let _ = self.send_members(id);
            }
            ClientMsg::BanMember {
                person,
                seconds,
                reason,
            } => {
                let reason = clean_line(&reason, MAX_REASON_CHARS);
                self.ban_member(id, person, seconds, reason)?;
                let _ = self.send_members(id);
            }
            ClientMsg::KickFromChannel { user, reason } => {
                self.beats_user(
                    id,
                    user,
                    "i_client_kick_from_channel_power",
                    "i_client_needed_kick_from_channel_power",
                )?;
                let start = self.store.default_channel;
                if self.user(user)?.channel == start {
                    return Err("this user is in the first channel already".into());
                }
                self.may_leave(user, start)?;
                let by = Some(self.actor(id)?.nick.clone());
                let reason = clean_line(&reason, MAX_REASON_CHARS);
                self.relocate(user, start, by, Some(reason));
            }
            ClientMsg::KickFromServer { user, reason } => {
                self.beats_user(
                    id,
                    user,
                    "i_client_kick_from_server_power",
                    "i_client_needed_kick_from_server_power",
                )?;
                let by = self.actor(id)?.nick.clone();
                let reason = clean_line(&reason, MAX_REASON_CHARS);
                self.remove(user, LeftWhy::Kicked { by, reason });
            }
            ClientMsg::Ban {
                user,
                seconds,
                address,
                reason,
            } => {
                let reason = clean_line(&reason, MAX_REASON_CHARS);
                self.ban(id, user, seconds, address, reason)?;
            }
            ClientMsg::GetBans => self.send_bans(id)?,
            ClientMsg::Unban(ban) => {
                self.has(id, None, "b_client_ban_delete")?;
                self.store.change(|tx| {
                    tx.execute("DELETE FROM bans WHERE id = ?1", [ban])?;
                    Ok(())
                })?;
                self.send_bans(id)?;
            }
            ClientMsg::Move { user, channel } => {
                let target = self.channel(channel)?.clone();
                if self.user(user)?.channel == channel {
                    return Ok(());
                }
                self.beats_user(
                    id,
                    user,
                    "i_client_move_power",
                    "i_client_needed_move_power",
                )?;
                self.may_leave(user, channel)?;
                // Nobody can be brought to a place the mover could not go to.
                self.may_enter(id, &target)?;
                let by = Some(self.actor(id)?.nick.clone());
                self.relocate(user, channel, by, None);
            }
            ClientMsg::CreateChannel(spec) => {
                self.create_channel(id, spec)?;
            }
            ClientMsg::EditChannel(channel, spec) => self.edit_channel(id, channel, spec)?,
            ClientMsg::DeleteChannel(channel) => self.delete_channel(id, channel)?,
            ClientMsg::SetMember {
                uid,
                group,
                channel,
                member,
            } => self.set_member(id, uid, group, channel, member)?,
            ClientMsg::CreateGroup { kind, name, like } => {
                self.create_group(id, kind, &name, like)?
            }
            ClientMsg::RenameGroup(group, name) => {
                self.may_change_group(id, group)?;
                let name = self.group_name(&name, self.group(group)?.kind, Some(group))?;
                self.store.change(|tx| {
                    let sql = "UPDATE groups SET name = ?2 WHERE id = ?1";
                    tx.execute(sql, rusqlite::params![group, name])?;
                    Ok(())
                })?;
            }
            ClientMsg::DeleteGroup(group) => self.delete_group(id, group)?,
            ClientMsg::GetRights(target) => self.send_rights(id, target)?,
            ClientMsg::SetRight(target, name, value) => self.set_right(id, target, &name, value)?,
            ClientMsg::UseKey(key) => {
                let user = self.user(id)?.clone();
                match self.store.use_key(&key, &user.uid, &user.nick)? {
                    Some(text) => {
                        info!(nick = %user.nick, uid = %user.uid, "key used: {text}");
                        self.notice(id, true, text);
                    }
                    None => return Err("this key is wrong or was used already".into()),
                }
            }
            ClientMsg::CreateKey(group) => {
                let found = self.group(group)?.clone();
                self.has(id, None, "b_virtualserver_token_add")?;
                if found.default || found.kind == GroupKind::Channel {
                    return Err("keys are for server groups only".into());
                }
                let needed = On::Group(group);
                let needed = self
                    .store
                    .rules
                    .needed(needed, "i_group_needed_member_add_power");
                beats(self.right(id, None, "i_group_member_add_power"), needed)?;
                let key = self
                    .store
                    .change(|tx| store::new_key(tx, KeyFor::Group(group)))?;
                self.clients[&id].send(ServerMsg::NewKey {
                    group: found.name,
                    key,
                });
            }
        }
        Ok(())
    }

    fn send_members(&self, id: UserId) -> Answer {
        self.has(id, None, "b_virtualserver_token_add")?;
        let online: std::collections::HashSet<&Uid> =
            self.clients.values().map(|c| &c.user.uid).collect();
        let mut members: Vec<Member> = self
            .store
            .people
            .iter()
            .filter(|(_, p)| !p.uid.as_deref().is_some_and(store::is_api_uid))
            .map(|(person, p)| Member {
                person: *person,
                nick: p.nick.clone(),
                groups: self
                    .store
                    .rules
                    .server_groups
                    .get(person)
                    .cloned()
                    .unwrap_or_default(),
                waiting: p.uid.is_none(),
                online: p.uid.as_ref().is_some_and(|u| online.contains(u)),
            })
            .collect();
        members.sort_by_key(|m| (m.nick.to_lowercase(), m.person));
        self.clients[&id].send(ServerMsg::Members(members));
        Ok(())
    }

    /// For a member who lost their identity: whoever uses the key gets what they had.
    fn create_member_key(&mut self, id: UserId, person: PersonId) -> Answer {
        self.has(id, None, "b_virtualserver_token_add")?;
        let member = self
            .store
            .people
            .get(&person)
            .filter(|p| !p.uid.as_deref().is_some_and(store::is_api_uid))
            .ok_or_else(|| Refusal::from("this member is gone"))?
            .clone();
        let online = self
            .clients
            .values()
            .any(|c| Some(&c.user.uid) == member.uid.as_ref());
        if online {
            return Err("this member is connected: their identity still works".into());
        }
        // A key must not give more than its maker could give by hand.
        let rules = &self.store.rules;
        let mut groups = rules
            .server_groups
            .get(&person)
            .cloned()
            .unwrap_or_default();
        let in_channels = rules
            .channel_groups
            .iter()
            .filter(|((p, _), _)| *p == person);
        groups.extend(in_channels.map(|(_, group)| *group));
        let power = self.right(id, None, "i_group_member_add_power");
        for group in groups {
            beats(
                power,
                rules.needed(On::Group(group), "i_group_needed_member_add_power"),
            )?;
        }
        let key = self
            .store
            .change(|tx| store::new_key(tx, KeyFor::Person(person)))?;
        let by = &self.user(id)?.nick;
        info!(%by, nick = %member.nick, "key for a member made");
        self.clients[&id].send(ServerMsg::MemberKey {
            nick: member.nick,
            key,
        });
        Ok(())
    }

    fn send_bans(&self, id: UserId) -> Answer {
        self.has(id, None, "b_client_ban_list")?;
        let bans = self.store.bans.iter().filter(|b| !b.is_over());
        let bans = bans.map(|b| {
            let parts = [b.uid.clone(), b.ip.clone()];
            Ban {
                id: b.id,
                nick: b.nick.clone(),
                target: parts.into_iter().flatten().collect::<Vec<_>>().join(", "),
                reason: b.reason.clone(),
                by: b.by.clone(),
                until: b.until,
            }
        });
        self.clients[&id].send(ServerMsg::Bans(bans.collect()));
        Ok(())
    }
}

const LOCKED: &str = "this user is locked in their channel, lift the lock first";
const LOCKED_YOURSELF: &str = "you are locked in your channel";
const TOO_FAST: &str = "that was too much at once, wait a moment";
const DEFAULT_IS_OPEN: &str = "new users start in this channel, so it must be permanent and open";

fn set_talk_power(tx: &rusqlite::Transaction, channel: ChannelId, power: i32) -> Result<()> {
    let value = (power != 0).then_some(Value {
        value: power,
        ..Value::default()
    });
    let name = "i_client_needed_talk_power";
    store::set_right(tx, On::Channel(channel), name, value)
}

fn because(reason: &str) -> String {
    if reason.is_empty() {
        String::new()
    } else {
        format!(": {reason}")
    }
}

impl Hub {
    /// `api`: where the API listens.
    pub fn new(config: &Config, store: Store, api: Option<String>) -> Self {
        let hub = Self::silent(config, store, api);
        let mut state = hub.state();
        state.api_reads_chat = state.does_api_read_chat();
        state.valid_tokens = state.find_valid_tokens();
        drop(state);
        hub
    }

    fn silent(config: &Config, store: Store, api: Option<String>) -> Self {
        Self {
            name: config.name.clone(),
            password: config.password.clone(),
            max_users: config.max_users,
            max_users_per_address: config.max_users_per_address,
            state: Mutex::new(State {
                next_id: 0,
                clients: HashMap::new(),
                lockout: Lockout::default(),
                channels: store.channels.clone(),
                groups: store.groups.clone(),
                looks: store.looks(),
                icons: store.icons.iter().copied().collect(),
                banner: store.banner.clone(),
                mutes: store.mutes.clone(),
                locks: store.locks.clone(),
                api_reads_chat: false,
                valid_tokens: Vec::new(),
                released: HashMap::new(),
                api,
                events: broadcast::channel(EVENT_QUEUE).0,
                store,
            }),
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn tick(&self) {
        self.state().tick();
    }

    pub fn join(
        &self,
        uid: &Uid,
        nick: &str,
        password: &str,
        conn: &Connection,
        protocol: u8,
    ) -> Result<(UserId, mpsc::Receiver<ServerMsg>), RejectReason> {
        let ip = conn.remote_address().ip().to_canonical();
        let network = network_of(ip);
        let mut state = self.state();
        let state = &mut *state;
        let person = state.store.person(uid);
        let can = |name| state.store.rules.of(person, None, name) != 0;
        let admin = can("b_client_ignore_bans");
        // Members are known by their key, which nobody else at the same address can use, so
        // the limits per address only hold strangers.
        let stranger = person.is_none();
        let needs_password = !can("b_virtualserver_join_ignore_password");
        let now = Instant::now();
        if stranger {
            if let Some(minutes) = state.lockout.locked(network, now) {
                return Err(RejectReason::LockedOut(minutes));
            }
        }
        if needs_password && !same_password(password, &self.password) {
            state.lockout.wrong_password(network, now);
            return Err(RejectReason::WrongPassword);
        }
        let address = ip.to_string();
        let ban = state.store.bans.iter().find(|b| {
            let hit = b.uid.as_ref() == Some(uid) || b.ip.as_ref() == Some(&address);
            hit && !b.is_over()
        });
        if let Some(ban) = ban.filter(|_| !admin) {
            return Err(RejectReason::Banned(because(&ban.reason)));
        }
        let nick = clean_nick(nick).ok_or(RejectReason::BadNickname)?;
        if state.clients.len() >= self.max_users {
            return Err(RejectReason::ServerFull);
        }
        let limit = self.max_users_per_address;
        if limit != 0 && stranger {
            let here = state.clients.values();
            if here.filter(|c| network_of(c.ip) == network).count() >= limit {
                return Err(RejectReason::TooManyFromAddress);
            }
        }
        let taken = |n: &str| state.clients.values().any(|c| c.user.nick == n);
        let nick = if taken(&nick) {
            (2..)
                .map(|i| format!("{nick} ({i})"))
                .find(|n| !taken(n))
                .expect("there is always a free number")
        } else {
            nick
        };

        state.next_id += 1;
        let id = state.next_id;
        let user = state.describe(&User {
            id,
            uid: uid.clone(),
            nick,
            // Full or not: they belong there.
            channel: state.locked_in(uid).unwrap_or(state.store.default_channel),
            muted: false,
            deafened: false,
            can_talk: true,
            groups: Vec::new(),
            channel_group: None,
        });
        state.broadcast(ServerMsg::UserJoined(user.clone()));
        let muted = state.mutes.contains_key(uid);
        if muted {
            state.broadcast(state.server_mute(&user));
        }
        if state.locks.contains_key(uid) {
            state.broadcast(state.server_lock(&user));
        }
        if protocol < 3 {
            state.broadcast(ServerMsg::CannotChat(id));
        }
        info!(id, nick = %user.nick, uid = %user.uid, "joined");

        let (control, receiver) = mpsc::channel(CONTROL_QUEUE);
        let client = Client {
            user,
            ip,
            conn: conn.clone(),
            control,
            rights: Vec::new(),
            protocol,
            away: None,
            chat_limit: RateLimit::new(1.0, 8.0),
            poke_limit: RateLimit::new(0.2, 3.0),
            avatar_limit: RateLimit::new(0.1, 5.0),
            // Those before 0.4 do not tell, but the protocol gives them away.
            about: match protocol {
                2 | 3 => (format!("0.{protocol}"), String::new()),
                _ => Default::default(),
            },
            since: Instant::now(),
            active: Instant::now(),
            voice: VoiceCount::default(),
        };
        if !client.about.0.is_empty() {
            state.broadcast(client.about());
        }
        let hash = state.store.avatars.get(uid).cloned();
        if hash.is_some() {
            state.broadcast(ServerMsg::HasAvatar { id, hash });
        }
        state.clients.insert(id, client);
        let my_rights = state.rights_of(id);
        // Queued under the lock, so no later change can overtake the snapshot.
        let welcome = ServerMsg::Welcome {
            your_id: id,
            server_name: self.name.clone(),
            channels: state.channels.clone(),
            groups: state.groups.clone(),
            users: state.clients.values().map(|c| c.user.clone()).collect(),
            my_rights: my_rights.clone(),
        };
        let client = state.clients.get_mut(&id).expect("just added");
        client.rights = my_rights;
        client.send(welcome);
        // `Welcome` itself cannot say it, as old clients get the same one.
        let client = &state.clients[&id];
        client.send(ServerMsg::GroupLooks(state.looks.clone()));
        client.send(ServerMsg::Icons(state.icons.clone()));
        if state.banner.is_some() {
            client.send(state.has_banner());
        }
        if state.api_reads_chat {
            client.send(ServerMsg::ApiReadsChat(true));
        }
        if let Some(reason) = state.mute_reason(&client.user) {
            client.send(reason);
        }
        for (other, c) in &state.clients {
            if state.mutes.contains_key(&c.user.uid) {
                client.send(state.server_mute(&c.user));
            }
            if state.locks.contains_key(&c.user.uid) {
                client.send(state.server_lock(&c.user));
            }
            if let Some(text) = &c.away {
                let (id, text) = (*other, Some(text.clone()));
                client.send(ServerMsg::Away { id, text });
            }
            if !c.can_chat() {
                client.send(ServerMsg::CannotChat(*other));
            }
            if !c.about.0.is_empty() {
                client.send(c.about());
            }
            if let Some(hash) = state.store.avatars.get(&c.user.uid) {
                let (id, hash) = (*other, Some(hash.clone()));
                client.send(ServerMsg::HasAvatar { id, hash });
            }
        }
        Ok((id, receiver))
    }

    pub fn leave(&self, id: UserId) {
        self.state().remove(id, LeftWhy::Left);
    }

    pub fn handle(&self, id: UserId, msg: ClientMsg) {
        // Checking a password takes a while on purpose, so not while holding the lock.
        let mut password_ok = false;
        if let ClientMsg::Join { channel, password } = &msg {
            let stored = {
                let state = self.state();
                let ignores = "b_channel_join_ignore_password";
                let stored = state.store.passwords.get(channel).cloned();
                stored.filter(|_| state.right(id, Some(*channel), ignores) == 0)
            };
            if let Some(stored) = stored {
                password_ok = password.as_ref().is_some_and(|p| is_password(&stored, p));
                if !password_ok {
                    if let Some(client) = self.state().clients.get(&id) {
                        client.send(ServerMsg::NeedPassword {
                            channel: *channel,
                            wrong: password.is_some(),
                        });
                    }
                    return;
                }
            }
        }
        let mut state = self.state();
        // What a client asks by itself says nothing about its user.
        let by_itself = matches!(
            msg,
            ClientMsg::About { .. }
                | ClientMsg::GetAvatar(_)
                | ClientMsg::GetStats(_)
                | ClientMsg::GetIcon(_)
                | ClientMsg::GetBanner
        );
        if let Some(client) = state.clients.get_mut(&id).filter(|_| !by_itself) {
            client.active = Instant::now();
        }
        match state.act(id, msg, password_ok) {
            Ok(()) => state.sync(),
            Err(Refusal::Done) => {}
            Err(Refusal::Text(text)) => state.notice(id, false, text),
        }
    }

    pub fn relay_voice(&self, sender: UserId, upstream: &[u8]) {
        let Some(packet) = VoicePacket::relay(sender, upstream) else {
            return;
        };
        let packet = bytes::Bytes::from(packet);
        let mut state = self.state();
        let Some(from) = state.clients.get_mut(&sender) else {
            return;
        };
        let seq = upstream.first_chunk().map_or(0, |s| u32::from_be_bytes(*s));
        from.voice.packet(seq);
        from.active = Instant::now();
        let (state, from) = (&*state, &state.clients[&sender]);
        // Asked anew for every packet, so a release ends on time.
        if from.user.muted || !from.user.can_talk || state.is_silenced(&from.user.uid) {
            return;
        }
        let channel = from.user.channel;
        if state.channels.iter().any(|c| c.id == channel && c.echo) {
            let _ = from.conn.send_datagram(packet);
            return;
        }
        for (id, client) in &state.clients {
            if *id != sender && client.user.channel == channel && !client.user.deafened {
                let _ = client.conn.send_datagram(packet.clone());
            }
        }
    }
}

/// Compares digests, so the time taken says nothing about the password.
fn same_password(a: &str, b: &str) -> bool {
    use aws_lc_rs::digest::{digest, SHA256};
    let (a, b) = (digest(&SHA256, a.as_bytes()), digest(&SHA256, b.as_bytes()));
    a.as_ref()
        .iter()
        .zip(b.as_ref())
        .fold(0, |acc, (x, y)| acc | (x ^ y))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_ipv6_network_counts_as_one_address() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let a = network_of(ip("2a0f:6284:4300:101::11a8"));
        assert_eq!(a, network_of(ip("2a0f:6284:4300:101:dead:beef:1:2")));
        assert_ne!(a, network_of(ip("2a0f:6284:4300:102::11a8")));
        assert_eq!(network_of(ip("::ffff:5.231.58.41")), ip("5.231.58.41"));
        assert_ne!(network_of(ip("5.231.58.41")), network_of(ip("5.231.58.42")));
    }

    #[test]
    fn wrong_passwords_lock_for_a_while() {
        let mut lockout = Lockout::default();
        let network = network_of("10.0.0.1".parse().unwrap());
        let start = Instant::now();
        let mut state = |at: Duration, wrong: bool| {
            let now = start + at;
            if wrong {
                lockout.wrong_password(network, now);
            }
            lockout.locked(network, now)
        };
        for _ in 1..WRONG_PASSWORDS {
            assert_eq!(state(Duration::ZERO, true), None);
        }
        assert_eq!(state(Duration::from_secs(1), true), Some(10));
        assert_eq!(state(Duration::from_secs(9 * 60 + 1), false), Some(1));
        assert_eq!(state(LOCKOUT + Duration::from_secs(1), false), None);
        // Old guesses no longer count.
        assert_eq!(state(LOCKOUT * 3, true), None);
    }

    #[test]
    fn passwords() {
        assert!(same_password("", ""));
        assert!(same_password("geheim", "geheim"));
        assert!(!same_password("geheim", "geheiM"));
        assert!(!same_password("", "geheim"));
    }

    #[test]
    fn lost_voice_is_counted() {
        let mut count = VoiceCount::default();
        // 12 is only late, and the jump is a client that starts again.
        for seq in [10, 11, 13, 12, 14, 17, 1_000_000, 1_000_001] {
            count.packet(seq);
        }
        assert_eq!((count.received, count.lost), (8, 2));
        assert_eq!(loss(2, 8), 2500);
        assert_eq!(loss(0, 0), 0);
        let mut around = VoiceCount::default();
        for seq in [u32::MAX, 0, 1] {
            around.packet(seq);
        }
        assert_eq!(around.lost, 0);
    }

    #[test]
    fn no_power_beats_nobody() {
        assert!(beats(0, 0).is_err());
        assert!(beats(50, 75).is_err());
        assert!(beats(75, 75).is_ok());
    }
}
