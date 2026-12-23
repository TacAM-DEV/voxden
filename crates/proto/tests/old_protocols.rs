//! Programs that speak protocol 2 (VoxDen 0.2), 3 (0.3), 4 (0.4) and 9 (0.10) are still out there.
//! These are the messages as 0.2.1, 0.3.0, 0.4.0 and 0.10.0 wrote them; if one of them changes, old and new versions
//! misunderstand each other. Add new things as new messages at the end of the enums instead.

use serde::{de::DeserializeOwned, Serialize};
use voxden_proto::*;

fn client() -> Vec<ClientMsg> {
    let text = String::from;
    let spec = ChannelSpec {
        parent: 1,
        after: 2,
        name: text("n"),
        topic: text("t"),
        description: text("d"),
        password: Some(text("p")),
        max_users: 3,
        needed_talk_power: -4,
        temporary: true,
        default: false,
    };
    let value = Value {
        value: 75,
        negate: true,
        skip: false,
    };
    vec![
        ClientMsg::Hello {
            nick: text("Ann"),
            password: text("pw"),
        },
        ClientMsg::Join {
            channel: 2,
            password: Some(text("x")),
        },
        ClientMsg::SetStatus {
            muted: true,
            deafened: false,
        },
        ClientMsg::KickFromChannel {
            user: 3,
            reason: text("r"),
        },
        ClientMsg::KickFromServer {
            user: 4,
            reason: text("r"),
        },
        ClientMsg::Ban {
            user: 5,
            seconds: 3600,
            address: true,
            reason: text("r"),
        },
        ClientMsg::GetBans,
        ClientMsg::Unban(6),
        ClientMsg::Move {
            user: 7,
            channel: 8,
        },
        ClientMsg::CreateChannel(spec.clone()),
        ClientMsg::EditChannel(9, spec),
        ClientMsg::DeleteChannel(10),
        ClientMsg::SetMember {
            uid: text("u"),
            group: 11,
            channel: 12,
            member: true,
        },
        ClientMsg::CreateGroup {
            kind: GroupKind::Channel,
            name: text("g"),
            like: Some(13),
        },
        ClientMsg::RenameGroup(14, text("g")),
        ClientMsg::DeleteGroup(15),
        ClientMsg::GetRights(RightsOf::Group(16)),
        ClientMsg::GetRights(RightsOf::Channel(17)),
        ClientMsg::GetRights(RightsOf::Person(text("u"))),
        ClientMsg::SetRight(
            RightsOf::PersonInChannel(text("u"), 18),
            text("b_x"),
            Some(value),
        ),
        ClientMsg::UseKey(text("k")),
        ClientMsg::CreateKey(19),
    ]
}

fn server() -> Vec<ServerMsg> {
    let text = String::from;
    let channel = Channel {
        id: 1,
        parent: 2,
        name: text("n"),
        topic: text("t"),
        description: text("d"),
        echo: true,
        default: false,
        temporary: true,
        has_password: false,
        max_users: 3,
        needed_talk_power: -4,
    };
    let user = User {
        id: 5,
        uid: text("u"),
        nick: text("Ann"),
        channel: 1,
        muted: true,
        deafened: false,
        can_talk: true,
        groups: vec![6, 7],
        channel_group: Some(8),
    };
    let group = Group {
        id: 9,
        kind: GroupKind::Server,
        name: text("g"),
        default: true,
    };
    let ban = Ban {
        id: 10,
        nick: text("Eve"),
        target: text("1.2.3.4"),
        reason: text("r"),
        by: text("Ann"),
        until: 1 << 33,
    };
    let left = |why| ServerMsg::UserLeft { id: 5, why };
    let (by, reason) = (text("b"), text("r"));
    let mut all = vec![
        ServerMsg::Welcome {
            your_id: 5,
            server_name: text("S"),
            channels: vec![channel.clone()],
            groups: vec![group.clone()],
            users: vec![user.clone()],
            my_rights: vec![(text("b_x"), -1)],
        },
        ServerMsg::UserJoined(user.clone()),
        left(LeftWhy::Left),
        left(LeftWhy::Kicked {
            by: by.clone(),
            reason: reason.clone(),
        }),
        left(LeftWhy::Banned { by, reason }),
        ServerMsg::UserMoved {
            id: 5,
            channel: 1,
            by: Some(text("b")),
            kicked: None,
        },
        ServerMsg::UserStatus {
            id: 5,
            muted: false,
            deafened: true,
        },
        ServerMsg::UserChanged(user),
        ServerMsg::Channels(vec![channel]),
        ServerMsg::Groups(vec![group]),
        ServerMsg::MyRights(vec![(text("i_x"), 75)]),
        ServerMsg::Rights(RightsOf::Group(9), vec![(text("i_x"), Value::default())]),
        ServerMsg::Bans(vec![ban]),
        ServerMsg::NewKey {
            group: text("g"),
            key: text("k"),
        },
        ServerMsg::NeedPassword {
            channel: 1,
            wrong: true,
        },
        ServerMsg::Notice {
            good: true,
            text: text("ok"),
        },
    ];
    all.extend(
        [
            RejectReason::WrongPassword,
            RejectReason::ServerFull,
            RejectReason::BadNickname,
            RejectReason::Banned(text(": r")),
        ]
        .map(ServerMsg::Rejected),
    );
    all
}

