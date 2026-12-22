//! The hotkeys of TeamSpeak 3 and 6 on Windows. Both keep each profile in the table
//! `ProtobufItems` as a protobuf message without a public description; the numbers here come
//! from real clients.

use std::collections::BTreeSet;

use rusqlite::Connection;
use voxden_remote::Action;

use crate::{
    actions,
    hotkey::{names, simplify, Hotkey, DEFAULT_TALK_KEY},
    keys::ESCAPE,
    settings::Settings,
};

/// Item: what it is, and the profile if it is one of hotkeys.
const ITEM_KIND: u64 = 6;
const KIND_HOTKEYS: u64 = 3;
const ITEM_PROFILE: u64 = 19;
/// Profile: its id and, repeated, its hotkeys.
const PROFILE_ID: u64 = 1;
const PROFILE_HOTKEY: u64 = 3;
/// Hotkey: `Down` or `Up`, the keys (repeated), the action and what exactly it does.
const HOTKEY_WHEN: u64 = 6;
const HOTKEY_KEY: u64 = 7;
const HOTKEY_ACTION: u64 = 8;
const HOTKEY_DETAIL: u64 = 11;
/// Key: its name, such as `Keyboard:120`.
const KEY_NAME: u64 = 1;

#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// Those VoxDen has as well, the ones to use first in front.
    pub hotkeys: Vec<Hotkey>,
    /// How many do something else or have keys VoxDen does not know.
    pub others: usize,
}

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of a protobuf message, or `None` if it is none.
fn fields(mut data: &[u8]) -> Option<Vec<(u64, Value<'_>)>> {
    let mut fields = Vec::new();
    while !data.is_empty() {
        let tag = varint(&mut data)?;
        let value = match tag & 7 {
            0 => Value::Number(varint(&mut data)?),
            1 => Value::Bytes(take(&mut data, 8)?),
            2 => {
                let len = varint(&mut data)?;
                Value::Bytes(take(&mut data, len.try_into().ok()?)?)
            }
            5 => Value::Bytes(take(&mut data, 4)?),
            _ => return None,
        };
        fields.push((tag >> 3, value));
    }
    Some(fields)
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7F) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (taken, rest) = data.split_at_checked(len)?;
    *data = rest;
    Some(taken)
}

fn number(fields: &[(u64, Value)], id: u64) -> Option<u64> {
    fields.iter().find_map(|(field, value)| match value {
        Value::Number(n) if *field == id => Some(*n),
        _ => None,
    })
}

