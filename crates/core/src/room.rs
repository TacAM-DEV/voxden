use std::collections::{HashMap, HashSet};

use voxden_proto::{Channel, ChannelId, Group, GroupId, ServerMsg, User, UserId};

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
    pub fn has_members(&self) -> bool {
        self.protocol >= 5
    }

    /// Groups and bans of members who are away.
    pub fn has_member_changes(&self) -> bool {
        self.protocol >= 7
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
            }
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
            | ServerMsg::MemberKey { .. } => {}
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
        "*" => Spacer::Fill(text),
        "" | "l" if ["---", "...", "___", "-.-", "-.."].contains(&text) => Spacer::Fill(text),
        "" | "l" => Spacer::Left(text),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(kind("[spacer0]---", 0).unwrap(), "Fill(\"---\")");
        assert_eq!(kind("[spacer1]", 0).unwrap(), "Left(\"\")");
        for other in ["Games", "[xspacer]", "[clan] spacer", "spacer"] {
            assert_eq!(kind(other, 0), None, "{other}");
        }
        assert_eq!(kind("[cspacer]Games", 5), None);
    }
}
