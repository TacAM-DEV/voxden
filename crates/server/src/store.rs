//! What the server remembers: channels, groups, people with groups, rights, bans and
//! one-time keys, in one SQLite file. A copy of everything but the keys is in memory;
//! it is read again after every change, so the two cannot drift apart.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, ensure, Context, Result};
use aws_lc_rs::{digest, pbkdf2, rand};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use tracing::info;
use voxden_proto::{
    icon_id, rights, Channel, ChannelId, Group, GroupId, GroupKind, GroupLook, Uid, User, UserId,
    Value, MAX_ICON_BYTES,
};

use crate::{
    config::ChannelConfig,
    rights::{On, PersonId, Rules},
};

pub const DB_FILE: &str = "voxden.db";
const LOCK_FILE: &str = "voxden.lock";
/// 2: the same tables, but with rights for messages and pokes. 3: profile pictures.
/// 4: icons for groups. 5: tokens for the API, users muted for
/// everybody and users locked in a channel. 6: tokens can end by themselves.
/// 7: the picture of the server.
const SCHEMA_VERSION: i64 = 7;
const SCHEMA: &str = "
CREATE TABLE settings (name TEXT PRIMARY KEY, value INTEGER NOT NULL) STRICT;
CREATE TABLE channels (
    id INTEGER PRIMARY KEY, parent INTEGER NOT NULL, sort INTEGER NOT NULL,
    name TEXT NOT NULL, topic TEXT NOT NULL, description TEXT NOT NULL,
    password BLOB, max_users INTEGER NOT NULL, echo INTEGER NOT NULL,
    temporary INTEGER NOT NULL
) STRICT;
CREATE TABLE groups (id INTEGER PRIMARY KEY, channel INTEGER NOT NULL, name TEXT NOT NULL) STRICT;
-- Only people with groups or rights of their own. Without uid: imported, waits for its key.
CREATE TABLE people (
    id INTEGER PRIMARY KEY, uid TEXT UNIQUE, nick TEXT NOT NULL, ts3_uid TEXT
) STRICT;
-- channel 0: a server group.
CREATE TABLE members (
    person INTEGER NOT NULL, group_id INTEGER NOT NULL, channel INTEGER NOT NULL,
    PRIMARY KEY (person, group_id, channel)
) STRICT;
CREATE TABLE rights (
    layer INTEGER NOT NULL, a INTEGER NOT NULL, b INTEGER NOT NULL, name TEXT NOT NULL,
    value INTEGER NOT NULL, negate INTEGER NOT NULL, skip INTEGER NOT NULL,
    PRIMARY KEY (layer, a, b, name)
) STRICT;
CREATE TABLE bans (
    id INTEGER PRIMARY KEY, uid TEXT, ip TEXT, nick TEXT NOT NULL, reason TEXT NOT NULL,
    by TEXT NOT NULL, until INTEGER NOT NULL
) STRICT;
-- Only the hash of a key: the file does not help to become admin.
CREATE TABLE keys (hash BLOB PRIMARY KEY, group_id INTEGER, person INTEGER) STRICT;
";

const AVATARS: &str = "
-- uid is not a person: most people with a picture have no groups or rights of their own.
CREATE TABLE avatars (
    uid TEXT PRIMARY KEY, hash TEXT NOT NULL, data BLOB NOT NULL, changed INTEGER NOT NULL
) STRICT;
";
/// Pictures of at most 48 KB each, so this is below 50 MB.
const MAX_AVATARS: usize = 1000;

const ICONS: &str = "
-- id: the CRC32 of the file, as TeamSpeak 3 names its icons.
CREATE TABLE icons (id INTEGER PRIMARY KEY, data BLOB NOT NULL) STRICT;
";
pub const MAX_ICONS: usize = 100;

const API: &str = "
-- Each token is a person of its own (uid api:ID), so the rights work as for everybody else.
-- Only the hash is kept. AUTOINCREMENT: the number of a revoked token never comes back.
CREATE TABLE api_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT, person INTEGER NOT NULL, hash BLOB NOT NULL UNIQUE,
    by TEXT NOT NULL, created INTEGER NOT NULL
) STRICT;
-- until 0: until somebody lifts it.
CREATE TABLE mutes (
    uid TEXT PRIMARY KEY, nick TEXT NOT NULL, by TEXT NOT NULL, reason TEXT NOT NULL,
    until INTEGER NOT NULL
) STRICT;
CREATE TABLE locks (
    uid TEXT PRIMARY KEY, channel INTEGER NOT NULL, nick TEXT NOT NULL, by TEXT NOT NULL,
    until INTEGER NOT NULL
) STRICT;
";
const TOKENS_END: &str = "
-- 0: until somebody revokes it.
ALTER TABLE api_tokens ADD COLUMN until INTEGER NOT NULL DEFAULT 0;
";
const BANNER: &str = "
-- At most one row.
CREATE TABLE banner (
    id INTEGER PRIMARY KEY CHECK (id = 1), hash TEXT NOT NULL, data BLOB NOT NULL,
    link TEXT NOT NULL
) STRICT;
";
/// Real identities are hexadecimal, so nobody can connect as one of these.
const API_UID: &str = "api:";
/// Tokens act like users with a number from here on, which no connection ever gets.
pub const FIRST_API_USER: UserId = 1 << 31;

#[derive(Debug, Clone)]
pub struct Person {
    pub uid: Option<Uid>,
    pub nick: String,
}

#[derive(Debug, Clone)]
pub struct BanRow {
    pub id: u32,
    pub uid: Option<String>,
    pub ip: Option<String>,
    pub nick: String,
    pub reason: String,
    pub by: String,
    pub until: u64,
}

impl BanRow {
    pub fn is_over(&self) -> bool {
        self.until != 0 && self.until <= now()
    }
}

/// Somebody nobody hears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mute {
    pub nick: String,
    pub by: String,
    pub reason: String,
    /// 0 = until somebody lifts it.
    pub until: u64,
}

impl Mute {
    pub fn is_over(&self) -> bool {
        self.until != 0 && self.until <= now()
    }
}

/// Somebody who cannot leave a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub channel: ChannelId,
    pub nick: String,
    pub by: String,
    /// 0 = until somebody lifts it.
    pub until: u64,
}

impl Lock {
    pub fn is_over(&self) -> bool {
        self.until != 0 && self.until <= now()
    }
}

#[derive(Debug, Clone)]
pub struct TokenRow {
    pub id: u32,
    pub person: PersonId,
    pub hash: Vec<u8>,
    pub by: String,
    pub created: u64,
    /// 0 = until somebody revokes it.
    pub until: u64,
    /// What it acts as.
    pub user: User,
}

impl TokenRow {
    pub fn is_over(&self) -> bool {
        self.until != 0 && self.until <= now()
    }
}

#[derive(Debug, Default)]
pub struct Data {
    /// Parents before their children, then in the order to show.
    pub channels: Vec<Channel>,
    pub passwords: HashMap<ChannelId, Vec<u8>>,
    pub groups: Vec<Group>,
    pub people: HashMap<PersonId, Person>,
    pub by_uid: HashMap<Uid, PersonId>,
    pub bans: Vec<BanRow>,
    pub rules: Rules,
    pub default_channel: ChannelId,
    /// Who creates a channel gets this group in it.
    pub channel_admin_group: GroupId,
    /// The hash of each profile picture; the pictures themselves stay in the file.
    pub avatars: HashMap<Uid, String>,
    /// The icons for groups; the files stay in the file.
    pub icons: BTreeSet<u32>,
    /// The hash of the server's picture and the page behind it.
    pub banner: Option<(String, String)>,
    pub tokens: Vec<TokenRow>,
    pub mutes: BTreeMap<Uid, Mute>,
    pub locks: BTreeMap<Uid, Lock>,
}

