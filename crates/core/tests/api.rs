//! The HTTP API next to real clients.

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::mpsc::Receiver,
    time::{timeout, Instant},
};
use voxden_core::{
    identity::ClientIdentity,
    net::{connect_speaking, ConnectOptions, Event, Session},
    room::Room,
};
use voxden_proto::{ChannelId, ChatTo, ClientMsg, ServerMsg, PROTOCOL};
use voxden_server::{store::Store, ChannelConfig, Config, Identity, Server};

const WAIT: Duration = Duration::from_secs(3);
const GUEST: u32 = 1;
const ADMIN: u32 = 3;
const LOBBY: ChannelId = 1;
const GAME: ChannelId = 2;

struct TestServer {
    address: String,
    api: SocketAddr,
    fingerprint: String,
    admin_key: String,
}

fn start() -> TestServer {
    start_with("", None)
}

/// `more`: lines for the configuration. In `dir` the server follows it.
fn start_with(more: &str, dir: Option<&Path>) -> TestServer {
    let text = config(&format!("api = \"127.0.0.1:0\"\n{more}"));
    if let Some(dir) = dir {
        std::fs::write(Config::path(dir), &text).unwrap();
    }
    let config = Config::parse(&text).unwrap();
    let identity = Identity::generate().unwrap();
    let fingerprint = identity.fingerprint();
    let mut store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
    let admin_key = store.first_key.take().unwrap();
    let mut server = Server::bind(&config, identity, store).unwrap();
    if let Some(dir) = dir {
        server.follow_config(dir);
    }
    let address = server.local_addr().unwrap().to_string();
    let api = server.api_addr().unwrap();
    tokio::spawn(server.run());
    TestServer {
        address,
        api,
        fingerprint,
        admin_key,
    }
}

fn config(more: &str) -> String {
    format!("name = \"Test\"\nbind = \"127.0.0.1:0\"\nmax_users = 64\n{more}")
}

struct Person {
    session: Arc<Session>,
    room: Room,
    events: Receiver<Event>,
}

impl Person {
    fn uid(&self) -> String {
        self.room.me().unwrap().uid.clone()
    }

    async fn until(&mut self, what: &str, check: impl Fn(&Room, &ServerMsg) -> bool) -> ServerMsg {
        loop {
            let event = timeout(WAIT, self.events.recv()).await;
            match event.unwrap_or_else(|_| panic!("{what} did not happen")) {
                Some(Event::Control(msg)) => {
                    self.room.apply(msg.clone());
                    if check(&self.room, &msg) {
                        return msg;
                    }
                }
                Some(Event::Voice(_)) => {}
                other => panic!("{what}: unexpected {other:?}"),
            }
        }
    }

    /// Whether any voice arrives within this time.
    async fn hears(&mut self, time: Duration) -> bool {
        let end = Instant::now() + time;
        while let Ok(event) = tokio::time::timeout_at(end, self.events.recv()).await {
            match event.expect("still connected") {
                Event::Voice(_) => return true,
                Event::Control(msg) => self.room.apply(msg),
                other => panic!("{other:?}"),
            }
        }
        false
    }

    /// Forgets the voice that is still on its way.
    async fn settle(&mut self) {
        self.hears(Duration::ZERO).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(event) = self.events.try_recv() {
            if let Event::Control(msg) = event {
                self.room.apply(msg);
            }
        }
    }
}

impl TestServer {
    async fn join_as(&self, nick: &str, identity: Arc<ClientIdentity>, protocol: u8) -> Person {
        let options = ConnectOptions {
            address: self.address.clone(),
            nick: nick.into(),
            password: String::new(),
            trusted: Some(self.fingerprint.clone()),
            identity,
        };
        let (session, room, events) = connect_speaking(&options, protocol).await.unwrap();
        Person {
            session: Arc::new(session),
            room,
            events,
        }
    }

    async fn join(&self, nick: &str) -> Person {
        let identity = ClientIdentity::generate().unwrap();
        self.join_as(nick, identity, PROTOCOL).await
    }

    async fn admin(&self) -> Person {
        let mut admin = self.join("Admin").await;
        admin
            .session
            .send(ClientMsg::UseKey(self.admin_key.clone()));
        let is_admin = |r: &Room, _: &ServerMsg| r.can("b_api_token_manage");
        admin.until("becoming admin", is_admin).await;
        admin
    }

