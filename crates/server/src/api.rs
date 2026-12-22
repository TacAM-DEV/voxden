//! The HTTP API: programs control the server without being a client. Off unless the
//! configuration says where to listen.
//!
//! Every request carries a token, which belongs to a server group, and goes through the
//! same checks as that of a user in this group. What is sent out is put together here and
//! not taken from the protocol of the clients, so the one can change without the other.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Extension, Path, Request, State as Shared},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post, put},
    Router,
};
use futures_util::{stream, Stream};
use hyper::service::{service_fn, Service};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use tokio::{
    sync::{broadcast::error::RecvError, Semaphore},
    task::JoinSet,
};
use tracing::{debug, info, warn};
use voxden_proto::{
    Channel, ChannelId, ChannelSpec, ClientMsg, LeftWhy, ServerMsg, Uid, User, UserId, PROTOCOL,
};

use crate::{
    access::{Access, Brake, Knock},
    hub::{Hub, Refusal, State, NO_RIGHT},
    store::now,
    Places, RateLimit,
};

/// At the same time, open event streams included.
const MAX_CONNECTIONS: usize = 256;
/// Of those, from one address, but not from a proxy.
const MAX_CONNECTIONS_PER_ADDRESS: usize = 32;
/// For a client that sends its request too slowly, or nothing after the last one.
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_BODY: usize = 64 * 1024;
const REQUESTS_PER_SECOND: f32 = 20.0;
const REQUESTS_AT_ONCE: f32 = 100.0;
/// How often an event stream without events checks that its token still counts.
const TOKEN_CHECK: Duration = Duration::from_secs(5);
/// Longer than any timeout in a match; whoever needs more lifts the mute.
const MAX_RELEASE: u32 = 3600;
/// Sorts a channel behind all others on its level.
const LAST: ChannelId = ChannelId::MAX;

// What programs get to see.

/// Something that happened, for the event stream.
#[derive(Debug, Clone)]
pub struct ApiEvent {
    name: &'static str,
    data: Value,
    /// Only for those who may read this channel.
    channel: Option<ChannelId>,
}

impl ApiEvent {
    fn new(name: &'static str, data: Value) -> Self {
        Self {
            name,
            data,
            channel: None,
        }
    }

    fn to_sse(&self) -> Event {
        Event::default()
            .event(self.name)
            .data(self.data.to_string())
    }
}

fn user_json(state: &State, user: &User) -> Value {
    json!({
        "id": user.id,
        "uid": user.uid,
        "nick": user.nick,
        "channel": user.channel,
        "microphone_muted": user.muted,
        "speakers_muted": user.deafened,
        "can_talk": user.can_talk,
        "server_muted": state.store().mutes.contains_key(&user.uid),
        "locked": state.store().locks.contains_key(&user.uid),
        "away": state.away(user.id),
        "groups": user.groups,
        "channel_group": user.channel_group,
        "connected_seconds": state.connected_seconds(user.id),
    })
}

fn channel_json(c: &Channel) -> Value {
    json!({
        "id": c.id,
        "parent": c.parent,
        "name": c.name,
        "topic": c.topic,
        "description": c.description,
        "default": c.default,
        "temporary": c.temporary,
        "echo": c.echo,
        "has_password": c.has_password,
        "max_users": c.max_users,
        "needed_talk_power": c.needed_talk_power,
    })
}

fn channels_json(state: &State) -> Value {
    state.store().channels.iter().map(channel_json).collect()
}

fn groups_json(state: &State) -> Value {
    let groups = state.store().groups.iter();
    let kind = |g: &voxden_proto::Group| match g.kind {
        voxden_proto::GroupKind::Server => "server",
        voxden_proto::GroupKind::Channel => "channel",
    };
    groups
        .map(|g| json!({ "id": g.id, "kind": kind(g), "name": g.name, "default": g.default }))
        .collect()
}

fn users_json(state: &State) -> Value {
    let mut users: Vec<&User> = state.users().collect();
    users.sort_by_key(|u| u.id);
    users.into_iter().map(|u| user_json(state, u)).collect()
}

