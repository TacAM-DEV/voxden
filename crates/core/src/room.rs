use voxden_proto::{Channel, ChannelId, ServerMsg, User, UserId};

/// The client's copy of who is where on the server.
#[derive(Debug, Clone, Default)]
pub struct Room {
    pub my_id: UserId,
    pub server_name: String,
    pub channels: Vec<Channel>,
    pub users: Vec<User>,
}

impl Room {
    pub fn me(&self) -> Option<&User> {
        self.users.iter().find(|u| u.id == self.my_id)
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
                users,
            } => {
                *self = Self {
                    my_id: your_id,
                    server_name,
                    channels,
                    users,
                };
            }
            ServerMsg::Rejected(_) => {}
            ServerMsg::UserJoined(user) => self.users.push(user),
            ServerMsg::UserLeft { id } => self.users.retain(|u| u.id != id),
            ServerMsg::UserMoved { id, channel } => {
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
        }
        self.users.sort_by_key(|u| u.nick.to_lowercase());
    }

    fn user_mut(&mut self, id: UserId) -> Option<&mut User> {
        self.users.iter_mut().find(|u| u.id == id)
    }
}