impl Data {
    /// How the members of each group are shown, from the rights of the group.
    pub fn looks(&self) -> Vec<GroupLook> {
        let value = |id, name| self.rules.needed(On::Group(id), name);
        let looks = self.groups.iter().map(|g| GroupLook {
            id: g.id,
            sort: value(g.id, "i_group_sort_id"),
            // TeamSpeak 3 stores the CRC32 as a number above i32, it arrives wrapped.
            icon: value(g.id, "i_icon_id") as u32,
            show_name: value(g.id, "i_group_show_name_in_tree").clamp(0, 2) as u8,
        });
        looks
            .filter(|l| {
                *l != GroupLook {
                    id: l.id,
                    ..GroupLook::default()
                }
            })
            .collect()
    }
}

pub struct Store {
    db: Connection,
    data: Data,
    /// The key for the first admin, if this store is new.
    pub first_key: Option<String>,
    _lock: Option<File>,
}

impl std::ops::Deref for Store {
    type Target = Data;
    fn deref(&self) -> &Data {
        &self.data
    }
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

impl Store {
    /// For the server or an import: nobody else may have it open like this. `channels`
    /// are used if the file does not exist yet.
    pub fn open(dir: &Path, channels: &[ChannelConfig]) -> Result<Self> {
        let path = dir.join(LOCK_FILE);
        let lock =
            File::create(&path).with_context(|| format!("cannot open {}", path.display()))?;
        if lock.try_lock().is_err() {
            bail!(
                "a VoxDen server is running in {}: stop it first",
                dir.display()
            );
        }
        let mut store = Self::with(open_file(&dir.join(DB_FILE))?, channels, Some(dir))?;
        store._lock = Some(lock);
        Ok(store)
    }

    /// Gone when dropped.
    pub fn in_memory(channels: &[ChannelConfig]) -> Result<Self> {
        Self::with(Connection::open_in_memory()?, channels, None)
    }

