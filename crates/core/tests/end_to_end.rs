//! Real server and real clients over localhost UDP, without sound cards.

use std::{
    f32::consts::TAU,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc,
    },
    time::Duration,
};

use tokio::{sync::mpsc::Receiver, time::timeout};
use voxden_core::{
    capture::{Capture, Gate},
    identity::ClientIdentity,
    net::{connect, connect_speaking, ConnectError, ConnectOptions, Event, Session},
    playback::Mixer,
    room::Room,
};
use voxden_proto::{ClientMsg, RejectReason, ServerMsg, FRAME, OLDEST_PROTOCOL, PROTOCOL};
use voxden_server::{
    store::{self, Store},
    ChannelConfig, Config, Identity, Server,
};

struct TestServer {
    address: String,
    fingerprint: String,
}

fn start(password: &str, max_users: usize) -> TestServer {
    start_speaking(password, max_users, PROTOCOL)
}

fn start_speaking(password: &str, max_users: usize, newest: u8) -> TestServer {
    let config = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        password: password.into(),
        max_users,
        ..Config::default()
    };
    start_with(config, newest)
}

fn start_with(config: Config, newest: u8) -> TestServer {
    let store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
    start_with_store(config, store, newest)
}

fn start_with_store(config: Config, store: Store, newest: u8) -> TestServer {
    let identity = Identity::generate().unwrap();
    let fingerprint = identity.fingerprint();
    let server = Server::bind_speaking(&config, identity, store, newest).unwrap();
    let address = server.local_addr().unwrap().to_string();
    tokio::spawn(server.run());
    TestServer {
        address,
        fingerprint,
    }
}

impl TestServer {
    fn options(&self, nick: &str, password: &str) -> ConnectOptions {
        ConnectOptions {
            address: self.address.clone(),
            nick: nick.into(),
            password: password.into(),
            trusted: Some(self.fingerprint.clone()),
            identity: ClientIdentity::generate().unwrap(),
        }
    }

    async fn join(&self, nick: &str) -> (Session, Room, Receiver<Event>) {
        connect(&self.options(nick, "")).await.unwrap()
    }
}

