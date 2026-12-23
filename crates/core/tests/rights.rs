//! What the server allows and refuses, over real connections.

use std::{sync::Arc, time::Duration};

use tokio::{sync::mpsc::Receiver, time::timeout};
use voxden_core::{
    identity::ClientIdentity,
    net::{connect, connect_speaking, ConnectError, ConnectOptions, End, Event, Session},
    room::Room,
};
use voxden_proto::{
    icon_id, ChannelSpec, ChatTo, ClientMsg, GroupId, GroupKind, RejectReason, RightsOf, ServerMsg,
    UserId, Value, MAX_AVATAR_BYTES,
};
use voxden_server::{store::Store, ChannelConfig, Config, Identity, Server};

struct TestServer {
    address: String,
    fingerprint: String,
    admin_key: String,
}

fn start(password: &str) -> TestServer {
    let config = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        password: password.into(),
        ..Config::default()
    };
    let identity = Identity::generate().unwrap();
    let fingerprint = identity.fingerprint();
    let mut store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
    let admin_key = store.first_key.take().unwrap();
    let server = Server::bind(&config, identity, store).unwrap();
    let address = server.local_addr().unwrap().to_string();
    tokio::spawn(server.run());
    TestServer {
        address,
        fingerprint,
        admin_key,
    }
}

struct Person {
    session: Session,
    room: Room,
    events: Receiver<Event>,
    options: ConnectOptions,
}

impl Person {
    fn id(&self) -> UserId {
        self.room.my_id
    }

    fn send(&self, msg: ClientMsg) {
        self.session.send(msg);
    }

