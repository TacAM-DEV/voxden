use std::collections::{HashMap, HashSet};

use voxden_proto::{
    Channel, ChannelId, Group, GroupId, GroupKind, GroupLook, ServerMsg, User, UserId,
};

/// The client's copy of who is where on the server.
#[derive(Debug, Clone, Default)]
pub struct Room {
    /// What the server and this client both speak.
    pub protocol: u8,
    pub my_id: UserId,
    pub server_name: String,
    /// Parents before their children, in the order to show.
    pub channels: Vec<Channel>,
    pub groups: Vec<Group>,
    pub users: Vec<User>,
    /// What I can do in my channel, without the rights that are 0.
    pub my_rights: Vec<(String, i32)>,
    /// Who is away, with the reason if they gave one.
    pub away: HashMap<UserId, String>,
    /// Whose client is too old for messages.
    pub cannot_chat: HashSet<UserId>,
    /// The program of every user: version and system, which can be empty.
    pub about: HashMap<UserId, (String, String)>,
    /// The hash of the profile picture of those who have one.
    pub avatars: HashMap<UserId, String>,
    /// How the members of a group are shown, for those groups where it is set.
    pub looks: HashMap<GroupId, GroupLook>,
    /// The icon files the server keeps.
    pub icons: Vec<u32>,
    /// The hash of the server's picture, if it has one.
    pub banner: Option<String>,
    /// The page behind that picture, can be empty.
    pub banner_link: String,
    /// Who is muted for everybody, and by whom.
    pub server_mutes: HashMap<UserId, String>,
    /// Why I am muted for everybody, empty if nobody said it.
    pub mute_reason: String,
    /// Who is locked in their channel, and by whom.
    pub server_locks: HashMap<UserId, String>,
    /// Whether programs can read what is written in channels.
    pub api_reads_chat: bool,
}

impl Room {
    /// Whether the server has messages, poking and being away.
    pub fn has_chat(&self) -> bool {
        self.protocol >= 3
    }

    /// Whether the server has profile pictures and details about connections.
    pub fn has_profiles(&self) -> bool {
        self.protocol >= 4
    }

    /// Whether the server lists its members and makes keys for them.
    /// Whether the server has icons and names of groups.
    pub fn has_group_looks(&self) -> bool {
        self.protocol >= 8
    }

    pub fn has_members(&self) -> bool {
        self.protocol >= 5
    }

    /// Groups and bans of members who are away.
    pub fn has_member_changes(&self) -> bool {
        self.protocol >= 7
    }

    /// Whether the server can mute users for everybody and has tokens for programs.
    pub fn has_api(&self) -> bool {
        self.protocol >= 9
    }

    /// Whether tokens for programs can end by themselves.
    pub fn has_token_ends(&self) -> bool {
        self.protocol >= 10
    }

    /// Whether the server can have a picture.
    pub fn has_banner(&self) -> bool {
        self.protocol >= 12
    }

    pub fn me(&self) -> Option<&User> {
        self.users.iter().find(|u| u.id == self.my_id)
    }

    pub fn user(&self, id: UserId) -> Option<&User> {
        self.users.iter().find(|u| u.id == id)
    }

    pub fn channel(&self, id: ChannelId) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// How many channels are above this one.
    pub fn depth(&self, channel: &Channel) -> usize {
        let mut depth = 0;
        let mut at = channel.parent;
        while let Some(parent) = self.channel(at).filter(|_| depth < self.channels.len()) {
            depth += 1;
            at = parent.parent;
        }
        depth
    }

    /// Only for showing or hiding things: the server decides.
    pub fn right(&self, name: &str) -> i32 {
        let found = self.my_rights.iter().find(|(n, _)| n == name);
        found.map_or(0, |(_, value)| *value)
    }

    pub fn can(&self, name: &str) -> bool {
        self.right(name) > 0 || (name.starts_with("b_") && self.right(name) != 0)
    }

    /// The groups of a user that are shown by their name, in their order: server groups,
    /// then the channel group, each by `i_group_sort_id`.
    pub fn shown_groups(&self, user: &User) -> Vec<(&Group, GroupLook)> {
        let default_channel_group = self
            .groups
            .iter()
            .find(|g| g.kind == GroupKind::Channel && g.default)
            .map(|g| g.id);
        let default_server_group = self
            .groups
            .iter()
            .find(|g| g.kind == GroupKind::Server && g.default)
            .map(|g| g.id);
        // Like TeamSpeak 3: those without another server group show the default one.
        let server = match user.groups.is_empty() {
            true => default_server_group.into_iter().collect(),
            false => user.groups.clone(),
        };
        let channel = user.channel_group.or(default_channel_group);
        let mut shown: Vec<(&Group, GroupLook)> = server
            .iter()
            .chain(channel.iter())
            .filter_map(|id| self.group(*id))
            .map(|g| {
                let look = self.looks.get(&g.id).copied();
                (
                    g,
                    look.unwrap_or(GroupLook {
                        id: g.id,
                        ..GroupLook::default()
                    }),
                )
            })
            .collect();
        shown.sort_by_key(|(g, look)| (g.kind == GroupKind::Channel, look.sort, g.id));
        shown
    }