/// Only what protocol 3 added.
fn client_3() -> Vec<ClientMsg> {
    let text = String::from;
    let say = |to| ClientMsg::Say {
        to,
        text: text("hi"),
    };
    vec![
        say(ChatTo::Server),
        say(ChatTo::Channel),
        say(ChatTo::User(5)),
        ClientMsg::Poke {
            user: 5,
            text: text("p"),
        },
        ClientMsg::SetAway(Some(text("a"))),
        ClientMsg::SetAway(None),
    ]
}

fn server_3() -> Vec<ServerMsg> {
    let text = String::from;
    let said = |to| ServerMsg::Said {
        from: 300,
        to,
        text: text("hi"),
    };
    vec![
        said(ChatTo::Server),
        said(ChatTo::Channel),
        said(ChatTo::User(5)),
        ServerMsg::NotSaid {
            to: ChatTo::User(5),
            why: text("w"),
        },
        ServerMsg::Poked {
            from: 5,
            text: text("p"),
        },
        ServerMsg::Away {
            id: 5,
            text: Some(text("a")),
        },
        ServerMsg::Away { id: 5, text: None },
        ServerMsg::CannotChat(5),
    ]
}

/// Only what protocol 4 added.
fn client_4() -> Vec<ClientMsg> {
    let text = String::from;
    vec![
        ClientMsg::About {
            version: text("0.4.0"),
            system: text("Windows"),
        },
        ClientMsg::SetAvatar(Some(vec![1, 2, 3])),
        ClientMsg::SetAvatar(None),
        ClientMsg::GetAvatar(5),
        ClientMsg::DeleteAvatar(5),
        ClientMsg::GetStats(5),
    ]
}

fn server_4() -> Vec<ServerMsg> {
    let text = String::from;
    let traffic = Traffic {
        packets: 1000,
        bytes: 70000,
        loss: 125,
    };
    vec![
        ServerMsg::About {
            id: 5,
            version: text("0.4.0"),
            system: text("Linux"),
        },
        ServerMsg::HasAvatar {
            id: 5,
            hash: Some(text("h")),
        },
        ServerMsg::HasAvatar { id: 5, hash: None },
        ServerMsg::Avatar {
            hash: text("h"),
            data: vec![1, 2, 3],
        },
        ServerMsg::Stats(
            5,
            Stats {
                connected_seconds: 3600,
                idle_seconds: 7,
                ping_ms: 25,
                from_user: traffic,
                to_user: Traffic::default(),
                address: Some(text("192.0.2.1")),
            },
        ),
    ]
}

/// Only what protocol 9 added.
fn client_9() -> Vec<ClientMsg> {
    vec![
        ClientMsg::MuteUser(5),
        ClientMsg::UnmuteUser(5),
        ClientMsg::LockUser(5),
        ClientMsg::UnlockUser(5),
        ClientMsg::GetApiTokens,
        ClientMsg::CreateApiToken {
            name: "Cup".into(),
            group: 3,
        },
        ClientMsg::DeleteApiToken(7),
    ]
}