fn mute_json(state: &State, uid: &Uid) -> Option<Value> {
    let mute = state.store().mutes.get(uid)?;
    let released = state.released_for(uid);
    Some(json!({
        "uid": uid,
        "nick": mute.nick,
        "by": mute.by,
        "reason": mute.reason,
        "until": (mute.until != 0).then_some(mute.until),
        // Rounded up, so it is not 0 while they can still be heard.
        "released_seconds": released.map(|d| d.as_millis().div_ceil(1000) as u64),
    }))
}

fn mutes_json(state: &State) -> Value {
    let uids = state.store().mutes.keys();
    uids.filter_map(|uid| mute_json(state, uid)).collect()
}

fn lock_json(state: &State, uid: &Uid) -> Option<Value> {
    let lock = state.store().locks.get(uid)?;
    Some(json!({
        "uid": uid,
        "nick": lock.nick,
        "channel": lock.channel,
        "by": lock.by,
        "until": (lock.until != 0).then_some(lock.until),
    }))
}

fn locks_json(state: &State) -> Value {
    let uids = state.store().locks.keys();
    uids.filter_map(|uid| lock_json(state, uid)).collect()
}

/// What an event stream begins with, so that nothing is missed in between.
fn snapshot(state: &State) -> ApiEvent {
    let data = json!({
        "channels": channels_json(state),
        "groups": groups_json(state),
        "users": users_json(state),
        "mutes": mutes_json(state),
        "locks": locks_json(state),
    });
    ApiEvent::new("snapshot", data)
}

pub fn mutes_changed(state: &State) -> ApiEvent {
    ApiEvent::new("mutes_changed", json!({ "mutes": mutes_json(state) }))
}

pub fn locks_changed(state: &State) -> ApiEvent {
    ApiEvent::new("locks_changed", json!({ "locks": locks_json(state) }))
}

pub fn message(from: &User, channel: ChannelId, text: &str) -> ApiEvent {
    let from = json!({ "id": from.id, "uid": from.uid, "nick": from.nick });
    let data = json!({ "channel": channel, "from": from, "text": text, "at": now() });
    ApiEvent {
        channel: Some(channel),
        ..ApiEvent::new("message", data)
    }
}

pub fn left(state: &State, user: &User, why: &LeftWhy) -> ApiEvent {
    let (why, by, reason) = match why {
        LeftWhy::Left => ("left", None, None),
        LeftWhy::Kicked { by, reason } => ("kicked", Some(by), Some(reason)),
        LeftWhy::Banned { by, reason } => ("banned", Some(by), Some(reason)),
    };
    let user = user_json(state, user);
    let data = json!({ "user": user, "why": why, "by": by, "reason": reason });
    ApiEvent::new("user_left", data)
}

/// What the clients are told, for programs. `None` = not for them, or told elsewhere.
pub fn event(state: &State, msg: &ServerMsg) -> Option<ApiEvent> {
    let user = |id: &UserId| Some(user_json(state, state.user(*id).ok()?));
    Some(match msg {
        ServerMsg::UserJoined(u) => {
            ApiEvent::new("user_joined", json!({ "user": user_json(state, u) }))
        }
        ServerMsg::UserMoved { id, by, kicked, .. } => {
            let data = json!({ "user": user(id)?, "by": by, "kicked": kicked });
            ApiEvent::new("user_moved", data)
        }
        ServerMsg::UserStatus { id, .. } | ServerMsg::Away { id, .. } => {
            ApiEvent::new("user_changed", json!({ "user": user(id)? }))
        }
        ServerMsg::UserChanged(u) => {
            ApiEvent::new("user_changed", json!({ "user": user_json(state, u) }))
        }
        ServerMsg::Channels(_) => ApiEvent::new(
            "channels_changed",
            json!({ "channels": channels_json(state) }),
        ),
        ServerMsg::Groups(_) => {
            ApiEvent::new("groups_changed", json!({ "groups": groups_json(state) }))
        }
        _ => return None,
    })
}

// Requests and answers.

struct Problem(StatusCode, String);

impl Problem {
    fn not_found(what: &str) -> Self {
        Self(StatusCode::NOT_FOUND, format!("there is no such {what}"))
    }

    fn bad(why: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, why.into())
    }
}