    /// The nickname with the names of groups that ask for it, as in TeamSpeak 3.
    pub fn shown_nick(&self, user: &User) -> String {
        let groups = self.shown_groups(user);
        let names = |mode| {
            let names = groups.iter().filter(|(_, l)| l.show_name == mode);
            names
                .map(|(g, _)| format!("[{}]", g.name))
                .collect::<Vec<_>>()
        };
        let mut parts = names(1);
        parts.push(user.nick.clone());
        parts.extend(names(2));
        parts.join(" ")
    }

    pub fn users_in(&self, channel: ChannelId) -> impl Iterator<Item = &User> {
        self.users.iter().filter(move |u| u.channel == channel)
    }

    pub fn apply(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::Welcome {
                your_id,
                server_name,
                channels,
                groups,
                users,
                my_rights,
            } => {
                *self = Self {
                    protocol: self.protocol,
                    my_id: your_id,
                    server_name,
                    channels,
                    groups,
                    users,
                    my_rights,
                    ..Self::default()
                };
            }
            ServerMsg::UserJoined(user) => self.users.push(user),
            ServerMsg::UserLeft { id, .. } => {
                self.users.retain(|u| u.id != id);
                self.away.remove(&id);
                self.cannot_chat.remove(&id);
                self.about.remove(&id);
                self.avatars.remove(&id);
                self.server_mutes.remove(&id);
                self.server_locks.remove(&id);
            }
            ServerMsg::MuteReason(reason) => self.mute_reason = reason,
            ServerMsg::ServerMute { id, by } => {
                if id == self.my_id && by.is_none() {
                    self.mute_reason.clear();
                }
                match by {
                    Some(by) => self.server_mutes.insert(id, by),
                    None => self.server_mutes.remove(&id),
                };
            }
            ServerMsg::ServerLock { id, by } => {
                match by {
                    Some(by) => self.server_locks.insert(id, by),
                    None => self.server_locks.remove(&id),
                };
            }
            ServerMsg::ApiReadsChat(reads) => self.api_reads_chat = reads,
            ServerMsg::Away { id, text } => {
                match text {
                    Some(text) => self.away.insert(id, text),
                    None => self.away.remove(&id),
                };
            }
            ServerMsg::About {
                id,
                version,
                system,
            } => {
                self.about.insert(id, (version, system));
            }
            ServerMsg::HasAvatar { id, hash } => {
                match hash {
                    Some(hash) => self.avatars.insert(id, hash),
                    None => self.avatars.remove(&id),
                };
            }
            ServerMsg::CannotChat(id) => {
                self.cannot_chat.insert(id);
            }
            ServerMsg::UserMoved { id, channel, .. } => {
                if let Some(u) = self.user_mut(id) {
                    u.channel = channel;
                }
            }
            ServerMsg::UserStatus {
                id,
                muted,
                deafened,
            } => {
                if let Some(u) = self.user_mut(id) {
                    u.muted = muted;
                    u.deafened = deafened;
                }
            }
            ServerMsg::UserChanged(user) => {
                if let Some(u) = self.user_mut(user.id) {
                    *u = user;
                }
            }
            ServerMsg::Channels(channels) => self.channels = channels,
            ServerMsg::Groups(groups) => self.groups = groups,
            ServerMsg::GroupLooks(looks) => {
                self.looks = looks.into_iter().map(|l| (l.id, l)).collect();
            }
            ServerMsg::Icons(icons) => self.icons = icons,
            ServerMsg::HasBanner { hash, link } => {
                self.banner = hash;
                self.banner_link = link;
            }
            ServerMsg::MyRights(rights) => self.my_rights = rights,
            // Answers for the window, not part of the room.
            ServerMsg::Rejected(_)
            | ServerMsg::Rights(..)
            | ServerMsg::Bans(_)
            | ServerMsg::NewKey { .. }
            | ServerMsg::NeedPassword { .. }
            | ServerMsg::Notice { .. }
            | ServerMsg::Said { .. }
            | ServerMsg::NotSaid { .. }
            | ServerMsg::Poked { .. }
            | ServerMsg::Avatar { .. }
            | ServerMsg::Stats(..)
            | ServerMsg::Members(_)
            | ServerMsg::MemberKey { .. }
            | ServerMsg::Icon { .. }
            | ServerMsg::Banner { .. }
            | ServerMsg::ApiTokens { .. }
            | ServerMsg::NewApiToken { .. }
            | ServerMsg::ApiTokenEnds(_)
            | ServerMsg::LostPackets { .. } => {}
        }
        self.users.sort_by_key(|u| u.nick.to_lowercase());
    }

    fn user_mut(&mut self, id: UserId) -> Option<&mut User> {
        self.users.iter_mut().find(|u| u.id == id)
    }
}