    /// Takes over messages until one fits.
    async fn until(&mut self, what: &str, check: impl Fn(&Room, &ServerMsg) -> bool) -> ServerMsg {
        loop {
            let event = timeout(Duration::from_secs(3), self.events.recv()).await;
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

    async fn refused(&mut self) -> String {
        let answer = self.until("a refusal", |_, m| matches!(m, ServerMsg::Notice { .. }));
        match answer.await {
            ServerMsg::Notice { good: false, text } => text,
            other => panic!("{other:?}"),
        }
    }

    async fn end(&mut self) -> End {
        loop {
            match timeout(Duration::from_secs(3), self.events.recv()).await {
                Ok(Some(Event::Disconnected(end))) => return end,
                Ok(Some(_)) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    fn group(&self, name: &str, kind: GroupKind) -> GroupId {
        let mut groups = self.room.groups.iter();
        groups
            .find(|g| g.name == name && g.kind == kind)
            .unwrap()
            .id
    }
}

impl TestServer {
    async fn try_join(
        &self,
        nick: &str,
        password: &str,
        identity: Arc<ClientIdentity>,
    ) -> Result<Person, ConnectError> {
        let options = ConnectOptions {
            address: self.address.clone(),
            nick: nick.into(),
            password: password.into(),
            trusted: Some(self.fingerprint.clone()),
            identity,
        };
        let (session, room, events) = connect(&options).await?;
        Ok(Person {
            session,
            room,
            events,
            options,
        })
    }

    async fn join(&self, nick: &str) -> Person {
        let identity = ClientIdentity::generate().unwrap();
        self.try_join(nick, "", identity).await.unwrap()
    }

    async fn admin(&self) -> Person {
        let mut admin = self.join("Admin").await;
        admin.send(ClientMsg::UseKey(self.admin_key.clone()));
        admin
            .until("becoming admin", |r, _| r.can("b_client_ban_create"))
            .await;
        admin
    }
}

fn spec(name: &str) -> ChannelSpec {
    ChannelSpec {
        name: name.into(),
        ..ChannelSpec::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn guests_can_do_nothing_to_others() {
    let server = start("");
    let mut guest = server.join("Guest").await;
    let mut other = server.join("Other").await;
    let target = other.id();
    let uid = other.options.identity.uid().clone();
    let admins = guest.group("Admin", GroupKind::Server);
    let reason = String::new;
    let mine = guest.options.identity.uid().clone();
    let value = Some(Value {
        value: 100,
        ..Value::default()
    });
    for msg in [
        ClientMsg::KickFromServer {
            user: target,
            reason: reason(),
        },
        ClientMsg::Ban {
            user: target,
            seconds: 1,
            address: false,
            reason: reason(),
        },
        ClientMsg::Move {
            user: target,
            channel: 2,
        },
        ClientMsg::GetBans,
        ClientMsg::Unban(1),
        ClientMsg::CreateChannel(spec("New")),
        ClientMsg::CreateChannel(ChannelSpec {
            temporary: true,
            ..spec("New")
        }),
        ClientMsg::EditChannel(2, spec("New")),
        ClientMsg::DeleteChannel(2),
        ClientMsg::SetMember {
            uid: uid.clone(),
            group: admins,
            channel: 0,
            member: true,
        },
        ClientMsg::SetMember {
            uid: mine.clone(),
            group: admins,
            channel: 0,
            member: true,
        },
        ClientMsg::SetMember {
            uid: mine.clone(),
            group: guest.group("Channel Admin", GroupKind::Channel),
            channel: 1,
            member: true,
        },
        ClientMsg::CreateGroup {
            kind: GroupKind::Server,
            name: "Mine".into(),
            like: Some(admins),
        },
        ClientMsg::RenameGroup(admins, "Hacked".into()),
        ClientMsg::DeleteGroup(admins),
        ClientMsg::GetRights(RightsOf::Group(admins)),
        ClientMsg::SetRight(RightsOf::Person(mine), "i_client_ban_power".into(), value),
        ClientMsg::SetRight(RightsOf::Channel(1), "i_client_ban_power".into(), value),
        ClientMsg::UseKey("AAAAA-AAAAA-AAAAA-AAAAA".into()),
        ClientMsg::CreateKey(admins),
        ClientMsg::DeleteAvatar(target),
        ClientMsg::AddIcon(vec![0; 16]),
        ClientMsg::DeleteIcon(100),
    ] {
        let shown = format!("{msg:?}");
        guest.send(msg);
        let text = guest.refused().await;
        assert!(!text.is_empty(), "{shown}");
        assert!(!text.contains("see its log"), "{shown}");
    }
    while let Ok(event) = other.events.try_recv() {
        // Both told their programs when they came, and got the looks of the groups; nobody
        // else noticed anything.
        let is_about = matches!(
            event,
            Event::Control(
                ServerMsg::About { .. } | ServerMsg::GroupLooks(_) | ServerMsg::Icons(_)
            )
        );
        assert!(is_about, "{event:?}");
    }
    other.session.join(2, None);
    let moved = |r: &Room, _: &ServerMsg| r.me().unwrap().channel == 2;
    other.until("joining", moved).await;
}

fn say(to: ChatTo, text: &str) -> ClientMsg {
    let text = text.into();
    ClientMsg::Say { to, text }
}

fn right(on: RightsOf, name: &str, value: i32) -> ClientMsg {
    let value = Value {
        value,
        ..Value::default()
    };
    ClientMsg::SetRight(on, name.into(), Some(value))
}

impl Person {
    async fn hears(&mut self) -> (UserId, ChatTo, String) {
        let said = self.until("a message", |_, m| matches!(m, ServerMsg::Said { .. }));
        match said.await {
            ServerMsg::Said { from, to, text } => (from, to, text),
            _ => unreachable!(),
        }
    }

    async fn not_said(&mut self) -> String {
        let answer = self.until("a refusal", |_, m| matches!(m, ServerMsg::NotSaid { .. }));
        match answer.await {
            ServerMsg::NotSaid { why, .. } => why,
            _ => unreachable!(),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_reach_those_they_are_for() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    let mut ben = server.join("Ben").await;
    let mut cleo = server.join("Cleo").await;
    cleo.session.join(2, None);
    cleo.until("moving", |r, _| r.me().unwrap().channel == 2)
        .await;

    // Each one gets the messages in this order, so a wrong one would show up.
    ann.send(say(ChatTo::User(ben.id()), "only you"));
    ann.send(say(ChatTo::Channel, " to\nthe\u{202e} channel "));
    for person in [&mut ann, &mut ben] {
        let (from, to, text) = person.hears().await;
        assert!(matches!(to, ChatTo::User(_)));
        assert_eq!(text, "only you");
        let (other, to, text) = person.hears().await;
        assert_eq!(
            (from, to, text.as_str()),
            (other, ChatTo::Channel, "to the channel")
        );
    }
    ann.send(say(ChatTo::Server, "x"));
    assert!(ann.not_said().await.contains("right"));
    ann.send(say(ChatTo::User(ann.id()), "x"));
    assert!(ann.not_said().await.contains("you"));
    ann.send(say(ChatTo::User(999), "x"));
    assert!(ann.not_said().await.contains("left"));

    assert_eq!(admin.hears().await.2, "to the channel");
    admin.send(say(ChatTo::Server, "to all"));
    for person in [&mut admin, &mut ann, &mut ben, &mut cleo] {
        let (_, to, text) = person.hears().await;
        assert_eq!((to, text.as_str()), (ChatTo::Server, "to all"));
    }

    // Only so many at once, but nobody is thrown out.
    for i in 0..20 {
        cleo.send(say(ChatTo::Channel, &i.to_string()));
    }
    assert!(cleo.not_said().await.contains("too much"));
    ann.send(say(ChatTo::User(cleo.id()), "still there?"));
    cleo.until(
        "a message",
        |_, m| matches!(m, ServerMsg::Said { text, .. } if text == "still there?"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rights_for_messages_and_pokes() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    admin.until("Ann joining", |r, _| r.users.len() == 2).await;
    let poke = |user| ClientMsg::Poke {
        user,
        text: "hey".into(),
    };
    ann.send(poke(admin.id()));
    let poked = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Poked { .. });
    let poked = admin.until("a poke", poked).await;
    let expected = ServerMsg::Poked {
        from: ann.id(),
        text: "hey".into(),
    };
    assert_eq!(poked, expected);

    let uid = admin.options.identity.uid().clone();
    for name in [
        "i_client_needed_poke_power",
        "i_client_needed_private_textmessage_power",
    ] {
        admin.send(right(RightsOf::Person(uid.clone()), name, 75));
    }
    let guests = admin.group("Guest", GroupKind::Server);
    let name = "b_client_channel_textmessage_send";
    admin.send(right(RightsOf::Group(guests), name, 0));
    ann.until("losing the right", |r, _| !r.can(name)).await;
    ann.send(poke(admin.id()));
    assert!(ann.refused().await.contains("right"));
    ann.send(say(ChatTo::User(admin.id()), "x"));
    assert!(ann.not_said().await.contains("right"));
    ann.send(say(ChatTo::Channel, "x"));
    assert!(ann.not_said().await.contains("right"));

    for _ in 0..4 {
        admin.send(poke(ann.id()));
    }
    let refused = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Notice { good: false, text } if text.contains("too much"));
    admin.until("a refusal", refused).await;

    // -1 takes it away even from those who reach people without any number.
    admin.send(right(RightsOf::Group(guests), "i_client_poke_power", -1));
    let gone = |r: &Room, _: &ServerMsg| r.right("i_client_poke_power") < 0;
    ann.until("losing the power", gone).await;
    let ben = server.join("Ben").await;
    ann.send(poke(ben.id()));
    assert!(ann.refused().await.contains("right"));
}

#[tokio::test(flavor = "multi_thread")]
async fn being_away_is_seen_by_all() {
    let server = start("");
    let mut ann = server.join("Ann").await;
    let id = ann.id();
    ann.send(ClientMsg::SetAway(Some("lunch".into())));
    let is = |text: Option<&'static str>| {
        move |r: &Room, _: &ServerMsg| r.away.get(&id).map(String::as_str) == text
    };
    ann.until("being away", is(Some("lunch"))).await;
    let mut ben = server.join("Ben").await;
    ben.until("learning it later", is(Some("lunch"))).await;
    ann.send(ClientMsg::SetAway(Some(String::new())));
    ben.until("no reason", is(Some(""))).await;
    ann.send(ClientMsg::SetAway(None));
    ben.until("being back", is(None)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn old_clients_never_see_what_they_do_not_know() {
    let server = start("");
    let mut ann = server.join("Ann").await;
    ann.send(ClientMsg::SetAway(Some("lunch".into())));
    let options = ConnectOptions {
        nick: "Old".into(),
        identity: ClientIdentity::generate().unwrap(),
        ..ann.options.clone()
    };
    let (session, room, events) = connect_speaking(&options, 2).await.unwrap();
    let mut old = Person {
        session,
        room,
        events,
        options,
    };
    assert!(!old.room.has_chat());
    let id = old.id();
    let marked = move |r: &Room, _: &ServerMsg| r.cannot_chat.contains(&id);
    ann.until("marking the old one", marked).await;
    let mut ben = server.join("Ben").await;
    ben.until("learning it later", marked).await;

    ann.send(say(ChatTo::User(id), "hello"));
    assert!(ann.not_said().await.contains("old version"));
    ann.send(ClientMsg::Poke {
        user: id,
        text: String::new(),
    });
    assert!(ann.refused().await.contains("old version"));
    ann.send(say(ChatTo::Channel, "hello"));
    ann.send(ClientMsg::SetAway(None));
    ann.hears().await;
    // Dropped on this side already, so the connection survives.
    old.send(say(ChatTo::Channel, "hello"));
    old.session.set_status(true, false);
    loop {
        match timeout(Duration::from_secs(3), old.events.recv()).await {
            Ok(Some(Event::Control(ServerMsg::UserStatus { .. }))) => break,
            Ok(Some(Event::Control(msg))) => assert!(msg.since() <= 2, "{msg:?}"),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn kick_ban_and_unban() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    admin.until("Ann joining", |r, _| r.users.len() == 2).await;

    ann.session.join(2, None);
    ann.until("joining", |r, _| r.me().unwrap().channel == 2)
        .await;
    admin.send(ClientMsg::KickFromChannel {
        user: ann.id(),
        reason: "wrong room".into(),
    });
    let kicked = ann
        .until("the kick", |r, _| r.me().unwrap().channel == 1)
        .await;
    assert!(
        matches!(kicked, ServerMsg::UserMoved { by: Some(by), kicked: Some(why), .. }
            if by == "Admin" && why == "wrong room")
    );

    admin.send(ClientMsg::KickFromServer {
        user: ann.id(),
        reason: "bye".into(),
    });
    assert_eq!(
        ann.end().await,
        End::Removed("Admin kicked you: bye".into())
    );

    let identity = ann.options.identity.clone();
    let mut ann = server.try_join("Ann", "", identity.clone()).await.unwrap();
    admin
        .until("Ann coming back", |r, _| r.users.len() == 2)
        .await;
    admin.send(ClientMsg::Ban {
        user: ann.id(),
        seconds: 0,
        address: false,
        reason: "spam".into(),
    });
    assert_eq!(
        ann.end().await,
        End::Removed("Admin banned you: spam".into())
    );
    let again = server.try_join("Renamed", "", identity.clone()).await;
    assert!(matches!(
        again.map(|_| ()),
        Err(ConnectError::Rejected(RejectReason::Banned(text))) if text == ": spam"
    ));

    admin.send(ClientMsg::GetBans);
    let bans = admin.until("the bans", |_, m| matches!(m, ServerMsg::Bans(_)));
    let ServerMsg::Bans(bans) = bans.await else {
        unreachable!()
    };
    assert_eq!((bans.len(), bans[0].nick.as_str()), (1, "Ann"));
    admin.send(ClientMsg::Unban(bans[0].id));
    let none = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Bans(b) if b.is_empty());
    admin.until("lifting the ban", none).await;
    server.try_join("Ann", "", identity).await.unwrap();

    // Not even other admins of the same rank are out of reach, but nobody is above.
    let own = admin.id();
    admin.send(ClientMsg::KickFromChannel {
        user: own,
        reason: String::new(),
    });
    assert!(admin.refused().await.contains("first channel"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_banned_address_keeps_new_identities_out() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    let mut ben = server.join("Ben").await;
    admin.until("both joining", |r, _| r.users.len() == 3).await;

    admin.send(ClientMsg::Ban {
        user: ann.id(),
        seconds: 3600,
        address: true,
        reason: "spam".into(),
    });
    assert_eq!(
        ann.end().await,
        End::Removed("Admin banned you: spam".into())
    );
    // Others at the same address stay, but nobody new gets in from there.
    ben.until("Ann leaving", |r, _| r.users.len() == 2).await;
    let identity = ClientIdentity::generate().unwrap();
    let other = server.try_join("Other", "", identity.clone()).await;
    assert!(matches!(
        other.map(|_| ()),
        Err(ConnectError::Rejected(RejectReason::Banned(text))) if text == ": spam"
    ));

    admin.send(ClientMsg::GetBans);
    let bans = admin.until("the bans", |_, m| matches!(m, ServerMsg::Bans(_)));
    let ServerMsg::Bans(bans) = bans.await else {
        unreachable!()
    };
    assert_eq!(bans.len(), 1);
    admin.send(ClientMsg::Unban(bans[0].id));
    let none = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Bans(b) if b.is_empty());
    admin.until("lifting the ban", none).await;
    server.try_join("Other", "", identity).await.unwrap();
    let identity = ann.options.identity.clone();
    server.try_join("Ann", "", identity).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn channels_with_passwords_limits_and_owners() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;

    admin.send(ClientMsg::CreateChannel(ChannelSpec {
        password: Some("sesame".into()),
        max_users: 1,
        after: 1,
        ..spec(" Secret\n ")
    }));
    let created = |r: &Room, _: &ServerMsg| r.channels.iter().any(|c| c.name == "Secret");
    ann.until("the new channel", created).await;
    assert_eq!(ann.room.channels[1].name, "Secret");
    let secret = ann.room.channels[1].id;
    for (password, wrong) in [(None, false), (Some("open".to_string()), true)] {
        ann.session.join(secret, password);
        let asked = ann.until("asking for the password", |_, m| {
            matches!(m, ServerMsg::NeedPassword { .. })
        });
        assert_eq!(
            asked.await,
            ServerMsg::NeedPassword {
                channel: secret,
                wrong
            }
        );
    }
    ann.session.join(secret, Some("sesame".into()));
    ann.until("joining", |r, _| r.me().unwrap().channel == secret)
        .await;
    let mut ben = server.join("Ben").await;
    ben.session.join(secret, Some("sesame".into()));
    assert!(ben.refused().await.contains("full"));
    // Admins need neither the password nor a free place.
    admin.session.join(secret, None);
    admin
        .until("joining", |r, _| r.me().unwrap().channel == secret)
        .await;

    // Members can make temporary channels and own them.
    let members = admin.group("Member", GroupKind::Server);
    admin.send(ClientMsg::SetMember {
        uid: ben.options.identity.uid().clone(),
        group: members,
        channel: 0,
        member: true,
    });
    ben.until("becoming a member", |r, _| {
        r.can("b_channel_create_temporary")
    })
    .await;
    ben.send(ClientMsg::CreateChannel(ChannelSpec {
        temporary: true,
        ..spec("Ben's")
    }));
    ben.until("being admin there", |r, _| r.can("b_channel_modify_name"))
        .await;
    let room = ben.room.me().unwrap().channel;
    assert_eq!(ben.room.channel(room).unwrap().name, "Ben's");
    ben.send(ClientMsg::EditChannel(
        room,
        ChannelSpec {
            temporary: true,
            ..spec("Ben's room")
        },
    ));
    ben.until("renaming", |r, _| {
        r.channel(room).is_some_and(|c| c.name == "Ben's room")
    })
    .await;
    ben.send(ClientMsg::EditChannel(secret, spec("Mine")));
    ben.refused().await;
    ben.session.join(1, None);
    ben.until("the empty channel vanishing", |r, _| {
        r.channel(room).is_none()
    })
    .await;

    // Users are not lost with their channel.
    admin.send(ClientMsg::DeleteChannel(secret));
    ann.until("being in the first channel", |r, _| {
        r.channel(secret).is_none() && r.me().unwrap().channel == 1
    })
    .await;
    admin.send(ClientMsg::DeleteChannel(1));
    assert!(admin.refused().await.contains("start"));
}

#[tokio::test(flavor = "multi_thread")]
async fn channels_inside_of_channels() {
    let server = start("");
    let mut admin = server.admin().await;
    admin.send(ClientMsg::CreateChannel(ChannelSpec {
        parent: 2,
        ..spec("Inner")
    }));
    admin
        .until("the channel", |r, _| r.channels.len() == 5)
        .await;
    assert_eq!(admin.room.channels[2].name, "Inner");
    assert_eq!(admin.room.depth(&admin.room.channels[2]), 1);
    let inner = admin.room.channels[2].id;
    admin.send(ClientMsg::EditChannel(
        2,
        ChannelSpec {
            parent: inner,
            ..spec("Game 1")
        },
    ));
    assert!(admin.refused().await.contains("inside itself"));
    admin.send(ClientMsg::EditChannel(
        inner,
        ChannelSpec {
            after: 4,
            ..spec("Inner")
        },
    ));
    admin
        .until("moving it out", |r, _| {
            r.channels.last().unwrap().id == inner && r.channels.last().unwrap().parent == 0
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn talk_power_decides_who_is_heard() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    admin.until("Ann joining", |r, _| r.users.len() == 2).await;
    admin.send(ClientMsg::EditChannel(
        1,
        ChannelSpec {
            needed_talk_power: 10,
            default: true,
            ..spec("Lobby")
        },
    ));
    ann.until("silence", |r, _| !r.me().unwrap().can_talk).await;
    admin
        .until("silence", |r, _| r.users.iter().any(|u| !u.can_talk))
        .await;
    assert!(admin.room.me().unwrap().can_talk);
    ann.session.send_voice(1, b"voice");
    admin.session.send_voice(1, b"voice");
    let heard = async {
        loop {
            match ann.events.recv().await {
                Some(Event::Voice(p)) => return p.sender,
                Some(_) => {}
                None => panic!("disconnected"),
            }
        }
    };
    let sender = timeout(Duration::from_secs(3), heard).await.unwrap();
    assert_eq!(sender, admin.id());
    let quiet = timeout(Duration::from_millis(300), async {
        loop {
            if let Some(Event::Voice(_)) = admin.events.recv().await {
                return;
            }
        }
    });
    assert!(quiet.await.is_err(), "Ann was heard");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_hands_out_more_than_allowed() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    admin.send(ClientMsg::CreateGroup {
        kind: GroupKind::Server,
        name: "Helper".into(),
        like: None,
    });
    let exists = |r: &Room, _: &ServerMsg| r.groups.iter().any(|g| g.name == "Helper");
    admin.until("the group", exists).await;
    let helper = admin.group("Helper", GroupKind::Server);
    // Enough to change low groups, but not to hand out the ban right.
    for (name, value) in [
        ("i_group_modify_power", 50),
        ("i_permission_modify_power", 50),
        ("i_group_member_add_power", 50),
        ("b_virtualserver_servergroup_create", 1),
        ("i_needed_modify_power_channel_create_temporary", 50),
    ] {
        let value = Some(Value {
            value,
            ..Value::default()
        });
        admin.send(ClientMsg::SetRight(
            RightsOf::Group(helper),
            name.into(),
            value,
        ));
        admin
            .until(name, |_, m| {
                matches!(m, ServerMsg::Rights(_, list) if list.iter().any(|(n, _)| n == name))
            })
            .await;
    }
    admin.send(ClientMsg::SetMember {
        uid: ann.options.identity.uid().clone(),
        group: helper,
        channel: 0,
        member: true,
    });
    ann.until("becoming a helper", |r, _| {
        r.right("i_group_modify_power") == 50
    })
    .await;

    ann.send(ClientMsg::CreateGroup {
        kind: GroupKind::Server,
        name: "Friends".into(),
        like: None,
    });
    let exists = |r: &Room, _: &ServerMsg| r.groups.iter().any(|g| g.name == "Friends");
    ann.until("her group", exists).await;
    let friends = ann.group("Friends", GroupKind::Server);
    let value = Some(Value {
        value: 1,
        ..Value::default()
    });
    let set = |group, name: &str| ClientMsg::SetRight(RightsOf::Group(group), name.into(), value);
    ann.send(set(friends, "b_client_ban_create"));
    assert!(ann.refused().await.contains("hand out"));
    ann.send(set(helper, "b_channel_create_temporary"));
    ann.refused().await;
    ann.send(ClientMsg::CreateGroup {
        kind: GroupKind::Server,
        name: "Admins too".into(),
        like: Some(ann.group("Admin", GroupKind::Server)),
    });
    ann.refused().await;
    ann.send(set(friends, "b_no_such_right"));
    ann.refused().await;
    ann.send(set(friends, "b_channel_create_temporary"));
    ann.send(ClientMsg::GetRights(RightsOf::Group(friends)));
    assert!(ann.refused().await.contains("right to do that"));
    admin.send(ClientMsg::GetRights(RightsOf::Group(friends)));
    admin
        .until("the right", |_, m| {
            matches!(m, ServerMsg::Rights(_, list)
                if list.iter().any(|(n, _)| n == "b_channel_create_temporary"))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn admins_do_not_need_the_server_password() {
    let server = start("secret");
    let identity = ClientIdentity::generate().unwrap();
    let mut admin = server
        .try_join("A", "secret", identity.clone())
        .await
        .unwrap();
    admin.send(ClientMsg::UseKey(server.admin_key.clone()));
    admin
        .until("becoming admin", |r, _| r.can("b_client_ban_create"))
        .await;
    server.try_join("B", "", identity).await.unwrap();

    // A key for a friend.
    let members = admin.group("Member", GroupKind::Server);
    admin.send(ClientMsg::CreateKey(members));
    let key = admin.until("the key", |_, m| matches!(m, ServerMsg::NewKey { .. }));
    let ServerMsg::NewKey { key, .. } = key.await else {
        unreachable!()
    };
    let other = ClientIdentity::generate().unwrap();
    let mut ann = server.try_join("Ann", "secret", other).await.unwrap();
    ann.send(ClientMsg::UseKey(key));
    ann.until("becoming a member", |r, _| {
        r.me().unwrap().groups == [members]
    })
    .await;

    // Strangers at the same address guess until it is locked; known people still get in.
    let guess = || server.try_join("X", "nope", ClientIdentity::generate().unwrap());
    for _ in 0..3 {
        let (a, b, c, d) = tokio::join!(guess(), guess(), guess(), guess());
        assert!([a, b, c, d].iter().all(Result::is_err));
    }
    let stranger = ClientIdentity::generate().unwrap();
    let locked = server.try_join("Y", "secret", stranger).await;
    assert!(
        matches!(
            locked,
            Err(ConnectError::Rejected(RejectReason::LockedOut(_)))
        ),
        "{:?}",
        locked.map(|_| ())
    );
    let ann_identity = ann.options.identity.clone();
    drop(ann);
    server
        .try_join("Ann", "secret", ann_identity)
        .await
        .unwrap();
}

fn picture(fill: u8) -> Vec<u8> {
    let mut data = vec![fill; MAX_AVATAR_BYTES];
    data[..3].copy_from_slice(b"\xff\xd8\xff");
    data
}

#[tokio::test]
async fn profile_pictures() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    let id = ann.id();
    ann.send(ClientMsg::SetAvatar(Some(b"<svg>".to_vec())));
    assert!(ann.refused().await.contains("not a picture"));
    ann.send(ClientMsg::SetAvatar(Some(picture(1))));
    let has = |room: &Room, _: &ServerMsg| room.avatars.contains_key(&id);
    ann.until("my own picture", has).await;
    admin.until("a picture", has).await;

    // Those who come later learn about it, and the picture outlives the connection.
    let mut ben = server.join("Ben").await;
    ben.until("the picture from before", has).await;
    ann.session.disconnect();
    ben.until("leaving", |r, _| r.user(id).is_none()).await;
    assert!(ben.room.avatars.is_empty());
    let options = &ann.options;
    let again = server.try_join("Anna", "", options.identity.clone()).await;
    let mut ann = again.unwrap();
    let id = ann.id();
    let has = |room: &Room, _: &ServerMsg| room.avatars.contains_key(&id);
    ben.until("the picture after coming back", has).await;
    ben.send(ClientMsg::GetAvatar(id));
    let answer = ben.until("the file", |_, m| matches!(m, ServerMsg::Avatar { .. }));
    let ServerMsg::Avatar { hash, data } = answer.await else {
        unreachable!()
    };
    assert_eq!((&hash, data), (&ben.room.avatars[&id], picture(1)));

    // Only admins remove pictures of others, and they can forbid them.
    ben.send(ClientMsg::DeleteAvatar(id));
    assert!(ben.refused().await.contains("right"));
    admin.until("the new Ann", has).await;
    admin.send(ClientMsg::DeleteAvatar(id));
    let gone = |room: &Room, m: &ServerMsg| {
        matches!(m, ServerMsg::HasAvatar { hash: None, .. }) && room.avatars.is_empty()
    };
    ben.until("no picture", gone).await;
    ann.until("no picture of mine", gone).await;
    let told = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Notice { text, .. } if text.ends_with("removed your profile picture"));
    ann.until("being told", told).await;
    let guests = RightsOf::Group(admin.group("Guest", GroupKind::Server));
    for (largest, why) in [(1000, "1000 bytes"), (0, "right")] {
        admin.send(right(
            guests.clone(),
            "i_client_max_avatar_filesize",
            largest,
        ));
        let name = "i_client_max_avatar_filesize";
        ann.until("the new limit", |r, _| r.right(name) == largest)
            .await;
        ann.send(ClientMsg::SetAvatar(Some(picture(2))));
        assert!(ann.refused().await.contains(why));
    }
}

#[tokio::test]
async fn details_of_connections() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    let (me, other) = (ann.id(), admin.id());
    let version = env!("CARGO_PKG_VERSION");
    let knows =
        |id| move |r: &Room, _: &ServerMsg| r.about.get(&id).is_some_and(|a| a.0 == version);
    ann.until("the program of the admin", knows(other)).await;
    admin.until("the program of Ann", knows(me)).await;

    // Four voice packets arrive, the one in between got lost.
    for seq in [0, 1, 3, 4] {
        ann.session.send_voice(seq, b"x");
    }
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let is_stats = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::Stats(..));
    let is_lost = |_: &Room, m: &ServerMsg| matches!(m, ServerMsg::LostPackets { .. });
    for asker in [&mut ann, &mut admin] {
        asker.send(ClientMsg::GetStats(me));
        let lost = asker.until("the lost packets", is_lost).await;
        let ServerMsg::LostPackets { id, from_user, .. } = lost else {
            unreachable!()
        };
        assert_eq!((id, from_user.lost, from_user.all), (me, 1, 5));
        let ServerMsg::Stats(id, stats) = asker.until("numbers", is_stats).await else {
            unreachable!()
        };
        assert_eq!(id, me);
        assert!(stats.connected_seconds >= 1 && stats.idle_seconds >= 1);
        assert_eq!(stats.from_user.loss, 2000);
        assert!(stats.from_user.bytes > 100 && stats.to_user.packets > 1);
        assert_eq!(stats.address.as_deref(), Some("127.0.0.1"), "own or admin");
    }
    ann.send(ClientMsg::GetStats(other));
    let ServerMsg::Stats(_, stats) = ann.until("numbers", is_stats).await else {
        unreachable!()
    };
    assert_eq!(stats.address, None, "addresses are for admins");
    assert!(stats.idle_seconds >= 1, "asking for numbers is no activity");
}

#[tokio::test]
async fn versions_before_profiles() {
    let server = start("");
    let mut ann = server.join("Ann").await;
    ann.send(ClientMsg::SetAvatar(Some(picture(1))));
    for (protocol, version) in [(2, "0.2"), (3, "0.3")] {
        let options = ConnectOptions {
            nick: version.into(),
            identity: ClientIdentity::generate().unwrap(),
            ..ann.options.clone()
        };
        let (session, room, mut events) = connect_speaking(&options, protocol).await.unwrap();
        let id = room.my_id;
        let known = move |r: &Room, _: &ServerMsg| r.about.get(&id).is_some_and(|a| a.0 == version);
        ann.until("the version of an old client", known).await;
        // It is not told about pictures and programs, and cannot break the connection.
        session.send(ClientMsg::GetStats(id));
        session.send(ClientMsg::GetAvatar(ann.id()));
        session.send(ClientMsg::GetIcon(100));
        tokio::time::sleep(Duration::from_millis(200)).await;
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Control(msg) => assert!(msg.since() <= protocol, "{msg:?}"),
                other => panic!("{other:?}"),
            }
        }
        session.disconnect();
    }
}

/// A PNG header of 16×16 pixels; the server reads no further.
fn icon(fill: u8) -> Vec<u8> {
    let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10".to_vec();
    data.extend([fill; 40]);
    data
}

#[tokio::test]
async fn icons_and_looks_of_groups() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    let admins = admin.group("Admin", GroupKind::Server);
    // New servers show the shield of the client by the admins.
    let shield = |r: &Room| r.looks.get(&admins).map(|l| l.icon);
    ann.until("the looks", |r, _| shield(r) == Some(100)).await;
    let other = admin.id();
    let is_admin =
        move |r: &Room, _: &ServerMsg| r.user(other).is_some_and(|u| u.groups == [admins]);
    ann.until("the admin", is_admin).await;
    let me = ann.room.user(other).unwrap().clone();
    assert_eq!(ann.room.shown_groups(&me)[0].1.icon, 100);

    ann.send(ClientMsg::AddIcon(icon(1)));
    assert!(ann.refused().await.contains("right"));
    admin.send(ClientMsg::AddIcon(b"<svg>".to_vec()));
    assert!(admin.refused().await.contains("PNG"));
    admin.send(ClientMsg::AddIcon(icon(1)));
    let id = icon_id(&icon(1));
    ann.until("the new icon", |r, _| r.icons == [id]).await;
    ann.send(ClientMsg::GetIcon(id));
    let file = ann.until("the file", |_, m| matches!(m, ServerMsg::Icon { .. }));
    assert_eq!(file.await, ServerMsg::Icon { id, data: icon(1) });

    // The look of a group is a right of it, as in TeamSpeak 3.
    let group = RightsOf::Group(admins);
    admin.send(right(group.clone(), "i_icon_id", id as i32));
    admin.send(right(group, "i_group_show_name_in_tree", 1));
    let looks = |r: &Room| r.looks.get(&admins).map(|l| (l.icon, l.show_name));
    ann.until("the new look", |r, _| looks(r) == Some((id, 1)))
        .await;
    assert_eq!(ann.room.shown_nick(&me), "[Admin] Admin");

    admin.send(ClientMsg::DeleteIcon(id));
    ann.until("the icon gone", |r, _| r.icons.is_empty()).await;
}

#[tokio::test]
async fn the_picture_of_the_server() {
    let server = start("");
    let mut admin = server.admin().await;
    let mut ann = server.join("Ann").await;
    let set = |picture: Option<&[u8]>, link: &str| ClientMsg::SetBanner {
        picture: picture.map(Into::into),
        link: link.into(),
    };
    let first = icon(1);
    ann.send(set(Some(&first), ""));
    assert!(ann.refused().await.contains("right"));
    ann.send(ClientMsg::DeleteBanner);
    assert!(ann.refused().await.contains("right"));
    admin.send(set(None, "https://example.org"));
    assert!(admin.refused().await.contains("no picture yet"));
    admin.send(set(Some(b"<svg>"), ""));
    assert!(admin.refused().await.contains("not a picture"));
    admin.send(set(Some(&first), "file:///etc/passwd"));
    assert!(admin.refused().await.contains("https://"));

    admin.send(set(Some(&first), ""));
    ann.until("the picture", |r, _| r.banner.is_some()).await;
    admin.send(set(None, "https://example.org"));
    ann.until("the link", |r, _| r.banner_link == "https://example.org")
        .await;
    ann.send(ClientMsg::GetBanner);
    let file = ann.until("the file", |_, m| matches!(m, ServerMsg::Banner { .. }));
    let ServerMsg::Banner { hash, data } = file.await else {
        unreachable!()
    };
    assert_eq!((Some(hash), data), (ann.room.banner.clone(), first));

    // Who comes later gets it too.
    let mut ben = server.join("Ben").await;
    ben.until("the picture", |r, _| r.banner == ann.room.banner)
        .await;
    admin.send(ClientMsg::DeleteBanner);
    ann.until("no picture", |r, _| {
        r.banner.is_none() && r.banner_link.is_empty()
    })
    .await;
}

async fn members_of(admin: &mut Person) -> Vec<voxden_proto::Member> {
    admin.send(ClientMsg::GetMembers);
    let answer = admin.until("the members", |_, m| matches!(m, ServerMsg::Members(_)));
    match answer.await {
        ServerMsg::Members(list) => list,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn a_member_who_lost_their_identity_gets_a_key() {
    let server = start("");
    let mut admin = server.admin().await;
    let ann = server.join("Ann").await;
    let members = admin.group("Member", GroupKind::Server);
    admin.send(ClientMsg::SetMember {
        uid: ann.options.identity.uid().clone(),
        group: members,
        channel: 0,
        member: true,
    });
    let ann_id = ann.id();
    admin
        .until("Ann a member", |r, _| {
            r.users
                .iter()
                .any(|u| u.id == ann_id && u.groups == [members])
        })
        .await;

    let found = members_of(&mut admin).await;
    let entry = found.iter().find(|m| m.nick == "Ann").unwrap().clone();
    assert!(entry.online && !entry.waiting);
    assert_eq!(entry.groups, [members]);

    // While she is here her identity works, so there is no key.
    admin.send(ClientMsg::CreateMemberKey(entry.person));
    assert!(admin.refused().await.contains("connected"));

    // Guests may neither see the list nor make keys.
    let mut bob = server.join("Bob").await;
    bob.send(ClientMsg::GetMembers);
    bob.refused().await;
    bob.send(ClientMsg::CreateMemberKey(entry.person));
    bob.refused().await;

    // Ann's PC breaks: she is gone, with her identity.
    ann.session.disconnect();
    drop(ann);
    admin
        .until("Ann gone", |r, _| !r.users.iter().any(|u| u.id == ann_id))
        .await;
    let found = members_of(&mut admin).await;
    assert!(!found.iter().find(|m| m.nick == "Ann").unwrap().online);

    admin.send(ClientMsg::CreateMemberKey(entry.person));
    let key = match admin
        .until("the key", |_, m| matches!(m, ServerMsg::MemberKey { .. }))
        .await
    {
        ServerMsg::MemberKey { nick, key } => {
            assert_eq!(nick, "Ann");
            key
        }
        _ => unreachable!(),
    };
    let mut new_ann = server.join("Ann").await;
    new_ann.send(ClientMsg::UseKey(key.clone()));
    new_ann
        .until("Ann a member again", |r, _| {
            r.me().unwrap().groups == [members]
        })
        .await;
    // Used once, and the old identity counts no more.
    let found = members_of(&mut admin).await;
    assert_eq!(found.iter().filter(|m| m.nick == "Ann").count(), 1);
    assert!(found.iter().find(|m| m.nick == "Ann").unwrap().online);
    bob.send(ClientMsg::UseKey(key));
    bob.refused().await;
}

#[tokio::test]
async fn a_member_key_gives_no_more_than_its_maker_could() {
    let server = start("");
    let mut admin = server.admin().await;
    let admin_entry = {
        admin.send(ClientMsg::GetMembers);
        match admin
            .until("the members", |_, m| matches!(m, ServerMsg::Members(_)))
            .await
        {
            ServerMsg::Members(list) => list.into_iter().find(|m| m.nick == "Admin").unwrap(),
            _ => unreachable!(),
        }
    };
    // A helper who may make keys, but only add people to low groups.
    let mut ann = server.join("Ann").await;
    admin.send(ClientMsg::CreateGroup {
        kind: GroupKind::Server,
        name: "Helper".into(),
        like: None,
    });
    let exists = |r: &Room, _: &ServerMsg| r.groups.iter().any(|g| g.name == "Helper");
    admin.until("the group", exists).await;
    let helper = admin.group("Helper", GroupKind::Server);
    for (name, value) in [
        ("b_virtualserver_token_add", 1),
        ("i_group_member_add_power", 10),
    ] {
        let value = Some(Value {
            value,
            ..Value::default()
        });
        admin.send(ClientMsg::SetRight(
            RightsOf::Group(helper),
            name.into(),
            value,
        ));
        admin
            .until(name, |_, m| {
                matches!(m, ServerMsg::Rights(_, list) if list.iter().any(|(n, _)| n == name))
            })
            .await;
    }
    admin.send(ClientMsg::SetMember {
        uid: ann.options.identity.uid().clone(),
        group: helper,
        channel: 0,
        member: true,
    });
    ann.until("becoming a helper", |r, _| {
        r.can("b_virtualserver_token_add")
    })
    .await;
    admin.session.disconnect();
    // The admin is away, but Ann cannot make herself one with the admin's key.
    let gone = admin_entry.person;
    tokio::time::sleep(Duration::from_millis(300)).await;
    ann.send(ClientMsg::CreateMemberKey(gone));
    assert!(ann.refused().await.contains("right"));
}

#[tokio::test]
async fn groups_and_bans_of_members_who_are_away() {
    let server = start("");
    let mut admin = server.admin().await;
    let ann = server.join("Ann").await;
    let members = admin.group("Member", GroupKind::Server);
    let admins = admin.group("Admin", GroupKind::Server);
    admin.send(ClientMsg::SetMember {
        uid: ann.options.identity.uid().clone(),
        group: members,
        channel: 0,
        member: true,
    });
    let ann_id = ann.id();
    admin
        .until("Ann a member", |r, _| {
            r.users
                .iter()
                .any(|u| u.id == ann_id && u.groups == [members])
        })
        .await;
    let identity = ann.options.identity.clone();
    ann.session.disconnect();
    drop(ann);
    admin
        .until("Ann gone", |r, _| !r.users.iter().any(|u| u.id == ann_id))
        .await;
    let person = members_of(&mut admin)
        .await
        .into_iter()
        .find(|m| m.nick == "Ann")
        .unwrap()
        .person;
    let groups_of_ann = |list: &[voxden_proto::Member]| {
        list.iter()
            .find(|m| m.nick == "Ann")
            .unwrap()
            .groups
            .clone()
    };

    // Guests can neither change her groups nor ban her.
    let mut bob = server.join("Bob").await;
    bob.send(ClientMsg::SetMemberGroup {
        person,
        group: admins,
        member: true,
    });
    bob.refused().await;
    bob.send(ClientMsg::BanMember {
        person,
        seconds: 0,
        reason: String::new(),
    });
    bob.refused().await;

    // The admin can, and gets the new list back.
    admin.send(ClientMsg::SetMemberGroup {
        person,
        group: admins,
        member: true,
    });
    let changed = admin.until(
        "the new list",
        |_, m| matches!(m, ServerMsg::Members(list) if list.iter().any(|m| m.groups.len() == 2)),
    );
    let ServerMsg::Members(list) = changed.await else {
        unreachable!()
    };
    assert_eq!(groups_of_ann(&list), [members, admins]);

    // Admins ignore bans, so banning her now would do nothing.
    admin.send(ClientMsg::BanMember {
        person,
        seconds: 0,
        reason: String::new(),
    });
    assert!(admin.refused().await.contains("despite bans"));
    admin.send(ClientMsg::SetMemberGroup {
        person,
        group: admins,
        member: false,
    });
    let changed = admin.until("the new list", |_, m| {
        matches!(m, ServerMsg::Members(list) if list.iter().any(|m| m.nick == "Ann" && m.groups.len() == 1))
    });
    let ServerMsg::Members(list) = changed.await else {
        unreachable!()
    };
    assert_eq!(groups_of_ann(&list), [members]);

    // Channel groups belong to a channel and are not changed here.
    let channel_group = admin.group("Guest", GroupKind::Channel);
    admin.send(ClientMsg::SetMemberGroup {
        person,
        group: channel_group,
        member: true,
    });
    assert!(admin.refused().await.contains("server groups"));

    admin.send(ClientMsg::BanMember {
        person,
        seconds: 0,
        reason: "spam".into(),
    });
    let after = admin
        .until("the answer to the ban", |_, m| {
            matches!(m, ServerMsg::Members(_) | ServerMsg::Notice { .. })
        })
        .await;
    assert!(matches!(after, ServerMsg::Members(_)), "{after:?}");
    let again = server.try_join("Ann", "", identity).await;
    assert!(matches!(
        again.map(|_| ()),
        Err(ConnectError::Rejected(RejectReason::Banned(text))) if text == ": spam"
    ));

    // Nobody bans themselves by mistake.
    let own = members_of(&mut admin)
        .await
        .into_iter()
        .find(|m| m.nick == "Admin")
        .unwrap()
        .person;
    admin.send(ClientMsg::BanMember {
        person: own,
        seconds: 0,
        reason: String::new(),
    });
    assert!(admin.refused().await.contains("you"));
}
