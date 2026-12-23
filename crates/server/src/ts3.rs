//! Takes over channels, groups, members, rights and bans from the database of a
//! TeamSpeak 3 server: `ts3server.sqlitedb` or a dump of MariaDB. The file itself is never
//! changed.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write as _,
    fs,
    io::{Cursor, Read as _},
    net::IpAddr,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, types::ValueRef, Connection, Row};
use voxden_proto::{
    clean_line, icon_id, is_icon, rights, GroupKind, Value, MAX_CHANNEL_NAME_CHARS,
    MAX_DESCRIPTION_CHARS, MAX_ICON_BYTES, MAX_ICON_SIDE, MAX_NICK_CHARS, MAX_TOPIC_CHARS,
    OWN_ICONS,
};

use crate::{
    rights::On,
    store::{self, now, KeyFor, NewChannel, Store},
    ts3_dump,
};

/// What the import reads.
const TABLES: &[&str] = &[
    "servers",
    "server_properties",
    "channels",
    "channel_properties",
    "clients",
    "groups_server",
    "groups_channel",
    "group_server_to_client",
    "group_channel_to_client",
    "perm_server_group",
    "perm_channel_groups",
    "perm_channel",
    "perm_client",
    "perm_channel_clients",
    "bans",
];

pub const KEYS_FILE: &str = "ts3-keys.txt";

/// Numbers as TeamSpeak uses them.
type Id = i64;

#[derive(Debug, Default)]
struct Ts3Channel {
    id: Id,
    parent: Id,
    /// The channel above it on the same level, 0 = first.
    after: Id,
    name: String,
    topic: String,
    description: String,
    has_password: bool,
    /// The hash of its password: TeamSpeak 3 keeps it in base64, see `store::set_ts3_password`.
    password_hash: Option<[u8; 20]>,
    max_users: u32,
    has_family_limit: bool,
    default: bool,
    needed_talk_power: i32,
}

#[derive(Debug)]
struct Ts3Group {
    id: Id,
    kind: GroupKind,
    name: String,
}

#[derive(Debug)]
struct Ts3Person {
    uid: String,
    nick: String,
}

/// On what a right is set, with TeamSpeak's numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Group(GroupKind, Id),
    Channel(Id),
    Person(Id),
    PersonInChannel(Id, Id),
}

#[derive(Debug)]
struct Ts3Ban {
    ip: String,
    uid: String,
    name: String,
    reason: String,
    by: String,
    until: u64,
}

/// Powers for managing groups and rights, and what asks for them.
const MANAGING: &[(&str, &str)] = &[
    ("i_group_modify_power", "i_group_needed_modify_power"),
    (
        "i_group_member_add_power",
        "i_group_needed_member_add_power",
    ),
    (
        "i_group_member_remove_power",
        "i_group_needed_member_remove_power",
    ),
    (
        "i_channel_permission_modify_power",
        "i_channel_needed_permission_modify_power",
    ),
    (
        "i_client_permission_modify_power",
        "i_client_needed_permission_modify_power",
    ),
];

/// What the file says about one virtual server.
#[derive(Debug, Default)]
pub struct Ts3 {
    name: String,
    port: Id,
    max_users: Id,
    has_password: bool,
    /// The salt of its channel passwords: the key pair of the virtual server.
    password_salt: String,
    /// Parents before their children, in the right order.
    channels: Vec<Ts3Channel>,
    groups: Vec<Ts3Group>,
    default_server_group: Id,
    default_channel_group: Id,
    channel_admin_group: Id,
    /// Only those with a group or rights of their own.
    people: BTreeMap<Id, Ts3Person>,
    /// Person, group, channel (0 for server groups).
    members: Vec<(Id, GroupKind, Id, Id)>,
    rights: Vec<(Target, String, Value)>,
    /// How many rights the file has.
    right_count: usize,
    /// The group that takes the place of the query admin, and how many rights only they
    /// could manage.
    heir: Option<(Id, usize)>,
    bans: Vec<Ts3Ban>,
    /// The ID that names the folder in which a TeamSpeak client keeps the server's icons.
    uid: String,
    icons: Option<Icons>,
    /// Where TeamSpeak clients load the picture of the server from.
    banner: String,
}

/// The icon files that were found, those of the groups first.
#[derive(Debug, Default)]
struct Icons {
    files: Vec<Vec<u8>>,
    skipped: usize,
}

fn text(row: &Row, i: usize) -> rusqlite::Result<String> {
    // Old servers wrote names that are not valid UTF-8, and numbers where text belongs.
    Ok(match row.get_ref(i)? {
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => n.to_string(),
        ValueRef::Null => String::new(),
    })
}

fn number(row: &Row, i: usize) -> rusqlite::Result<i64> {
    Ok(match row.get_ref(i)? {
        ValueRef::Integer(n) => n,
        ValueRef::Text(_) => text(row, i)?.trim().parse().unwrap_or(0),
        _ => 0,
    })
}