    async fn token(&self, admin: &mut Person, group: u32) -> Program {
        let name = "Cup".into();
        admin
            .session
            .send(ClientMsg::CreateApiToken { name, group });
        let new = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::NewApiToken { .. });
        match admin.until("a token", new).await {
            ServerMsg::NewApiToken { token, .. } => Program {
                api: self.api,
                token,
            },
            other => panic!("{other:?}"),
        }
    }
}

/// Something that uses the API.
#[derive(Clone)]
struct Program {
    api: SocketAddr,
    token: String,
}

impl Program {
    async fn open(&self, method: &str, path: &str, body: &str) -> TcpStream {
        self.open_for("", method, path, body).await
    }

    /// `forwarded`: for whom a proxy asks.
    async fn open_for(&self, forwarded: &str, method: &str, path: &str, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(self.api).await.unwrap();
        let request = format!(
            "{method} /api/v1{path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\
             {forwarded}Authorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{body}",
            self.token,
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        stream
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let body = match body {
            Value::Null => String::new(),
            body => body.to_string(),
        };
        answer(self.open(method, path, &body).await).await
    }

    /// The status for somebody behind a proxy.
    async fn status_for(&self, address: &str) -> u16 {
        let forwarded = format!("X-Forwarded-For: {address}\r\n");
        answer(self.open_for(&forwarded, "GET", "/server", "").await)
            .await
            .0
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn events(&self) -> Events {
        let stream = self.open("GET", "/events", "").await;
        Events(BufReader::new(stream))
    }
}

async fn answer(mut stream: TcpStream) -> (u16, Value) {
    let mut answer = String::new();
    let read = stream.read_to_string(&mut answer);
    timeout(WAIT, read).await.unwrap().unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

struct Events(BufReader<TcpStream>);

impl Events {
    /// The next event, `None` at the end of the stream.
    async fn next(&mut self) -> Option<(String, Value)> {
        let mut name = String::new();
        loop {
            let mut line = String::new();
            let read = self.0.read_line(&mut line);
            if timeout(3 * WAIT, read).await.expect("an event").unwrap() == 0 {
                return None;
            }
            if let Some(event) = line.strip_prefix("event: ") {
                name = event.trim().into();
            } else if let Some(data) = line.strip_prefix("data: ") {
                return Some((name, serde_json::from_str(data.trim()).unwrap()));
            }
        }
    }

    async fn until(&mut self, wanted: &str) -> Value {
        loop {
            let (name, data) = self.next().await.expect("the stream goes on");
            if name == wanted {
                return data;
            }
        }
    }
}

/// Talks without end, as a client that does not care about being muted.
fn talk(person: &Person) -> tokio::task::JoinHandle<()> {
    let session = person.session.clone();
    tokio::spawn(async move {
        for seq in 0..u32::MAX {
            session.send_voice(seq, b"opus");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
}

#[tokio::test]
async fn a_coach_is_heard_only_during_the_timeout() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, ADMIN).await;
    let identity = ClientIdentity::generate().unwrap();
    let mut coach = server.join_as("Coach", identity.clone(), PROTOCOL).await;
    let mut player = server.join("Player").await;
    let mute = format!("/mutes/{}", coach.uid());
    let release = format!("{mute}/release");
    let talking = talk(&coach);
    assert!(player.hears(WAIT).await, "nobody is muted yet");

    let (status, body) = cup.call("PUT", &mute, json!({ "reason": "round" })).await;
    assert_eq!(
        (status, &body["by"], &body["nick"]),
        (200, &json!("Cup"), &json!("Coach"))
    );
    assert_eq!(body["released_seconds"], Value::Null);
    let muted = |r: &Room, _: &ServerMsg| r.server_mutes.contains_key(&r.my_id);
    coach.until("being muted", muted).await;
    assert_eq!(coach.room.mute_reason, "round");
    player.settle().await;
    assert_eq!(player.room.mute_reason, "", "only the coach is told why");
    assert!(!player.hears(Duration::from_millis(500)).await);

    // Timeout: the server ends it by itself.
    let (status, body) = cup.call("PUT", &release, json!({ "seconds": 1 })).await;
    assert_eq!((status, &body["released_seconds"]), (200, &json!(1)));
    assert!(player.hears(Duration::from_millis(500)).await);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    player.settle().await;
    assert!(!player.hears(Duration::from_millis(500)).await, "over");

    // The program can also end it early, by releasing or muting.
    let live = json!({ "reason": "Match is live" });
    for (method, path, body) in [("DELETE", &release, Value::Null), ("PUT", &mute, live)] {
        cup.call("PUT", &release, json!({ "seconds": 60 })).await;
        assert!(player.hears(Duration::from_millis(500)).await);
        assert_eq!(cup.call(method, path, body).await.0, 200);
        player.settle().await;
        assert!(!player.hears(Duration::from_millis(500)).await, "{method}");
    }

    // The reason comes first, then the mute.
    let new = |r: &Room, _: &ServerMsg| {
        r.mute_reason == "Match is live" && r.server_mutes.contains_key(&r.my_id)
    };
    coach.until("the new reason", new).await;

    // Connecting again or another channel does not help.
    talking.abort();
    coach.session.disconnect();
    player
        .until("the coach leaving", |_, m| {
            matches!(m, ServerMsg::UserLeft { .. })
        })
        .await;
    let mut coach = server.join_as("Other name", identity, PROTOCOL).await;
    assert!(!coach.room.me().unwrap().can_talk);
    coach.until("why, also after connecting again", new).await;
    let talking = talk(&coach);
    player.settle().await;
    assert!(!player.hears(Duration::from_millis(500)).await);
    for person in [&coach, &player] {
        person.session.join(GAME, None);
    }
    let me = player.room.my_id;
    let moved = move |r: &Room, _: &ServerMsg| r.user(me).is_some_and(|u| u.channel == GAME);
    player.until("the other channel", moved).await;
    player.settle().await;
    assert!(!player.hears(Duration::from_millis(500)).await);

    assert_eq!(cup.call("DELETE", &mute, Value::Null).await.0, 204);
    assert!(player.hears(WAIT).await, "lifted");
    let lifted = |r: &Room, _: &ServerMsg| !r.server_mutes.contains_key(&r.my_id);
    coach.until("the end of the mute", lifted).await;
    assert_eq!(coach.room.mute_reason, "");
    assert_eq!(
        cup.call("PUT", &release, json!({ "seconds": 9 })).await.0,
        404
    );
    talking.abort();
}

#[tokio::test]
async fn a_mute_can_come_first_and_end_by_itself() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, ADMIN).await;
    let identity = ClientIdentity::generate().unwrap();
    let old = server.join_as("Coach", identity.clone(), 8).await;
    let mute = format!("/mutes/{}", old.uid());
    old.session.disconnect();
    assert_eq!(cup.call("PUT", &mute, json!({ "seconds": 2 })).await.0, 200);
    // Clients of an older protocol know it from the right to talk.
    let mut coach = server.join_as("Coach", identity, 8).await;
    assert!(!coach.room.me().unwrap().can_talk);
    coach
        .until("the end", |r, _| r.me().is_some_and(|me| me.can_talk))
        .await;
    assert_eq!(cup.get("/mutes").await, json!([]));

    for (path, body) in [
        ("/mutes/coach", json!({})),
        (mute.as_str(), json!({ "secs": 5 })),
        (mute.as_str(), json!({ "seconds": 0 })),
    ] {
        assert_eq!(cup.call("PUT", path, body).await.0, 400);
    }
}

#[tokio::test]
async fn a_locked_player_stays_in_the_team_channel() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, ADMIN).await;
    let site = server.token(&mut admin, GUEST).await;
    let identity = ClientIdentity::generate().unwrap();
    let mut player = server.join_as("Player", identity.clone(), PROTOCOL).await;
    let id = player.room.my_id;
    let path = format!("/locks/{}", player.uid());
    let lock = json!({ "channel": GAME });
    assert_eq!(site.call("PUT", &path, lock.clone()).await.0, 403);
    let nowhere = json!({ "channel": 99 });
    assert_eq!(cup.call("PUT", &path, nowhere).await.0, 404);
    let mut events = cup.events().await;
    let (status, body) = cup.call("PUT", &path, lock.clone()).await;
    assert_eq!((status, &body["channel"]), (200, &json!(GAME)));
    let locks = events.until("locks_changed").await;
    assert_eq!(locks["locks"][0]["nick"], json!("Player"));
    player
        .until("the lock", |r, _| r.server_locks.contains_key(&r.my_id))
        .await;
    assert_eq!(player.room.me().unwrap().channel, GAME, "moved there");

