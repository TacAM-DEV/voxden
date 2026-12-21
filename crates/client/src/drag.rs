//! Dragging in the server tree: where something lands, and whether that is allowed. The
//! drawing is in `app.rs`; the server checks everything again.

use voxden_core::room::{spacer, Room};
use voxden_proto::{Channel, ChannelId, ChannelSpec, UserId};

/// What is being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dragged {
    /// In the order of the tree.
    Users(Vec<UserId>),
    Channel(ChannelId),
}

/// Where a channel lands, by the height of the pointer on the row of another channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Above,
    Inside,
    Below,
}

impl Place {
    /// `at`: how far down the row the pointer is, 0 to 1.
    pub fn at(at: f32) -> Place {
        match at {
            _ if at < 0.25 => Place::Above,
            _ if at > 0.75 => Place::Below,
            _ => Place::Inside,
        }
    }
}

/// What a drop would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drop {
    /// Users into a channel. Those already there are left out.
    Users {
        users: Vec<UserId>,
        channel: ChannelId,
    },
    Channel(ChannelId, ChannelSpec),
}

/// The users who would go into `channel`, or `None` when that is no target: a spacer, or
/// everybody is there already. The bool says whether it is allowed.
pub fn users_into(room: &Room, users: &[UserId], channel: ChannelId) -> Option<(Drop, bool)> {
    let target = room.channel(channel)?;
    if spacer(target).is_some() {
        return None;
    }
    let users: Vec<UserId> = users
        .iter()
        .copied()
        .filter(|id| room.user(*id).is_some_and(|u| u.channel != channel))
        .collect();
    if users.is_empty() {
        return None;
    }
    let others = users.iter().any(|id| *id != room.my_id);
    let mut allowed = !others || room.can("i_client_move_power");
    // Like a double click: a full channel takes nobody, unless the server lets them in anyway.
    let inside = room.users_in(channel).count();
    let full = target.max_users != 0 && inside + users.len() > target.max_users as usize;
    if full && !room.can("b_channel_join_ignore_maxclients") {
        allowed = false;
    }
    Some((Drop::Users { users, channel }, allowed))
}

/// Where `dragged` would go when dropped at `place` of `target`, or `None` when it stays
/// where it is or the target is not one. The bool says whether it is allowed.
pub fn channel_to(
    room: &Room,
    dragged: ChannelId,
    target: ChannelId,
    place: Place,
) -> Option<(Drop, bool)> {
    let channel = room.channel(dragged)?;
    let to = room.channel(target)?;
    if dragged == target {
        return None;
    }
    // The others on a level, without the one that moves.
    let level = |parent: ChannelId| {
        room.channels
            .iter()
            .filter(move |c| c.parent == parent && c.id != dragged)
            .map(|c| c.id)
    };
    let (parent, after) = match place {
        Place::Inside => (target, level(target).next_back().unwrap_or(0)),
        Place::Below => (to.parent, target),
        Place::Above => {
            let above = level(to.parent).take_while(|c| *c != target).last();
            (to.parent, above.unwrap_or(0))
        }
    };
    if parent == channel.parent && after == above(room, channel) {
        return None;
    }
    let mut allowed = room.can("i_channel_modify_power") && room.can("b_channel_modify_sortorder");
    if parent != channel.parent && !room.can("b_channel_modify_parent") {
        allowed = false;
    }
    let mut up = parent;
    while let Some(c) = room.channel(up) {
        // Not into itself, and a permanent channel not into a temporary one.
        if c.id == dragged || (c.temporary && !channel.temporary) {
            allowed = false;
        }
        up = c.parent;
    }
    let spec = ChannelSpec {
        parent,
        after,
        name: channel.name.clone(),
        topic: channel.topic.clone(),
        description: channel.description.clone(),
        password: None,
        max_users: channel.max_users,
        needed_talk_power: channel.needed_talk_power,
        temporary: channel.temporary,
        default: channel.default,
    };
    Some((Drop::Channel(dragged, spec), allowed))
}

/// The channel above this one on its level, 0 if it is the first.
pub fn above(room: &Room, channel: &Channel) -> ChannelId {
    let same_level = room.channels.iter().filter(|c| c.parent == channel.parent);
    let above = same_level.take_while(|c| c.id != channel.id).last();
    above.map_or(0, |c| c.id)
}

/// Shift and a click: the users from the one clicked before (`from`) to `to`, in the order
/// of the tree. Only `to` if `from` is gone.
pub fn range(order: &[UserId], from: Option<UserId>, to: UserId) -> Vec<UserId> {
    let at = |id| order.iter().position(|u| *u == id);
    match (from.and_then(at), at(to)) {
        (Some(a), Some(b)) => order[a.min(b)..=a.max(b)].to_vec(),
        _ => vec![to],
    }
}

#[cfg(test)]
mod tests {
    use voxden_proto::User;

    use super::*;

    fn channel(id: ChannelId, parent: ChannelId, name: &str) -> Channel {
        Channel {
            id,
            parent,
            name: name.into(),
            ..Channel::default()
        }
    }

    fn user(id: UserId, channel: ChannelId) -> User {
        User {
            id,
            nick: format!("u{id}"),
            uid: format!("uid{id}"),
            channel,
            ..User::default()
        }
    }