fn all<T>(
    db: &Connection,
    sql: &str,
    server: Id,
    row: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut query = db.prepare(sql)?;
    let rows = query.query_map([server], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// A copy to read from, so nothing next to the original is touched.
fn open_copy(file: &Path) -> Result<(Option<tempfile::TempDir>, Connection)> {
    ensure!(file.is_file(), "there is no file {}", file.display());
    let mut start = Vec::new();
    let cannot_read = || format!("cannot read {}", file.display());
    let opened = fs::File::open(file).with_context(cannot_read)?;
    opened.take(1000).read_to_end(&mut start)?;
    if ts3_dump::is_dump(&start) {
        let data = fs::read(file).with_context(cannot_read)?;
        let db = ts3_dump::read(&data, TABLES).with_context(cannot_read)?;
        for table in TABLES {
            ensure!(
                db.table_exists(None, *table)?,
                "{} is no dump of a whole TeamSpeak 3 database (no table \"{table}\")",
                file.display()
            );
        }
        return Ok((None, db));
    }
    let dir = tempfile::tempdir()?;
    let copy = dir.path().join("ts3.db");
    fs::copy(file, &copy).with_context(cannot_read)?;
    // If the server was not stopped, the newest changes are in this second file.
    let mut wal = file.as_os_str().to_owned();
    wal.push("-wal");
    if Path::new(&wal).is_file() {
        fs::copy(&wal, dir.path().join("ts3.db-wal"))?;
    }
    let db = Connection::open(&copy)?;
    let tables = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .and_then(|mut q| {
            q.query_map([], |r| r.get(0))?
                .collect::<Result<HashSet<String>, _>>()
        });
    let Ok(tables) = tables else {
        bail!(
            "{} is not a TeamSpeak 3 database. It has to be a copy of ts3server.sqlitedb or, for \
             servers that use MariaDB, a dump.",
            file.display()
        );
    };
    for table in TABLES {
        ensure!(
            tables.contains(*table),
            "{} is not complete (no table \"{table}\"). Stop the TeamSpeak server, \
             copy ts3server.sqlitedb again and start it afterwards.",
            file.display()
        );
    }
    Ok((Some(dir), db))
}

/// Reads one virtual server. If the file has several, `server` has to say which.
pub fn read(file: &Path, server: Option<i64>) -> Result<Ts3> {
    let (_dir, db) = open_copy(file)?;
    let servers: Vec<(Id, Id, String)> = all(
        &db,
        "SELECT s.server_id, s.server_port, (SELECT value FROM server_properties p
            WHERE p.server_id = s.server_id AND ident = 'virtualserver_name')
         FROM servers s WHERE ?1 = 0 ORDER BY s.server_id",
        0,
        |r| Ok((number(r, 0)?, number(r, 1)?, text(r, 2)?)),
    )?;
    let listed = || {
        let lines = servers
            .iter()
            .map(|(id, port, name)| format!("  --server {id}   \"{name}\", port {port}"));
        lines.collect::<Vec<_>>().join("\n")
    };
    let chosen = match (server, servers.as_slice()) {
        (_, []) => bail!("there is no virtual server in this file"),
        (None, [one]) => one,
        (None, _) => bail!(
            "there are several servers in this file, choose one:\n{}",
            listed()
        ),
        (Some(id), _) => servers
            .iter()
            .find(|s| s.0 == id)
            .with_context(|| format!("there is no server {id} in this file:\n{}", listed()))?,
    };
    let (server, port, name) = chosen.clone();
    let mut ts3 = Ts3 {
        name,
        port,
        ..Ts3::default()
    };

    let sql = "SELECT ident, value FROM server_properties WHERE server_id = ?1";
    let properties: HashMap<String, String> =
        all(&db, sql, server, |r| Ok((text(r, 0)?, text(r, 1)?)))?
            .into_iter()
            .collect();
    let property = |name: &str| -> Id {
        let value = properties.get(&format!("virtualserver_{name}"));
        value.and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    };
    ts3.uid = (properties.get("virtualserver_unique_identifier").cloned()).unwrap_or_default();
    ts3.banner = (properties.get("virtualserver_hostbanner_gfx_url").cloned()).unwrap_or_default();
    ts3.max_users = property("maxclients");
    ts3.has_password = property("flag_password") != 0;
    ts3.password_salt = (properties.get("virtualserver_keypair").cloned()).unwrap_or_default();
    ts3.default_server_group = property("default_server_group");
    ts3.default_channel_group = property("default_channel_group");
    ts3.channel_admin_group = property("default_channel_admin_group");

    ts3.read_channels(&db, server)?;
    ts3.read_groups(&db, server)?;
    ts3.read_members_and_rights(&db, server)?;
    ts3.right_count = ts3.rights.len();
    ts3.replace_query_admin();
    let sql = "SELECT ban_ip, ban_uid, ban_name, ban_reason, ban_invoker_name, ban_timestamp,
        ban_length FROM bans WHERE server_id = ?1 OR server_id = 0 ORDER BY ban_id";
    ts3.bans = all(&db, sql, server, |r| {
        let (start, length) = (number(r, 5)?, number(r, 6)?);
        Ok(Ts3Ban {
            ip: text(r, 0)?,
            uid: text(r, 1)?,
            name: text(r, 2)?,
            reason: text(r, 3)?,
            by: text(r, 4)?,
            until: if length == 0 {
                0
            } else {
                (start + length).max(1) as u64
            },
        })
    })?;
    ts3.bans.retain(|b| b.until == 0 || b.until > now());
    Ok(ts3)
}

impl Ts3 {
    fn read_channels(&mut self, db: &Connection, server: Id) -> Result<()> {
        let sql = "SELECT channel_id, channel_parent_id FROM channels WHERE server_id = ?1
            ORDER BY channel_id";
        let mut channels: BTreeMap<Id, Ts3Channel> = all(db, sql, server, |r| {
            let (id, parent) = (number(r, 0)?, number(r, 1)?);
            Ok((
                id,
                Ts3Channel {
                    id,
                    parent,
                    ..Ts3Channel::default()
                },
            ))
        })?
        .into_iter()
        .collect();

        let sql = "SELECT id, ident, value FROM channel_properties WHERE server_id = ?1";
        let mut limited = HashSet::new();
        for (id, name, value) in all(db, sql, server, |r| {
            Ok((number(r, 0)?, text(r, 1)?, text(r, 2)?))
        })? {
            let Some(c) = channels.get_mut(&id) else {
                continue;
            };
            let number: i64 = value.trim().parse().unwrap_or(0);
            match name.as_str() {
                "channel_name" => c.name = clean_line(&value, MAX_CHANNEL_NAME_CHARS),
                "channel_topic" => c.topic = clean_line(&value, MAX_TOPIC_CHARS),
                "channel_description" => {
                    c.description = value.chars().take(MAX_DESCRIPTION_CHARS).collect()
                }
                "channel_order" => c.after = number,
                "channel_flag_password" => c.has_password = number != 0,
                "channel_password" => c.password_hash = ts3_password(&value),
                "channel_flag_default" => c.default = number != 0,
                "channel_maxclients" => c.max_users = number.try_into().unwrap_or(0),
                "channel_flag_maxclients_unlimited" if number == 0 => {
                    limited.insert(id);
                }
                "channel_maxfamilyclients" => c.has_family_limit = number > 0,
                "channel_needed_talk_power" => c.needed_talk_power = number as i32,
                _ => {}
            }
        }
        for c in channels.values_mut() {
            if !limited.contains(&c.id) {
                c.max_users = 0;
            }
            if c.name.is_empty() {
                c.name = format!("Channel {}", c.id);
            }
        }
        ensure!(!channels.is_empty(), "this server has no channels");

        // Every level is a chain: each channel names the one above it.
        let mut below: HashMap<Id, Vec<Id>> = HashMap::new();
        for c in channels.values() {
            let known = channels.contains_key(&c.parent);
            below
                .entry(if known { c.parent } else { 0 })
                .or_default()
                .push(c.id);
        }
        for ids in below.values_mut() {
            let mut sorted = Vec::new();
            let mut left: Vec<Id> = std::mem::take(ids);
            let mut last = 0;
            while let Some(i) = left.iter().position(|id| channels[id].after == last) {
                last = left.remove(i);
                sorted.push(last);
            }
            // A broken chain: better at the end than lost.
            sorted.append(&mut left);
            *ids = sorted;
        }
        let mut open = below.remove(&0).unwrap_or_default();
        open.reverse();
        while let Some(id) = open.pop() {
            let mut children = below.remove(&id).unwrap_or_default();
            children.reverse();
            open.extend(children);
            let mut channel = channels.remove(&id).context("broken channel tree")?;
            if !self.channels.iter().any(|c| c.id == channel.parent) {
                channel.parent = 0;
            }
            self.channels.push(channel);
        }
        ensure!(
            channels.is_empty(),
            "the channel tree in the file is broken"
        );
        Ok(())
    }

    fn read_groups(&mut self, db: &Connection, server: Id) -> Result<()> {
        for (kind, table) in [
            (GroupKind::Server, "groups_server"),
            (GroupKind::Channel, "groups_channel"),
        ] {
            // 0 = template, 2 = for query logins.
            let sql = format!(
                "SELECT group_id, name FROM {table} WHERE server_id = ?1 AND type = 1
                 ORDER BY group_id"
            );
            self.groups.extend(all(db, &sql, server, |r| {
                let id = number(r, 0)?;
                let name = clean_line(&text(r, 1)?, MAX_CHANNEL_NAME_CHARS);
                Ok(Ts3Group { id, kind, name })
            })?);
        }
        for (kind, id, what) in [
            (GroupKind::Server, self.default_server_group, "server group"),
            (
                GroupKind::Channel,
                self.default_channel_group,
                "channel group",
            ),
            (
                GroupKind::Channel,
                self.channel_admin_group,
                "channel admin group",
            ),
        ] {
            ensure!(self.has_group(kind, id), "the default {what} is missing");
        }
        Ok(())
    }

    fn has_group(&self, kind: GroupKind, id: Id) -> bool {
        self.groups.iter().any(|g| g.id == id && g.kind == kind)
    }

    fn read_members_and_rights(&mut self, db: &Connection, server: Id) -> Result<()> {
        let sql = "SELECT client_id, client_unique_id, client_nickname FROM clients
            WHERE server_id = ?1";
        let mut known: HashMap<Id, Ts3Person> = all(db, sql, server, |r| {
            let nick = clean_line(&text(r, 2)?, MAX_NICK_CHARS);
            let uid = text(r, 1)?;
            Ok((number(r, 0)?, Ts3Person { uid, nick }))
        })?
        .into_iter()
        .collect();
        // Not a person, but the login every server has for guests of its query interface.
        known.retain(|_, p| p.uid != "ServerQuery");
        let channels: HashSet<Id> = self.channels.iter().map(|c| c.id).collect();
        let mut wanted = BTreeSet::new();

        // In both tables the client comes first.
        for (kind, table, default) in [
            (
                GroupKind::Server,
                "group_server_to_client",
                self.default_server_group,
            ),
            (
                GroupKind::Channel,
                "group_channel_to_client",
                self.default_channel_group,
            ),
        ] {
            let sql = format!("SELECT id1, group_id, id2 FROM {table} WHERE server_id = ?1");
            for (person, group, channel) in all(db, &sql, server, |r| {
                Ok((number(r, 0)?, number(r, 1)?, number(r, 2)?))
            })? {
                let channel = match kind {
                    GroupKind::Server => 0,
                    GroupKind::Channel if channels.contains(&channel) => channel,
                    GroupKind::Channel => continue,
                };
                if group != default && self.has_group(kind, group) && known.contains_key(&person) {
                    self.members.push((person, kind, group, channel));
                    wanted.insert(person);
                }
            }
        }

        for table in [
            "perm_server_group",
            "perm_channel_groups",
            "perm_channel",
            "perm_client",
            "perm_channel_clients",
        ] {
            let sql = format!(
                "SELECT id1, id2, perm_id, perm_value, perm_negated, perm_skip FROM {table}
                 WHERE server_id = ?1"
            );
            for (id1, id2, name, value) in all(db, &sql, server, |r| {
                let value = Value {
                    // Only icons use the numbers above i32.
                    value: number(r, 3)? as i32,
                    negate: number(r, 4)? != 0,
                    skip: number(r, 5)? != 0,
                };
                Ok((number(r, 0)?, number(r, 1)?, text(r, 2)?, value))
            })? {
                let target = match table {
                    "perm_server_group" => Target::Group(GroupKind::Server, id1),
                    "perm_channel_groups" => Target::Group(GroupKind::Channel, id1),
                    "perm_channel" => Target::Channel(id1),
                    "perm_client" => Target::Person(id1),
                    // Here the channel comes first.
                    _ => Target::PersonInChannel(id2, id1),
                };
                let exists = match target {
                    Target::Group(kind, id) => self.has_group(kind, id),
                    Target::Channel(c) => channels.contains(&c),
                    Target::Person(p) => known.contains_key(&p),
                    Target::PersonInChannel(p, c) => {
                        known.contains_key(&p) && channels.contains(&c)
                    }
                };
                if !exists || name.is_empty() {
                    continue;
                }
                if let Target::Person(p) | Target::PersonInChannel(p, _) = target {
                    wanted.insert(p);
                }
                self.rights.push((target, name, value));
            }
        }
        for id in wanted {
            if let Some(person) = known.remove(&id) {
                self.people.insert(id, person);
            }
        }
        Ok(())
    }

    /// The query admin stands above all groups of a TeamSpeak server. Groups they made ask
    /// for more power than anybody has, so nobody could ever change them in VoxDen. That
    /// is why the strongest group gets to manage everything.
    fn replace_query_admin(&mut self) {
        let strongest = self
            .rights
            .iter()
            .filter_map(|(target, name, value)| match target {
                Target::Group(GroupKind::Server, id) if name == MANAGING[0].0 => {
                    Some((value.value, std::cmp::Reverse(*id)))
                }
                _ => None,
            })
            .max();
        let Some((power, std::cmp::Reverse(heir))) = strongest.filter(|(power, _)| *power > 0)
        else {
            return;
        };
        let on_heir = Target::Group(GroupKind::Server, heir);
        let mut changed = 0;
        let value = Value {
            value: power,
            ..Value::default()
        };
        let mut raise = |rights: &mut Vec<(Target, String, Value)>, name: &str| -> i32 {
            let found = rights
                .iter_mut()
                .find(|(t, n, _)| *t == on_heir && n == name);
            match found {
                Some((_, _, v)) if v.value > 0 => return v.value,
                Some((_, _, v)) => v.value = power,
                None => rights.push((on_heir, name.into(), value)),
            }
            changed += 1;
            power
        };
        let hand_out = raise(&mut self.rights, "i_permission_modify_power");
        let mut limits = HashMap::new();
        for (power, needed) in MANAGING {
            limits.insert(needed.to_string(), raise(&mut self.rights, power));
        }
        for (name, _) in rights::KNOWN {
            raise(&mut self.rights, &rights::grant_of(name));
        }
        for (target, name, value) in &mut self.rights {
            let limit = match limits.get(name) {
                Some(limit) => *limit,
                None if *target == on_heir && rights::is_grant(name) => hand_out,
                None => continue,
            };
            if value.value > limit {
                value.value = limit;
                changed += 1;
            }
        }
        self.heir = Some((heir, changed));
    }

    /// Bans by a plain IP address, each one once: TeamSpeak often has the same several times.
    fn ip_bans(&self) -> Vec<(&Ts3Ban, IpAddr)> {
        let mut seen = HashSet::new();
        let bans = self.bans.iter().filter_map(|b| Some((b, plain_ip(&b.ip)?)));
        bans.filter(|(b, ip)| seen.insert((*ip, b.until))).collect()
    }

    /// Reads the icons in these folders: the one of the server or of a TeamSpeak client.
    pub fn take_icons(&mut self, dirs: &[PathBuf]) -> Result<()> {
        let mut files = icon_files(dirs)?;
        let mut icons = Icons::default();
        let mut numbers = HashMap::new();
        // If there is not room for all, those of the groups are more important.
        let used: BTreeSet<u32> = self.group_icons().map(|(icon, _)| icon).collect();
        let used: Vec<_> = (used.iter())
            .filter_map(|n| files.remove_entry(n))
            .collect();
        for (number, path) in used.into_iter().chain(files) {
            match read_icon(&path) {
                Some(data) if icons.files.len() < store::MAX_ICONS => {
                    numbers.insert(number, icon_id(&data));
                    icons.files.push(data);
                }
                _ => icons.skipped += 1,
            }
        }
        // VoxDen numbers icons by their content. That is another number for files that were
        // converted, and for some that TeamSpeak itself has under a number that does not fit.
        for (_, name, value) in &mut self.rights {
            if name == "i_icon_id" {
                if let Some(number) = numbers.get(&(value.value as u32)) {
                    value.value = *number as i32;
                }
            }
        }
        self.icons = Some(icons);
        Ok(())
    }

    /// The icon files that were taken, for the store.
    pub fn icons(&self) -> &[Vec<u8>] {
        self.icons.as_ref().map_or(&[], |i| &i.files)
    }

    /// Groups with an icon that is a file, not one of those every client has.
    fn group_icons(&self) -> impl Iterator<Item = (u32, &str)> {
        self.rights.iter().filter_map(|(target, name, value)| {
            let icon = value.value as u32;
            let Target::Group(kind, id) = target else {
                return None;
            };
            let group = self
                .groups
                .iter()
                .find(|g| g.id == *id && g.kind == *kind)?;
            (name == "i_icon_id" && icon >= OWN_ICONS).then_some((icon, group.name.as_str()))
        })
    }

    /// Which groups lose their icon, and where it may still be.
    fn icon_note(&self) -> Option<String> {
        let taken: HashSet<u32> = self.icons().iter().map(|data| icon_id(data)).collect();
        let missing: Vec<&str> = self
            .group_icons()
            .filter(|(icon, _)| !taken.contains(icon))
            .map(|(_, group)| group)
            .collect();
        let skipped = self.icons.as_ref().map_or(0, |i| i.skipped);
        let mut note = String::new();
        if skipped > 0 {
            note += &format!(
                "Icon files left out: {skipped} (too large, no picture, or more than {} files). ",
                store::MAX_ICONS
            );
        }
        if !missing.is_empty() {
            note += &format!(
                "The icons of these groups are missing: {}. Name the folder they are in with \
                 --icons. ",
                missing.join(", ")
            );
            if !self.uid.is_empty() {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let folder = STANDARD.encode(&self.uid);
                note += &format!(
                    "Icons the server has lost are often still on the computer of somebody who \
                     uses it, in %APPDATA%\\TS3Client\\cache\\{folder}\\icons "
                );
            }
        }
        (!note.is_empty()).then(|| note.trim_end().to_string())
    }

    /// What will be taken over and what will not, for the admin to read first.
    pub fn report(&self) -> String {
        let mut out = String::new();
        let mut line = |text: String| writeln!(out, "{text}").expect("writing to a string");
        let count = |kind| self.groups.iter().filter(|g| g.kind == kind).count();
        let with_password = |known: bool| -> Vec<&str> {
            self.channels
                .iter()
                .filter(|c| c.has_password && !c.default)
                .filter(|c| c.password_hash.is_some() == known)
                .map(|c| c.name.as_str())
                .collect()
        };
        let (kept, locked) = (with_password(true), with_password(false));
        let bans = self.ip_bans().len();

        line(format!(
            "TeamSpeak 3 server \"{}\", port {}",
            self.name, self.port
        ));
        line("\nThis is taken over:".into());
        line(format!("  {:>6}  channels", self.channels.len()));
        line(format!("  {:>6}  server groups", count(GroupKind::Server)));
        line(format!(
            "  {:>6}  channel groups",
            count(GroupKind::Channel)
        ));
        line(format!(
            "  {:>6}  people with groups or rights of their own",
            self.people.len()
        ));
        line(format!("  {:>6}  rights", self.right_count));
        let noun = if bans == 1 { "ban" } else { "bans" };
        line(format!("  {bans:>6}  {noun} by IP address"));
        if let Some(icons) = &self.icons {
            line(format!("  {:>6}  icons", icons.files.len()));
        }

        let mut notes: Vec<String> = Vec::new();
        if !kept.is_empty() {
            notes.push(format!(
                "These channels keep their password from TeamSpeak 3 until an admin sets a new \
                 one: {}",
                kept.join(", ")
            ));
        }
        if !locked.is_empty() {
            notes.push(format!(
                "The file does not tell the password of these channels. They stay closed until \
                 an admin sets a new one: {}",
                locked.join(", ")
            ));
        }
        if self.has_password {
            notes.push(
                "The server had a password. VoxDen has its own one in voxden-server.toml: set it."
                    .into(),
            );
        }
        if let Some((heir, count)) = self.heir.filter(|(_, count)| *count > 0) {
            let mut groups = self.groups.iter();
            let group = groups.find(|g| g.kind == GroupKind::Server && g.id == heir);
            let name = group.map_or("", |g| g.name.as_str());
            notes.push(format!(
                "Only the query admin could manage everything. VoxDen has none, so the group \
                 \"{name}\" takes that place: {count} rights are adjusted for it."
            ));
        }
        let other_bans = self.bans.iter().filter(|b| plain_ip(&b.ip).is_none());
        let other_bans = other_bans.count();
        if other_bans > 0 {
            notes.push(format!(
                "Bans by name, identity or address pattern cannot be taken over: {other_bans}. \
                 People who are banned by identity get no key."
            ));
        }
        let families = self.channels.iter().filter(|c| c.has_family_limit);
        let families = families.count();
        if families > 0 {
            notes.push(format!(
                "{families} channels limit the users including the channels inside of them. \
                 VoxDen only knows limits for single channels."
            ));
        }
        let hidden = self.rights.iter().any(|(target, name, value)| {
            let is_channel = matches!(target, Target::Channel(_));
            is_channel && name == "i_channel_needed_subscribe_power" && value.value > 0
        });
        if hidden {
            notes.push(
                "Some channels hide who is in them (subscribe power). In VoxDen everybody \
                 sees that."
                    .into(),
            );
        }
        notes.extend(self.icon_note());
        if !self.banner.is_empty() {
            notes.push(format!(
                "The picture of the server is at {} Save it and add it in VoxDen under Server > \
                 Server picture.",
                clean_line(&self.banner, MAX_DESCRIPTION_CHARS)
            ));
        }
        if !notes.is_empty() {
            line("\nPlease note:".into());
            for note in notes {
                line(format!("  - {}", wrapped(&note, 4)));
            }
        }

        let idle: BTreeSet<&str> = self
            .rights
            .iter()
            .map(|(_, name, _)| name.as_str())
            .filter(|n| !rights::is_known(n) && !rights::is_grant(n))
            .collect();
        if !idle.is_empty() {
            let names: Vec<&str> = idle.into_iter().collect();
            line(format!(
                "\n{} kinds of rights are stored, but do nothing yet because VoxDen does not \
                 have\nthe feature or handles it differently:",
                names.len()
            ));
            line(format!("  {}", wrapped(&names.join(", "), 2)));
        }
        out
    }

    /// Replaces channels, groups, members and rights in `store`. Returns the text with the
    /// keys: everybody needs one to prove that the old rights are theirs.
    pub fn apply(&self, store: &mut Store) -> Result<String> {
        store.change(|tx| {
            // Echo channels are VoxDen's own, so keep them.
            let mut query = tx.prepare("SELECT name FROM channels WHERE echo != 0")?;
            let echoes: Vec<String> = query
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            drop(query);
            for table in [
                "channels",
                "groups",
                "people",
                "members",
                "rights",
                "keys",
                // They belong to groups and channels that are gone.
                "api_tokens",
                "locks",
            ] {
                tx.execute(&format!("DELETE FROM {table}"), [])?;
            }

            let mut groups = HashMap::new();
            for g in &self.groups {
                groups.insert((g.kind, g.id), store::new_group(tx, g.kind, &g.name)?);
            }
            for (name, kind, id) in [
                (
                    "default_server_group",
                    GroupKind::Server,
                    self.default_server_group,
                ),
                (
                    "default_channel_group",
                    GroupKind::Channel,
                    self.default_channel_group,
                ),
                (
                    "channel_admin_group",
                    GroupKind::Channel,
                    self.channel_admin_group,
                ),
            ] {
                store::set_setting(tx, name, groups[&(kind, id)])?;
            }

            let mut channels = HashMap::from([(0, 0)]);
            for (i, c) in self.channels.iter().enumerate() {
                let id = store::new_channel(
                    tx,
                    &NewChannel {
                        parent: channels[&c.parent],
                        sort: i as i64,
                        name: &c.name,
                        topic: &c.topic,
                        description: &c.description,
                        max_users: c.max_users,
                        echo: false,
                        temporary: false,
                    },
                )?;
                channels.insert(c.id, id);
                if c.has_password && !c.default {
                    match &c.password_hash {
                        Some(hash) => {
                            let salt = self.password_salt.as_bytes();
                            store::set_ts3_password(tx, id, hash, salt)?
                        }
                        // Nobody knows this one, so the channel is closed, not open.
                        None => store::lock_channel(tx, id)?,
                    }
                }
                if c.needed_talk_power != 0 {
                    let value = Value {
                        value: c.needed_talk_power,
                        ..Value::default()
                    };
                    let name = "i_client_needed_talk_power";
                    store::set_right(tx, On::Channel(id), name, Some(value))?;
                }
            }
            let start = self.channels.iter().find(|c| c.default);
            let start = start.unwrap_or(&self.channels[0]);
            store::set_setting(tx, "default_channel", channels[&start.id])?;
            for (i, name) in echoes.iter().enumerate() {
                store::new_channel(
                    tx,
                    &NewChannel {
                        parent: 0,
                        sort: (self.channels.len() + i) as i64,
                        name,
                        topic: "",
                        description: "",
                        max_users: 0,
                        echo: true,
                        temporary: false,
                    },
                )?;
            }

            let mut people = HashMap::new();
            for (id, p) in &self.people {
                let sql = "INSERT INTO people (nick, ts3_uid) VALUES (?1, ?2)";
                tx.execute(sql, params![p.nick, p.uid])?;
                people.insert(*id, tx.last_insert_rowid());
            }
            for (person, kind, group, channel) in &self.members {
                let (person, group) = (people[person], groups[&(*kind, *group)]);
                store::set_member(tx, person, group, channels[channel], true)?;
            }
            for (target, name, value) in &self.rights {
                let on = match target {
                    Target::Group(kind, id) => On::Group(groups[&(*kind, *id)]),
                    Target::Channel(c) => On::Channel(channels[c]),
                    Target::Person(p) => On::Person(people[p]),
                    Target::PersonInChannel(p, c) => On::PersonInChannel(people[p], channels[c]),
                };
                store::set_right(tx, on, name, Some(*value))?;
            }
            for (ban, ip) in self.ip_bans() {
                tx.execute(
                    "INSERT INTO bans (ip, nick, reason, by, until) SELECT ?1, ?2, ?3, ?4, ?5
                        WHERE NOT EXISTS (SELECT 1 FROM bans WHERE ip = ?1 AND until = ?5)",
                    params![
                        ip.to_string(),
                        ban.name,
                        ban.reason,
                        ban.by,
                        ban.until as i64
                    ],
                )?;
            }

            let mut text = format!(
                "Keys for the people of \"{}\"\n\nGive everybody their own key in private. \
                 Enter it in VoxDen under Connection > Use a key;\neach one works once and \
                 gives its user the old groups and rights.\n\n",
                self.name
            );
            if let Some((group, name)) = store::strongest_group(tx)? {
                let key = store::new_key(tx, KeyFor::Group(group))?;
                writeln!(text, "{key}  for yourself: the group \"{name}\"\n")?;
            }
            for (id, p) in &self.people {
                if self.bans.iter().any(|b| b.uid == p.uid) {
                    continue;
                }
                let key = store::new_key(tx, KeyFor::Person(people[id]))?;
                let mut names: Vec<&str> = self
                    .members
                    .iter()
                    .filter(|(person, ..)| person == id)
                    .filter_map(|(_, kind, group, _)| {
                        let mut groups = self.groups.iter();
                        groups.find(|g| g.kind == *kind && g.id == *group)
                    })
                    .map(|g| g.name.as_str())
                    .collect();
                names.sort();
                names.dedup();
                let names = if names.is_empty() {
                    "own rights".into()
                } else {
                    names.join(", ")
                };
                writeln!(text, "{key}  {} ({names}), TeamSpeak ID {}", p.nick, p.uid)?;
            }
            Ok(text)
        })
    }
}

/// TeamSpeak bans addresses by pattern; a pattern without wildcards is an address.
fn plain_ip(pattern: &str) -> Option<IpAddr> {
    let ip: IpAddr = pattern.trim().replace("\\.", ".").parse().ok()?;
    Some(ip.to_canonical())
}

/// Breaks lines at about 80 characters.
fn wrapped(text: &str, indent: usize) -> String {
    let mut out = String::new();
    let mut width = indent;
    for word in text.split(' ') {
        let length = word.chars().count();
        if width + length > 80 && width > indent {
            out.push('\n');
            out.push_str(&" ".repeat(indent));
            width = indent;
        } else if !out.is_empty() {
            out.push(' ');
            width += 1;
        }
        out.push_str(word);
        width += length;
    }
    out
}

/// The icon files in these folders by their number: they are named `icon_` and that number.
/// If two folders have the same one, the first counts.
fn icon_files(dirs: &[PathBuf]) -> Result<BTreeMap<u32, PathBuf>> {
    let mut files = BTreeMap::new();
    for dir in dirs {
        let entries = fs::read_dir(dir);
        for entry in entries.with_context(|| format!("cannot read {}", dir.display()))? {
            let path = entry?.path();
            let name = path.file_name().and_then(|n| n.to_str());
            let number = name.and_then(|n| n.strip_prefix("icon_")?.parse().ok());
            if let Some(number) = number {
                files.entry(number).or_insert(path);
            }
        }
    }
    Ok(files)
}

/// The file as a small PNG, `None` if it cannot be one.
fn read_icon(path: &Path) -> Option<Vec<u8>> {
    // Not read at all if it cannot be an icon.
    if fs::metadata(path).ok()?.len() > MAX_ICON_BYTES as u64 {
        return None;
    }
    let data = fs::read(path).ok()?;
    if is_icon(&data) {
        return Some(data);
    }
    // TeamSpeak also takes GIF, JPEG and BMP.
    let mut reader = image::ImageReader::new(Cursor::new(&data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_ICON_SIDE);
    limits.max_image_height = Some(MAX_ICON_SIDE);
    reader.limits(limits);
    let mut png = Cursor::new(Vec::new());
    let picture = reader.decode().ok()?.to_rgba8();
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner()).filter(|png| is_icon(png))
}

/// Only the user may read the keys.
pub fn write_keys(dir: &Path, text: &str) -> Result<PathBuf> {
    use std::io::Write;
    let path = dir.join(KEYS_FILE);
    // A new file, so that access rights of an old one do not matter.
    let _ = fs::remove_file(&path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    let text = if cfg!(windows) {
        text.replace('\n', "\r\n")
    } else {
        text.into()
    };
    file.write_all(text.as_bytes())?;
    Ok(path)
}

/// The hash TeamSpeak 3 keeps of a channel password, in base64. Anything else is not taken
/// for a password.
fn ts3_password(value: &str) -> Option<[u8; 20]> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    STANDARD.decode(value.trim()).ok()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChannelConfig;

    /// The tables with the columns that are read, as a TeamSpeak 3 server fills them.
    fn artificial(file: &Path) {
        let db = Connection::open(file).unwrap();
        let member = "(group_id, server_id, id1, id2)";
        let right = "(server_id, id1, id2, perm_id, perm_value, perm_negated, perm_skip)";
        let mut sql = String::from(
            "CREATE TABLE servers (server_id INTEGER, server_port INTEGER);
             INSERT INTO servers VALUES (1, 9987), (2, 9988);
             CREATE TABLE server_properties (server_id INTEGER, ident TEXT, value TEXT);
             INSERT INTO server_properties VALUES
                (1, 'virtualserver_name', 'Clan'), (2, 'virtualserver_name', 'Other'),
                (1, 'virtualserver_flag_password', '1'),
                (1, 'virtualserver_keypair', 'test key pair'),
                (1, 'virtualserver_unique_identifier', 'server uid'),
                (1, 'virtualserver_hostbanner_gfx_url', 'https://example.org/a.png'),
                (1, 'virtualserver_default_server_group', '8'),
                (1, 'virtualserver_default_channel_group', '8'),
                (1, 'virtualserver_default_channel_admin_group', '5');
             CREATE TABLE channels (channel_id INTEGER, channel_parent_id INTEGER,
                server_id INTEGER);
             INSERT INTO channels VALUES (1, 0, 1), (2, 0, 1), (3, 0, 1), (4, 3, 1), (5, 3, 1),
                (9, 0, 2);
             CREATE TABLE channel_properties (server_id INTEGER, id INTEGER, ident TEXT,
                value TEXT);
             INSERT INTO channel_properties VALUES
                (1, 1, 'channel_name', 'Last'), (1, 1, 'channel_order', '3'),
                (1, 1, 'channel_flag_password', '1'), (1, 1, 'channel_password', 'not a hash'),
                (1, 2, 'channel_name', 'Lobby'), (1, 2, 'channel_order', '0'),
                (1, 2, 'channel_flag_default', '1'),
                (1, 3, 'channel_name', 'War'), (1, 3, 'channel_order', '2'),
                (1, 3, 'channel_topic', 'Squads'),
                (1, 4, 'channel_name', 'B'), (1, 4, 'channel_order', '5'),
                (1, 4, 'channel_flag_password', '1'),
                (1, 4, 'channel_password', 'z/VmPOULrugLMnIwM8fmYJvyC1I='),
                (1, 4, 'channel_maxclients', '5'),
                (1, 4, 'channel_flag_maxclients_unlimited', '0'),
                (1, 5, 'channel_name', 'A'), (1, 5, 'channel_order', '0'),
                (1, 5, 'channel_maxclients', '-1'),
                (1, 5, 'channel_flag_maxclients_unlimited', '1');
             CREATE TABLE clients (client_id INTEGER, server_id INTEGER,
                client_unique_id TEXT, client_nickname TEXT);
             INSERT INTO clients VALUES (2, 1, 'ServerQuery', 'ServerQuery Guest'),
                (3, 1, 'annuid=', 'Ann'), (4, 1, 'benuid=', 'Ben'), (5, 1, 'eveuid=', 'Eve'),
                (6, 1, 'guestuid=', 'Only a guest'), (7, 2, 'otheruid=', 'Other');
             CREATE TABLE groups_server (group_id INTEGER, server_id INTEGER, name TEXT,
                type INTEGER);
             INSERT INTO groups_server VALUES (2, 0, 'Admin Server Query', 2),
                (3, 0, 'Server Admin', 0), (6, 1, 'Server Admin', 1), (8, 1, 'Guest', 1),
                (9, 1, 'Clan', 1);
             CREATE TABLE groups_channel (group_id INTEGER, server_id INTEGER, name TEXT,
                type INTEGER);
             INSERT INTO groups_channel VALUES (5, 1, 'Channel Admin', 1), (8, 1, 'Guest', 1),
                (9, 1, 'Squad Lead', 1);
             CREATE TABLE bans (ban_id INTEGER, server_id INTEGER, ban_ip TEXT, ban_uid TEXT,
                ban_name TEXT, ban_reason TEXT, ban_invoker_name TEXT, ban_timestamp INTEGER,
                ban_length INTEGER);
             INSERT INTO bans VALUES (1, 1, '192\\.0\\.2\\.7', '', '', 'spam', 'Ann', 1, 0),
                (2, 1, '192.0.2.*', '', '', '', 'Ann', 1, 0),
                (3, 1, '', 'eveuid=', '', '', 'Ann', 1, 0),
                (4, 1, '192.0.2.8', '', '', 'over', 'Ann', 1, 60),
                (5, 1, '192.0.2.7', '', '', 'again', 'Ann', 2, 0);",
        );
        for table in ["group_server_to_client", "group_channel_to_client"] {
            sql += &format!(
                "CREATE TABLE {table} (group_id INTEGER, server_id INTEGER, id1 INTEGER,
                    id2 INTEGER);"
            );
        }
        for table in [
            "perm_server_group",
            "perm_channel_groups",
            "perm_channel",
            "perm_client",
            "perm_channel_clients",
        ] {
            sql += &format!(
                "CREATE TABLE {table} (server_id INTEGER, id1 INTEGER, id2 INTEGER,
                    perm_id TEXT, perm_value INTEGER, perm_negated INTEGER, perm_skip INTEGER);"
            );
        }
        sql += &format!(
            "INSERT INTO group_server_to_client {member} VALUES (6, 1, 3, 0), (9, 1, 4, 0),
                (9, 1, 5, 0), (8, 1, 6, 0), (2, 0, 1, 0);
             INSERT INTO group_channel_to_client {member} VALUES (9, 1, 4, 3), (5, 1, 3, 5);
             INSERT INTO perm_server_group {right} VALUES
                (1, 6, 0, 'i_group_modify_power', 75, 0, 0),
                (1, 6, 0, 'i_channel_join_power', 75, 0, 1),
                (1, 8, 0, 'b_channel_join_permanent', 1, 0, 0),
                (1, 9, 0, 'b_channel_join_permanent', 1, 0, 0),
                (1, 9, 0, 'i_channel_join_power', -1, 1, 0),
                (1, 9, 0, 'i_icon_id', 4000000000, 0, 0),
                (1, 9, 0, 'i_group_needed_modify_power', 100, 0, 0),
                (1, 9, 0, 'b_client_use_channel_commander', 1, 0, 0),
                (0, 3, 0, 'i_group_modify_power', 75, 0, 0);
             INSERT INTO perm_channel_groups {right} VALUES
                (1, 9, 0, 'i_client_kick_from_channel_power', 40, 0, 0);
             INSERT INTO perm_channel {right} VALUES
                (1, 4, 0, 'i_channel_needed_join_power', 50, 0, 0),
                (1, 1, 0, 'i_client_needed_talk_power', 10, 0, 0);
             INSERT INTO perm_client {right} VALUES (1, 4, 0, 'i_client_talk_power', 30, 0, 0);
             INSERT INTO perm_channel_clients {right} VALUES
                (1, 3, 4, 'i_client_move_power', 20, 0, 0);"
        );
        db.execute_batch(&sql).unwrap();
    }

    #[test]
    fn icons_are_read_from_their_folder() {
        let dir = tempfile::tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10".to_vec();
        let mut large = png.clone();
        large.resize(MAX_ICON_BYTES + 1, 0);
        for (name, data) in [
            ("icon_1", png.clone()),
            ("icon_2", b"GIF89a".to_vec()),
            ("icon_3", large),
            ("other", png.clone()),
        ] {
            fs::write(dir.path().join(name), data).unwrap();
        }
        let files = icon_files(&[dir.path().into()]).unwrap();
        assert_eq!(files.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(read_icon(&files[&1]), Some(png));
        assert_eq!(read_icon(&files[&2]), None, "a GIF without a picture");
        assert_eq!(read_icon(&files[&3]), None, "too large");
        assert!(icon_files(&[dir.path().join("missing")]).is_err());
    }

    #[test]
    fn groups_keep_their_icons() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ts3server.sqlitedb");
        artificial(&file);
        let picture = |format, side| {
            let mut out = Cursor::new(Vec::new());
            let image = image::RgbImage::from_pixel(side, side, image::Rgb([200, 0, 0]));
            image.write_to(&mut out, format).unwrap();
            out.into_inner()
        };
        let read_again = || read(&file, Some(1)).unwrap();
        let mut ts3 = read_again();
        assert!(ts3.report().contains("groups are missing: Clan"));
        let folder = "TS3Client\\cache\\c2VydmVyIHVpZA==\\icons";
        assert!(ts3.report().contains(folder), "{}", ts3.report());

        let icons = dir.path().join("icons");
        fs::create_dir(&icons).unwrap();
        ts3.take_icons(std::slice::from_ref(&icons)).unwrap();
        assert!(ts3.report().contains("groups are missing: Clan"));

        // Its number does not fit the content, and it is no PNG.
        let gif = picture(image::ImageFormat::Gif, 16);
        fs::write(icons.join("icon_4000000000"), gif).unwrap();
        let other = picture(image::ImageFormat::Png, 16);
        fs::write(icons.join(format!("icon_{}", icon_id(&other))), &other).unwrap();
        let wide = picture(image::ImageFormat::Gif, 65);
        fs::write(icons.join("icon_5000"), wide).unwrap();
        let mut ts3 = read_again();
        ts3.take_icons(&[icons]).unwrap();
        let report = ts3.report();
        assert!(report.contains("2  icons"), "{report}");
        assert!(!report.contains("are missing"), "{report}");
        assert!(report.contains("Icon files left out: 1"), "{report}");
        assert!(ts3.icons().iter().all(|i| is_icon(i)));

        let mut store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
        ts3.apply(&mut store).unwrap();
        for data in ts3.icons() {
            store.add_icon(data).unwrap().unwrap();
        }
        let clan = store.groups.iter().find(|g| g.name == "Clan").unwrap();
        let icon = store.rules.needed(On::Group(clan.id), "i_icon_id") as u32;
        assert!(store.icons.contains(&icon), "the group shows its icon");
    }

    /// The same content as a dump of MariaDB.
    fn dumped(file: &Path) -> String {
        let db = Connection::open(file).unwrap();
        let mut out = String::from("-- MariaDB dump 10.19\n");
        for table in TABLES {
            let mut query = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let names: Vec<String> = (query.column_names().iter())
                .map(|n| format!("`{n}`"))
                .collect();
            let columns: Vec<String> = names.iter().map(|n| format!("{n} text")).collect();
            writeln!(out, "CREATE TABLE `{table}` ({});", columns.join(", ")).unwrap();
            let mut rows = query.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values: Vec<String> = (0..names.len())
                    .map(|i| match row.get_ref(i).unwrap() {
                        ValueRef::Integer(n) => n.to_string(),
                        _ => {
                            let text = text(row, i).unwrap();
                            format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
                        }
                    })
                    .collect();
                writeln!(out, "INSERT INTO `{table}` VALUES ({});", values.join(",")).unwrap();
            }
        }
        out + "-- Dump completed\n"
    }

    #[test]
    fn a_dump_says_the_same_as_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (file, dump) = (dir.path().join("ts3.db"), dir.path().join("ts3.sql"));
        artificial(&file);
        let sql = dumped(&file);
        fs::write(&dump, &sql).unwrap();
        let of = |file: &Path| format!("{:?}", read(file, Some(1)).unwrap().rights);
        assert_eq!(of(&file), of(&dump));
        let of = |file: &Path| read(file, Some(1)).unwrap().report();
        assert_eq!(of(&file), of(&dump));

        fs::write(&dump, sql.replace("`bans`", "`else`")).unwrap();
        let error = format!("{:#}", read(&dump, Some(1)).unwrap_err());
        assert!(error.contains("no table \"bans\""), "{error}");
    }

    #[test]
    fn a_server_moves_over() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ts3server.sqlitedb");
        artificial(&file);
        let before = fs::read(&file).unwrap();

        let several = read(&file, None).unwrap_err().to_string();
        assert!(
            several.contains("--server 2   \"Other\", port 9988"),
            "{several}"
        );
        assert!(read(&file, Some(3)).is_err());
        let ts3 = read(&file, Some(1)).unwrap();
        let report = ts3.report();
        let one_line = report.split_whitespace().collect::<Vec<_>>().join(" ");
        for expected in [
            "\"Clan\", port 9987",
            "5 channels",
            "3 server groups",
            "3 people",
            "1 ban by IP",
            "keep their password from TeamSpeak 3 until an admin sets a new one: B",
            "They stay closed until an admin sets a new one: Last",
            "address pattern cannot be taken over: 2",
            "\"Server Admin\" takes that place",
            "voxden-server.toml",
            "is at https://example.org/a.png Save it",
            "b_client_use_channel_commander",
        ] {
            assert!(
                one_line.contains(expected),
                "{expected} is not in\n{report}"
            );
        }

        let mut store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
        let old_key = store.first_key.clone().unwrap();
        let keys = ts3.apply(&mut store).unwrap();
        assert_eq!(fs::read(&file).unwrap(), before, "the file is untouched");

        let tree: Vec<(&str, usize)> = store
            .channels
            .iter()
            .map(|c| (c.name.as_str(), usize::from(c.parent != 0)))
            .collect();
        assert_eq!(
            tree,
            [
                ("Lobby", 0),
                ("War", 0),
                ("A", 1),
                ("B", 1),
                ("Last", 0),
                ("Echo test", 0)
            ]
        );
        let channel = |name: &str| store.channels.iter().find(|c| c.name == name).unwrap();
        let (war, a, b) = (
            channel("War").clone(),
            channel("A").clone(),
            channel("B").clone(),
        );
        assert!(channel("Lobby").default);
        assert_eq!(war.topic, "Squads");
        assert_eq!((a.max_users, a.has_password), (0, false));
        assert_eq!((b.max_users, b.has_password), (5, true));
        // B keeps its password from TeamSpeak 3; Last had one nobody can read.
        assert!(store::is_password(&store.passwords[&b.id], "secret"));
        assert!(!store::is_password(&store.passwords[&b.id], "wrong"));
        let last = channel("Last").id;
        assert!(!store::is_password(&store.passwords[&last], "not a hash"));
        assert!(!store::is_password(&store.passwords[&last], ""));
        assert_eq!(channel("Last").needed_talk_power, 10);
        assert_eq!(store.bans.len(), 1);
        assert_eq!(store.bans[0].ip.as_deref(), Some("192.0.2.7"));

        // Nobody has anything before using a key.
        assert_eq!(store.use_key(&old_key, "x", "X").unwrap(), None);
        assert!(!keys.contains("Eve"), "banned");
        assert!(!keys.contains("Only a guest"));
        let key = |name: &str| {
            let line = keys.lines().find(|l| l.contains(name)).unwrap();
            line.split(' ').next().unwrap().to_string()
        };
        assert!(store.by_uid.is_empty());
        store
            .use_key(&key("for yourself"), "me", "Me")
            .unwrap()
            .unwrap();
        store.use_key(&key("Ann"), "ann", "Ann").unwrap().unwrap();
        store.use_key(&key("Ben"), "ben", "Benny").unwrap().unwrap();
        let (me, ann, ben) = (store.person("me"), store.person("ann"), store.person("ben"));
        let rules = &store.rules;
        assert_eq!(rules.of(me, None, "i_group_modify_power"), 75);
        assert_eq!(rules.of(ann, None, "i_channel_join_power"), 75);
        assert_eq!(rules.of(ben, None, "i_channel_join_power"), -1);
        assert_eq!(rules.of(ben, None, "i_client_talk_power"), 30);
        assert_eq!(rules.of(None, None, "b_channel_join_permanent"), 1);
        let kick = "i_client_kick_from_channel_power";
        assert_eq!(
            rules.of(ben, Some(war.id), kick),
            40,
            "person and channel mixed up"
        );
        assert_eq!(rules.of(ben, Some(a.id), kick), 40, "handed down");
        assert_eq!(rules.of(ann, Some(war.id), kick), 0);
        assert_eq!(rules.of(ben, Some(war.id), "i_client_move_power"), 20);
        assert_eq!(rules.of(ben, Some(a.id), "i_client_move_power"), 0);
        // Made by the query admin, but not out of reach.
        let clan = store.groups.iter().find(|g| g.name == "Clan").unwrap();
        let needed = rules.needed(On::Group(clan.id), "i_group_needed_modify_power");
        assert_eq!(needed, 75);
        for name in ["i_permission_modify_power", "i_group_member_add_power"] {
            assert_eq!(rules.of(me, None, name), 75, "{name}");
            assert_eq!(rules.of(ben, None, name), 0, "{name}");
        }
        let grant = rights::grant_of("b_client_ban_create");
        assert_eq!(rules.of(me, None, &grant), 75);
        let needed = rules.needed(On::Channel(b.id), "i_channel_needed_join_power");
        assert_eq!(needed, 50);
        assert_eq!(
            store.group(store.channel_admin_group).unwrap().name,
            "Channel Admin"
        );
        let left = store.people.values().filter(|p| p.uid.is_none());
        assert_eq!(left.count(), 1, "only Eve has not come");

        let second = ts3.apply(&mut store).unwrap();
        assert!(second.contains("Ann") && store.by_uid.is_empty());
        assert_eq!(
            (store.bans.len(), store.channels.len()),
            (1, 6),
            "nothing twice"
        );
    }

    #[test]
    fn useless_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ts3server.sqlitedb");
        let error = |file: &Path| format!("{:#}", read(file, None).unwrap_err());
        assert!(error(&file).contains("no file"));
        fs::write(
            &file,
            "This is not a database, but long enough to look at it.",
        )
        .unwrap();
        assert!(error(&file).contains("not a TeamSpeak 3 database"));

        // Copied while the server was running, without the second file.
        fs::remove_file(&file).unwrap();
        let db = Connection::open(&file).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        db.execute_batch("CREATE TABLE servers (server_id INTEGER);")
            .unwrap();
        let copy = dir.path().join("copy.sqlitedb");
        fs::copy(&file, &copy).unwrap();
        assert!(error(&copy).contains("Stop the TeamSpeak server"));
        // With it the content is there, only not much in this case.
        let wal = dir.path().join("copy.sqlitedb-wal");
        fs::copy(dir.path().join("ts3server.sqlitedb-wal"), wal).unwrap();
        assert!(error(&copy).contains("server_properties"));
    }

    #[test]
    fn addresses() {
        assert_eq!(plain_ip("10\\.0\\.0\\.1"), "10.0.0.1".parse().ok());
        assert_eq!(plain_ip("10.0.0.1"), "10.0.0.1".parse().ok());
        assert_eq!(plain_ip("10.0.0.*"), None);
        assert_eq!(plain_ip(""), None);
    }
}