    fn with(mut db: Connection, channels: &[ChannelConfig], dir: Option<&Path>) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(5))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(
            version <= SCHEMA_VERSION,
            "{DB_FILE} belongs to a newer version of VoxDen"
        );
        let mut first_key = None;
        if version == 0 {
            let tx = db.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.execute_batch(AVATARS)?;
            tx.execute_batch(ICONS)?;
            tx.execute_batch(API)?;
            tx.execute_batch(TOKENS_END)?;
            tx.execute_batch(BANNER)?;
            let admins = fill(&tx, channels)?;
            first_key = Some(new_key(&tx, KeyFor::Group(admins))?);
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        if (1..SCHEMA_VERSION).contains(&version) {
            if let Some(dir) = dir {
                let name = concat!("voxden-before-", env!("CARGO_PKG_VERSION"));
                let copy = copy_to(&db, dir, name)?;
                info!(
                    "{DB_FILE} is made ready for this version, copy: {}",
                    copy.display()
                );
            }
            let tx = db.transaction()?;
            if version == 1 {
                add_rights(&tx, CHAT, chat_rights)?;
            }
            if version <= 2 {
                add_rights(&tx, PROFILE, profile_rights)?;
                tx.execute_batch(AVATARS)?;
            }
            if version <= 3 {
                add_rights(&tx, ICON_RIGHTS, icon_rights)?;
                tx.execute_batch(ICONS)?;
            }
            if version <= 4 {
                add_rights(&tx, &rights::OWN, own_rights)?;
                tx.execute_batch(API)?;
            }
            if version <= 5 {
                tx.execute_batch(TOKENS_END)?;
            }
            add_rights(&tx, BANNER_RIGHTS, banner_rights)?;
            tx.execute_batch(BANNER)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        db.execute(
            "DELETE FROM bans WHERE until != 0 AND until <= ?1",
            [now() as i64],
        )?;
        for table in ["mutes", "locks"] {
            let sql = format!("DELETE FROM {table} WHERE until != 0 AND until <= ?1");
            db.execute(&sql, [now() as i64])?;
        }
        let mut store = Self {
            db,
            data: Data::default(),
            first_key,
            _lock: None,
        };
        // Nobody is connected yet, so nobody is in a temporary channel.
        store.change(|tx| {
            let temporary: Vec<ChannelId> = tx
                .prepare("SELECT id FROM channels WHERE temporary != 0")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            temporary
                .into_iter()
                .try_for_each(|c| delete_channel(tx, c))
        })?;
        Ok(store)
    }

    /// All or nothing.
    pub fn change<T>(&mut self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let tx = self.db.transaction()?;
        let result = f(&tx)?;
        let data = load(&tx)?;
        tx.commit()?;
        self.data = data;
        Ok(result)
    }

    pub fn person(&self, uid: &str) -> Option<PersonId> {
        self.by_uid.get(uid).copied()
    }

    pub fn channel(&self, id: ChannelId) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// `None` removes the picture. Returns whether there was room for it.
    pub fn set_avatar(&mut self, uid: &str, data: Option<&[u8]>) -> Result<bool> {
        let full = self.avatars.len() >= MAX_AVATARS && !self.avatars.contains_key(uid);
        self.change(|tx| {
            let Some(data) = data else {
                tx.execute("DELETE FROM avatars WHERE uid = ?1", [uid])?;
                return Ok(true);
            };
            if full {
                // Strangers make room, members of the server keep theirs.
                let sql = "DELETE FROM avatars WHERE uid = (SELECT uid FROM avatars
                    WHERE uid NOT IN (SELECT uid FROM people WHERE uid IS NOT NULL)
                    ORDER BY changed LIMIT 1)";
                if tx.execute(sql, [])? == 0 {
                    return Ok(false);
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO avatars (uid, hash, data, changed) VALUES (?1, ?2, ?3, ?4)",
                params![uid, hash_of(data), data, now() as i64],
            )?;
            Ok(true)
        })
    }

    /// The picture of the server, `None` keeps the one there is. Returns `false` if there is
    /// none to keep.
    pub fn set_banner(&mut self, picture: Option<&[u8]>, link: &str) -> Result<bool> {
        self.change(|tx| {
            let rows = match picture {
                Some(data) => tx.execute(
                    "INSERT OR REPLACE INTO banner (id, hash, data, link) VALUES (1, ?1, ?2, ?3)",
                    params![hash_of(data), data, link],
                )?,
                None => tx.execute("UPDATE banner SET link = ?1", [link])?,
            };
            Ok(rows > 0)
        })
    }

    pub fn delete_banner(&mut self) -> Result<()> {
        self.change(|tx| {
            tx.execute("DELETE FROM banner", [])?;
            Ok(())
        })
    }

    /// Hash and file of the server's picture.
    pub fn banner_file(&self) -> Result<Option<(String, Vec<u8>)>> {
        let sql = "SELECT hash, data FROM banner";
        let row = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?));
        Ok(self.db.query_row(sql, [], row).optional()?)
    }

    /// Keeps an icon file. Returns its number, `None` if there is no room for it.
    pub fn add_icon(&mut self, data: &[u8]) -> Result<Option<u32>> {
        let id = icon_id(data);
        if self.icons.len() >= MAX_ICONS && !self.icons.contains(&id) {
            return Ok(None);
        }
        self.change(|tx| {
            let sql = "INSERT OR REPLACE INTO icons (id, data) VALUES (?1, ?2)";
            tx.execute(sql, params![id, data])?;
            Ok(Some(id))
        })
    }

    /// Groups that show it keep its number, as in TeamSpeak 3, and show nothing.
    pub fn delete_icon(&mut self, id: u32) -> Result<()> {
        self.change(|tx| {
            tx.execute("DELETE FROM icons WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// The token that belongs to this text, if it still counts.
    pub fn token(&self, token: &str) -> Option<&TokenRow> {
        let hash = digest::digest(&digest::SHA256, token.as_bytes());
        let found = self.tokens.iter().find(|t| t.hash == hash.as_ref());
        found.filter(|t| !t.is_over())
    }

    pub fn icon(&self, id: u32) -> Result<Option<Vec<u8>>> {
        let sql = "SELECT data FROM icons WHERE id = ?1";
        Ok(self.db.query_row(sql, [id], |r| r.get(0)).optional()?)
    }

    pub fn avatar(&self, uid: &str) -> Result<Option<(String, Vec<u8>)>> {
        let sql = "SELECT hash, data FROM avatars WHERE uid = ?1";
        let found = self
            .db
            .query_row(sql, [uid], |r| Ok((r.get(0)?, r.get(1)?)));
        Ok(found.optional()?)
    }

    /// Turns a one-time key into what it stands for. `None` if there is no such key.
    pub fn use_key(&mut self, key: &str, uid: &str, nick: &str) -> Result<Option<String>> {
        let hash = key_hash(key);
        let found: Option<(Option<GroupId>, Option<PersonId>)> = self
            .db
            .query_row(
                "SELECT group_id, person FROM keys WHERE hash = ?1",
                [&hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((group, imported)) = found else {
            return Ok(None);
        };
        self.change(|tx| {
            tx.execute("DELETE FROM keys WHERE hash = ?1", [&hash])?;
            let me = person_for(tx, uid, nick)?;
            if let Some(group) = group {
                set_member(tx, me, group, 0, true)?;
                let name = "SELECT name FROM groups WHERE id = ?1";
                let name: String = tx.query_row(name, [group], |r| r.get(0))?;
                return Ok(Some(format!("You are now in the group \"{name}\"")));
            }
            let imported = imported.context("broken key")?;
            let name = "SELECT nick FROM people WHERE id = ?1";
            let name: String = tx.query_row(name, [imported], |r| r.get(0))?;
            merge(tx, imported, me)?;
            Ok(Some(format!(
                "You have the groups and rights of \"{name}\" now"
            )))
        })
    }
}

fn open_file(path: &Path) -> Result<Connection> {
    let is_new = !path.exists();
    #[cfg(unix)]
    if is_new {
        // SQLite gives its other files the same access.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(path)
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
    let _ = is_new;
    let db = Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(db)
}

/// Makes a key while the server may be running: for the admins, or for an imported person.
pub fn make_key(dir: &Path, person: Option<&str>) -> Result<(String, String)> {
    let path = dir.join(DB_FILE);
    ensure!(
        path.exists(),
        "there is no {DB_FILE} in {}: start the server once",
        dir.display()
    );
    let mut db = open_file(&path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let tx = db.transaction()?;
    let result = match person {
        None => {
            let found = strongest_group(&tx)?;
            let (group, name) = found.context("there is no group that may change groups")?;
            (
                format!("the group \"{name}\""),
                new_key(&tx, KeyFor::Group(group))?,
            )
        }
        Some(wanted) => {
            let sql =
                "SELECT id, nick FROM people WHERE uid IS NULL AND (nick = ?1 OR ts3_uid = ?1)";
            let mut found = tx.prepare(sql)?;
            let found: Vec<(PersonId, String)> = found
                .query_map([wanted], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let (id, nick) = match found.as_slice() {
                [one] => one.clone(),
                [] => bail!("nobody called \"{wanted}\" waits for a key"),
                _ => bail!("several people are called \"{wanted}\": use the TeamSpeak ID"),
            };
            tx.execute("DELETE FROM keys WHERE person = ?1", [id])?;
            (format!("\"{nick}\""), new_key(&tx, KeyFor::Person(id))?)
        }
    };
    tx.commit()?;
    Ok(result)
}

/// Copies the file away before something big changes. Returns where to.
pub fn backup(store: &Store, dir: &Path) -> Result<PathBuf> {
    copy_to(&store.db, dir, "voxden-before-import")
}

fn copy_to(db: &Connection, dir: &Path, name: &str) -> Result<PathBuf> {
    let path = (0..)
        .map(|i| dir.join(format!("{name}-{}.db", now() + i)))
        .find(|p| !p.exists())
        .expect("there is always a free name");
    let target = path.to_str().context("the path is not valid text")?;
    db.execute("VACUUM INTO ?1", [target])?;
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(path)
}

fn load(db: &Connection) -> Result<Data> {
    let mut data = Data::default();
    let rules = &mut data.rules;

    let mut query = db.prepare("SELECT name, value FROM settings")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let (name, value): (String, u32) = (r.get(0)?, r.get(1)?);
        match name.as_str() {
            "default_server_group" => rules.default_server_group = value,
            "default_channel_group" => rules.default_channel_group = value,
            "channel_admin_group" => data.channel_admin_group = value,
            "default_channel" => data.default_channel = value,
            _ => {}
        }
    }

    let mut query = db.prepare("SELECT layer, a, b, name, value, negate, skip FROM rights")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let on = match r.get::<_, i64>(0)? {
            0 => On::Group(r.get(1)?),
            1 => On::Channel(r.get(1)?),
            2 => On::Person(r.get(1)?),
            3 => On::PersonInChannel(r.get(1)?, r.get(2)?),
            other => bail!("unknown layer {other}"),
        };
        let value = Value {
            value: r.get(4)?,
            negate: r.get(5)?,
            skip: r.get(6)?,
        };
        rules.values.entry(on).or_default().insert(r.get(3)?, value);
    }

    let mut query =
        db.prepare("SELECT person, group_id, channel FROM members ORDER BY group_id")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let (person, group): (PersonId, GroupId) = (r.get(0)?, r.get(1)?);
        match r.get(2)? {
            0 => rules.server_groups.entry(person).or_default().push(group),
            channel => {
                rules.channel_groups.insert((person, channel), group);
            }
        }
    }

    let mut query = db.prepare("SELECT id, channel, name FROM groups ORDER BY id")?;
    let defaults = [rules.default_server_group, rules.default_channel_group];
    data.groups = query
        .query_map([], |r| {
            let id = r.get(0)?;
            Ok(Group {
                id,
                kind: if r.get(1)? {
                    GroupKind::Channel
                } else {
                    GroupKind::Server
                },
                name: r.get(2)?,
                default: defaults.contains(&id),
            })
        })?
        .collect::<Result<_, _>>()?;

    data.icons = db
        .prepare("SELECT id FROM icons")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;

    data.banner = db
        .query_row("SELECT hash, link FROM banner", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;

    data.avatars = db
        .prepare("SELECT uid, hash FROM avatars")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;

    let mut query = db.prepare("SELECT id, uid, nick FROM people")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let person = Person {
            uid: r.get(1)?,
            nick: r.get(2)?,
        };
        if let Some(uid) = &person.uid {
            data.by_uid.insert(uid.clone(), r.get(0)?);
        }
        data.people.insert(r.get(0)?, person);
    }

    // A token without its person does not count.
    data.tokens = db
        .prepare(
            "SELECT t.id, t.person, t.hash, t.by, t.created, p.uid, p.nick, t.until
             FROM api_tokens t JOIN people p ON p.id = t.person ORDER BY t.id",
        )?
        .query_map([], |r| {
            let id: u32 = r.get(0)?;
            Ok(TokenRow {
                id,
                person: r.get(1)?,
                hash: r.get(2)?,
                by: r.get(3)?,
                created: r.get::<_, i64>(4)? as u64,
                until: r.get::<_, i64>(7)? as u64,
                user: User {
                    id: FIRST_API_USER | id,
                    uid: r.get(5)?,
                    nick: r.get(6)?,
                    ..User::default()
                },
            })
        })?
        .collect::<Result<_, _>>()?;

    data.mutes = db
        .prepare("SELECT uid, nick, by, reason, until FROM mutes")?
        .query_map([], |r| {
            let mute = Mute {
                nick: r.get(1)?,
                by: r.get(2)?,
                reason: r.get(3)?,
                until: r.get::<_, i64>(4)? as u64,
            };
            Ok((r.get(0)?, mute))
        })?
        .collect::<Result<_, _>>()?;

    data.locks = db
        .prepare("SELECT uid, channel, nick, by, until FROM locks")?
        .query_map([], |r| {
            let lock = Lock {
                channel: r.get(1)?,
                nick: r.get(2)?,
                by: r.get(3)?,
                until: r.get::<_, i64>(4)? as u64,
            };
            Ok((r.get(0)?, lock))
        })?
        .collect::<Result<_, _>>()?;

    let mut query =
        db.prepare("SELECT id, uid, ip, nick, reason, by, until FROM bans ORDER BY id")?;
    data.bans = query
        .query_map([], |r| {
            Ok(BanRow {
                id: r.get(0)?,
                uid: r.get(1)?,
                ip: r.get(2)?,
                nick: r.get(3)?,
                reason: r.get(4)?,
                by: r.get(5)?,
                until: r.get::<_, i64>(6)? as u64,
            })
        })?
        .collect::<Result<_, _>>()?;

    let mut query = db.prepare(
        "SELECT id, parent, name, topic, description, password, max_users, echo, temporary
         FROM channels ORDER BY sort, id",
    )?;
    let mut rows = query.query([])?;
    let mut below: HashMap<ChannelId, Vec<Channel>> = HashMap::new();
    while let Some(r) = rows.next()? {
        let (id, parent) = (r.get(0)?, r.get(1)?);
        let password: Option<Vec<u8>> = r.get(5)?;
        let channel = Channel {
            id,
            parent,
            name: r.get(2)?,
            topic: r.get(3)?,
            description: r.get(4)?,
            echo: r.get(7)?,
            default: id == data.default_channel,
            temporary: r.get(8)?,
            has_password: password.is_some(),
            max_users: r.get(6)?,
            needed_talk_power: rules.needed(On::Channel(id), "i_client_needed_talk_power"),
        };
        if let Some(password) = password {
            data.passwords.insert(id, password);
        }
        rules.parents.insert(id, parent);
        below.entry(parent).or_default().push(channel);
    }
    let mut open = below.remove(&0).unwrap_or_default();
    open.reverse();
    while let Some(channel) = open.pop() {
        let mut children = below.remove(&channel.id).unwrap_or_default();
        children.reverse();
        data.channels.push(channel);
        open.extend(children);
    }
    ensure!(
        below.is_empty(),
        "some channels are not connected to the others"
    );
    ensure!(
        data.channels.iter().any(|c| c.default),
        "there is no channel to start in"
    );
    Ok(data)
}

// Building blocks for `Store::change`.

pub fn set_setting(tx: &Transaction, name: &str, value: u32) -> Result<()> {
    let sql = "INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)";
    tx.execute(sql, params![name, value])?;
    Ok(())
}

fn layer(on: On) -> (i64, i64, i64) {
    match on {
        On::Group(g) => (0, g.into(), 0),
        On::Channel(c) => (1, c.into(), 0),
        On::Person(p) => (2, p, 0),
        On::PersonInChannel(p, c) => (3, p, c.into()),
    }
}

pub fn set_right(tx: &Transaction, on: On, name: &str, value: Option<Value>) -> Result<()> {
    let (layer, a, b) = layer(on);
    let Some(v) = value else {
        let sql = "DELETE FROM rights WHERE layer = ?1 AND a = ?2 AND b = ?3 AND name = ?4";
        tx.execute(sql, params![layer, a, b, name])?;
        return Ok(());
    };
    tx.prepare_cached("INSERT OR REPLACE INTO rights VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?
        .execute(params![layer, a, b, name, v.value, v.negate, v.skip])?;
    Ok(())
}

pub fn new_group(tx: &Transaction, kind: GroupKind, name: &str) -> Result<GroupId> {
    let sql = "INSERT INTO groups (channel, name) VALUES (?1, ?2)";
    tx.execute(sql, params![kind == GroupKind::Channel, name])?;
    Ok(tx.last_insert_rowid().try_into()?)
}

pub fn delete_group(tx: &Transaction, id: GroupId) -> Result<()> {
    tx.execute("DELETE FROM groups WHERE id = ?1", [id])?;
    tx.execute("DELETE FROM members WHERE group_id = ?1", [id])?;
    tx.execute("DELETE FROM keys WHERE group_id = ?1", [id])?;
    tx.execute("DELETE FROM rights WHERE layer = 0 AND a = ?1", [id])?;
    Ok(())
}

pub fn set_member(
    tx: &Transaction,
    person: PersonId,
    group: GroupId,
    channel: ChannelId,
    member: bool,
) -> Result<()> {
    if channel != 0 {
        // Exactly one group in every channel.
        let sql = "DELETE FROM members WHERE person = ?1 AND channel = ?2";
        tx.execute(sql, params![person, channel])?;
    }
    let sql = if member {
        "INSERT OR IGNORE INTO members (person, group_id, channel) VALUES (?1, ?2, ?3)"
    } else {
        "DELETE FROM members WHERE person = ?1 AND group_id = ?2 AND channel = ?3"
    };
    tx.execute(sql, params![person, group, channel])?;
    Ok(())
}

/// The entry of somebody who is about to get a group or a right.
pub fn person_for(tx: &Transaction, uid: &str, nick: &str) -> Result<PersonId> {
    let sql = "INSERT INTO people (uid, nick) VALUES (?1, ?2)
        ON CONFLICT (uid) DO UPDATE SET nick = excluded.nick RETURNING id";
    Ok(tx.query_row(sql, [uid, nick], |r| r.get(0))?)
}

/// `to` gets everything `from` had; what `to` already has in the same place stays.
fn merge(tx: &Transaction, from: PersonId, to: PersonId) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO members (person, group_id, channel)
         SELECT ?2, group_id, channel FROM members m WHERE person = ?1 AND (channel = 0
            OR NOT EXISTS (SELECT 1 FROM members WHERE person = ?2 AND channel = m.channel))",
        [from, to],
    )?;
    tx.execute("DELETE FROM members WHERE person = ?1", [from])?;
    let sql = "UPDATE OR IGNORE rights SET a = ?2 WHERE layer IN (2, 3) AND a = ?1";
    tx.execute(sql, [from, to])?;
    tx.execute(
        "DELETE FROM rights WHERE layer IN (2, 3) AND a = ?1",
        [from],
    )?;
    tx.execute("DELETE FROM keys WHERE person = ?1", [from])?;
    tx.execute("DELETE FROM people WHERE id = ?1", [from])?;
    Ok(())
}

pub struct NewChannel<'a> {
    pub parent: ChannelId,
    pub sort: i64,
    pub name: &'a str,
    pub topic: &'a str,
    pub description: &'a str,
    pub max_users: u32,
    pub echo: bool,
    pub temporary: bool,
}

pub fn new_channel(tx: &Transaction, c: &NewChannel) -> Result<ChannelId> {
    tx.execute(
        "INSERT INTO channels (parent, sort, name, topic, description, max_users, echo, temporary)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            c.parent,
            c.sort,
            c.name,
            c.topic,
            c.description,
            c.max_users,
            c.echo,
            c.temporary
        ],
    )?;
    Ok(tx.last_insert_rowid().try_into()?)
}

/// Puts `channel` behind `after` (0 = first) among the channels with the same parent.
pub fn sort_channel(tx: &Transaction, channel: ChannelId, after: ChannelId) -> Result<()> {
    let sql = "SELECT id FROM channels WHERE id != ?1
        AND parent = (SELECT parent FROM channels WHERE id = ?1) ORDER BY sort, id";
    let mut order: Vec<ChannelId> = tx
        .prepare(sql)?
        .query_map([channel], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let at = match order.iter().position(|c| *c == after) {
        Some(i) => i + 1,
        None if after == 0 => 0,
        None => order.len(),
    };
    order.insert(at, channel);
    for (i, id) in order.iter().enumerate() {
        let sql = "UPDATE channels SET sort = ?2 WHERE id = ?1";
        tx.execute(sql, params![id, i as i64])?;
    }
    Ok(())
}

pub fn set_password(tx: &Transaction, channel: ChannelId, password: &str) -> Result<()> {
    let hash = (!password.is_empty()).then(|| hash_password(password));
    let sql = "UPDATE channels SET password = ?2 WHERE id = ?1";
    tx.execute(sql, params![channel, hash.transpose()?])?;
    Ok(())
}

/// Marks a password taken over from TeamSpeak 3: then the 20 bytes of its hash and the salt.
/// The prefix keeps it apart from a hash of our own, which is random bytes.
const TS3_PASSWORD: &[u8] = b"ts3-sha1:";

/// Takes over the password of a TeamSpeak 3 channel, so that the old password opens it until
/// an admin sets a new one. TeamSpeak 3 keeps `SHA1(base64(SHA1(password)) + salt)`, the salt
/// being the key pair of its virtual server.
pub fn set_ts3_password(
    tx: &Transaction,
    channel: ChannelId,
    hash: &[u8; 20],
    salt: &[u8],
) -> Result<()> {
    let stored = [TS3_PASSWORD, hash, salt].concat();
    let sql = "UPDATE channels SET password = ?2 WHERE id = ?1";
    tx.execute(sql, params![channel, stored])?;
    Ok(())
}

/// `SHA1(base64(SHA1(password)) + salt)`, as TeamSpeak 3 checks a channel password.
fn ts3_hash(password: &str, salt: &[u8]) -> digest::Digest {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let sha1 = &digest::SHA1_FOR_LEGACY_USE_ONLY;
    let inner = STANDARD.encode(digest::digest(sha1, password.as_bytes()));
    digest::digest(sha1, &[inner.as_bytes(), salt].concat())
}

/// Closes it with a password nobody knows, until an admin sets another one.
pub fn lock_channel(tx: &Transaction, channel: ChannelId) -> Result<()> {
    let mut random = vec![0u8; SALT + 32];
    rand::fill(&mut random).ok().context("no random numbers")?;
    let sql = "UPDATE channels SET password = ?2 WHERE id = ?1";
    tx.execute(sql, params![channel, random])?;
    Ok(())
}

/// With all channels inside of it.
pub fn delete_channel(tx: &Transaction, id: ChannelId) -> Result<()> {
    let mut children = tx.prepare_cached("SELECT id FROM channels WHERE parent = ?1")?;
    let children: Vec<ChannelId> = children
        .query_map([id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for child in children {
        delete_channel(tx, child)?;
    }
    tx.execute("DELETE FROM channels WHERE id = ?1", [id])?;
    tx.execute("DELETE FROM members WHERE channel = ?1", [id])?;
    tx.execute("DELETE FROM locks WHERE channel = ?1", [id])?;
    let sql = "DELETE FROM rights WHERE (layer = 1 AND a = ?1) OR (layer = 3 AND b = ?1)";
    tx.execute(sql, [id])?;
    Ok(())
}

/// The group that can do most, however it is called.
pub fn strongest_group(tx: &Transaction) -> Result<Option<(GroupId, String)>> {
    let sql = "SELECT g.id, g.name FROM groups g
        JOIN rights r ON r.layer = 0 AND r.a = g.id AND r.name = 'i_group_modify_power'
        WHERE g.channel = 0 AND r.value > 0 ORDER BY r.value DESC, g.id LIMIT 1";
    let found = tx.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)));
    Ok(found.optional()?)
}

pub enum KeyFor {
    Group(GroupId),
    Person(PersonId),
}

pub fn new_key(tx: &Transaction, what: KeyFor) -> Result<String> {
    // Without characters that look alike. 20 of 32 are 100 bits.
    const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut random = [0u8; 20];
    rand::fill(&mut random).ok().context("no random numbers")?;
    let letters = random.map(|b| LETTERS[usize::from(b % 32)] as char);
    let groups: Vec<String> = letters.chunks(5).map(|c| c.iter().collect()).collect();
    let key = groups.join("-");
    let (group, person) = match what {
        KeyFor::Group(g) => (Some(g), None),
        KeyFor::Person(p) => (None, Some(p)),
    };
    let sql = "INSERT INTO keys (hash, group_id, person) VALUES (?1, ?2, ?3)";
    tx.execute(sql, params![key_hash(&key), group, person])?;
    Ok(key)
}

pub fn is_api_uid(uid: &str) -> bool {
    uid.starts_with(API_UID)
}

/// Makes a token for a program with the rights of `group`, `None` = the default group.
/// `until` 0 = until it is revoked.
pub fn new_token(
    tx: &Transaction,
    name: &str,
    group: Option<GroupId>,
    by: &str,
    until: u64,
) -> Result<String> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let mut random = [0u8; 32];
    rand::fill(&mut random).ok().context("no random numbers")?;
    let token = format!("voxden_{}", URL_SAFE_NO_PAD.encode(random));
    let hash = digest::digest(&digest::SHA256, token.as_bytes());
    tx.execute(
        "INSERT INTO api_tokens (person, hash, by, created, until) VALUES (0, ?1, ?2, ?3, ?4)",
        params![hash.as_ref(), by, now() as i64, until as i64],
    )?;
    let id = tx.last_insert_rowid();
    let person = person_for(tx, &format!("{API_UID}{id}"), name)?;
    let sql = "UPDATE api_tokens SET person = ?2 WHERE id = ?1";
    tx.execute(sql, [id, person])?;
    if let Some(group) = group {
        set_member(tx, person, group, 0, true)?;
    }
    Ok(token)
}

pub fn delete_token(tx: &Transaction, token: &TokenRow) -> Result<()> {
    let person = token.person;
    tx.execute("DELETE FROM api_tokens WHERE id = ?1", [token.id])?;
    tx.execute("DELETE FROM members WHERE person = ?1", [person])?;
    let sql = "DELETE FROM rights WHERE layer IN (2, 3) AND a = ?1";
    tx.execute(sql, [person])?;
    tx.execute("DELETE FROM people WHERE id = ?1", [person])?;
    Ok(())
}

pub fn set_mute(tx: &Transaction, uid: &str, mute: Option<&Mute>) -> Result<()> {
    match mute {
        Some(m) => tx.execute(
            "INSERT OR REPLACE INTO mutes (uid, nick, by, reason, until)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![uid, m.nick, m.by, m.reason, m.until as i64],
        )?,
        None => tx.execute("DELETE FROM mutes WHERE uid = ?1", [uid])?,
    };
    Ok(())
}

pub fn set_lock(tx: &Transaction, uid: &str, lock: Option<&Lock>) -> Result<()> {
    match lock {
        Some(l) => tx.execute(
            "INSERT OR REPLACE INTO locks (uid, channel, nick, by, until)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![uid, l.channel, l.nick, l.by, l.until as i64],
        )?,
        None => tx.execute("DELETE FROM locks WHERE uid = ?1", [uid])?,
    };
    Ok(())
}

/// Upper and lower case, spaces and dashes do not matter when typing a key.
fn key_hash(key: &str) -> Vec<u8> {
    let key: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    digest::digest(&digest::SHA256, key.as_bytes())
        .as_ref()
        .into()
}

const ROUNDS: std::num::NonZeroU32 = std::num::NonZeroU32::new(60_000).unwrap();
const SALT: usize = 16;

fn hash_password(password: &str) -> Result<Vec<u8>> {
    let mut stored = vec![0u8; SALT + 32];
    let (salt, hash) = stored.split_at_mut(SALT);
    rand::fill(salt).ok().context("no random numbers")?;
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ROUNDS,
        salt,
        password.as_bytes(),
        hash,
    );
    Ok(stored)
}