impl From<Refusal> for Problem {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Text(text) if text == NO_RIGHT => Self(
                StatusCode::FORBIDDEN,
                "the group of this token does not have the right to do that".into(),
            ),
            Refusal::Text(text) => Self(StatusCode::CONFLICT, text),
            // The token was revoked or ended in the meantime.
            Refusal::Done => unauthorized(),
        }
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        reply(self.0, &json!({ "error": self.1 }))
    }
}

type Answer = Result<Response, Problem>;

fn unauthorized() -> Problem {
    let why = "a valid token is needed: Authorization: Bearer …";
    Problem(StatusCode::UNAUTHORIZED, why.into())
}

fn too_many() -> Response {
    Problem(StatusCode::TOO_MANY_REQUESTS, TOO_MANY.into()).into_response()
}

fn reply(status: StatusCode, body: &Value) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "application/json"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (status, headers, body.to_string()).into_response()
}

fn ok(body: Value) -> Answer {
    Ok(reply(StatusCode::OK, &body))
}

fn done() -> Answer {
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// An empty body is the same as `{}`.
fn read<T: DeserializeOwned>(body: &Bytes) -> Result<T, Problem> {
    let body = if body.is_empty() { b"{}" } else { &body[..] };
    serde_json::from_slice(body).map_err(|e| Problem::bad(e.to_string()))
}

/// So that a typing error does not mute nobody and look like a success.
fn check_uid(uid: &str) -> Result<(), Problem> {
    let is_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    if uid.len() == 64 && uid.bytes().all(is_hex) {
        Ok(())
    } else {
        Err(Problem::bad("a uid has 64 characters from 0-9 and a-f"))
    }
}

#[derive(Clone)]
struct Api {
    hub: Arc<Hub>,
    /// By token.
    limits: Arc<Mutex<HashMap<UserId, RateLimit>>>,
    access: Arc<Access>,
    brake: Arc<Mutex<Brake>>,
}

/// The other end of the connection, maybe a proxy.
#[derive(Clone, Copy)]
struct Peer(IpAddr);

const TOO_MANY: &str = "too many requests, wait a moment";

/// What a token acts as.
#[derive(Clone, Copy)]
struct Actor(UserId);

async fn authorize(
    Shared(api): Shared<Api>,
    Extension(Peer(peer)): Extension<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    let forwarded = request.headers().get_all("x-forwarded-for").iter();
    // What is no text counts as nonsense, not as if it were not there.
    let forwarded = forwarded.map(|v| v.to_str().unwrap_or("?"));
    let ip = api.access.client(peer, forwarded);
    if !api.access.allows(ip) {
        return match api.brake.lock().unwrap().wrong_token(ip) {
            Knock::Answer { first } => {
                if first {
                    info!(%ip, "API: refused, not in api_allow");
                }
                let why = format!("the server does not allow {ip} to use the API");
                Problem(StatusCode::FORBIDDEN, why).into_response()
            }
            Knock::Refuse { .. } => too_many(),
        };
    }
    let given = request.headers().get(header::AUTHORIZATION);
    let given = given.and_then(|v| v.to_str().ok()?.split_once(' '));
    let token = given.filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
    let found = token.and_then(|(_, token)| {
        let state = api.hub.state();
        let token = state.store().token(token.trim())?;
        Some((token.user.id, token.user.nick.clone()))
    });
    // Tokens are 256 random bits, so guessing is hopeless. A valid one always gets through: a
    // lockout would also hit others behind the same router or proxy.
    let Some((id, name)) = found else {
        return match api.brake.lock().unwrap().wrong_token(ip) {
            Knock::Answer { .. } => unauthorized().into_response(),
            Knock::Refuse { first } => {
                if first {
                    warn!(%ip, "API: many requests without a valid token, slowed down");
                }
                too_many()
            }
        };
    };
    let allowed = {
        let mut limits = api.limits.lock().unwrap();
        let fresh = || RateLimit::new(REQUESTS_PER_SECOND, REQUESTS_AT_ONCE);
        limits.entry(id).or_insert_with(fresh).allow()
    };
    if !allowed {
        return too_many();
    }
    let (method, path) = (request.method().clone(), request.uri().path().to_string());
    request.extensions_mut().insert(Actor(id));
    let response = next.run(request).await;
    let status = response.status().as_u16();
    if method == "GET" {
        debug!(token = %name, %method, %path, status, "API");
    } else {
        info!(token = %name, %method, %path, status, "API");
    }
    response
}

async fn server(Shared(api): Shared<Api>) -> Answer {
    ok(json!({
        "name": api.hub.name,
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": PROTOCOL,
        "users": api.hub.state().users().count(),
        "max_users": api.hub.max_users,
    }))
}

async fn channels(Shared(api): Shared<Api>) -> Answer {
    ok(channels_json(&api.hub.state()))
}

async fn channel(Shared(api): Shared<Api>, Path(id): Path<ChannelId>) -> Answer {
    let state = api.hub.state();
    let channel = state.channel(id);
    ok(channel_json(
        channel.map_err(|_| Problem::not_found("channel"))?,
    ))
}

/// What is missing stays as it is, or gets the usual value in a new channel.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelBody {
    name: Option<String>,
    parent: Option<ChannelId>,
    /// 0 = first.
    after: Option<ChannelId>,
    topic: Option<String>,
    description: Option<String>,
    /// Empty = none.
    password: Option<String>,
    max_users: Option<u32>,
    needed_talk_power: Option<i32>,
    default: Option<bool>,
}