fn server_9() -> Vec<ServerMsg> {
    let text = String::from;
    vec![
        ServerMsg::ServerMute {
            id: 5,
            by: Some(text("Ann")),
        },
        ServerMsg::ServerLock { id: 5, by: None },
        ServerMsg::ApiReadsChat(true),
        ServerMsg::ApiTokens {
            address: Some(text("127.0.0.1:9991")),
            tokens: vec![ApiToken {
                id: 7,
                name: text("Cup"),
                group: Some(3),
                by: text("Ann"),
                created: 1_800_000_000,
            }],
        },
        ServerMsg::NewApiToken {
            name: text("Cup"),
            token: text("voxden_x"),
        },
        ServerMsg::LostPackets {
            id: 5,
            from_user: Lost { lost: 3, all: 200 },
            to_user: Lost::default(),
        },
    ]
}

/// Protocols 10 and 11 added one message each, and none for clients.
fn server_10_and_11() -> [ServerMsg; 2] {
    [
        ServerMsg::ApiTokenEnds(vec![(7, 1_800_000_000)]),
        ServerMsg::MuteReason("Live".into()),
    ]
}

fn client_12() -> [ClientMsg; 4] {
    [
        ClientMsg::SetBanner {
            picture: Some(vec![1, 2, 3]),
            link: "https://a.b".into(),
        },
        ClientMsg::SetBanner {
            picture: None,
            link: String::new(),
        },
        ClientMsg::DeleteBanner,
        ClientMsg::GetBanner,
    ]
}

fn server_12() -> [ServerMsg; 3] {
    [
        ServerMsg::HasBanner {
            hash: Some("ab12".into()),
            link: "https://a.b".into(),
        },
        ServerMsg::HasBanner {
            hash: None,
            link: String::new(),
        },
        ServerMsg::Banner {
            hash: "ab12".into(),
            data: vec![1, 2, 3],
        },
    ]
}

fn hex(msg: &impl Serialize) -> String {
    let bytes = postcard::to_stdvec(msg).unwrap();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn same<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(msgs: &[T], old: &str) {
    let old: Vec<&str> = old.lines().collect();
    assert_eq!(msgs.len(), old.len());
    for (msg, old) in msgs.iter().zip(old) {
        assert_eq!(hex(msg), old, "{msg:?}");
        let bytes: Vec<u8> = (0..old.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&old[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(&postcard::from_bytes::<T>(&bytes).unwrap(), msg);
    }
}

#[test]
fn messages_of_protocol_2_never_change() {
    same(&client(), include_str!("protocol_2_client.txt"));
    same(&server(), include_str!("protocol_2_server.txt"));
}

#[test]
fn messages_of_protocol_3_never_change() {
    same(&client_3(), include_str!("protocol_3_client.txt"));
    same(&server_3(), include_str!("protocol_3_server.txt"));
    assert!(client_3().iter().all(|m| m.since() == 3));
    assert!(server_3().iter().all(|m| m.since() == 3));
}

#[test]
fn messages_of_protocol_4_never_change() {
    same(&client_4(), include_str!("protocol_4_client.txt"));
    same(&server_4(), include_str!("protocol_4_server.txt"));
    assert!(client_4().iter().all(|m| m.since() == 4));
    assert!(server_4().iter().all(|m| m.since() == 4));
}

#[test]
fn messages_of_protocol_9_never_change() {
    same(&client_9(), include_str!("protocol_9_client.txt"));
    same(&server_9(), include_str!("protocol_9_server.txt"));
    assert!(client_9().iter().all(|m| m.since() == 9));
    assert!(server_9().iter().all(|m| m.since() == 9));
}

#[test]
fn messages_of_protocols_10_and_11_never_change() {
    let msgs = server_10_and_11();
    same(&msgs, include_str!("protocol_10_11_server.txt"));
    assert_eq!(msgs.map(|m| m.since()), [10, 11]);
}

#[test]
fn messages_of_protocol_12_never_change() {
    same(&client_12(), include_str!("protocol_12_client.txt"));
    same(&server_12(), include_str!("protocol_12_server.txt"));
    assert!(client_12().iter().all(|m| m.since() == 12));
    assert!(server_12().iter().all(|m| m.since() == 12));
}