/// Slow on purpose: do not call it while others wait.
pub fn is_password(stored: &[u8], password: &str) -> bool {
    if let Some(ts3) = stored.strip_prefix(TS3_PASSWORD) {
        return ts3.len() >= 20 && {
            let (hash, salt) = ts3.split_at(20);
            let given = ts3_hash(password, salt);
            aws_lc_rs::constant_time::verify_slices_are_equal(hash, given.as_ref()).is_ok()
        };
    }
    stored.len() > SALT && {
        let (salt, hash) = stored.split_at(SALT);
        let algorithm = pbkdf2::PBKDF2_HMAC_SHA256;
        pbkdf2::verify(algorithm, ROUNDS, salt, password.as_bytes(), hash).is_ok()
    }
}

const CHAT: &[&str] = &[
    "b_client_channel_textmessage_send",
    "b_client_server_textmessage_send",
    "i_client_private_textmessage_power",
    "i_client_needed_private_textmessage_power",
    "i_client_poke_power",
    "i_client_needed_poke_power",
];

/// Everybody may write to the channel and to single users and poke them, the admins also
/// write to the whole server.
fn chat_rights(power: i32) -> Vec<(&'static str, i32)> {
    let reach = if power > 0 { power } else { 50 };
    let mut rights = vec![
        ("b_client_channel_textmessage_send", 1),
        ("i_client_private_textmessage_power", reach),
        ("i_client_poke_power", reach),
    ];
    if power > 0 {
        rights.push(("b_client_server_textmessage_send", 1));
    }
    rights
}