impl ChannelBody {
    fn change(self, spec: &mut ChannelSpec) {
        fn set<T>(to: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *to = value;
            }
        }
        if self.parent.is_some_and(|p| p != spec.parent) {
            spec.after = LAST;
        }
        set(&mut spec.name, self.name);
        set(&mut spec.parent, self.parent);
        set(&mut spec.after, self.after);
        set(&mut spec.topic, self.topic);
        set(&mut spec.description, self.description);
        set(&mut spec.max_users, self.max_users);
        set(&mut spec.needed_talk_power, self.needed_talk_power);
        set(&mut spec.default, self.default);
        spec.password = self.password;
    }
}

async fn create_channel(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    body: Bytes,
) -> Answer {
    // Temporary ones are not offered: without a user in it, it would vanish at once.
    let mut spec = ChannelSpec {
        after: LAST,
        ..ChannelSpec::default()
    };
    read::<ChannelBody>(&body)?.change(&mut spec);
    let mut state = api.hub.state();
    let id = state.create_channel(me, spec)?;
    state.sync();
    let made = state.channel(id)?;
    Ok(reply(StatusCode::CREATED, &channel_json(made)))
}

async fn edit_channel(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(id): Path<ChannelId>,
    body: Bytes,
) -> Answer {
    let body = read::<ChannelBody>(&body)?;
    let mut state = api.hub.state();
    let old = state
        .channel(id)
        .map_err(|_| Problem::not_found("channel"))?;
    let mut spec = ChannelSpec {
        parent: old.parent,
        after: state.above(old),
        name: old.name.clone(),
        topic: old.topic.clone(),
        description: old.description.clone(),
        password: None,
        max_users: old.max_users,
        needed_talk_power: old.needed_talk_power,
        temporary: old.temporary,
        default: old.default,
    };
    body.change(&mut spec);
    state.act(me, ClientMsg::EditChannel(id, spec), false)?;
    state.sync();
    let changed = channel_json(state.channel(id)?);
    ok(changed)
}

async fn delete_channel(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(id): Path<ChannelId>,
) -> Answer {
    let mut state = api.hub.state();
    if state.channel(id).is_err() {
        return Err(Problem::not_found("channel"));
    }
    state.act(me, ClientMsg::DeleteChannel(id), false)?;
    state.sync();
    done()
}

async fn groups(Shared(api): Shared<Api>) -> Answer {
    ok(groups_json(&api.hub.state()))
}

async fn users(Shared(api): Shared<Api>) -> Answer {
    ok(users_json(&api.hub.state()))
}