fn all<'a>(fields: &'a [(u64, Value<'a>)], id: u64) -> impl Iterator<Item = &'a [u8]> {
    fields.iter().filter_map(move |(field, value)| match value {
        Value::Bytes(bytes) if *field == id => Some(*bytes),
        _ => None,
    })
}

fn text<'a>(fields: &'a [(u64, Value<'a>)], id: u64) -> &'a str {
    let bytes = all(fields, id).next().unwrap_or_default();
    std::str::from_utf8(bytes).unwrap_or_default()
}

/// The code of a key in VoxDen, see [`crate::keys`].
fn key(name: &str) -> Option<u16> {
    let (device, code) = name.split_once(':')?;
    let code: u16 = code.parse().ok()?;
    match device {
        // The codes of Windows, as in VoxDen.
        "Keyboard" => (0x08..=0xFE).contains(&code).then_some(code),
        // The number of the button; Windows has the codes 5 and 6 for the buttons 4 and 5.
        "Mouse" => (4..=5).contains(&code).then_some(code + 1),
        _ => None,
    }
    .filter(|code| *code != ESCAPE)
}

fn action(id: u64, detail: &str) -> Option<Action> {
    match (id, detail) {
        (48, "Toggle") => Some(Action::ToggleMicrophone),
        (64, "Toggle") => Some(Action::ToggleSpeakers),
        (320, "Activate") => Some(Action::Talk),
        (336, "Next Channel") => Some(Action::NextChannel),
        _ => None,
    }
}

fn keys(hotkey: &[(u64, Value)]) -> Option<BTreeSet<u16>> {
    let keys = all(hotkey, HOTKEY_KEY).map(|k| key(text(&fields(k)?, KEY_NAME)));
    let keys: BTreeSet<u16> = keys.collect::<Option<_>>()?;
    (!keys.is_empty()).then(|| simplify(keys))
}

fn read_profile(profile: &[(u64, Value)]) -> Found {
    let mut found = Found::default();
    let mut on_release = Vec::new();
    for hotkey in all(profile, PROFILE_HOTKEY).filter_map(fields) {
        let id = number(&hotkey, HOTKEY_ACTION).unwrap_or_default();
        let detail = text(&hotkey, HOTKEY_DETAIL);
        if (id, detail) == (320, "Deactivate") {
            // The end of push to talk, which TeamSpeak keeps as a hotkey of its own.
            continue;
        }
        match action(id, detail).zip(keys(&hotkey)) {
            // VoxDen acts when a key goes down, so take those that did the same first.
            Some((action, keys)) => match text(&hotkey, HOTKEY_WHEN) {
                "Up" => on_release.push(Hotkey { action, keys }),
                _ => found.hotkeys.push(Hotkey { action, keys }),
            },
            None => found.others += 1,
        }
    }
    found.hotkeys.append(&mut on_release);
    found
}

/// Reads the profile with the id `active`, or the first one if there is none with it.
pub fn read(db: &Connection, active: Option<&str>) -> Found {
    let items = || -> rusqlite::Result<Vec<Vec<u8>>> {
        let mut query = db.prepare("SELECT value FROM ProtobufItems ORDER BY key")?;
        // Version 6 stores them as text, which they are not.
        let bytes = query.query_map([], |r| Ok(r.get_ref(0)?.as_bytes()?.to_vec()))?;
        bytes.collect()
    };
    let items = items().unwrap_or_default();
    let mut profiles: Vec<_> = items
        .iter()
        .filter_map(|item| fields(item))
        .filter(|item| number(item, ITEM_KIND) == Some(KIND_HOTKEYS))
        .filter_map(|item| {
            let profile = all(&item, ITEM_PROFILE).next()?;
            let profile = fields(profile)?;
            Some((
                text(&profile, PROFILE_ID).to_string(),
                read_profile(&profile),
            ))
        })
        .collect();
    if profiles.is_empty() {
        return Found::default();
    }
    let index = profiles.iter().position(|(id, _)| Some(&**id) == active);
    profiles.swap_remove(index.unwrap_or(0)).1
}

/// Puts them into the settings, one per action. Returns what it did, for the log.
pub fn apply(found: &Found, settings: &mut Settings) -> Vec<String> {
    let mut log = Vec::new();
    let mut taken: Vec<&Hotkey> = Vec::new();
    let mut others = found.others;
    for hotkey in &found.hotkeys {
        if taken.iter().any(|t| t.action == hotkey.action) {
            others += 1;
            continue;
        }
        settings.set_keys(hotkey.action.clone(), hotkey.keys.clone());
        let action = actions::name(&hotkey.action);
        log.push(format!("hotkey: {action} = {}", names(&hotkey.keys)));
        taken.push(hotkey);
    }
    // The key VoxDen starts with must not do two things at once.
    let default = BTreeSet::from([DEFAULT_TALK_KEY]);
    let used = taken.iter().any(|h| h.keys == default);
    if used && !taken.iter().any(|h| h.action == Action::Talk) {
        settings.set_keys(Action::Talk, BTreeSet::new());
    }
    if others > 0 {
        log.push(format!(
            "not taken over: {others} more hotkeys (VoxDen has one per action, and not all actions)"
        ));
    }
    log
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::keys::{CTRL, SHIFT};

    fn bytes(id: u64, value: &[u8]) -> Vec<u8> {
        let mut out = vec![(id << 3 | 2) as u8];
        if id > 15 {
            out = vec![(id << 3 | 2) as u8 | 0x80, (id >> 4) as u8];
        }
        let len = value.len();
        if len > 127 {
            out.push(len as u8 | 0x80);
        }
        out.push(if len > 127 {
            (len >> 7) as u8
        } else {
            len as u8
        });
        out.extend(value);
        out
    }

    fn hotkey(when: &str, keys: &[&str], action: u64, detail: &str) -> Vec<u8> {
        let mut out = vec![4 << 3, 1];
        out.extend(bytes(HOTKEY_WHEN, when.as_bytes()));
        for key in keys {
            out.extend(bytes(HOTKEY_KEY, &bytes(KEY_NAME, key.as_bytes())));
        }
        out.push((HOTKEY_ACTION << 3) as u8);
        if action > 127 {
            out.push(action as u8 | 0x80);
        }
        out.push(if action > 127 { action >> 7 } else { action } as u8);
        out.extend(bytes(HOTKEY_DETAIL, detail.as_bytes()));
        // The name in the language of the user.
        out.extend(bytes(13, "Irgendwas – Umschalten".as_bytes()));
        out
    }

    fn profile(id: &str, hotkeys: &[Vec<u8>]) -> Vec<u8> {
        let mut profile = bytes(PROFILE_ID, id.as_bytes());
        profile.extend(bytes(2, b"Standard"));
        for hotkey in hotkeys {
            profile.extend(bytes(PROFILE_HOTKEY, hotkey));
        }
        let mut item = vec![(ITEM_KIND << 3) as u8, KIND_HOTKEYS as u8];
        item.extend(bytes(ITEM_PROFILE, &profile));
        item
    }

    /// The same as in a real client.
    pub fn insert(db: &Connection) {
        let mine = profile(
            "mine",
            &[
                hotkey("Up", &["Keyboard:112"], 48, "Toggle"),
                hotkey(
                    "Down",
                    &["Keyboard:162", "Keyboard:160", "Keyboard:120"],
                    48,
                    "Toggle",
                ),
                hotkey("Down", &["Keyboard:220"], 64, "Toggle"),
                hotkey("Down", &["Keyboard:162", "Keyboard:83"], 80, "Toggle"),
                hotkey("Down", &["Mouse:5"], 320, "Activate"),
                hotkey("Up", &["Mouse:5"], 320, "Deactivate"),
                hotkey(
                    "Down",
                    &["Keyboard:162", "Keyboard:121"],
                    336,
                    "Next Channel",
                ),
                hotkey("Down", &["Gamepad:1"], 64, "Toggle"),
            ],
        );
        let other = profile("other", &[hotkey("Down", &["Mouse:4"], 64, "Toggle")]);
        db.execute_batch("CREATE TABLE ProtobufItems (timestamp INTEGER, key TEXT, value TEXT)")
            .unwrap();
        let items = [&other[..], &mine[..], b"\x8a\xafu\xb0", b""];
        for (key, item) in items.iter().enumerate() {
            let sql = "INSERT INTO ProtobufItems VALUES (0, ?1, ?2)";
            db.execute(sql, (key.to_string(), item)).unwrap();
        }
    }

    fn keys(settings: &Settings, action: Action) -> Vec<u16> {
        settings
            .keys(&action)
            .into_iter()
            .flatten()
            .copied()
            .collect()
    }

    #[test]
    fn takes_those_of_the_active_profile() {
        let db = Connection::open_in_memory().unwrap();
        insert(&db);
        let found = read(&db, Some("mine"));
        assert_eq!(found.others, 2);
        let mut settings = Settings::default();
        let log = apply(&found, &mut settings);
        assert_eq!(keys(&settings, Action::Talk), [6]);
        // The one that acts when the key goes down.
        assert_eq!(
            keys(&settings, Action::ToggleMicrophone),
            [SHIFT, CTRL, 120]
        );
        assert_eq!(keys(&settings, Action::ToggleSpeakers), [220]);
        assert_eq!(keys(&settings, Action::NextChannel), [CTRL, 121]);
        assert_eq!(log.len(), 5);
        assert!(log.contains(&"hotkey: Mute microphone = Ctrl + Shift + F9".to_string()));
        assert!(log[4].contains("3 more"), "{}", log[4]);
    }

    #[test]
    fn the_first_talk_key_makes_room() {
        let db = Connection::open_in_memory().unwrap();
        insert(&db);
        // Version 6 does not say which profile is active.
        let mut settings = Settings::default();
        apply(&read(&db, None), &mut settings);
        assert_eq!(keys(&settings, Action::ToggleSpeakers), [DEFAULT_TALK_KEY]);
        assert!(keys(&settings, Action::Talk).is_empty());
    }

    #[test]
    fn broken_data_is_no_hotkey() {
        let db = Connection::open_in_memory().unwrap();
        assert_eq!(read(&db, None), Found::default());
        let whole = profile("mine", &[hotkey("Down", &["Mouse:5"], 320, "Activate")]);
        for end in 0..whole.len() {
            assert!(
                end == 0 || end == 2 || fields(&whole[..end]).is_none(),
                "{end}"
            );
        }
        assert_eq!(key("Mouse:1"), None);
        assert_eq!(key("Keyboard:27"), None);
        assert_eq!(key("Keyboard:70000"), None);
    }
}
