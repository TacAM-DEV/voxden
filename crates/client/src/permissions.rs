//! The parts of the rights window that follow TeamSpeak 3: its five areas and the categories
//! of its rights tree.

use voxden_core::room::Room;
use voxden_proto::{rights, GroupKind, RightsOf};

use crate::lang::{later, tf, tr};

/// The entries of TeamSpeak 3's menu *Permissions*, in its order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    ServerGroups,
    ClientPermissions,
    ChannelPermissions,
    ChannelGroups,
    ChannelClientPermissions,
}

impl Area {
    pub const ALL: [Area; 5] = [
        Area::ServerGroups,
        Area::ClientPermissions,
        Area::ChannelPermissions,
        Area::ChannelGroups,
        Area::ChannelClientPermissions,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Area::ServerGroups => tr("Server Groups"),
            Area::ClientPermissions => tr("Client Permissions"),
            Area::ChannelPermissions => tr("Channel Permissions"),
            Area::ChannelGroups => tr("Channel Groups"),
            Area::ChannelClientPermissions => tr("Channel Client Permissions"),
        }
    }

    /// The right to see the rights of this area.
    pub fn may_see(self) -> &'static str {
        match self {
            Area::ServerGroups => "b_virtualserver_servergroup_permission_list",
            Area::ChannelGroups => "b_virtualserver_channelgroup_permission_list",
            Area::ChannelPermissions => "b_virtualserver_channel_permission_list",
            Area::ClientPermissions | Area::ChannelClientPermissions => {
                "b_virtualserver_client_permission_list"
            }
        }
    }

    pub fn of(target: &RightsOf, room: &Room) -> Area {
        match target {
            RightsOf::Group(id) => match room.group(*id).map(|g| g.kind) {
                Some(GroupKind::Channel) => Area::ChannelGroups,
                _ => Area::ServerGroups,
            },
            RightsOf::Channel(_) => Area::ChannelPermissions,
            RightsOf::Person(_) => Area::ClientPermissions,
            RightsOf::PersonInChannel(..) => Area::ChannelClientPermissions,
        }
    }

    /// What it shows first: the first group, or myself and my channel. `None` if there is
    /// nothing to show.
    pub fn first(self, room: &Room) -> Option<(RightsOf, String)> {
        let me = room.me()?;
        let group = |kind| {
            let group = room.groups.iter().find(|g| g.kind == kind)?;
            Some((RightsOf::Group(group.id), String::new()))
        };
        match self {
            Area::ServerGroups => group(GroupKind::Server),
            Area::ChannelGroups => group(GroupKind::Channel),
            Area::ClientPermissions => {
                Some((RightsOf::Person(me.uid.clone()), title_of_user(&me.nick)))
            }
            Area::ChannelPermissions => {
                let channel = room.channel(me.channel)?;
                Some((
                    RightsOf::Channel(channel.id),
                    title_of_channel(&channel.name),
                ))
            }
            Area::ChannelClientPermissions => {
                let channel = room.channel(me.channel)?;
                let target = RightsOf::PersonInChannel(me.uid.clone(), channel.id);
                Some((target, title_in_channel(&me.nick, &channel.name)))
            }
        }
    }
}

pub fn title_of_user(nick: &str) -> String {
    tf("User \"{nick}\"", &[&nick])
}

pub fn title_of_channel(name: &str) -> String {
    tf("Channel \"{name}\"", &[&name])
}

pub fn title_in_channel(nick: &str, channel: &str) -> String {
    tf("User \"{nick}\" in \"{channel}\"", &[&nick, &channel])
}

/// The top level of TeamSpeak 3's rights tree.
pub const CATEGORIES: [&str; 6] = [
    later("Global"),
    later("Virtual Server"),
    later("Channel"),
    later("Group"),
    later("Client"),
    later("File Transfer"),
];

/// Where TeamSpeak 3 puts a right, by its name.
pub fn category(name: &str) -> &'static str {
    let bare = name.get(2..).unwrap_or(name);
    let starts = |prefix: &str| bare.starts_with(prefix);
    if starts("serverinstance") || starts("serverquery") {
        tr("Global")
    } else if starts("ft_") || name == "b_icon_manage" || name == "i_max_icon_filesize" {
        tr("File Transfer")
    } else if rights::LOOKS.contains(&name)
        || starts("group_")
        || name == "i_permission_modify_power"
    {
        tr("Group")
    } else if bare.contains("virtualserver") {
        tr("Virtual Server")
    } else if starts("channel_") {
        tr("Channel")
    } else if starts("client_") {
        tr("Client")
    } else {
        tr("Global")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rights_are_sorted_like_in_teamspeak() {
        assert_eq!(category("b_serverinstance_help_view"), "Global");
        assert_eq!(category("b_virtualserver_token_add"), "Virtual Server");
        assert_eq!(
            category("b_virtualserver_servergroup_create"),
            "Virtual Server"
        );
        assert_eq!(category("i_channel_join_power"), "Channel");
        assert_eq!(category("b_channel_modify_name"), "Channel");
        assert_eq!(category("i_group_member_add_power"), "Group");
        assert_eq!(category("i_icon_id"), "Group");
        assert_eq!(category("i_permission_modify_power"), "Group");
        assert_eq!(category("i_client_talk_power"), "Client");
        assert_eq!(category("b_client_skip_channelgroup_permissions"), "Client");
        assert_eq!(category("b_ft_ignore_password"), "File Transfer");
        assert_eq!(category("b_icon_manage"), "File Transfer");
        assert_eq!(category("something_else"), "Global");
        // Every right VoxDen knows lands somewhere.
        for (name, _) in rights::KNOWN {
            assert!(CATEGORIES.contains(&category(name)), "{name}");
        }
    }

    #[test]
    fn each_area_opens_on_something() {
        use voxden_proto::{Channel, Group, User};
        let room = Room {
            my_id: 1,
            channels: vec![Channel {
                id: 4,
                name: "Lobby".into(),
                ..Channel::default()
            }],
            groups: vec![
                Group {
                    id: 2,
                    kind: GroupKind::Channel,
                    name: "Op".into(),
                    default: false,
                },
                Group {
                    id: 3,
                    kind: GroupKind::Server,
                    name: "Admin".into(),
                    default: false,
                },
            ],
            users: vec![User {
                id: 1,
                uid: "me".into(),
                nick: "Alex".into(),
                channel: 4,
                ..User::default()
            }],
            ..Room::default()
        };
        let first = |area: Area| area.first(&room).unwrap().0;
        assert_eq!(first(Area::ServerGroups), RightsOf::Group(3));
        assert_eq!(first(Area::ChannelGroups), RightsOf::Group(2));
        assert_eq!(
            first(Area::ClientPermissions),
            RightsOf::Person("me".into())
        );
        assert_eq!(first(Area::ChannelPermissions), RightsOf::Channel(4));
        assert_eq!(
            first(Area::ChannelClientPermissions),
            RightsOf::PersonInChannel("me".into(), 4)
        );
        for area in Area::ALL {
            assert_eq!(Area::of(&first(area), &room), area);
        }
    }
}