const PROFILE: &[&str] = &[
    "i_client_max_avatar_filesize",
    "b_client_avatar_delete_other",
    "b_client_info_view",
    "b_client_remoteaddress_view",
];
/// The number TeamSpeak 3 gives its groups. VoxDen's own limit is lower.
const AVATAR_BYTES: i32 = 200_000;

/// Everybody may have a picture and see details of connections, but only the admins remove
/// pictures of others and see addresses.
fn profile_rights(power: i32) -> Vec<(&'static str, i32)> {
    let mut rights = vec![
        ("i_client_max_avatar_filesize", AVATAR_BYTES),
        ("b_client_info_view", 1),
    ];
    if power > 0 {
        rights.push(("b_client_avatar_delete_other", 1));
        rights.push(("b_client_remoteaddress_view", 1));
    }
    rights
}

const ICON_RIGHTS: &[&str] = &[
    "b_icon_manage",
    "i_max_icon_filesize",
    "i_icon_id",
    "i_group_sort_id",
    "i_group_show_name_in_tree",
];

/// The admins add icons and show the shield every client has; the looks of groups are given
/// by the rights to change rights.
fn icon_rights(power: i32) -> Vec<(&'static str, i32)> {
    match power > 0 {
        true => vec![
            ("b_icon_manage", 1),
            ("i_max_icon_filesize", MAX_ICON_BYTES as i32),
            ("i_icon_id", 100),
        ],
        false => vec![],
    }
}

