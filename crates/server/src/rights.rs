//! Works out what somebody may do. The rules are those of TeamSpeak 3; five layers, each
//! one overrides the ones before:
//!
//! 1. server groups: the highest value counts, or the lowest negated one
//! 2. the person
//! 3. the channel
//! 4. the channel group, also from the channels above
//! 5. the person in this channel
//!
//! `skip` on layer 1 or 2 ignores layers 3 and 4. What is set nowhere is 0.

use std::collections::HashMap;

use voxden_proto::{ChannelId, GroupId, Value};

pub type PersonId = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum On {
    Group(GroupId),
    Channel(ChannelId),
    Person(PersonId),
    PersonInChannel(PersonId, ChannelId),
}

/// Everything that decides about rights.
#[derive(Debug, Default, Clone)]
pub struct Rules {
    pub values: HashMap<On, HashMap<String, Value>>,
    /// Without the default group.
    pub server_groups: HashMap<PersonId, Vec<GroupId>>,
    pub channel_groups: HashMap<(PersonId, ChannelId), GroupId>,
    /// Channel to the one above it.
    pub parents: HashMap<ChannelId, ChannelId>,
    pub default_server_group: GroupId,
    pub default_channel_group: GroupId,
}

impl Rules {
    pub fn on(&self, on: On, name: &str) -> Option<Value> {
        self.values.get(&on)?.get(name).copied()
    }

    /// The value set on a channel or group itself, such as the power it asks for.
    pub fn needed(&self, on: On, name: &str) -> i32 {
        self.on(on, name).map_or(0, |v| v.value)
    }

    /// `None` as person: somebody the server has not stored anything about.
    pub fn of(&self, person: Option<PersonId>, channel: Option<ChannelId>, name: &str) -> i32 {
        let groups = person.and_then(|p| self.server_groups.get(&p));
        let default = [self.default_server_group];
        let groups = groups.map_or(&default[..], |g| g.as_slice());
        let values: Vec<Value> = groups
            .iter()
            .filter_map(|g| self.on(On::Group(*g), name))
            .collect();
        let negated = values.iter().filter(|v| v.negate).map(|v| v.value).min();
        let mut result = negated.or(values.iter().map(|v| v.value).max());
        let mut skip = values.iter().any(|v| v.skip);

        if let Some(own) = person.and_then(|p| self.on(On::Person(p), name)) {
            result = Some(own.value);
            skip |= own.skip;
        }
        if let Some(channel) = channel {
            if !skip {
                if let Some(v) = self.on(On::Channel(channel), name) {
                    result = Some(v.value);
                }
                let group = On::Group(self.channel_group(person, channel));
                if let Some(v) = self.on(group, name) {
                    const SKIP_GROUPS: &str = "b_client_skip_channelgroup_permissions";
                    if name == SKIP_GROUPS || self.of(person, None, SKIP_GROUPS) == 0 {
                        result = Some(v.value);
                    }
                }
            }
            let own = person.and_then(|p| self.on(On::PersonInChannel(p, channel), name));
            if let Some(v) = own {
                result = Some(v.value);
            }
        }
        result.unwrap_or(0)
    }

    pub fn channel_group(&self, person: Option<PersonId>, channel: ChannelId) -> GroupId {
        self.own_channel_group(person, channel)
            .unwrap_or(self.default_channel_group)
    }