async fn user(Shared(api): Shared<Api>, Path(id): Path<UserId>) -> Answer {
    let state = api.hub.state();
    let user = state.user(id).map_err(|_| Problem::not_found("user"))?;
    ok(user_json(&state, user))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveBody {
    channel: ChannelId,
}

async fn move_user(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(user): Path<UserId>,
    body: Bytes,
) -> Answer {
    let MoveBody { channel } = read(&body)?;
    let mut state = api.hub.state();
    if state.user(user).is_err() {
        return Err(Problem::not_found("user"));
    }
    if state.channel(channel).is_err() {
        return Err(Problem::not_found("channel"));
    }
    state.act(me, ClientMsg::Move { user, channel }, false)?;
    state.sync();
    done()
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum KickFrom {
    Channel,
    Server,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KickBody {
    from: KickFrom,
    #[serde(default)]
    reason: String,
}

async fn kick(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(user): Path<UserId>,
    body: Bytes,
) -> Answer {
    let KickBody { from, reason } = read(&body)?;
    let mut state = api.hub.state();
    if state.user(user).is_err() {
        return Err(Problem::not_found("user"));
    }
    let msg = match from {
        KickFrom::Channel => ClientMsg::KickFromChannel { user, reason },
        KickFrom::Server => ClientMsg::KickFromServer { user, reason },
    };
    state.act(me, msg, false)?;
    state.sync();
    done()
}

async fn mutes(Shared(api): Shared<Api>) -> Answer {
    ok(mutes_json(&api.hub.state()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MuteBody {
    #[serde(default)]
    reason: String,
    /// Missing = until it is lifted.
    seconds: Option<u32>,
}

fn mute_answer(state: &State, uid: &Uid) -> Answer {
    ok(mute_json(state, uid).ok_or_else(|| Problem::not_found("mute"))?)
}

async fn mute(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(uid): Path<Uid>,
    body: Bytes,
) -> Answer {
    check_uid(&uid)?;
    let MuteBody { reason, seconds } = read(&body)?;
    if seconds == Some(0) {
        return Err(Problem::bad(
            "seconds: leave it out to mute until it is lifted",
        ));
    }
    let mut state = api.hub.state();
    state.mute(me, &uid, &reason, seconds.unwrap_or(0))?;
    state.sync();
    mute_answer(&state, &uid)
}

async fn unmute(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(uid): Path<Uid>,
) -> Answer {
    check_uid(&uid)?;
    let mut state = api.hub.state();
    state.unmute(me, &uid)?;
    state.sync();
    done()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseBody {
    seconds: u32,
}

async fn release(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(uid): Path<Uid>,
    body: Bytes,
) -> Answer {
    check_uid(&uid)?;
    let ReleaseBody { seconds } = read(&body)?;
    if !(1..=MAX_RELEASE).contains(&seconds) {
        let why = format!("seconds has to be between 1 and {MAX_RELEASE}");
        return Err(Problem::bad(why));
    }
    let time = Duration::from_secs(seconds.into());
    set_release(&api, me, &uid, Some(time))
}

async fn end_release(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(uid): Path<Uid>,
) -> Answer {
    check_uid(&uid)?;
    set_release(&api, me, &uid, None)
}

fn set_release(api: &Api, me: UserId, uid: &Uid, time: Option<Duration>) -> Answer {
    let mut state = api.hub.state();
    if !state.store().mutes.contains_key(uid) {
        return Err(Problem::not_found("mute"));
    }
    state.release(me, uid, time)?;
    state.sync();
    mute_answer(&state, uid)
}

async fn locks(Shared(api): Shared<Api>) -> Answer {
    ok(locks_json(&api.hub.state()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LockBody {
    channel: ChannelId,
    /// Missing = until it is lifted.
    seconds: Option<u32>,
}

async fn lock(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(uid): Path<Uid>,
    body: Bytes,
) -> Answer {
    check_uid(&uid)?;
    let LockBody { channel, seconds } = read(&body)?;
    if seconds == Some(0) {
        return Err(Problem::bad(
            "seconds: leave it out to lock until it is lifted",
        ));
    }
    let mut state = api.hub.state();
    if state.channel(channel).is_err() {
        return Err(Problem::not_found("channel"));
    }
    state.lock(me, &uid, channel, seconds.unwrap_or(0))?;
    state.sync();
    ok(lock_json(&state, &uid).ok_or_else(|| Problem::not_found("lock"))?)
}

async fn unlock(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
    Path(uid): Path<Uid>,
) -> Answer {
    check_uid(&uid)?;
    let mut state = api.hub.state();
    state.unlock(me, &uid)?;
    state.sync();
    done()
}

async fn events(
    Shared(api): Shared<Api>,
    Extension(Actor(me)): Extension<Actor>,
) -> Sse<impl Stream<Item = Result<Event, std::convert::Infallible>>> {
    // Under one lock, so that no event is lost between the two.
    let (first, receiver) = {
        let state = api.hub.state();
        (snapshot(&state), state.events.subscribe())
    };
    let start = (Some(first), receiver, api.hub);
    let stream = stream::unfold(start, move |(first, mut receiver, hub)| async move {
        if let Some(first) = first {
            return Some((Ok(first.to_sse()), (None, receiver, hub)));
        }
        loop {
            let next = tokio::time::timeout(TOKEN_CHECK, receiver.recv()).await;
            let state = hub.state();
            // Revoked or over: the stream ends as well.
            let mut tokens = state.store().tokens.iter();
            if !tokens.any(|t| t.user.id == me && !t.is_over()) {
                return None;
            }
            let event = match next {
                Err(_) => continue,
                Ok(Ok(event)) => match event.channel {
                    Some(channel) if !state.may_read(me, channel) => continue,
                    _ => event,
                },
                Ok(Err(RecvError::Lagged(_))) => {
                    // Too slow: begin again with how things are now.
                    receiver = receiver.resubscribe();
                    snapshot(&state)
                }
                Ok(Err(RecvError::Closed)) => return None,
            };
            drop(state);
            return Some((Ok(event.to_sse()), (None, receiver, hub)));
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

fn router(hub: Arc<Hub>, access: Arc<Access>) -> Router {
    let api = Api {
        hub,
        limits: Arc::default(),
        access,
        brake: Arc::default(),
    };
    let v1 = Router::new()
        .route("/server", get(server))
        .route("/channels", get(channels).post(create_channel))
        .route(
            "/channels/{id}",
            get(channel).patch(edit_channel).delete(delete_channel),
        )
        .route("/groups", get(groups))
        .route("/users", get(users))
        .route("/users/{id}", get(user))
        .route("/users/{id}/move", post(move_user))
        .route("/users/{id}/kick", post(kick))
        .route("/mutes", get(mutes))
        .route("/mutes/{uid}", put(mute).delete(unmute))
        .route("/mutes/{uid}/release", put(release).delete(end_release))
        .route("/locks", get(locks))
        .route("/locks/{uid}", put(lock).delete(unlock))
        .route("/events", get(events))
        .fallback(|| async { Problem::not_found("address, see docs/api.md") })
        .method_not_allowed_fallback(|| async {
            let why = "this address does not take this method";
            Problem(StatusCode::METHOD_NOT_ALLOWED, why.into())
        })
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(api.clone(), authorize))
        .with_state(api);
    Router::new().nest("/api/v1", v1)
}

/// Dropping this ends all connections.
pub async fn run(hub: Arc<Hub>, listener: std::net::TcpListener, access: Access) -> Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let access = Arc::new(access);
    let router = router(hub, access.clone());
    let places = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let by_address = Places::default();
    let mut connections = JoinSet::new();
    loop {
        let place = places.clone().acquire_owned().await?;
        let (connection, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                // Such as too many open files. It must not end the API.
                warn!("API: cannot accept a connection: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        while connections.try_join_next().is_some() {}
        let ip = peer.ip().to_canonical();
        let each = if access.is_proxy(ip) {
            MAX_CONNECTIONS
        } else {
            MAX_CONNECTIONS_PER_ADDRESS
        };
        let Some(mine) = by_address.take(ip, MAX_CONNECTIONS, each) else {
            debug!(%peer, "API: too many connections from there");
            continue;
        };
        let router = TowerToHyperService::new(router.clone());
        let service = service_fn(move |mut request: hyper::Request<hyper::body::Incoming>| {
            request.extensions_mut().insert(Peer(ip));
            router.call(request)
        });
        connections.spawn(async move {
            let _places = (place, mine);
            let result = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_TIMEOUT)
                .serve_connection(TokioIo::new(connection), service)
                .await;
            if let Err(e) = result {
                debug!(%peer, "API connection ended: {e}");
            }
        });
    }
}