    /// Lobby (1) with Squads (2) and Squad 1 (3) inside it, AFK (4); I am 1 in Lobby.
    fn room(rights: &[&str]) -> Room {
        Room {
            my_id: 1,
            channels: vec![
                channel(1, 0, "Lobby"),
                channel(2, 0, "Squads"),
                channel(3, 2, "Squad 1"),
                channel(4, 0, "AFK"),
            ],
            users: vec![user(1, 1), user(2, 1), user(3, 3)],
            my_rights: rights.iter().map(|r| (r.to_string(), 75)).collect(),
            ..Room::default()
        }
    }

    const ALL: &[&str] = &[
        "i_client_move_power",
        "i_channel_modify_power",
        "b_channel_modify_sortorder",
        "b_channel_modify_parent",
    ];

    fn spec_of(drop: Option<(Drop, bool)>) -> (ChannelId, ChannelId, bool) {
        match drop {
            Some((Drop::Channel(_, spec), allowed)) => (spec.parent, spec.after, allowed),
            other => panic!("not a channel drop: {other:?}"),
        }
    }

    #[test]
    fn users_go_where_they_are_not_yet() {
        let room = room(ALL);
        let drop = users_into(&room, &[1, 2, 3], 3).unwrap();
        let expected = Drop::Users {
            users: vec![1, 2],
            channel: 3,
        };
        assert_eq!(drop, (expected, true));
        assert_eq!(
            users_into(&room, &[1, 2], 1),
            None,
            "both are there already"
        );
    }

    #[test]
    fn moving_others_needs_the_right_but_not_moving_myself() {
        let room = room(&[]);
        assert!(users_into(&room, &[1], 4).unwrap().1);
        assert!(!users_into(&room, &[1, 2], 4).unwrap().1);
    }

    #[test]
    fn a_full_channel_takes_nobody() {
        let mut room = room(ALL);
        room.channels[3].max_users = 1;
        assert!(users_into(&room, &[1], 4).unwrap().1);
        assert!(!users_into(&room, &[1, 2], 4).unwrap().1, "two do not fit");
        room.my_rights
            .push(("b_channel_join_ignore_maxclients".into(), 1));
        assert!(users_into(&room, &[1, 2], 4).unwrap().1);
    }

    #[test]
    fn nobody_goes_into_a_spacer() {
        let mut room = room(ALL);
        room.channels[3].name = "[*spacer]---".into();
        assert_eq!(users_into(&room, &[1], 4), None);
    }

    #[test]
    fn a_channel_goes_above_below_or_inside() {
        let room = room(ALL);
        // AFK above Squads: first after Lobby.
        assert_eq!(spec_of(channel_to(&room, 4, 2, Place::Above)), (0, 1, true));
        // Lobby below AFK: last.
        assert_eq!(spec_of(channel_to(&room, 1, 4, Place::Below)), (0, 4, true));
        // AFK inside Squads: after Squad 1.
        assert_eq!(
            spec_of(channel_to(&room, 4, 2, Place::Inside)),
            (2, 3, true)
        );
        // Squad 1 above Lobby: out of Squads, first.
        assert_eq!(spec_of(channel_to(&room, 3, 1, Place::Above)), (0, 0, true));
    }

    #[test]
    fn a_channel_that_stays_is_no_drop() {
        let room = room(ALL);
        assert_eq!(
            channel_to(&room, 2, 1, Place::Below),
            None,
            "already below Lobby"
        );
        assert_eq!(
            channel_to(&room, 2, 4, Place::Above),
            None,
            "already above AFK"
        );
        assert_eq!(
            channel_to(&room, 3, 2, Place::Inside),
            None,
            "already inside"
        );
        assert_eq!(channel_to(&room, 2, 2, Place::Inside), None);
    }

    #[test]
    fn a_channel_cannot_go_into_itself() {
        let room = room(ALL);
        assert!(!spec_of(channel_to(&room, 2, 3, Place::Inside)).2);
        assert!(!spec_of(channel_to(&room, 2, 3, Place::Below)).2);
    }

    #[test]
    fn moving_channels_needs_rights() {
        let sort = &["i_channel_modify_power", "b_channel_modify_sortorder"];
        let room = room(sort);
        assert!(
            spec_of(channel_to(&room, 4, 2, Place::Above)).2,
            "same level"
        );
        assert!(
            !spec_of(channel_to(&room, 4, 2, Place::Inside)).2,
            "another parent"
        );
        assert!(!spec_of(channel_to(&self::room(&[]), 4, 2, Place::Above)).2);
    }

    #[test]
    fn a_permanent_channel_stays_out_of_temporary_ones() {
        let mut room = room(ALL);
        room.channels[1].temporary = true;
        assert!(!spec_of(channel_to(&room, 4, 2, Place::Inside)).2);
        room.channels[3].temporary = true;
        assert!(spec_of(channel_to(&room, 4, 2, Place::Inside)).2);
    }

    #[test]
    fn shift_takes_the_users_in_between() {
        let order = [5, 7, 2, 9];
        assert_eq!(range(&order, Some(7), 9), vec![7, 2, 9]);
        assert_eq!(range(&order, Some(9), 5), vec![5, 7, 2, 9]);
        assert_eq!(range(&order, None, 2), vec![2]);
        assert_eq!(range(&order, Some(4), 2), vec![2], "the first one left");
    }
}