    // No way out: not alone, not with the help of others.
    player.session.join(LOBBY, None);
    let refused = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Notice { good: false, .. });
    player.until("a refusal", refused).await;
    for msg in [
        ClientMsg::Move {
            user: id,
            channel: LOBBY,
        },
        ClientMsg::KickFromChannel {
            user: id,
            reason: String::new(),
        },
    ] {
        admin.session.send(msg);
        admin.until("a refusal", refused).await;
    }
    let to = json!({ "channel": LOBBY });
    let there = format!("/users/{id}/move");
    assert_eq!(cup.call("POST", &there, to.clone()).await.0, 409);
    assert_eq!(
        cup.get(&format!("/users/{id}")).await["channel"],
        json!(GAME)
    );

    // Connecting again leads back, also with an older client.
    for protocol in [PROTOCOL, 8] {
        player.session.disconnect();
        events.until("user_left").await;
        player = server.join_as("Other", identity.clone(), protocol).await;
        assert_eq!(player.room.me().unwrap().channel, GAME);
        events.until("user_joined").await;
    }

    // Lifted, then for a while only, then together with the channel.
    assert_eq!(cup.call("DELETE", &path, Value::Null).await.0, 204);
    let there = format!("/users/{}/move", player.room.my_id);
    assert_eq!(cup.call("POST", &there, to.clone()).await.0, 204);
    let short = json!({ "channel": GAME, "seconds": 1 });
    assert_eq!(cup.call("PUT", &path, short).await.0, 200);
    assert_eq!(cup.call("POST", &there, to.clone()).await.0, 409);
    tokio::time::sleep(Duration::from_millis(2300)).await;
    assert_eq!(cup.call("POST", &there, to).await.0, 204);
    assert_eq!(cup.call("PUT", &path, lock).await.0, 200);
    let channel = format!("/channels/{GAME}");
    assert_eq!(cup.call("DELETE", &channel, Value::Null).await.0, 204);
    assert_eq!(cup.get("/locks").await, json!([]));
    let user = cup.get(&format!("/users/{}", player.room.my_id)).await;
    assert_eq!(user["channel"], json!(LOBBY));
}