async fn control(events: &mut Receiver<Event>) -> ServerMsg {
    loop {
        match timeout(Duration::from_secs(3), events.recv())
            .await
            .expect("no event")
        {
            // Comes with everybody and says nothing about who is where.
            Some(Event::Control(
                ServerMsg::About { .. } | ServerMsg::GroupLooks(_) | ServerMsg::Icons(_),
            )) => {}
            Some(Event::Control(msg)) => return msg,
            Some(Event::Voice(_)) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// Sends a tone for `frames` frames at real-time speed.
async fn talk(session: &Session, hz: f32, frames: usize) {
    let mut capture = Capture::new().unwrap();
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    for f in 0..frames + 10 {
        tick.tick().await;
        let samples: Vec<f32> = (0..FRAME)
            .map(|i| 0.4 * ((f * FRAME + i) as f32 * hz * TAU / 48_000.0).sin())
            .collect();
        let gate = Gate::PushToTalk {
            pressed: f < frames,
        };
        capture.push(&samples, gate, false, |seq, opus| {
            session.send_voice(seq, opus)
        });
    }
}

/// Plays everything received within `time` and returns the samples.
async fn listen(events: &mut Receiver<Event>, time: Duration) -> Vec<f32> {
    let mut mixer = Mixer::default();
    let mut out = Vec::new();
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    let end = tokio::time::Instant::now() + time;
    while tokio::time::Instant::now() < end {
        tokio::select! {
            Some(event) = events.recv() => if let Event::Voice(p) = event { mixer.push(p, 1.0); },
            _ = tick.tick() => out.extend((0..FRAME).map(|_| mixer.next_sample())),
        }
    }
    out
}

fn loud_seconds(pcm: &[f32]) -> f32 {
    let loud = pcm
        .chunks(FRAME)
        .filter(|f| f.iter().any(|s| s.abs() > 0.2))
        .count();
    loud as f32 * 0.02
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_teamspeak_3_password_opens_its_channel() {
    // What the import takes over from TeamSpeak 3 for "secret": its hash and the salt.
    let hex = "cff5663ce50baee80b32723033c7e6609bf20b52";
    let hash: [u8; 20] =
        std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap());
    let mut store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
    let locked = store.channels.iter().find(|c| !c.default).unwrap().id;
    store
        .change(|tx| store::set_ts3_password(tx, locked, &hash, b"test key pair"))
        .unwrap();
    let config = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..Config::default()
    };
    let server = start_with_store(config, store, PROTOCOL);
    let (me, _, mut events) = server.join("Me").await;

    me.join(locked, Some("wrong".into()));
    loop {
        match control(&mut events).await {
            ServerMsg::NeedPassword { channel, wrong } if channel == locked => {
                assert!(wrong);
                break;
            }
            ServerMsg::UserMoved { channel, .. } if channel == locked => panic!("let in"),
            _ => {}
        }
    }
    me.join(locked, Some("secret".into()));
    while !matches!(control(&mut events).await, ServerMsg::UserMoved { channel, .. } if channel == locked)
    {
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_reaches_only_the_same_channel() {
    let server = start("", 10);
    let (anna, room, _anna_events) = server.join("Anna").await;
    let (_ben, _, mut ben_events) = server.join("Ben").await;
    let (cleo, _, mut cleo_events) = server.join("Cleo").await;
    let other = room.channels[1].id;
    cleo.join(other, None);
    while !matches!(control(&mut cleo_events).await, ServerMsg::UserMoved { channel, .. } if channel == other)
    {
    }

    let time = Duration::from_millis(1800);
    let (_, ben_heard, cleo_heard) = tokio::join!(
        talk(&anna, 440.0, 50),
        listen(&mut ben_events, time),
        listen(&mut cleo_events, time)
    );

    let heard = loud_seconds(&ben_heard);
    assert!((0.9..1.4).contains(&heard), "Ben heard {heard} s of 1 s");
    let start = ben_heard.iter().position(|s| s.abs() > 0.2).unwrap() + FRAME * 5;
    let second = &ben_heard[start..start + 24_000];
    let hz = 2 * second
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    assert!(hz.abs_diff(440) < 15, "pitch {hz} Hz");
    assert_eq!(loud_seconds(&cleo_heard), 0.0, "Cleo is in another channel");
}

#[tokio::test(flavor = "multi_thread")]
async fn echo_channel_and_server_side_mute() {
    let server = start("", 10);
    let (me, room, mut events) = server.join("Me").await;
    let echo = room.channels.iter().find(|c| c.echo).unwrap().id;
    me.join(echo, None);
    control(&mut events).await;

    let time = Duration::from_millis(1000);
    let (_, heard) = tokio::join!(talk(&me, 440.0, 25), listen(&mut events, time));
    assert!(loud_seconds(&heard) > 0.4);

    me.set_status(true, false);
    control(&mut events).await;
    let (_, heard) = tokio::join!(talk(&me, 440.0, 25), listen(&mut events, time));
    assert_eq!(loud_seconds(&heard), 0.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn deafened_users_receive_nothing() {
    let server = start("", 10);
    let (anna, _, _anna_events) = server.join("Anna").await;
    let (ben, _, mut ben_events) = server.join("Ben").await;
    ben.set_status(true, true);
    control(&mut ben_events).await;
    let (_, heard) = tokio::join!(
        talk(&anna, 440.0, 20),
        listen(&mut ben_events, Duration::from_millis(800))
    );
    assert_eq!(loud_seconds(&heard), 0.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn login_rules() {
    let server = start("secret", 1);
    let refused =
        |r: Result<_, ConnectError>| r.map(|_: (Session, Room, Receiver<Event>)| ()).unwrap_err();

    let wrong = refused(connect(&server.options("A", "nope")).await);
    assert!(
        matches!(wrong, ConnectError::Rejected(RejectReason::WrongPassword)),
        "{wrong:?}"
    );
    let empty = refused(connect(&server.options("  ", "secret")).await);
    assert!(
        matches!(empty, ConnectError::Rejected(RejectReason::BadNickname)),
        "{empty:?}"
    );

    let first = connect(&server.options("A", "secret")).await.unwrap();
    let full = refused(connect(&server.options("B", "secret")).await);
    assert!(
        matches!(full, ConnectError::Rejected(RejectReason::ServerFull)),
        "{full:?}"
    );
    drop(first);
}

#[tokio::test(flavor = "multi_thread")]
async fn users_per_address_are_limited() {
    let config = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_users_per_address: 2,
        ..Config::default()
    };
    let server = start_with(config, PROTOCOL);
    let a = server.join("A").await;
    let b = server.join("B").await;
    let third = connect(&server.options("C", ""))
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(
            third,
            ConnectError::Rejected(RejectReason::TooManyFromAddress)
        ),
        "{third:?}"
    );
    assert!(third.is_temporary());
    drop(a);
    // The server notices the closed connection.
    let mut joined = None;
    for _ in 0..50 {
        if let Ok(c) = connect(&server.options("C", "")).await {
            joined = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(joined.is_some(), "a place became free");
    drop(b);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_wrong_passwords_lock_the_address() {
    let server = start("secret", 10);
    let attempt = |nick: &str, password: &str, newest: u8| {
        let options = server.options(nick, password);
        async move {
            connect_speaking(&options, newest)
                .await
                .map(|_| ())
                .unwrap_err()
        }
    };
    // Four at a time: the server keeps a wrong guess waiting for a second.
    for _ in 0..3 {
        let guesses = tokio::join!(
            attempt("X", "nope", PROTOCOL),
            attempt("X", "nope", PROTOCOL),
            attempt("X", "nope", PROTOCOL),
            attempt("X", "nope", PROTOCOL)
        );
        for e in [guesses.0, guesses.1, guesses.2, guesses.3] {
            assert!(
                matches!(
                    e,
                    ConnectError::Rejected(
                        RejectReason::WrongPassword | RejectReason::LockedOut(_)
                    )
                ),
                "{e:?}"
            );
        }
    }
    // Now even the right password waits.
    let locked = attempt("X", "secret", PROTOCOL).await;
    assert!(
        matches!(locked, ConnectError::Rejected(RejectReason::LockedOut(10))),
        "{locked:?}"
    );
    // A client of 0.5 hears it as a ban for a while.
    let old = attempt("X", "secret", 5).await;
    assert!(
        matches!(&old, ConnectError::Rejected(RejectReason::Banned(t)) if t.contains("10 min")),
        "{old:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_and_changed_fingerprints_stop_the_connection() {
    let server = start("", 10);
    for trusted in [None, Some("00".repeat(32))] {
        let options = ConnectOptions {
            trusted,
            ..server.options("A", "")
        };
        match connect(&options).await.map(|_| ()) {
            Err(ConnectError::Untrusted { fingerprint }) => {
                assert_eq!(fingerprint, server.fingerprint)
            }
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_leaving_and_duplicate_names() {
    let server = start("", 10);
    let (_anna, _, mut events) = server.join("Anna").await;
    let (second, room, _second_events) = server.join("Anna").await;
    assert_eq!(room.me().unwrap().nick, "Anna (2)");
    assert_eq!(room.users.len(), 2);
    assert!(matches!(control(&mut events).await, ServerMsg::UserJoined(u) if u.nick == "Anna (2)"));
    second.disconnect();
    assert!(
        matches!(control(&mut events).await, ServerMsg::UserLeft { id, .. } if id == room.my_id)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_knows_people_by_their_key() {
    let server = start("", 10);
    let options = server.options("Anna", "");
    let (first, room, _events) = connect(&options).await.unwrap();
    assert_eq!(&room.me().unwrap().uid, options.identity.uid());
    first.disconnect();
    let renamed = ConnectOptions {
        nick: "Other".into(),
        ..options.clone()
    };
    let (_again, room, _events) = connect(&renamed).await.unwrap();
    assert_eq!(&room.me().unwrap().uid, options.identity.uid());
    let (_ben, room, _events) = server.join("Ben").await;
    assert_ne!(&room.me().unwrap().uid, options.identity.uid());
}

#[tokio::test(flavor = "multi_thread")]
async fn versions_next_to_each_other_can_talk() {
    for (server_speaks, client_speaks) in [
        (PROTOCOL, OLDEST_PROTOCOL),
        (OLDEST_PROTOCOL, PROTOCOL),
        (OLDEST_PROTOCOL, OLDEST_PROTOCOL),
        (PROTOCOL, PROTOCOL - 1),
        (PROTOCOL - 1, PROTOCOL),
    ] {
        let server = start_speaking("", 10, server_speaks);
        let (new, room, _new_events) = server.join("New").await;
        assert_eq!(room.protocol, server_speaks);
        let options = server.options("Old", "");
        let old = connect_speaking(&options, client_speaks).await.unwrap();
        let (old, room, mut old_events) = old;
        assert_eq!(room.protocol, server_speaks.min(client_speaks));
        assert_eq!(room.users.len(), 2);
        let time = Duration::from_millis(800);
        let (_, heard) = tokio::join!(talk(&new, 440.0, 20), listen(&mut old_events, time));
        assert!(
            loud_seconds(&heard) > 0.3,
            "{server_speaks} {client_speaks}"
        );
        old.disconnect();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_protocol_version_is_named_as_the_reason() {
    let identity = Identity::generate().unwrap();
    let fingerprint = identity.fingerprint();
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![identity.cert], identity.key)
        .unwrap();
    tls.alpn_protocols = vec![b"voxden/1".to_vec()];
    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls).unwrap();
    let config = quinn::ServerConfig::with_crypto(std::sync::Arc::new(quic));
    let endpoint = quinn::Endpoint::server(config, "127.0.0.1:0".parse().unwrap()).unwrap();
    let address = endpoint.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Some(incoming) = endpoint.accept().await {
            let _ = incoming.await;
        }
    });
    let old = TestServer {
        address,
        fingerprint,
    };
    let result = connect(&old.options("A", "")).await.map(|_| ());
    assert!(
        matches!(result, Err(ConnectError::OtherVersion)),
        "{result:?}"
    );
}

/// Passes UDP between one client and the server, each way as much later as `delay_ms` says.
async fn slow_relay(server: &str, delay_ms: Arc<AtomicU64>) -> String {
    use tokio::{net::UdpSocket, sync::Mutex};
    let front = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let back = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let server: SocketAddr = server.parse().unwrap();
    let address = front.local_addr().unwrap().to_string();
    let client: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
    let pass = |from: Arc<UdpSocket>, to: Arc<UdpSocket>, upstream: bool| {
        let (client, delay_ms) = (client.clone(), delay_ms.clone());
        async move {
            let mut buffer = vec![0u8; 65_536];
            loop {
                let (size, sender) = from.recv_from(&mut buffer).await.unwrap();
                let target = if upstream {
                    *client.lock().await = Some(sender);
                    server
                } else {
                    match *client.lock().await {
                        Some(client) => client,
                        None => continue,
                    }
                };
                let (data, to) = (buffer[..size].to_vec(), to.clone());
                let delay = Duration::from_millis(delay_ms.load(Relaxed));
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let _ = to.send_to(&data, target).await;
                });
            }
        }
    };
    tokio::spawn(pass(front.clone(), back.clone(), true));
    tokio::spawn(pass(back, front, false));
    address
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_measures_the_real_ping() {
    let server = start("", 10);
    let delay_ms = Arc::new(AtomicU64::new(0));
    let address = slow_relay(&server.address, delay_ms.clone()).await;
    let options = ConnectOptions {
        address,
        ..server.options("Ann", "")
    };
    let (session, room, mut events) = connect(&options).await.unwrap();
    // The network gets slow only after the connection is made.
    tokio::time::sleep(Duration::from_secs(1)).await;
    delay_ms.store(100, Relaxed);
    // Talking, like a user who only sends voice and gets nothing back. QUIC smooths the
    // value, so it takes some seconds to get there.
    talk(&session, 440.0, 400).await;
    session.send(ClientMsg::GetStats(room.my_id));
    let stats = loop {
        if let ServerMsg::Stats(id, stats) = control(&mut events).await {
            assert_eq!(id, room.my_id);
            break stats;
        }
    };
    let client = session.ping().as_millis();
    eprintln!("client {client} ms, server {} ms", stats.ping_ms);
    assert!(client >= 180, "client measured {client} ms");
    // Before the fix the server stayed at the few milliseconds of the start.
    assert!(stats.ping_ms >= 150, "server measured {} ms", stats.ping_ms);
}