const BANNER_RIGHTS: &[&str] = &["b_virtualserver_modify_hostbanner"];

/// The admins change the picture of the server.
fn banner_rights(power: i32) -> Vec<(&'static str, i32)> {
    match power > 0 {
        true => vec![(BANNER_RIGHTS[0], 1)],
        false => vec![],
    }
}

/// The admins mute users for everybody and manage the API.
fn own_rights(power: i32) -> Vec<(&'static str, i32)> {
    match power > 0 {
        true => vec![
            ("i_client_mute_power", power),
            ("i_client_needed_mute_power", power),
            ("b_api_token_manage", 1),
            ("b_api_channel_textmessage_read", 1),
        ],
        false => vec![],
    }
}

fn hash_of(data: &[u8]) -> String {
    let hash = digest::digest(&digest::SHA256, data);
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// For servers from before VoxDen had these rights. `defaults` says what a group gets that
/// has this much power over groups.
fn add_rights(
    tx: &Transaction,
    names: &[&str],
    defaults: fn(i32) -> Vec<(&'static str, i32)>,
) -> Result<()> {
    let add = |group: GroupId, name: &str, value: i32| {
        let sql = "INSERT OR IGNORE INTO rights VALUES (0, ?1, 0, ?2, ?3, 0, 0)";
        tx.execute(sql, params![group, name, value]).map(|_| ())
    };
    // Rights from TeamSpeak 3 were stored all the time and are the owner's own choice.
    let mut imported = false;
    for name in names {
        let sql = "SELECT EXISTS (SELECT 1 FROM rights WHERE name = ?1)";
        imported |= tx.query_row(sql, [name], |r| r.get::<_, bool>(0))?;
    }
    if !imported {
        let sql = "SELECT g.id, coalesce(max(r.value), 0) FROM groups g LEFT JOIN rights r
            ON r.layer = 0 AND r.a = g.id AND r.name = 'i_group_modify_power'
            WHERE g.channel = 0 GROUP BY g.id";
        let groups: Vec<(GroupId, i32)> = tx
            .prepare(sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (group, power) in groups {
            for (name, value) in defaults(power) {
                add(group, name, value)?;
            }
        }
    }
    // Somebody has to be able to change them.
    if let Some((admins, _)) = strongest_group(tx)? {
        let sql = "SELECT value FROM rights WHERE layer = 0 AND a = ?1
            AND name = 'i_permission_modify_power'";
        let power: Option<i32> = tx.query_row(sql, [admins], |r| r.get(0)).optional()?;
        for name in names {
            add(admins, &rights::grant_of(name), power.unwrap_or(0))?;
        }
    }
    Ok(())
}

/// The content of a new server. Returns the group of the admins.
fn fill(tx: &Transaction, channels: &[ChannelConfig]) -> Result<GroupId> {
    let set = |group, values: &[(&str, i32)]| {
        values.iter().try_for_each(|(name, value)| {
            let value = Value {
                value: *value,
                ..Value::default()
            };
            set_right(tx, On::Group(group), name, Some(value))
        })
    };
    let protected = |power| {
        [
            ("i_client_needed_move_power", power),
            ("i_client_needed_kick_from_channel_power", power),
            ("i_client_needed_kick_from_server_power", power),
            ("i_client_needed_ban_power", power),
        ]
    };
    // Who may join and change the group.
    let closed = |power| {
        [
            ("i_group_needed_modify_power", 75),
            ("i_group_needed_member_add_power", power),
            ("i_group_needed_member_remove_power", power),
        ]
    };

    let guests = new_group(tx, GroupKind::Server, "Guest")?;
    set(guests, &protected(25))?;
    set(guests, &closed(75))?;
    set(
        guests,
        &[
            ("b_channel_join_permanent", 1),
            ("b_channel_join_temporary", 1),
            ("b_client_channel_textmessage_send", 1),
            ("i_client_private_textmessage_power", 50),
            ("i_client_poke_power", 50),
            ("i_client_max_avatar_filesize", AVATAR_BYTES),
            ("b_client_info_view", 1),
        ],
    )?;

    let members = new_group(tx, GroupKind::Server, "Member")?;
    set(members, &protected(50))?;
    set(members, &closed(75))?;
    set(
        members,
        &[
            ("b_channel_join_permanent", 1),
            ("b_channel_join_temporary", 1),
            ("i_channel_join_power", 50),
            ("i_client_talk_power", 50),
            ("b_client_channel_textmessage_send", 1),
            ("i_client_private_textmessage_power", 50),
            ("i_client_poke_power", 50),
            ("i_client_max_avatar_filesize", AVATAR_BYTES),
            ("b_client_info_view", 1),
            ("b_channel_create_temporary", 1),
            ("b_channel_create_child", 1),
            ("b_channel_create_with_password", 1),
            ("b_channel_create_with_topic", 1),
            ("b_channel_create_with_description", 1),
            ("b_channel_create_with_maxclients", 1),
        ],
    )?;

    let admins = new_group(tx, GroupKind::Server, "Admin")?;
    for (name, _) in rights::KNOWN {
        // What channels ask for, and what would weaken the admins.
        let not_for_a_group = name.starts_with("i_channel_needed_")
            || *name == "i_client_needed_talk_power"
            // Everybody may talk to the admins.
            || *name == "i_client_needed_private_textmessage_power"
            || *name == "i_client_needed_poke_power"
            || *name == "b_channel_group_inheritance_end"
            || rights::LOOKS.contains(name);
        if !not_for_a_group {
            let value = match *name {
                "i_client_ban_max_bantime" => -1,
                "i_client_max_avatar_filesize" => AVATAR_BYTES,
                "i_max_icon_filesize" => MAX_ICON_BYTES as i32,
                _ if rights::is_switch(name) => 1,
                _ => 75,
            };
            set(admins, &[(name, value)])?;
        }
        set(admins, &[(&rights::grant_of(name), 75)])?;
    }
    // The shield every client has, like the admins of a new TeamSpeak 3 server.
    set(admins, &[("i_icon_id", 100)])?;

    let visitors = new_group(tx, GroupKind::Channel, "Guest")?;
    set(visitors, &closed(50))?;
    let owners = new_group(tx, GroupKind::Channel, "Channel Admin")?;
    set(owners, &closed(50))?;
    set(
        owners,
        &[
            ("b_channel_modify_name", 1),
            ("b_channel_modify_topic", 1),
            ("b_channel_modify_description", 1),
            ("b_channel_modify_password", 1),
            ("b_channel_modify_maxclients", 1),
            ("b_channel_modify_needed_talk_power", 1),
            ("b_channel_delete_temporary", 1),
            ("b_channel_delete_flag_force", 1),
            ("i_channel_modify_power", 50),
            ("i_channel_delete_power", 50),
            ("i_client_talk_power", 60),
            ("i_client_kick_from_channel_power", 50),
            ("i_client_needed_kick_from_channel_power", 50),
            ("i_group_member_add_power", 50),
            ("i_group_member_remove_power", 50),
        ],
    )?;

    set_setting(tx, "default_server_group", guests)?;
    set_setting(tx, "default_channel_group", visitors)?;
    set_setting(tx, "channel_admin_group", owners)?;
    for (i, c) in channels.iter().enumerate() {
        let id = new_channel(
            tx,
            &NewChannel {
                parent: 0,
                sort: i as i64,
                name: &c.name,
                topic: "",
                description: "",
                max_users: 0,
                echo: c.echo,
                temporary: false,
            },
        )?;
        if i == 0 {
            set_setting(tx, "default_channel", id)?;
        }
    }
    Ok(admins)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels() -> Vec<ChannelConfig> {
        ChannelConfig::defaults()
    }

    #[test]
    fn passwords_from_teamspeak_3_open_the_channel() {
        // Worked out apart from this code: SHA1(base64(SHA1("secret")) + salt). The formula
        // was checked against a real TeamSpeak 3 server 3.13.9.
        let salt = b"test key pair";
        let hex = "cff5663ce50baee80b32723033c7e6609bf20b52";
        let hash: [u8; 20] =
            std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap());
        let stored = [TS3_PASSWORD, &hash, salt].concat();
        assert!(is_password(&stored, "secret"));
        assert!(!is_password(&stored, "Secret"));
        assert!(!is_password(&stored, ""));
        // Another salt is another server.
        assert!(!is_password(
            &[TS3_PASSWORD, &hash, b"other"].concat(),
            "secret"
        ));
        // A broken one opens nothing, and never counts as a hash of our own.
        assert!(!is_password(&stored[..20], "secret"));
        assert!(!is_password(TS3_PASSWORD, ""));
    }

    #[test]
    fn everything_is_there_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path(), &channels()).unwrap();
        let key = store.first_key.clone().unwrap();
        assert!(Store::open(dir.path(), &channels()).is_err(), "locked");
        let text = store.use_key(&key.to_lowercase().replace('-', " "), "uid", "Ann");
        assert!(text.unwrap().unwrap().contains("Admin"));
        assert_eq!(store.use_key(&key, "other", "Eve").unwrap(), None, "used");
        store
            .change(|tx| {
                let new = |parent, temporary| NewChannel {
                    parent,
                    sort: 9,
                    name: "New",
                    topic: "",
                    description: "",
                    max_users: 0,
                    echo: false,
                    temporary,
                };
                let parent = new_channel(tx, &new(0, false))?;
                set_password(tx, parent, "pw")?;
                new_channel(tx, &new(parent, true))
            })
            .unwrap();
        assert_eq!(store.channels.len(), channels().len() + 2);
        assert_eq!(store.channels.last().unwrap().parent, 5);
        drop(store);

        let store = Store::open(dir.path(), &[]).unwrap();
        assert!(store.first_key.is_none());
        assert_eq!(
            store.channels.len(),
            channels().len() + 1,
            "temporary one gone"
        );
        assert!(is_password(&store.passwords[&5], "pw"));
        assert!(!is_password(&store.passwords[&5], "PW"));
        let ann = store.person("uid");
        assert_eq!(store.rules.of(ann, None, "i_client_ban_power"), 75);
        assert_eq!(store.rules.of(None, None, "i_client_ban_power"), 0);

        // The server keeps running while somebody makes a key.
        let (group, key) = make_key(dir.path(), None).unwrap();
        assert!(group.contains("Admin"));
        let mut store = store;
        assert!(store.use_key(&key, "ben", "Ben").unwrap().is_some());
    }

    const NO_API: &str =
        "DROP TABLE api_tokens; DROP TABLE mutes; DROP TABLE locks; DROP TABLE banner;
        DELETE FROM rights WHERE name LIKE '%mute_power' OR name LIKE '%_api_%'
        OR name LIKE '%hostbanner';";
    const NO_BANNER: &str = "DROP TABLE banner; DELETE FROM rights WHERE name LIKE '%hostbanner';";
    const NO_ICONS: &str = "DROP TABLE icons; DELETE FROM rights
        WHERE name LIKE '%icon%' OR name LIKE '%group_sort_id' OR name LIKE '%show_name_in_tree';";
    const NO_PROFILES: &str = "DROP TABLE avatars; DROP TABLE icons; DELETE FROM rights
        WHERE name LIKE '%avatar%' OR name LIKE '%info_view' OR name LIKE '%address_view'
        OR name LIKE '%icon%' OR name LIKE '%group_sort_id' OR name LIKE '%show_name_in_tree';";

    /// Takes the new rights out again, as in a file from 0.2.
    fn as_in_0_2(dir: &Path, extra: &str) {
        drop(Store::open(dir, &channels()).unwrap());
        let db = Connection::open(dir.join(DB_FILE)).unwrap();
        db.execute_batch(&format!(
            "DELETE FROM rights WHERE name LIKE '%textmessage%' OR name LIKE '%poke%';
             {NO_API} {NO_PROFILES} {extra} PRAGMA user_version = 1;"
        ))
        .unwrap();
    }

    #[test]
    fn a_file_from_0_9_gets_the_api() {
        let new = Store::in_memory(&channels()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path(), &channels()).unwrap());
        let db = Connection::open(dir.path().join(DB_FILE)).unwrap();
        db.execute_batch(&format!("{NO_API} PRAGMA user_version = 4;"))
            .unwrap();
        drop(db);
        let store = Store::open(dir.path(), &channels()).unwrap();
        assert_eq!(store.rules.values, new.rules.values, "like a new server");
        assert!(store.tokens.is_empty() && store.mutes.is_empty());
    }

    #[test]
    fn tokens_from_0_10_do_not_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path(), &channels()).unwrap();
        let token = store
            .change(|tx| new_token(tx, "Cup", None, "Ann", 0))
            .unwrap();
        drop(store);
        let db = Connection::open(dir.path().join(DB_FILE)).unwrap();
        db.execute_batch(&format!(
            "{NO_BANNER} ALTER TABLE api_tokens DROP COLUMN until; PRAGMA user_version = 5;"
        ))
        .unwrap();
        drop(db);
        let store = Store::open(dir.path(), &channels()).unwrap();
        assert_eq!(store.token(&token).unwrap().until, 0);
    }

    #[test]
    fn a_file_from_0_12_gets_a_picture_of_the_server() {
        let new = Store::in_memory(&channels()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path(), &channels()).unwrap());
        let db = Connection::open(dir.path().join(DB_FILE)).unwrap();
        db.execute_batch(&format!("{NO_BANNER} PRAGMA user_version = 6;"))
            .unwrap();
        drop(db);
        let mut store = Store::open(dir.path(), &channels()).unwrap();
        assert_eq!(store.rules.values, new.rules.values, "like a new server");
        assert_eq!(store.banner, None);

        assert!(!store.set_banner(None, "https://a").unwrap(), "no picture");
        assert!(store.set_banner(Some(b"a"), "").unwrap());
        assert!(store.set_banner(Some(b"b"), "https://a").unwrap());
        assert!(store.set_banner(None, "https://b").unwrap());
        drop(store);
        let mut store = Store::open(dir.path(), &channels()).unwrap();
        let (hash, data) = store.banner_file().unwrap().unwrap();
        assert_eq!(data, b"b");
        assert_eq!(store.banner, Some((hash, "https://b".into())));
        store.delete_banner().unwrap();
        assert_eq!((store.banner_file().unwrap(), &store.banner), (None, &None));
    }

    #[test]
    fn a_token_counts_until_it_ends() {
        let mut store = Store::in_memory(&channels()).unwrap();
        let mut make = |until| {
            store
                .change(|tx| new_token(tx, "Cup", None, "Ann", until))
                .unwrap()
        };
        let (over, valid) = (make(now()), make(now() + 60));
        assert!(store.token(&over).is_none());
        assert!(store.token(&valid).is_some());
        assert_eq!(store.tokens.len(), 2, "still in the list");
    }

    #[test]
    fn tokens_have_the_rights_of_their_group_until_they_are_revoked() {
        let mut store = Store::in_memory(&channels()).unwrap();
        let make = |store: &mut Store, group| {
            store
                .change(|tx| new_token(tx, "Cup", group, "Ann", 0))
                .unwrap()
        };
        let token = make(&mut store, Some(3));
        let row = store.token(&token).unwrap().clone();
        assert_eq!((row.user.nick.as_str(), row.by.as_str()), ("Cup", "Ann"));
        let power =
            |store: &Store, person| store.rules.of(Some(person), None, "i_client_mute_power");
        assert_eq!(power(&store, row.person), 75);
        assert!(store.token(&token[1..]).is_none() && store.token("").is_none());

        // Without its group it can do no more than a guest.
        store.change(|tx| delete_group(tx, 3)).unwrap();
        assert_eq!(power(&store, row.person), 0);

        store.change(|tx| delete_token(tx, &row)).unwrap();
        assert!(store.token(&token).is_none());
        assert!(!store.people.contains_key(&row.person));
        let next = make(&mut store, None);
        assert_ne!(store.token(&next).unwrap().id, row.id, "never used again");
    }

    #[test]
    fn a_file_from_0_2_gets_rights_for_messages() {
        let new = Store::in_memory(&channels()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        as_in_0_2(dir.path(), "");
        let store = Store::open(dir.path(), &channels()).unwrap();
        assert_eq!(store.rules.values, new.rules.values, "like a new server");
        drop(store);
        drop(Store::open(dir.path(), &channels()).unwrap());
        let copies = std::fs::read_dir(dir.path()).unwrap().filter(|f| {
            let name = f.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("voxden-before-")
        });
        assert_eq!(copies.count(), 1, "copied once");
    }

    #[test]
    fn a_file_from_0_3_gets_profiles() {
        let new = Store::in_memory(&channels()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path(), &channels()).unwrap());
        let db = Connection::open(dir.path().join(DB_FILE)).unwrap();
        // An admin took this one away, which is not ours to undo.
        let poke = "DELETE FROM rights WHERE a = 1 AND name = 'i_client_poke_power';";
        db.execute_batch(&format!(
            "{NO_API} {NO_PROFILES} {poke} PRAGMA user_version = 2;"
        ))
        .unwrap();
        drop(db);
        let mut store = Store::open(dir.path(), &channels()).unwrap();
        let mut want = new.rules.values.clone();
        let guests = want.get_mut(&On::Group(1)).unwrap();
        guests.remove("i_client_poke_power").unwrap();
        assert_eq!(store.rules.values, want);
        assert!(store.set_avatar("ann", Some(b"picture")).unwrap());
    }

    #[test]
    fn pictures_are_kept_and_strangers_make_room() {
        let mut store = Store::in_memory(&channels()).unwrap();
        store.change(|tx| person_for(tx, "member", "Ann")).unwrap();
        assert!(store.set_avatar("member", Some(b"a")).unwrap());
        for i in 1..MAX_AVATARS {
            let sql = "INSERT INTO avatars VALUES (?1, 'h', x'00', ?2)";
            let row = params![format!("stranger {i}"), i as i64];
            store.db.execute(sql, row).unwrap();
        }
        assert!(store.set_avatar("member", Some(b"b")).unwrap(), "replaced");
        assert_eq!(store.avatars.len(), MAX_AVATARS);
        assert!(store.set_avatar("new", Some(b"c")).unwrap());
        assert_eq!(store.avatars.len(), MAX_AVATARS);
        assert!(!store.avatars.contains_key("stranger 1"), "the oldest");
        let (hash, data) = store.avatar("member").unwrap().unwrap();
        assert_eq!((&hash, &data[..]), (&store.avatars["member"], &b"b"[..]));
        assert!(store.set_avatar("new", None).unwrap());
        assert!(store.avatar("new").unwrap().is_none());
    }

    #[test]
    fn imported_rights_for_messages_stay_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let name = "b_client_channel_textmessage_send";
        let extra = format!("INSERT INTO rights VALUES (0, 2, 0, '{name}', 1, 0, 0);");
        as_in_0_2(dir.path(), &extra);
        let store = Store::open(dir.path(), &channels()).unwrap();
        assert_eq!(store.rules.needed(On::Group(2), name), 1);
        assert_eq!(
            store.rules.needed(On::Group(1), name),
            0,
            "guests stay silent"
        );
        let admins = On::Group(3);
        assert_eq!(store.rules.needed(admins, "i_client_poke_power"), 0);
        let grant = rights::grant_of("i_client_poke_power");
        assert_eq!(store.rules.needed(admins, &grant), 75);
    }

    #[test]
    fn a_file_from_0_8_gets_icons() {
        let new = Store::in_memory(&channels()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path(), &channels()).unwrap());
        let db = Connection::open(dir.path().join(DB_FILE)).unwrap();
        db.execute_batch(&format!("{NO_API} {NO_ICONS} PRAGMA user_version = 3;"))
            .unwrap();
        drop(db);
        let store = Store::open(dir.path(), &channels()).unwrap();
        assert_eq!(store.rules.values, new.rules.values, "like a new server");
        let admins = store.looks();
        assert_eq!(admins.len(), 1);
        assert_eq!((admins[0].id, admins[0].icon), (3, 100), "the shield");
    }

    #[test]
    fn icons_are_kept_by_their_crc() {
        let mut store = Store::in_memory(&channels()).unwrap();
        let mut icon = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10".to_vec();
        let id = store.add_icon(&icon).unwrap().unwrap();
        assert_eq!(id, icon_id(&icon));
        assert_eq!(store.icon(id).unwrap(), Some(icon.clone()));
        for i in 1..MAX_ICONS {
            icon.push(i as u8);
            assert!(store.add_icon(&icon).unwrap().is_some());
        }
        icon.push(0);
        assert_eq!(store.add_icon(&icon).unwrap(), None, "full");
        assert_eq!(
            store.add_icon(&icon[..24]).unwrap(),
            Some(id),
            "already there"
        );
        store.delete_icon(id).unwrap();
        assert!(!store.icons.contains(&id));
        assert_eq!(store.icon(id).unwrap(), None);
    }

    #[test]
    fn the_looks_of_groups_come_from_their_rights() {
        let mut store = Store::in_memory(&channels()).unwrap();
        for (name, value) in [
            ("i_group_sort_id", 7),
            // As TeamSpeak 3 stores a CRC32 above i32.
            ("i_icon_id", 4_000_000_000u32 as i32),
            ("i_group_show_name_in_tree", 9),
        ] {
            let value = Some(Value {
                value,
                ..Value::default()
            });
            store
                .change(|tx| set_right(tx, On::Group(2), name, value))
                .unwrap();
        }
        let member = store.looks().into_iter().find(|l| l.id == 2).unwrap();
        let want = GroupLook {
            id: 2,
            sort: 7,
            icon: 4_000_000_000,
            show_name: 2,
        };
        assert_eq!(member, want);
    }

    #[test]
    fn a_failed_change_changes_nothing() {
        let mut store = Store::in_memory(&channels()).unwrap();
        let before = store.channels.clone();
        let result = store.change(|tx| {
            delete_channel(tx, 2)?;
            delete_channel(tx, 1)
        });
        assert!(result.is_err(), "the channel to start in is gone");
        assert_eq!(store.channels, before);
        store.change(|tx| delete_channel(tx, 2)).unwrap();
        assert_eq!(store.channels.len(), before.len() - 1);
    }

    #[test]
    fn channels_are_sorted() {
        let mut store = Store::in_memory(&channels()).unwrap();
        let ids = |s: &Store| s.channels.iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(&store), [1, 2, 3, 4]);
        store.change(|tx| sort_channel(tx, 4, 0)).unwrap();
        assert_eq!(ids(&store), [4, 1, 2, 3]);
        store.change(|tx| sort_channel(tx, 4, 2)).unwrap();
        assert_eq!(ids(&store), [1, 2, 4, 3]);
    }
}