#[tokio::test]
async fn channels_and_users() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, ADMIN).await;
    let mut ann = server.join("Ann").await;
    let id = ann.room.my_id;

    let info = cup.get("/server").await;
    assert_eq!(
        (&info["users"], &info["protocol"]),
        (&json!(2), &json!(PROTOCOL))
    );
    let groups = cup.get("/groups").await;
    let is_admin = json!({ "id": ADMIN, "kind": "server", "name": "Admin", "default": false });
    assert!(groups.as_array().unwrap().contains(&is_admin));
    let users = cup.get("/users").await;
    assert_eq!(users[0]["groups"], json!([ADMIN]));
    let user = cup.get(&format!("/users/{id}")).await;
    assert_eq!(
        (&user["nick"], &user["uid"]),
        (&json!("Ann"), &json!(ann.uid()))
    );

    let team = json!({ "name": "Team A", "password": "x", "max_users": 6 });
    let (status, team) = cup.call("POST", "/channels", team).await;
    assert_eq!((status, &team["has_password"]), (201, &json!(true)));
    let path = format!("/channels/{}", team["id"]);
    let order = |all: Value| {
        let all = all.as_array().unwrap().iter();
        all.map(|c| c["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(cup.get("/channels").await).last().unwrap(), "Team A");
    let change = json!({ "topic": "Map 1", "after": LOBBY });
    let (status, team) = cup.call("PATCH", &path, change).await;
    assert_eq!(status, 200, "{team}");
    assert_eq!(
        (&team["topic"], &team["max_users"]),
        (&json!("Map 1"), &json!(6))
    );
    assert_eq!(team["has_password"], json!(true), "it stays");
    assert_eq!(order(cup.get("/channels").await)[1], "Team A");

    let to = json!({ "channel": team["id"] });
    let (status, _) = cup.call("POST", &format!("/users/{id}/move"), to).await;
    assert_eq!(status, 204);
    let moved = ann.until("being moved", |_, m| {
        matches!(m, ServerMsg::UserMoved { .. })
    });
    let ServerMsg::UserMoved { by, .. } = moved.await else {
        unreachable!()
    };
    assert_eq!(by.as_deref(), Some("Cup"));

    let kick = format!("/users/{id}/kick");
    assert_eq!(
        cup.call("POST", &kick, json!({ "from": "channel" }))
            .await
            .0,
        204
    );
    assert_eq!(
        cup.get(&format!("/users/{id}")).await["channel"],
        json!(LOBBY)
    );
    assert_eq!(
        cup.call("POST", &kick, json!({ "from": "server" })).await.0,
        204
    );
    assert_eq!(
        cup.call("POST", &kick, json!({ "from": "server" })).await.0,
        404
    );

    assert_eq!(cup.call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(cup.call("DELETE", &path, Value::Null).await.0, 404);
    assert_eq!(cup.call("PUT", "/users", Value::Null).await.0, 405);
    assert_eq!(cup.call("GET", "/nothing", Value::Null).await.0, 404);

    // A client cannot use the number behind a token as if somebody were connected.
    let token_user = (1 << 31) | 1;
    for msg in [
        ClientMsg::GetStats(token_user),
        ClientMsg::Say {
            to: ChatTo::User(token_user),
            text: "hello".into(),
        },
        ClientMsg::KickFromServer {
            user: token_user,
            reason: String::new(),
        },
        ClientMsg::MuteUser(token_user),
        ClientMsg::GetMembers,
    ] {
        admin.session.send(msg);
    }
    let members = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Members(_));
    let ServerMsg::Members(members) = admin.until("the members", members).await else {
        unreachable!()
    };
    assert!(members.iter().all(|m| m.nick != "Cup"));
}

#[tokio::test]
async fn only_programs_mute_for_everybody() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, ADMIN).await;
    let ann = server.join("Ann").await;
    let id = ann.room.my_id;
    admin.session.send(ClientMsg::MuteUser(id));
    let refused = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Notice { .. });
    admin.until("the refusal", refused).await;
    assert_eq!(cup.get("/mutes").await, json!([]));

    // But an admin can help if a program left somebody muted.
    let mute = format!("/mutes/{}", ann.uid());
    assert_eq!(cup.call("PUT", &mute, json!({})).await.0, 200);
    let muted = move |r: &Room, _: &ServerMsg| r.server_mutes.contains_key(&id);
    admin.until("the mute", muted).await;
    admin.session.send(ClientMsg::UnmuteUser(id));
    let lifted = move |r: &Room, _: &ServerMsg| !r.server_mutes.contains_key(&id);
    admin.until("the end", lifted).await;
    assert_eq!(cup.get("/mutes").await, json!([]));
}

