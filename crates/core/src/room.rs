use voxden_proto::{Channel, ChannelId, Group, GroupId, ServerMsg, User, UserId};

/// The client's copy of who is where on the server.
#[derive(Debug, Clone, Default)]
pub struct Room {
    pub my_id: UserId,
    pub server_name: String,
    /// Parents before their children, in the order to show.
    pub channels: Vec<Channel>,
    pub groups: Vec<Group>,
    pub users: Vec<User>,
    /// What I can do in my channel, without the rights that are 0.
    pub my_rights: Vec<(String, i32)>,
}

impl Room {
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
                    my_id: your_id,
                    server_name,
                    channels,
                    groups,
                    users,
                    my_rights,
                };
            }
            ServerMsg::UserJoined(user) => self.users.push(user),
            ServerMsg::UserLeft { id, .. } => self.users.retain(|u| u.id != id),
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
            | ServerMsg::Notice { .. } => {}
        }
        self.users.sort_by_key(|u| u.nick.to_lowercase());
    }

    fn user_mut(&mut self, id: UserId) -> Option<&mut User> {
        self.users.iter_mut().find(|u| u.id == id)
    }
}