    /// The group in this channel or the closest one above that hands its groups down.
    pub fn own_channel_group(
        &self,
        person: Option<PersonId>,
        channel: ChannelId,
    ) -> Option<GroupId> {
        let person = person?;
        let mut at = channel;
        // Every step goes up; the limit is for a broken file only.
        for _ in 0..=self.parents.len() {
            if let Some(group) = self.channel_groups.get(&(person, at)) {
                return Some(*group);
            }
            if self.needed(On::Channel(at), "b_channel_group_inheritance_end") != 0 {
                return None;
            }
            at = *self.parents.get(&at).filter(|p| **p != 0)?;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANN: PersonId = 1;
    const GUESTS: GroupId = 1;
    const ADMINS: GroupId = 2;
    const CLAN: GroupId = 3;
    const LEADERS: GroupId = 11;
    const ROOM: ChannelId = 1;
    const INNER: ChannelId = 2;
    const JOIN: &str = "i_channel_join_power";

    fn rules() -> Rules {
        Rules {
            parents: [(ROOM, 0), (INNER, ROOM)].into(),
            default_server_group: GUESTS,
            default_channel_group: 10,
            ..Rules::default()
        }
    }

    fn set(rules: &mut Rules, on: On, value: i32, flags: &str) {
        let value = Value {
            value,
            negate: flags.contains("negate"),
            skip: flags.contains("skip"),
        };
        let values = rules.values.entry(on).or_default();
        values.insert(JOIN.into(), value);
    }

    #[test]
    fn every_layer_overrides_the_ones_before() {
        let mut r = rules();
        let ann = |r: &Rules| r.of(Some(ANN), Some(ROOM), JOIN);
        assert_eq!(ann(&r), 0);
        set(&mut r, On::Group(GUESTS), 10, "");
        assert_eq!((ann(&r), r.of(None, Some(ROOM), JOIN)), (10, 10));
        r.server_groups.insert(ANN, vec![ADMINS]);
        assert_eq!(ann(&r), 0, "no longer in the default group");
        set(&mut r, On::Group(ADMINS), 75, "");
        assert_eq!(ann(&r), 75);
        set(&mut r, On::Person(ANN), 20, "");
        assert_eq!(ann(&r), 20);
        set(&mut r, On::Channel(ROOM), 30, "");
        assert_eq!(ann(&r), 30);
        r.channel_groups.insert((ANN, ROOM), LEADERS);
        set(&mut r, On::Group(LEADERS), 40, "");
        assert_eq!(ann(&r), 40);
        set(&mut r, On::PersonInChannel(ANN, ROOM), 50, "");
        assert_eq!(ann(&r), 50);
        assert_eq!(r.of(Some(ANN), None, JOIN), 20, "outside of a channel");
        assert_eq!(r.of(None, None, JOIN), 10);
    }

    #[test]
    fn several_server_groups() {
        let mut r = rules();
        r.server_groups.insert(ANN, vec![ADMINS, CLAN]);
        set(&mut r, On::Group(ADMINS), 50, "");
        set(&mut r, On::Group(CLAN), 100, "");
        assert_eq!(r.of(Some(ANN), None, JOIN), 100);
        set(&mut r, On::Group(CLAN), -1, "negate");
        assert_eq!(r.of(Some(ANN), None, JOIN), -1);
        set(&mut r, On::Group(ADMINS), -5, "negate");
        assert_eq!(r.of(Some(ANN), None, JOIN), -5);
    }

    #[test]
    fn skip_ignores_the_channel_but_not_the_person_in_it() {
        for skipper in [On::Group(GUESTS), On::Person(ANN)] {
            let mut r = rules();
            set(&mut r, skipper, 60, "skip");
            set(&mut r, On::Channel(ROOM), 1, "");
            r.channel_groups.insert((ANN, ROOM), LEADERS);
            set(&mut r, On::Group(LEADERS), 2, "");
            assert_eq!(r.of(Some(ANN), Some(ROOM), JOIN), 60);
            set(&mut r, On::PersonInChannel(ANN, ROOM), 3, "");
            assert_eq!(r.of(Some(ANN), Some(ROOM), JOIN), 3);
        }
    }

    #[test]
    fn channel_groups_reach_into_the_channels_below() {
        let mut r = rules();
        r.channel_groups.insert((ANN, ROOM), LEADERS);
        set(&mut r, On::Group(LEADERS), 40, "");
        assert_eq!(r.of(Some(ANN), Some(INNER), JOIN), 40);
        let end = [("b_channel_group_inheritance_end".to_string(), 1)];
        let end = end.map(|(n, value)| {
            (
                n,
                Value {
                    value,
                    ..Value::default()
                },
            )
        });
        r.values.insert(On::Channel(INNER), end.into());
        assert_eq!(r.of(Some(ANN), Some(INNER), JOIN), 0);

        r.values.remove(&On::Channel(INNER));
        let skip = [("b_client_skip_channelgroup_permissions".to_string(), 1)];
        let skip = skip.map(|(n, value)| {
            (
                n,
                Value {
                    value,
                    ..Value::default()
                },
            )
        });
        r.values.insert(On::Person(ANN), skip.into());
        assert_eq!(r.of(Some(ANN), Some(INNER), JOIN), 0);
    }

    #[test]
    fn a_circle_of_channels_ends() {
        let mut r = rules();
        r.parents = [(ROOM, INNER), (INNER, ROOM)].into();
        assert_eq!(r.own_channel_group(Some(ANN), ROOM), None);
    }
}