#[tokio::test]
async fn a_token_can_do_what_its_group_can_until_it_is_revoked() {
    let server = start();
    let mut admin = server.admin().await;
    let ann = server.join("Ann").await;
    let site = server.token(&mut admin, GUEST).await;
    let mute = format!("/mutes/{}", ann.uid());
    let kick = format!("/users/{}/kick", ann.room.my_id);
    assert_eq!(site.get("/users").await.as_array().unwrap().len(), 2);
    assert_eq!(site.call("PUT", &mute, json!({})).await.0, 403);
    assert_eq!(
        site.call("POST", &kick, json!({ "from": "server" }))
            .await
            .0,
        403
    );
    let channel = json!({ "name": "Mine" });
    assert_eq!(site.call("POST", "/channels", channel).await.0, 403);

    // Guests cannot read messages, and are not told about each other's.
    let mut events = site.events().await;
    assert_eq!(events.next().await.unwrap().0, "snapshot");
    ann.session.send(ClientMsg::Say {
        to: ChatTo::Channel,
        text: "secret".into(),
    });
    ann.session.set_status(true, false);
    let (name, data) = events.next().await.unwrap();
    assert_eq!(
        (name.as_str(), &data["user"]["microphone_muted"]),
        ("user_changed", &json!(true))
    );

    let wrong = Program {
        token: "voxden_wrong".into(),
        ..site.clone()
    };
    assert_eq!(wrong.call("GET", "/users", Value::Null).await.0, 401);

    // Only those with the right to manage tokens get to them.
    ann.session.send(ClientMsg::CreateApiToken {
        name: "Mine".into(),
        group: GUEST,
    });
    ann.session.send(ClientMsg::DeleteApiToken(1));
    admin.session.send(ClientMsg::GetApiTokens);
    let list = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::ApiTokens { .. });
    let ServerMsg::ApiTokens { address, tokens } = admin.until("the tokens", list).await else {
        unreachable!()
    };
    assert_eq!(address, Some(server.api.to_string()));
    assert_eq!(
        (tokens.len(), tokens[0].by.as_str(), tokens[0].group),
        (1, "Admin", None)
    );
    assert_eq!(site.call("GET", "/users", Value::Null).await.0, 200);

    admin.session.send(ClientMsg::DeleteApiToken(tokens[0].id));
    while events.next().await.is_some() {}
    assert_eq!(site.call("GET", "/users", Value::Null).await.0, 401);
}