/// A top-level channel that only divides the list, named as in TeamSpeak 3: `[spacer]text`,
/// with `l`, `c`, `r` (left, center, right) or `*` (fill the line) before "spacer" and
/// anything after it to make the name unique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spacer<'a> {
    Left(&'a str),
    Center(&'a str),
    Right(&'a str),
    Fill(&'a str),
}

pub fn spacer(channel: &Channel) -> Option<Spacer<'_>> {
    if channel.parent != 0 {
        return None;
    }
    let (tag, text) = channel.name.strip_prefix('[')?.split_once(']')?;
    let (kind, _) = tag.split_once("spacer")?;
    Some(match kind {
        "c" => Spacer::Center(text),
        "r" => Spacer::Right(text),
        // Also [*cspacer]: people combine them, and a line is what they want.
        k if k.contains('*') && k.chars().all(|c| "*lcr".contains(c)) => Spacer::Fill(text),
        "" | "l" if ["---", "...", "___", "-.-", "-.."].contains(&text) => Spacer::Fill(text),
        "" | "l" => Spacer::Left(text),
        _ => return None,
    })
}

/// The name of a channel for a title: without the tag if it is a spacer with a text.
pub fn title(channel: &Channel) -> &str {
    let text = match spacer(channel) {
        Some(Spacer::Left(t) | Spacer::Center(t) | Spacer::Right(t)) => t.trim(),
        _ => "",
    };
    if text.is_empty() {
        &channel.name
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_are_shown_in_their_order() {
        let group = |id, kind, name: &str, default| Group {
            id,
            kind,
            name: name.into(),
            default,
        };
        let look = |id, sort, icon, show_name| GroupLook {
            id,
            sort,
            icon,
            show_name,
        };
        let mut room = Room {
            groups: vec![
                group(1, GroupKind::Server, "Guest", true),
                group(2, GroupKind::Server, "Admin", false),
                group(3, GroupKind::Server, "Clan", false),
                group(4, GroupKind::Channel, "Visitor", true),
                group(5, GroupKind::Channel, "Op", false),
            ],
            looks: [look(2, 10, 100, 1), look(3, 5, 0, 2), look(5, 0, 300, 0)]
                .into_iter()
                .map(|l| (l.id, l))
                .collect(),
            ..Room::default()
        };
        let mut ann = User {
            nick: "Ann".into(),
            groups: vec![2, 3],
            channel_group: Some(5),
            ..User::default()
        };
        let ids = |room: &Room, user: &User| {
            let shown = room.shown_groups(user);
            shown.iter().map(|(g, _)| g.id).collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&room, &ann),
            [3, 2, 5],
            "by sort, the channel group last"
        );
        assert_eq!(room.shown_nick(&ann), "[Admin] Ann [Clan]");
        ann.groups.clear();
        ann.channel_group = None;
        assert_eq!(ids(&room, &ann), [1, 4], "the default groups");
        assert_eq!(room.shown_nick(&ann), "Ann");
        room.looks.clear();
        ann.groups = vec![2];
        assert_eq!(room.shown_nick(&ann), "Ann");
    }

    #[test]
    fn spacers() {
        let kind = |name: &str, parent| {
            let name = name.to_string();
            let channel = Channel {
                name,
                parent,
                ..Channel::default()
            };
            spacer(&channel).map(|s| format!("{s:?}"))
        };
        assert_eq!(kind("[cspacer]Games", 0).unwrap(), "Center(\"Games\")");
        assert_eq!(kind("[*spacer12]=", 0).unwrap(), "Fill(\"=\")");
        assert_eq!(kind("[*cspacer66]__", 0).unwrap(), "Fill(\"__\")");
        assert_eq!(kind("[spacer0]---", 0).unwrap(), "Fill(\"---\")");
        assert_eq!(kind("[spacer1]", 0).unwrap(), "Left(\"\")");
        for other in [
            "Games",
            "[xspacer]",
            "[*xspacer]",
            "[clan] spacer",
            "spacer",
        ] {
            assert_eq!(kind(other, 0), None, "{other}");
        }
        assert_eq!(kind("[cspacer]Games", 5), None);
        for (name, expected) in [
            ("[cspacer1] Hall ", "Hall"),
            ("[cspacer]", "[cspacer]"),
            ("Games", "Games"),
        ] {
            let name = name.to_string();
            let channel = Channel {
                name,
                ..Channel::default()
            };
            assert_eq!(title(&channel), expected);
        }
    }
}