#[tokio::test]
async fn events_and_messages_in_channels() {
    let server = start();
    let mut admin = server.admin().await;
    assert!(!admin.room.api_reads_chat);
    let cup = server.token(&mut admin, ADMIN).await;
    admin.until("being told", |r, _| r.api_reads_chat).await;
    let mut events = cup.events().await;
    let (name, start) = events.next().await.unwrap();
    assert_eq!(
        (name.as_str(), &start["users"][0]["nick"]),
        ("snapshot", &json!("Admin"))
    );

    let mut ann = server.join("Ann").await;
    ann.until("being told", |r, _| r.api_reads_chat).await;
    let joined = events.until("user_joined").await;
    assert_eq!(joined["user"]["uid"], json!(ann.uid()));

    let say = |to, text: &str| {
        let text = text.into();
        ann.session.send(ClientMsg::Say { to, text });
    };
    // What two people write to each other is none of the program's business.
    say(ChatTo::User(admin.room.my_id), "private");
    say(ChatTo::Channel, "!ready");
    let message = events.until("message").await;
    assert_eq!(
        (&message["text"], &message["channel"]),
        (&json!("!ready"), &json!(LOBBY))
    );
    assert_eq!(message["from"]["uid"], json!(ann.uid()));

    cup.call("PUT", &format!("/mutes/{}", ann.uid()), json!({}))
        .await;
    let mutes = events.until("mutes_changed").await;
    assert_eq!(mutes["mutes"][0]["nick"], json!("Ann"));
    let changed = events.until("user_changed").await;
    assert_eq!(
        (
            &changed["user"]["can_talk"],
            &changed["user"]["server_muted"]
        ),
        (&json!(false), &json!(true))
    );
    ann.session.disconnect();
    let left = events.until("user_left").await;
    assert_eq!(
        (&left["why"], &left["user"]["nick"]),
        (&json!("left"), &json!("Ann"))
    );
}

#[tokio::test]
async fn too_many_requests_are_refused() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, GUEST).await;
    let mut refused = 0;
    for _ in 0..200 {
        refused += u32::from(cup.call("GET", "/server", Value::Null).await.0 == 429);
    }
    assert!(refused > 0);
}

#[tokio::test]
async fn wrong_tokens_are_slowed_down_but_never_a_valid_one() {
    let server = start();
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, GUEST).await;
    let guess = Program {
        token: "voxden_wrong".into(),
        ..cup.clone()
    };
    for i in 0..10 {
        assert_eq!(guess.status_for("198.51.100.1").await, 401, "{i}");
    }
    assert_eq!(guess.status_for("198.51.100.1").await, 429);
    // Made up by the client in front of its real address.
    assert_eq!(guess.status_for("192.0.2.1, 198.51.100.1").await, 429);
    assert_eq!(guess.status_for("198.51.100.2").await, 401);
    assert_eq!(cup.status_for("198.51.100.1").await, 200);
}

#[tokio::test]
async fn only_allowed_addresses_get_in() {
    let server = start_with("api_allow = [\"203.0.113.7\", \"2001:db8::/64\"]", None);
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, GUEST).await;
    assert_eq!(cup.status_for("203.0.113.7").await, 200);
    assert_eq!(cup.status_for("2001:db8::5").await, 200);
    assert_eq!(cup.status_for("198.51.100.1").await, 403);
    assert_eq!(cup.status_for("203.0.113.7, 198.51.100.1").await, 403);
    // The proxy does not say for whom it asks.
    assert_eq!(cup.call("GET", "/server", Value::Null).await.0, 403);
}

#[tokio::test]
async fn nobody_is_believed_who_is_no_proxy() {
    let lines = "api_allow = [\"203.0.113.7\"]\napi_proxy = [\"192.0.2.1\"]";
    let server = start_with(lines, None);
    let mut admin = server.admin().await;
    let cup = server.token(&mut admin, GUEST).await;
    assert_eq!(cup.status_for("203.0.113.7").await, 403);
}

#[tokio::test]
async fn one_address_cannot_take_all_connections() {
    let server = start_with("api_proxy = []", None);
    let mut open = Vec::new();
    for _ in 0..40 {
        open.push(TcpStream::connect(server.api).await.unwrap());
    }
    let mut closed = 0;
    for mut stream in open {
        let read = timeout(Duration::from_millis(100), stream.read_u8()).await;
        closed += u32::from(read.is_ok());
    }
    assert_eq!(closed, 8);
}

#[tokio::test]
async fn the_api_follows_the_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with("", Some(dir.path()));
    let mut admin = server.admin().await;
    let mut cup = server.token(&mut admin, GUEST).await;
    let mut events = cup.events().await;
    events.until("snapshot").await;
    let write = |lines: &str| std::fs::write(Config::path(dir.path()), config(lines)).unwrap();
    let on = |api: SocketAddr| async move { TcpStream::connect(api).await.is_ok() };
    let wait = Duration::from_secs(3);

    // A mistake changes nothing.
    write("api = \"127.0.0.1:0\"\napi_allow = [\"nonsense\"]");
    tokio::time::sleep(wait).await;
    assert_eq!(cup.call("GET", "/server", Value::Null).await.0, 200);

    // Off: open streams end as well, and nobody leaves the server.
    write("");
    tokio::time::sleep(wait).await;
    assert!(!on(cup.api).await);
    assert!(events.next().await.is_none());

    // On again, now only for one address.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    cup.api = free.local_addr().unwrap();
    drop(free);
    write(&format!(
        "api = \"{}\"\napi_allow = [\"203.0.113.7\"]",
        cup.api
    ));
    tokio::time::sleep(wait).await;
    assert_eq!(cup.status_for("203.0.113.7").await, 200);
    assert_eq!(cup.status_for("198.51.100.1").await, 403);
    let users = 1;
    assert_eq!(admin.room.users.len(), users);
    admin.settle().await;
    assert_eq!(admin.room.users.len(), users);
}

#[tokio::test]
async fn a_token_ends_by_itself() {
    let server = start();
    let mut admin = server.admin().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let create = |until| ClientMsg::CreateApiTokenUntil {
        name: "Cup".into(),
        group: ADMIN,
        until,
    };
    // Over before it begins: no token.
    admin.session.send(create(now - 1));
    let refused = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Notice { .. });
    admin.until("a refusal", refused).await;

    let end = now + 3;
    admin.session.send(create(end));
    let new = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::NewApiToken { .. });
    let ServerMsg::NewApiToken { token, .. } = admin.until("a token", new).await else {
        unreachable!()
    };
    let cup = Program {
        api: server.api,
        token,
    };
    let ends = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::ApiTokenEnds(_));
    let told = admin.until("the end", ends).await;
    assert_eq!(told, ServerMsg::ApiTokenEnds(vec![(1, end)]));
    admin.until("being told", |r, _| r.api_reads_chat).await;
    let mut events = cup.events().await;
    assert_eq!(cup.call("GET", "/users", Value::Null).await.0, 200);

    // Long, as the clock of a virtual machine may be set back in between.
    // Nobody can read along any more, the stream ends and the token is like a revoked one.
    timeout(4 * WAIT, async {
        while admin.room.api_reads_chat {
            match admin.events.recv().await.unwrap() {
                Event::Control(msg) => admin.room.apply(msg),
                other => panic!("{other:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(cup.call("GET", "/users", Value::Null).await.0, 401);
    while events.next().await.is_some() {}

    // An older client sees it without its end.
    admin.session.send(ClientMsg::GetApiTokens);
    let list = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::ApiTokens { .. });
    let ServerMsg::ApiTokens { tokens, .. } = admin.until("the tokens", list).await else {
        unreachable!()
    };
    assert_eq!(tokens.len(), 1);
    let old = server.join_as("Old", ClientIdentity::generate().unwrap(), 9);
    assert_eq!(old.await.room.protocol, 9);
}
