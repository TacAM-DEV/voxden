//! Menus and windows for managing channels, users, groups and rights. The server decides
//! what is allowed; here it is only used to hide what would be refused anyway.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::UNIX_EPOCH,
};

use eframe::egui::{self, Button, RichText, TextEdit, Ui, Vec2};
use voxden_core::room::{spacer, Room};
use voxden_proto::{
    icon_id, is_icon, rights, ApiToken, Ban, Channel, ChannelId, ChannelSpec, ClientMsg, Group,
    GroupId, GroupKind, Member, RightsOf, ServerMsg, User, UserId, Value, MAX_AWAY_CHARS,
    MAX_CHANNEL_NAME_CHARS, MAX_DESCRIPTION_CHARS, MAX_NICK_CHARS, MAX_TOPIC_CHARS,
};

use crate::{
    app::dialog,
    badges::{self, Badges},
    chat::{OLD_CLIENT, TOO_OLD},
    controller::Shared,
    lang::{self, later, tf, tr},
    permissions::{self, Area, CATEGORIES},
    theme::{self, bold, palette},
};

const MAX_REASON_CHARS: usize = 200;
const NO_RIGHT_TO_SEE: &str = later("You do not have the right to see these rights");

const BAN_TIMES: &[(u32, &str)] = &[
    (3600, later("1 hour")),
    (24 * 3600, later("1 day")),
    (7 * 24 * 3600, later("1 week")),
    (30 * 24 * 3600, later("30 days")),
    (0, later("for ever")),
];

/// Somebody connected, or a member of *Server > Members* who may be away.
#[derive(Clone, Copy)]
enum BanTarget {
    User(UserId),
    Member(i64),
}

enum Dialog {
    Poke {
        user: UserId,
        nick: String,
        text: String,
    },
    Away(String),
    Password {
        channel: ChannelId,
        text: String,
        wrong: bool,
    },
    Kick {
        user: UserId,
        nick: String,
        from_server: bool,
        reason: String,
    },
    Ban {
        target: BanTarget,
        nick: String,
        seconds: u32,
        address: bool,
        reason: String,
    },
    Channel(Box<ChannelForm>),
    DeleteChannel(Channel),
    UseKey(String),
    NewKey {
        group: String,
        key: String,
    },
    MemberKey {
        nick: String,
        key: String,
    },
    NewGroup {
        kind: GroupKind,
        name: String,
        like: Option<GroupId>,
    },
    RenameGroup(GroupId, String),
    DeleteGroup(Group),
}

struct ChannelForm {
    /// `None` = a new one.
    id: Option<ChannelId>,
    had_password: bool,
    with_password: bool,
    password: String,
    spec: ChannelSpec,
}

struct RightsWindow {
    target: RightsOf,
    /// What the rights belong to, if it is not a group from the list.
    title: String,
    values: HashMap<String, Value>,
    search: String,
    /// In the view of TeamSpeak 3: only what is set here.
    only_granted: bool,
    /// A number that is being changed, sent when the user is done.
    changing: Option<String>,
    /// Why an icon was not taken.
    problem: Option<String>,
}

/// The programs that may use the API.
#[derive(Default)]
struct TokensWindow {
    /// Where the API listens, `None` = it is off.
    address: Option<String>,
    tokens: Vec<ApiToken>,
    /// When they end, for those that do.
    ends: HashMap<u32, u64>,
    /// The new one.
    name: String,
    group: Option<GroupId>,
    valid: Valid,
    /// For `Valid::Until`, as the user types it.
    last_day: String,
    /// Name and token of the one just made. In this window, as the main one may be behind it
    /// and the token is never shown again.
    fresh: Option<(String, String)>,
}

/// How long a new token counts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Valid {
    #[default]
    NoEnd,
    Days(u64),
    /// To the end of a day.
    Until,
}

impl Valid {
    const ALL: [Self; 5] = [
        Self::NoEnd,
        Self::Days(1),
        Self::Days(7),
        Self::Days(30),
        Self::Until,
    ];

    fn text(self) -> String {
        match self {
            Self::NoEnd => tr("No end").into(),
            Self::Days(1) => tr("1 day").into(),
            Self::Days(days) => tf("{days} days", &[&days]),
            Self::Until => tr("Until the end of").into(),
        }
    }

    /// Seconds since 1970, 0 = no end. `None`: `last_day` is no day, or over already.
    fn end(self, now: u64, last_day: &str) -> Option<u64> {
        match self {
            Self::NoEnd => Some(0),
            Self::Days(days) => Some(now + days * 24 * 3600),
            Self::Until => {
                let day = chrono::NaiveDate::parse_from_str(last_day.trim(), "%Y-%m-%d").ok()?;
                let end = day
                    .and_hms_opt(23, 59, 59)?
                    .and_local_timezone(chrono::Local);
                let end = u64::try_from(end.latest()?.timestamp()).ok()?;
                (end > now).then_some(end)
            }
        }
    }
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |t| t.as_secs())
}

/// An icon file being chosen in its own thread, for the group it is meant for.
type IconFile = Arc<Mutex<Option<(RightsOf, Result<Vec<u8>, String>)>>>;

#[derive(Default)]
pub struct Admin {
    dialog: Option<Dialog>,
    bans: Option<Vec<Ban>>,
    members: Option<Vec<Member>>,
    tokens: Option<TokensWindow>,
    /// The widest the groups of *Members* have been since it opened. The column never gets
    /// narrower, so the buttons do not move away from an open group menu.
    groups_width: f32,
    rights: Option<RightsWindow>,
    /// The rights of groups as TeamSpeak 3 shows them, instead of switches. Kept in the
    /// settings.
    pub ts3_view: bool,
    icon_file: IconFile,
}

/// One switch of the simple view. `main` are the rights it stands for, `also` those that
/// are needed to make use of it but that other switches need as well.
struct Switch {
    text: &'static str,
    main: &'static [&'static str],
    also: &'static [&'static str],
}

const fn switch(
    text: &'static str,
    main: &'static [&'static str],
    also: &'static [&'static str],
) -> Switch {
    Switch { text, main, also }
}

const SWITCHES: &[(&str, &[Switch])] = &[
    (
        later("Channels"),
        &[
            switch(
                "Join channels",
                &["b_channel_join_permanent", "b_channel_join_temporary"],
                &[],
            ),
            switch(
                "Join without the password",
                &["b_channel_join_ignore_password"],
                &[],
            ),
            switch(
                "Join full channels",
                &["b_channel_join_ignore_maxclients"],
                &[],
            ),
            switch(
                "Create temporary channels",
                &["b_channel_create_temporary"],
                CREATE,
            ),
            switch(
                "Create permanent channels",
                &["b_channel_create_permanent"],
                CREATE,
            ),
            switch(
                "Change channels",
                &[
                    "i_channel_modify_power",
                    "b_channel_modify_name",
                    "b_channel_modify_topic",
                    "b_channel_modify_description",
                    "b_channel_modify_password",
                    "b_channel_modify_maxclients",
                ],
                &[],
            ),
            switch(
                "Move and sort channels",
                &["b_channel_modify_parent", "b_channel_modify_sortorder"],
                &["i_channel_modify_power"],
            ),
            switch(
                "Delete channels",
                &[
                    "i_channel_delete_power",
                    "b_channel_delete_temporary",
                    "b_channel_delete_permanent",
                    "b_channel_delete_flag_force",
                ],
                &[],
            ),
        ],
    ),
    (
        later("Messages"),
        &[
            switch(
                "Write to the channel",
                &["b_client_channel_textmessage_send"],
                &[],
            ),
            switch(
                "Write to the whole server",
                &["b_client_server_textmessage_send"],
                &[],
            ),
        ],
    ),
    (
        later("Users"),
        &[
            switch(
                "Have a profile picture",
                &["i_client_max_avatar_filesize"],
                &[],
            ),
            switch(
                "Remove pictures of others",
                &["b_client_avatar_delete_other"],
                &[],
            ),
            switch("See connection details", &["b_client_info_view"], &[]),
            switch(
                "See IP addresses",
                &["b_client_remoteaddress_view"],
                &["b_client_info_view"],
            ),
            switch("Move users", &["i_client_move_power"], &[]),
            switch(
                "Mute users for everybody (API)",
                &["i_client_mute_power"],
                &[],
            ),
            switch(
                "Kick out of the channel",
                &["i_client_kick_from_channel_power"],
                &[],
            ),
            switch(
                "Kick from the server",
                &["i_client_kick_from_server_power"],
                &[],
            ),
            switch(
                "Ban",
                &["b_client_ban_create", "i_client_ban_power"],
                &["i_client_ban_max_bantime"],
            ),
            switch(
                "See and lift bans",
                &["b_client_ban_list", "b_client_ban_delete"],
                &[],
            ),
        ],
    ),
    (
        later("Groups and rights"),
        &[
            switch(
                "Put users into groups",
                &["i_group_member_add_power", "i_group_member_remove_power"],
                &["i_client_permission_modify_power"],
            ),
            switch(
                "Create keys for groups",
                &["b_virtualserver_token_add"],
                &["i_group_member_add_power"],
            ),
            switch(
                "Create and delete groups",
                &[
                    "b_virtualserver_servergroup_create",
                    "b_virtualserver_servergroup_delete",
                    "b_virtualserver_channelgroup_create",
                    "b_virtualserver_channelgroup_delete",
                ],
                &["i_group_modify_power"],
            ),
            switch("See rights", SEE_RIGHTS, &[]),
            switch(
                "Change rights",
                &[
                    "i_permission_modify_power",
                    "i_channel_permission_modify_power",
                ],
                &["i_group_modify_power", "i_client_permission_modify_power"],
            ),
        ],
    ),
    (
        later("Programs (API)"),
        &[
            switch(
                "Create and revoke tokens",
                &["b_api_token_manage"],
                &["i_group_member_add_power"],
            ),
            switch(
                "Tokens of this group read messages in channels",
                &["b_api_channel_textmessage_read"],
                &[],
            ),
        ],
    ),
];

const CREATE: &[&str] = &[
    "b_channel_create_child",
    "b_channel_create_with_password",
    "b_channel_create_with_topic",
    "b_channel_create_with_description",
    "b_channel_create_with_maxclients",
];

const SEE_RIGHTS: &[&str] = &[
    "b_virtualserver_servergroup_permission_list",
    "b_virtualserver_channelgroup_permission_list",
    "b_virtualserver_channel_permission_list",
    "b_virtualserver_client_permission_list",
];

/// What a switch of the simple view sets for `name`, given what the group has already.
fn value_when_on(values: &HashMap<String, Value>, name: &str, mine: i32) -> i32 {
    if rights::is_switch(name) {
        return 1;
    }
    if name == "i_client_ban_max_bantime" {
        return -1;
    }
    if name == "i_client_max_avatar_filesize" {
        // What TeamSpeak 3 gives its groups.
        return 200_000;
    }
    // As strong as the group is otherwise, so that equals can act on each other.
    let strongest = values
        .iter()
        .filter(|(n, _)| n.ends_with("_power") && !rights::is_grant(n))
        .map(|(_, v)| v.value)
        .max();
    let value = strongest.unwrap_or(0).max(50);
    if mine > 0 {
        value.min(mine)
    } else {
        value
    }
}

/// `Some(true)` = all are on, `None` = only some.
fn state(values: &HashMap<String, Value>, names: &[&str]) -> Option<bool> {
    let is_on = |name: &&&str| values.get(**name).is_some_and(|v| v.value != 0);
    match names.iter().filter(is_on).count() {
        0 => Some(false),
        n if n == names.len() => Some(true),
        _ => None,
    }
}

impl Admin {
    /// The connection is gone, and with it everything the numbers belong to.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// "Server" in the menu bar.
    pub fn server_menu(&mut self, ui: &mut Ui, shared: &Shared, room: &Room) {
        let may_create =
            room.can("b_channel_create_permanent") || room.can("b_channel_create_temporary");
        let button = Button::new(tr("New channel…"));
        if ui.add_enabled(may_create, button).clicked() {
            self.new_channel(room, 0);
            ui.close_menu();
        }
        let button = Button::new(tr("Members…"));
        let may = room.has_members() && room.can("b_virtualserver_token_add");
        if ui.add_enabled(may, button).clicked() {
            shared.send(ClientMsg::GetMembers);
            ui.close_menu();
        }
        let button = Button::new(tr("Bans…"));
        if ui
            .add_enabled(room.can("b_client_ban_list"), button)
            .clicked()
        {
            shared.send(ClientMsg::GetBans);
            ui.close_menu();
        }
        let button = Button::new(tr("API tokens…"));
        let may = room.has_api() && room.can("b_api_token_manage");
        if ui.add_enabled(may, button).clicked() {
            shared.send(ClientMsg::GetApiTokens);
            ui.close_menu();
        }
    }

    /// "Permissions" in the menu bar, as in TeamSpeak 3.
    pub fn permissions_menu(&mut self, ui: &mut Ui, shared: &Shared, room: &Room) {
        for area in Area::ALL {
            let button = Button::new(format!("{}…", area.name()));
            let button = ui.add_enabled(room.can(area.may_see()), button);
            if button.on_disabled_hover_text(tr(NO_RIGHT_TO_SEE)).clicked() {
                self.open_area(shared, room, area);
                ui.close_menu();
            }
        }
    }

    fn open_area(&mut self, shared: &Shared, room: &Room, area: Area) {
        if let Some((target, title)) = area.first(room) {
            self.open_rights(shared, target, title);
        }
    }

    pub fn away(&mut self) {
        self.dialog = Some(Dialog::Away(String::new()));
    }

    /// What everybody can do with others, at the top of their menu.
    pub fn contact_menu(&mut self, ui: &mut Ui, shared: &Shared, room: &Room, user: &User) {
        let problem = if !room.has_chat() {
            Some(tr(TOO_OLD))
        } else if room.cannot_chat.contains(&user.id) {
            Some(tr(OLD_CLIENT))
        } else {
            None
        };
        let mut item = |text: &str, power: &str| {
            let ready = problem.is_none() && room.right(power) >= 0;
            let hint = problem.unwrap_or(tr("You do not have the right to do that"));
            let response = ui.add_enabled(ready, Button::new(text));
            let clicked = response.on_disabled_hover_text(hint).clicked();
            if clicked {
                ui.close_menu();
            }
            clicked
        };
        if item(tr("Write a message"), "i_client_private_textmessage_power") {
            let mut chats = shared.chats.lock().unwrap();
            chats.open_person(&user.uid, &user.nick);
        }
        if item(tr("Poke…"), "i_client_poke_power") {
            self.dialog = Some(Dialog::Poke {
                user: user.id,
                nick: user.nick.clone(),
                text: String::new(),
            });
        }
    }

    pub fn use_key(&mut self) {
        self.dialog = Some(Dialog::UseKey(String::new()));
    }

    pub fn channel_menu(&mut self, ui: &mut Ui, shared: &Shared, room: &Room, channel: &Channel) {
        let mut item = |shown: bool, text: &str| {
            let clicked = shown && ui.button(text).clicked();
            if clicked {
                ui.close_menu();
            }
            clicked
        };
        let may_create =
            room.can("b_channel_create_permanent") || room.can("b_channel_create_temporary");
        let may_nest = may_create && room.can("b_channel_create_child");
        if item(may_nest, tr("New channel inside…")) {
            self.new_channel(room, channel.id);
        }
        if item(room.can("i_channel_modify_power"), tr("Edit…")) {
            self.dialog = Some(Dialog::Channel(Box::new(ChannelForm {
                id: Some(channel.id),
                had_password: channel.has_password,
                with_password: channel.has_password,
                password: String::new(),
                spec: ChannelSpec {
                    parent: channel.parent,
                    after: crate::drag::above(room, channel),
                    name: channel.name.clone(),
                    topic: channel.topic.clone(),
                    description: channel.description.clone(),
                    password: None,
                    max_users: channel.max_users,
                    needed_talk_power: channel.needed_talk_power,
                    temporary: channel.temporary,
                    default: channel.default,
                },
            })));
        }
        if item(room.can("i_channel_delete_power"), tr("Delete…")) {
            self.dialog = Some(Dialog::DeleteChannel(channel.clone()));
        }
        if item(room.can(SEE_RIGHTS[2]), tr("Rights…")) {
            let title = tf("Channel \"{}\"", &[&channel.name]);
            self.open_rights(shared, RightsOf::Channel(channel.id), title);
        }
    }

    fn new_channel(&mut self, room: &Room, parent: ChannelId) {
        let last = room.channels.iter().rfind(|c| c.parent == parent);
        self.dialog = Some(Dialog::Channel(Box::new(ChannelForm {
            id: None,
            had_password: false,
            with_password: false,
            password: String::new(),
            spec: ChannelSpec {
                parent,
                after: last.map_or(0, |c| c.id),
                temporary: !room.can("b_channel_create_permanent"),
                ..ChannelSpec::default()
            },
        })));
    }

    pub fn user_menu(&mut self, ui: &mut Ui, shared: &Shared, room: &Room, user: &User) {
        if room.can("i_group_member_add_power") || room.can("i_group_member_remove_power") {
            ui.menu_button(tr("Server groups"), |ui| {
                for group in groups(room, GroupKind::Server).filter(|g| !g.default) {
                    let mut member = user.groups.contains(&group.id);
                    if ui.checkbox(&mut member, &group.name).changed() {
                        shared.send(ClientMsg::SetMember {
                            uid: user.uid.clone(),
                            group: group.id,
                            channel: 0,
                            member,
                        });
                    }
                }
            });
            ui.menu_button(tr("Channel group"), |ui| {
                for group in groups(room, GroupKind::Channel) {
                    let chosen = match user.channel_group {
                        Some(id) => id == group.id,
                        None => group.default,
                    };
                    if ui.radio(chosen, &group.name).clicked() {
                        shared.send(ClientMsg::SetMember {
                            uid: user.uid.clone(),
                            group: group.id,
                            channel: user.channel,
                            member: true,
                        });
                        ui.close_menu();
                    }
                }
            });
        }
        let me = user.id == room.my_id;
        if !me && room.can("i_client_move_power") {
            ui.menu_button(tr("Move to"), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        let others = room.channels.iter().filter(|c| c.id != user.channel);
                        for channel in others.filter(|c| spacer(c).is_none()) {
                            let indent = "    ".repeat(room.depth(channel));
                            if ui.button(format!("{indent}{}", channel.name)).clicked() {
                                shared.send(ClientMsg::Move {
                                    user: user.id,
                                    channel: channel.id,
                                });
                                ui.close_menu();
                            }
                        }
                    });
            });
        }
        let mut item = |shown: bool, text: &str| {
            let clicked = shown && ui.button(text).clicked();
            if clicked {
                ui.close_menu();
            }
            clicked
        };
        let has_picture = !me && room.avatars.contains_key(&user.id);
        let may_remove = has_picture && room.can("b_client_avatar_delete_other");
        if item(may_remove, tr("Remove the profile picture")) {
            shared.send(ClientMsg::DeleteAvatar(user.id));
        }
        let may_lock = !me && room.has_api() && room.can("i_client_move_power");
        let is_locked = room.server_locks.contains_key(&user.id);
        if item(may_lock && !is_locked, tr("Lock in this channel")) {
            shared.send(ClientMsg::LockUser(user.id));
        }
        if item(may_lock && is_locked, tr("Lift the lock")) {
            shared.send(ClientMsg::UnlockUser(user.id));
        }
        let may_mute = !me && room.has_api() && room.can("i_client_mute_power");
        let is_muted = room.server_mutes.contains_key(&user.id);
        // Only programs mute, over the API. This is for when one has left somebody muted.
        if item(may_mute && is_muted, tr("Lift the mute for everybody")) {
            shared.send(ClientMsg::UnmuteUser(user.id));
        }
        let kick = |from_server| Dialog::Kick {
            user: user.id,
            nick: user.nick.clone(),
            from_server,
            reason: String::new(),
        };
        let in_first = room.channel(user.channel).is_some_and(|c| c.default);
        let may_kick = !me && !in_first && room.can("i_client_kick_from_channel_power");
        if item(may_kick, tr("Kick out of the channel…")) {
            self.dialog = Some(kick(false));
        }
        let may_kick = !me && room.can("i_client_kick_from_server_power");
        if item(may_kick, tr("Kick from the server…")) {
            self.dialog = Some(kick(true));
        }
        if item(!me && room.can("b_client_ban_create"), tr("Ban…")) {
            self.dialog = Some(Dialog::Ban {
                target: BanTarget::User(user.id),
                nick: user.nick.clone(),
                seconds: BAN_TIMES[1].0,
                address: false,
                reason: String::new(),
            });
        }
        if item(room.can(SEE_RIGHTS[3]), tr("Rights…")) {
            let title = tf("User \"{}\"", &[&user.nick]);
            self.open_rights(shared, RightsOf::Person(user.uid.clone()), title);
        }
    }

    fn open_rights(&mut self, shared: &Shared, target: RightsOf, title: String) {
        shared.send(ClientMsg::GetRights(target.clone()));
        let old = self.rights.take();
        self.rights = Some(RightsWindow {
            target,
            title,
            values: HashMap::new(),
            search: old.as_ref().map_or(String::new(), |w| w.search.clone()),
            only_granted: old.is_some_and(|w| w.only_granted),
            changing: None,
            problem: None,
        });
    }

    /// Lets the user choose a PNG file for the group that is open.
    fn choose_icon(&self, ctx: &egui::Context, target: RightsOf) {
        let (slot, ctx) = (self.icon_file.clone(), ctx.clone());
        std::thread::spawn(move || {
            let read = || -> Result<Option<Vec<u8>>, String> {
                let chosen = crate::files::open(tr("Icon"), (tr("PNG pictures"), &["png"]));
                let Some(path) = chosen.map_err(|e| format!("{e:#}"))? else {
                    return Ok(None);
                };
                let data = std::fs::read(&path).map_err(|e| format!("{e}"))?;
                match is_icon(&data) {
                    true => Ok(Some(data)),
                    false => {
                        Err(tr("Icons are PNG files of 64 × 64 pixels and 8 KB at most.").into())
                    }
                }
            };
            let result = match read() {
                Ok(None) => return,
                Ok(Some(data)) => Ok(data),
                Err(e) => Err(e),
            };
            *slot.lock().unwrap() = Some((target, result));
            ctx.request_repaint();
        });
    }

    /// Shows what is open. Called once per frame while connected.
    /// Closes the views that have a window of their own.
    pub fn close_windows(&mut self) {
        self.bans = None;
        self.members = None;
        self.tokens = None;
        self.rights = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room, badges: &mut Badges) {
        if let Some((target, result)) = self.icon_file.lock().unwrap().take() {
            match result {
                Ok(data) => {
                    // The server takes them in this order, so the icon is there in time.
                    let id = icon_id(&data);
                    shared.send(ClientMsg::AddIcon(data));
                    let value = Value {
                        value: id as i32,
                        ..Value::default()
                    };
                    shared.send(ClientMsg::SetRight(
                        target.clone(),
                        "i_icon_id".into(),
                        Some(value),
                    ));
                    shared.send(ClientMsg::GetRights(target));
                }
                Err(problem) => {
                    if let Some(window) = &mut self.rights {
                        window.problem = Some(problem);
                    }
                }
            }
        }
        let answers = std::mem::take(&mut *shared.answers.lock().unwrap());
        for answer in answers {
            match answer {
                ServerMsg::NeedPassword { channel, wrong } => {
                    let text = String::new();
                    self.dialog = Some(Dialog::Password {
                        channel,
                        text,
                        wrong,
                    });
                }
                ServerMsg::NewKey { group, key } => {
                    self.dialog = Some(Dialog::NewKey { group, key })
                }
                ServerMsg::Bans(bans) => self.bans = Some(bans),
                ServerMsg::Members(members) => self.members = Some(members),
                ServerMsg::MemberKey { nick, key } => {
                    self.dialog = Some(Dialog::MemberKey { nick, key })
                }
                ServerMsg::ApiTokenEnds(ends) => {
                    self.tokens.get_or_insert_default().ends = ends.into_iter().collect();
                }
                ServerMsg::ApiTokens { address, tokens } => {
                    let window = self.tokens.get_or_insert_default();
                    window.address = address;
                    window.tokens = tokens;
                }
                ServerMsg::NewApiToken { name, token } => {
                    self.tokens.get_or_insert_default().fresh = Some((name, token));
                }
                ServerMsg::Rights(target, values) => {
                    if let Some(window) = self.rights.as_mut().filter(|w| w.target == target) {
                        // Not while the user is changing a number in there.
                        if window.changing.is_none() {
                            window.values = values.into_iter().collect();
                        }
                    }
                }
                _ => {}
            }
        }
        self.bans_window(ctx, shared, room);
        self.members_window(ctx, shared, room);
        self.tokens_window(ctx, shared, room);
        self.rights_window(ctx, shared, room, badges);
        self.show_dialog(ctx, shared, room);
    }

    fn show_dialog(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        let Some(mut open) = self.dialog.take() else {
            return;
        };
        // Enter confirms, except in the text of several lines.
        let mut enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut send = None;
        let mut close = false;
        let modal = dialog(ctx, "admin").show(ctx, |ui| {
            ui.set_width(380.0);
            let mut buttons = |ui: &mut Ui, yes: &str, ready: bool| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let button = theme::primary(yes).min_size(Vec2::new(100.0, 28.0));
                    let clicked = ui.add_enabled(ready, button).clicked();
                    let button = Button::new(tr("Cancel")).min_size(Vec2::new(80.0, 28.0));
                    close |= ui.add(button).clicked();
                    ready && (clicked || enter)
                })
                .inner
            };
            match &mut open {
                Dialog::Poke { user, nick, text } => {
                    heading(ui, &tf("Poke \"{nick}\"", &[&nick]));
                    let hint = tr("What is it about? You can leave it empty");
                    focus(&line(ui, text, hint, MAX_REASON_CHARS, false));
                    if buttons(ui, tr("Poke"), true) {
                        let (user, text) = (*user, text.clone());
                        send = Some(ClientMsg::Poke { user, text });
                    }
                }
                Dialog::Away(text) => {
                    heading(ui, tr("Away"));
                    let hint = tr("Reason, if you like");
                    focus(&line(ui, text, hint, MAX_AWAY_CHARS, false));
                    ui.label(tr(
                        "Everybody on the server sees it. Your microphone stays as it is.",
                    ));
                    if buttons(ui, tr("Away"), true) {
                        shared.set_away(Some(std::mem::take(text)));
                        return true;
                    }
                }
                Dialog::Password {
                    channel,
                    text,
                    wrong,
                } => {
                    let name = room.channel(*channel).map_or("", |c| c.name.as_str());
                    heading(ui, &tf("Password for \"{name}\"", &[&name]));
                    if *wrong {
                        ui.colored_label(palette(ui).error, tr("This password is wrong."));
                    }
                    focus(&line(ui, text, "", 256, true));
                    if buttons(ui, tr("Join"), !text.is_empty()) {
                        shared.join(*channel, Some(std::mem::take(text)));
                        return true;
                    }
                }
                Dialog::Kick {
                    user,
                    nick,
                    from_server,
                    reason,
                } => {
                    let from = if *from_server {
                        tr("from the server")
                    } else {
                        tr("out of the channel")
                    };
                    heading(ui, &tf("Kick \"{nick}\" {from}?", &[&nick, &from]));
                    focus(&line(
                        ui,
                        reason,
                        tr("Reason, if you like"),
                        MAX_REASON_CHARS,
                        false,
                    ));
                    if buttons(ui, tr("Kick"), true) {
                        let (user, reason) = (*user, reason.clone());
                        send = Some(if *from_server {
                            ClientMsg::KickFromServer { user, reason }
                        } else {
                            ClientMsg::KickFromChannel { user, reason }
                        });
                    }
                }
                Dialog::Ban {
                    target,
                    nick,
                    seconds,
                    address,
                    reason,
                } => {
                    heading(ui, &tf("Ban \"{nick}\"?", &[&nick]));
                    focus(&line(
                        ui,
                        reason,
                        tr("Reason, if you like"),
                        MAX_REASON_CHARS,
                        false,
                    ));
                    ui.horizontal_wrapped(|ui| {
                        for (value, text) in BAN_TIMES {
                            ui.radio_value(seconds, *value, tr(text));
                        }
                    });
                    let hint = match target {
                        BanTarget::User(_) => {
                            ui.checkbox(address, tr("Also ban the IP address"));
                            tr(
                                "Anybody can make a new identity. The address stops that, but \
                             also others in the same house, and it can change.",
                            )
                        }
                        // The server only knows the address of those who are connected.
                        BanTarget::Member(_) => {
                            tr("Bans their identity. If they are connected, they have to leave.")
                        }
                    };
                    ui.label(RichText::new(hint).small().color(palette(ui).dim));
                    if buttons(ui, tr("Ban"), true) {
                        send = Some(match *target {
                            BanTarget::User(user) => ClientMsg::Ban {
                                user,
                                seconds: *seconds,
                                address: *address,
                                reason: reason.clone(),
                            },
                            BanTarget::Member(person) => ClientMsg::BanMember {
                                person,
                                seconds: *seconds,
                                reason: reason.clone(),
                            },
                        });
                    }
                }
                Dialog::Channel(form) => {
                    let in_description = form.show(ui, room);
                    enter &= !in_description;
                    let text = if form.id.is_some() {
                        tr("Save")
                    } else {
                        tr("Create")
                    };
                    // Made anew as `enter` has changed.
                    ui.add_space(6.0);
                    let ready = form.is_ready();
                    ui.horizontal(|ui| {
                        let button = Button::new(text).min_size(Vec2::new(100.0, 28.0));
                        let clicked = ui.add_enabled(ready, button).clicked();
                        let button = Button::new(tr("Cancel")).min_size(Vec2::new(80.0, 28.0));
                        close |= ui.add(button).clicked();
                        if ready && (clicked || enter) {
                            send = Some(form.message());
                        }
                    });
                }
                Dialog::DeleteChannel(channel) => {
                    heading(ui, &tf("Delete \"{}\"?", &[&channel.name]));
                    ui.label(tr(
                        "Also the channels inside of it. Users in there get to the first \
                         channel.",
                    ));
                    if buttons(ui, tr("Delete"), true) {
                        send = Some(ClientMsg::DeleteChannel(channel.id));
                    }
                }
                Dialog::UseKey(key) => {
                    heading(ui, tr("Use a key"));
                    ui.label(tr(
                        "A key from the server's admin puts you into a group. It works once and \
                         belongs to your identity from then on.",
                    ));
                    focus(&line(ui, key, "XXXXX-XXXXX-XXXXX-XXXXX", 64, false));
                    if buttons(ui, tr("Use it"), !key.trim().is_empty()) {
                        send = Some(ClientMsg::UseKey(key.trim().to_string()));
                    }
                }
                Dialog::NewKey { group, key } => {
                    heading(ui, &tf("Key for the group \"{group}\"", &[&group]));
                    ui.label(RichText::new(&*key).monospace().size(18.0));
                    ui.label(tr(
                        "Works once, for whoever has it. They enter it under Connection > Use a \
                         key.",
                    ));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Copy")).clicked() {
                            ui.ctx().copy_text(key.clone());
                        }
                        close |= ui.button(tr("Close")).clicked();
                    });
                }
                Dialog::MemberKey { nick, key } => {
                    heading(ui, &tf("Key for \"{nick}\"", &[&nick]));
                    ui.label(RichText::new(&*key).monospace().size(18.0));
                    ui.label(tr(
                        "Give it only to them. With it, their new identity gets all their groups \
                         and rights, and the old one counts no more. Works once: Connection > \
                         Use a key.",
                    ));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Copy")).clicked() {
                            ui.ctx().copy_text(key.clone());
                        }
                        close |= ui.button(tr("Close")).clicked();
                    });
                }
                Dialog::NewGroup { kind, name, like } => {
                    heading(
                        ui,
                        match kind {
                            GroupKind::Server => tr("New server group"),
                            GroupKind::Channel => tr("New channel group"),
                        },
                    );
                    focus(&line(ui, name, tr("Name"), MAX_CHANNEL_NAME_CHARS, false));
                    let chosen = like.and_then(|id| room.group(id));
                    ui.label(tr("Start with the rights of"));
                    egui::ComboBox::from_id_salt("Start with the rights of")
                        .width(360.0)
                        .selected_text(chosen.map_or(tr("nobody"), |g| g.name.as_str()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(like, None, tr("nobody"));
                            for group in groups(room, *kind) {
                                ui.selectable_value(like, Some(group.id), &group.name);
                            }
                        });
                    if buttons(ui, tr("Create"), !name.trim().is_empty()) {
                        send = Some(ClientMsg::CreateGroup {
                            kind: *kind,
                            name: name.clone(),
                            like: *like,
                        });
                    }
                }
                Dialog::RenameGroup(group, name) => {
                    heading(ui, tr("Rename group"));
                    focus(&line(ui, name, tr("Name"), MAX_CHANNEL_NAME_CHARS, false));
                    if buttons(ui, tr("Rename"), !name.trim().is_empty()) {
                        send = Some(ClientMsg::RenameGroup(*group, name.clone()));
                    }
                }
                Dialog::DeleteGroup(group) => {
                    heading(ui, &tf("Delete the group \"{}\"?", &[&group.name]));
                    ui.label(tr("Its members lose the rights they have from it."));
                    if buttons(ui, tr("Delete"), true) {
                        send = Some(ClientMsg::DeleteGroup(group.id));
                    }
                }
            }
            false
        });
        // A click next to the window must not throw away what was typed.
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut done = modal.inner || close || escape;
        if let Some(msg) = send {
            shared.send(msg);
            done = true;
        }
        if !done {
            self.dialog = Some(open);
        }
    }

    fn bans_window(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        let Some(bans) = &self.bans else {
            return;
        };
        let mut open = true;
        let size = Vec2::new(560.0, 420.0);
        crate::window::show(ctx, later("Bans"), size, &mut open, |ui| {
            if bans.is_empty() {
                ui.label(tr("Nobody is banned."));
                return;
            }
            let dim = palette(ui).dim;
            egui::ScrollArea::both().max_height(360.0).show(ui, |ui| {
                egui::Grid::new("bans")
                    .num_columns(6)
                    .striped(true)
                    .show(ui, |ui| {
                        for title in [
                            tr("Name"),
                            tr("Banned"),
                            tr("Until"),
                            tr("Reason"),
                            tr("By"),
                            "",
                        ] {
                            ui.label(RichText::new(title).color(dim));
                        }
                        ui.end_row();
                        for ban in bans {
                            ui.label(&ban.nick);
                            let short: String = ban.target.chars().take(24).collect();
                            ui.label(short).on_hover_text(&ban.target);
                            ui.label(until(ban.until));
                            ui.label(&ban.reason);
                            ui.label(&ban.by);
                            let button = Button::new(tr("Lift"));
                            let may = room.can("b_client_ban_delete");
                            if ui.add_enabled(may, button).clicked() {
                                shared.send(ClientMsg::Unban(ban.id));
                            }
                            ui.end_row();
                        }
                    });
            });
        });
        if !open {
            self.bans = None;
        }
    }

    fn tokens_window(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        let Some(window) = &mut self.tokens else {
            return;
        };
        let mut open = true;
        let size = Vec2::new(680.0, 420.0);
        crate::window::show(ctx, later("API tokens"), size, &mut open, |ui| {
            let colors = palette(ui);
            ui.label(tr(
                "Programs such as bots, websites and tournament tools control the server with \
                 a token. It may do what its group may do.",
            ));
            match &window.address {
                Some(address) => {
                    let text = tf("The API listens on http://{address}/api/v1", &[&address]);
                    ui.label(RichText::new(text).color(colors.dim));
                }
                None => {
                    let text = tr("The API is off: set api in voxden-server.toml.");
                    ui.colored_label(colors.warning, text);
                }
            }
            ui.add_space(6.0);
            let default = groups(room, GroupKind::Server).find(|g| g.default);
            let name_of = |id: Option<GroupId>| {
                let group = id.map_or(default, |id| room.group(id));
                group.map_or("?", |g| g.name.as_str())
            };
            ui.horizontal(|ui| {
                let field = TextEdit::singleline(&mut window.name)
                    .hint_text(tr("Name of the program"))
                    .char_limit(MAX_NICK_CHARS)
                    .desired_width(200.0);
                ui.add(field);
                egui::ComboBox::from_id_salt("group of the token")
                    .selected_text(window.group.map_or(tr("Group"), |g| name_of(Some(g))))
                    .show_ui(ui, |ui| {
                        for group in groups(room, GroupKind::Server) {
                            let id = Some(group.id);
                            ui.selectable_value(&mut window.group, id, &group.name);
                        }
                    });
                if room.has_token_ends() {
                    egui::ComboBox::from_id_salt("end of the token")
                        .selected_text(window.valid.text())
                        .show_ui(ui, |ui| {
                            for valid in Valid::ALL {
                                ui.selectable_value(&mut window.valid, valid, valid.text());
                            }
                        });
                } else {
                    window.valid = Valid::NoEnd;
                }
                if window.valid == Valid::Until {
                    let field = TextEdit::singleline(&mut window.last_day)
                        .hint_text("2026-12-31")
                        .char_limit(10)
                        .desired_width(80.0);
                    ui.add(field);
                }
                let group = window.group.filter(|g| room.group(*g).is_some());
                let end = window.valid.end(now(), &window.last_day);
                let ready = group.zip(end).filter(|_| !window.name.trim().is_empty());
                let button = theme::primary(tr("Create token"));
                if ui.add_enabled(ready.is_some(), button).clicked() {
                    if let Some((group, until)) = ready {
                        let name = std::mem::take(&mut window.name);
                        shared.send(match until {
                            0 => ClientMsg::CreateApiToken { name, group },
                            until => ClientMsg::CreateApiTokenUntil { name, group, until },
                        });
                    }
                }
            });
            let mut seen = false;
            if let Some((name, token)) = &window.fresh {
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    heading(ui, &tf("Token for \"{name}\"", &[&name]));
                    ui.label(RichText::new(token).monospace());
                    ui.label(tr(
                        "Copy it now, it is not shown again. Whoever has it can do on this \
                         server what its group may do, until it ends or you revoke it.",
                    ));
                    ui.horizontal(|ui| {
                        if ui.button(tr("Copy")).clicked() {
                            ui.ctx().copy_text(token.clone());
                        }
                        seen = ui.button(tr("Done")).clicked();
                    });
                });
            }
            if seen {
                window.fresh = None;
            }
            ui.add_space(6.0);
            if window.tokens.is_empty() {
                ui.label(tr("There are no tokens yet."));
                return;
            }
            egui::ScrollArea::both().show(ui, |ui| {
                egui::Grid::new("tokens")
                    .num_columns(6)
                    .striped(true)
                    .show(ui, |ui| {
                        for title in [
                            tr("Name"),
                            tr("Group"),
                            tr("Made by"),
                            tr("Made on"),
                            tr("Valid until"),
                            "",
                        ] {
                            ui.label(RichText::new(title).color(colors.dim));
                        }
                        ui.end_row();
                        for token in &window.tokens {
                            ui.label(&token.name);
                            ui.label(name_of(token.group));
                            ui.label(&token.by);
                            ui.label(until(token.created));
                            match window.ends.get(&token.id) {
                                None => ui.label(tr("no end")),
                                Some(end) if *end <= now() => {
                                    let ended = ui.colored_label(colors.warning, tr("ended"));
                                    ended.on_hover_text(until(*end))
                                }
                                Some(end) => ui.label(until(*end)),
                            };
                            let revoke = ui.button(tr("Revoke"));
                            let hint = tr("The program loses its access at once");
                            if revoke.on_hover_text(hint).clicked() {
                                shared.send(ClientMsg::DeleteApiToken(token.id));
                            }
                            ui.end_row();
                        }
                    });
            });
        });
        if !open {
            self.tokens = None;
        }
    }

    fn members_window(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        let Some(members) = &self.members else {
            self.groups_width = 0.0;
            return;
        };
        let groups_width = &mut self.groups_width;
        let mut open = true;
        let mut ban = None;
        // Older servers can only make keys.
        let changes = room.has_member_changes();
        let may_group = changes
            && (room.can("i_group_member_add_power") || room.can("i_group_member_remove_power"));
        let may_ban = changes && room.can("b_client_ban_create");
        let server_groups: Vec<&Group> = groups(room, GroupKind::Server)
            .filter(|g| !g.default)
            .collect();
        let size = Vec2::new(600.0, 460.0);
        crate::window::show(ctx, later("Members"), size, &mut open, |ui| {
            let dim = palette(ui).dim;
            ui.label(tr(
                "Everybody with a group or rights of their own, also while away. Lost \
                     their identity? Their key brings all their groups to a new one.",
            ));
            if ui.button(tr("Refresh")).clicked() {
                shared.send(ClientMsg::GetMembers);
            }
            if members.is_empty() {
                ui.label(tr("Nobody has a group yet."));
                return;
            }
            egui::ScrollArea::both().max_height(360.0).show(ui, |ui| {
                egui::Grid::new("members")
                    .num_columns(6)
                    .striped(true)
                    .show(ui, |ui| {
                        for title in [tr("Name"), tr("Groups"), "", "", "", ""] {
                            ui.label(RichText::new(title).color(dim));
                        }
                        ui.end_row();
                        for member in members {
                            ui.label(&member.nick);
                            let names: Vec<&str> = member
                                .groups
                                .iter()
                                .filter_map(|g| room.group(*g))
                                .map(|g| g.name.as_str())
                                .collect();
                            let shown = ui
                                .horizontal(|ui| {
                                    ui.set_min_width(*groups_width);
                                    ui.label(names.join(", "));
                                })
                                .response;
                            *groups_width = groups_width.max(shown.rect.width());
                            let state = if member.online {
                                tr("connected")
                            } else if member.waiting {
                                tr("waits for their key")
                            } else {
                                ""
                            };
                            ui.label(RichText::new(state).color(dim));
                            let button = Button::new(tr("Key…"));
                            let response = ui
                                .add_enabled(!member.online, button)
                                .on_hover_text(tr(
                                    "A one-time key that gives its user everything this member has",
                                ))
                                .on_disabled_hover_text(tr("Connected: their identity works"));
                            if response.clicked() {
                                shared.send(ClientMsg::CreateMemberKey(member.person));
                            }
                            if may_group {
                                ui.menu_button(tr("Groups"), |ui| {
                                    for group in &server_groups {
                                        let mut is = member.groups.contains(&group.id);
                                        if ui.checkbox(&mut is, &group.name).changed() {
                                            shared.send(ClientMsg::SetMemberGroup {
                                                person: member.person,
                                                group: group.id,
                                                member: is,
                                            });
                                        }
                                    }
                                });
                            } else {
                                ui.label("");
                            }
                            let button = Button::new(tr("Ban…"));
                            let response = ui
                                .add_enabled(may_ban && !member.waiting, button)
                                .on_disabled_hover_text(if member.waiting {
                                    tr("Has no identity yet, so there is nothing to ban")
                                } else {
                                    tr("You may not ban")
                                });
                            if response.clicked() {
                                ban = Some((member.person, member.nick.clone()));
                            }
                            ui.end_row();
                        }
                    });
            });
        });
        if let Some((person, nick)) = ban {
            self.dialog = Some(Dialog::Ban {
                target: BanTarget::Member(person),
                nick,
                seconds: BAN_TIMES[1].0,
                address: false,
                reason: String::new(),
            });
        }
        if !open {
            self.members = None;
        }
    }

    fn rights_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Shared,
        room: &Room,
        badges: &mut Badges,
    ) {
        let Some(window) = &mut self.rights else {
            return;
        };
        let gone = match &window.target {
            RightsOf::Group(id) => room.group(*id).is_none(),
            RightsOf::Channel(id) | RightsOf::PersonInChannel(_, id) => room.channel(*id).is_none(),
            RightsOf::Person(_) => false,
        };
        if gone {
            self.rights = None;
            return;
        }
        let area = Area::of(&window.target, room);
        let mut open = true;
        let size = Vec2::new(820.0, 540.0);
        let mut chosen: Option<(RightsOf, String)> = None;
        let mut new_dialog = None;
        let mut choose_icon = false;
        let ts3_view = &mut self.ts3_view;
        crate::window::show(ctx, later("Permissions"), size, &mut open, |ui| {
            // The five areas of TeamSpeak 3's menu, as tabs.
            ui.horizontal_wrapped(|ui| {
                for other in Area::ALL {
                    let may = room.can(other.may_see());
                    let tab = ui
                        .add_enabled(may, egui::SelectableLabel::new(other == area, other.name()));
                    if tab.on_disabled_hover_text(tr(NO_RIGHT_TO_SEE)).clicked() && other != area {
                        chosen = other.first(room);
                    }
                }
            });
            ui.separator();
            // As big as the user makes the window.
            let size = ui.available_size();
            ui.horizontal_top(|ui| {
                let list = egui::ScrollArea::vertical().id_salt("targets");
                let down = egui::Layout::top_down(egui::Align::Min);
                ui.allocate_ui_with_layout(Vec2::new(170.0, size.y), down, |ui| {
                    list.auto_shrink(false).show(ui, |ui| {
                        if let Some(dialog) = targets(ui, room, area, &window.target, &mut chosen) {
                            new_dialog = Some(dialog);
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    let shown = window.show(ui, shared, room, badges, ts3_view);
                    if let Some(dialog) = shown.dialog {
                        new_dialog = Some(dialog);
                    }
                    choose_icon |= shown.choose_icon;
                });
            });
        });
        if choose_icon {
            let target = window.target.clone();
            window.problem = None;
            self.choose_icon(ctx, target);
        }
        if let Some((target, title)) = chosen {
            self.open_rights(shared, target, title);
        }
        if new_dialog.is_some() {
            self.dialog = new_dialog;
        }
        if !open {
            self.rights = None;
        }
    }
}

/// The left side of the rights window: what the rights of this area can belong to.
fn targets(
    ui: &mut Ui,
    room: &Room,
    area: Area,
    open: &RightsOf,
    chosen: &mut Option<(RightsOf, String)>,
) -> Option<Dialog> {
    let mut item = |ui: &mut Ui, target: RightsOf, text: &str, title: String| {
        let is_open = *open == target;
        if ui.selectable_label(is_open, text).clicked() && !is_open {
            *chosen = Some((target, title));
        }
    };
    let channels = |ui: &mut Ui, item: &mut dyn FnMut(&mut Ui, &Channel)| {
        for channel in room.channels.iter().filter(|c| spacer(c).is_none()) {
            ui.horizontal(|ui| {
                ui.add_space(12.0 * room.depth(channel) as f32);
                item(ui, channel);
            });
        }
    };
    match area {
        Area::ServerGroups | Area::ChannelGroups => {
            let (kind, right) = match area {
                Area::ServerGroups => (GroupKind::Server, "b_virtualserver_servergroup_create"),
                _ => (GroupKind::Channel, "b_virtualserver_channelgroup_create"),
            };
            for group in groups(room, kind) {
                item(ui, RightsOf::Group(group.id), &group.name, String::new());
            }
            if room.can(right) && ui.small_button(tr("New…")).clicked() {
                return Some(Dialog::NewGroup {
                    kind,
                    name: String::new(),
                    like: None,
                });
            }
        }
        Area::ChannelPermissions => channels(ui, &mut |ui, channel| {
            let title = permissions::title_of_channel(&channel.name);
            item(ui, RightsOf::Channel(channel.id), &channel.name, title);
        }),
        Area::ClientPermissions => {
            for user in &room.users {
                let title = permissions::title_of_user(&user.nick);
                item(ui, RightsOf::Person(user.uid.clone()), &user.nick, title);
            }
        }
        Area::ChannelClientPermissions => {
            let RightsOf::PersonInChannel(uid, channel) = open else {
                return None;
            };
            // As in TeamSpeak 3: a user, and the channel for them.
            ui.label(RichText::new(tr("User")).color(palette(ui).dim));
            let nick = |uid: &str| {
                room.users
                    .iter()
                    .find(|u| u.uid == uid)
                    .map(|u| u.nick.as_str())
            };
            egui::ComboBox::from_id_salt("user in channel")
                .width(150.0)
                .selected_text(nick(uid).unwrap_or("?"))
                .show_ui(ui, |ui| {
                    for user in &room.users {
                        let target = RightsOf::PersonInChannel(user.uid.clone(), *channel);
                        let channel_name = room.channel(*channel).map_or("", |c| c.name.as_str());
                        let title = permissions::title_in_channel(&user.nick, channel_name);
                        item(ui, target, &user.nick, title);
                    }
                });
            ui.add_space(6.0);
            ui.label(RichText::new(tr("Channel")).color(palette(ui).dim));
            let nick = nick(uid).unwrap_or("?").to_string();
            channels(ui, &mut |ui, c| {
                let title = permissions::title_in_channel(&nick, &c.name);
                item(
                    ui,
                    RightsOf::PersonInChannel(uid.clone(), c.id),
                    &c.name,
                    title,
                );
            });
        }
    }
    None
}

/// An icon to click, framed when it is the chosen one.
fn icon_button<'a>(
    badges: &'a mut Badges,
    shared: &'a Shared,
    id: u32,
    chosen: bool,
) -> impl egui::Widget + 'a {
    move |ui: &mut Ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
        if chosen || response.hovered() {
            let color = if chosen {
                palette(ui).accent
            } else {
                palette(ui).dim
            };
            ui.painter().rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.5_f32, color),
                egui::StrokeKind::Inside,
            );
        }
        let painter = ui.painter_at(rect);
        badges.paint(ui.ctx(), &painter, shared, rect.shrink(4.0), id);
        response
    }
}

/// What the right side of the rights window asks for.
#[derive(Default)]
struct Shown {
    dialog: Option<Dialog>,
    choose_icon: bool,
}

impl ChannelForm {
    /// Returns whether the user types into the description.
    fn show(&mut self, ui: &mut Ui, room: &Room) -> bool {
        let id = self.id;
        let spec = &mut self.spec;
        heading(
            ui,
            if id.is_some() {
                tr("Edit channel")
            } else {
                tr("New channel")
            },
        );
        ui.label(tr("Name"));
        focus(&line(ui, &mut spec.name, "", MAX_CHANNEL_NAME_CHARS, false));
        ui.label(tr("Topic"));
        line(ui, &mut spec.topic, "", MAX_TOPIC_CHARS, false);
        let hint = "[b] [i] [u] [s] [color=red] [size=14] [center]\n\
            [url]https://…[/url] [url=https://…]…[/url]\n[img]https://…[/img]\n\
            [list][*]…[/list] [hr]";
        ui.label(tr("Description, also with BBCode"))
            .on_hover_text(hint);
        let edit = TextEdit::multiline(&mut spec.description)
            .char_limit(MAX_DESCRIPTION_CHARS)
            .desired_rows(3)
            .desired_width(f32::INFINITY);
        let typing = egui::ScrollArea::vertical()
            .max_height(90.0)
            .show(ui, |ui| ui.add(edit).has_focus())
            .inner;
        ui.horizontal(|ui| {
            let ticked = ui
                .checkbox(&mut self.with_password, tr("Password"))
                .changed();
            let hint = if self.had_password {
                tr("unchanged")
            } else {
                ""
            };
            ui.add_enabled_ui(self.with_password, |ui| {
                let field = line(ui, &mut self.password, hint, 256, true);
                // Or the password would be typed into the name, for all to see.
                if ticked && self.with_password {
                    field.request_focus();
                }
            });
        });
        ui.horizontal(|ui| {
            let mut limited = spec.max_users != 0;
            if ui.checkbox(&mut limited, tr("At most")).changed() {
                spec.max_users = if limited { 5 } else { 0 };
            }
            let range = if limited { 1..=9999 } else { 0..=0 };
            let value = egui::DragValue::new(&mut spec.max_users).range(range);
            ui.add_enabled(limited, value);
            ui.label(tr("users"));
        });

        // A channel cannot be inside itself.
        let inside = |mut at: ChannelId| loop {
            if Some(at) == id {
                return true;
            }
            match room.channel(at) {
                Some(c) => at = c.parent,
                None => return false,
            }
        };
        let name = |id, nothing: &str| match room.channel(id) {
            Some(c) => c.name.clone(),
            None => nothing.to_string(),
        };
        let old_parent = spec.parent;
        ui.label(tr("Inside of"));
        egui::ComboBox::from_id_salt("Inside of")
            .width(360.0)
            .selected_text(name(spec.parent, tr("the server")))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut spec.parent, 0, tr("the server"));
                for channel in room.channels.iter().filter(|c| !inside(c.id)) {
                    let indent = "    ".repeat(room.depth(channel));
                    let text = format!("{indent}{}", channel.name);
                    ui.selectable_value(&mut spec.parent, channel.id, text);
                }
            });
        let siblings = |parent| {
            let all = room.channels.iter();
            all.filter(move |c| c.parent == parent && Some(c.id) != id)
        };
        if spec.parent != old_parent {
            spec.after = siblings(spec.parent).next_back().map_or(0, |c| c.id);
        }
        ui.label(tr("Below"));
        egui::ComboBox::from_id_salt("Below")
            .width(360.0)
            .selected_text(name(spec.after, tr("nothing, it is the first one")))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut spec.after, 0, tr("nothing, it is the first one"));
                for channel in siblings(spec.parent) {
                    ui.selectable_value(&mut spec.after, channel.id, &channel.name);
                }
            });
        ui.checkbox(
            &mut spec.temporary,
            tr("Delete it when the last user leaves"),
        );
        if room.can("b_channel_modify_make_default") {
            ui.checkbox(&mut spec.default, tr("New users start here"));
        }
        ui.collapsing(tr("Advanced"), |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut spec.needed_talk_power).range(0..=i32::MAX));
                ui.label(tr("talk power needed to speak, 0 = everybody may"));
            });
        });
        typing
    }

    fn is_ready(&self) -> bool {
        let password_ok = !self.with_password || self.had_password || !self.password.is_empty();
        !self.spec.name.trim().is_empty() && password_ok
    }

    fn message(&self) -> ClientMsg {
        let password = match (self.with_password, self.password.is_empty()) {
            (true, false) => Some(self.password.clone()),
            (false, _) if self.had_password => Some(String::new()),
            _ => None,
        };
        let spec = ChannelSpec {
            password,
            ..self.spec.clone()
        };
        match self.id {
            Some(id) => ClientMsg::EditChannel(id, spec),
            None => ClientMsg::CreateChannel(spec),
        }
    }
}

impl RightsWindow {
    fn set(&self, shared: &Shared, name: &str, value: Option<Value>) {
        let target = self.target.clone();
        shared.send(ClientMsg::SetRight(target, name.into(), value));
    }

    /// What the server made of it, also if it refused.
    fn refresh(&self, shared: &Shared) {
        shared.send(ClientMsg::GetRights(self.target.clone()));
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        room: &Room,
        badges: &mut Badges,
        ts3_view: &mut bool,
    ) -> Shown {
        let mut shown = Shown::default();
        let group = match self.target {
            RightsOf::Group(id) => room.group(id),
            _ => None,
        };
        ui.horizontal(|ui| {
            let title = group.map_or(self.title.as_str(), |g| g.name.as_str());
            ui.label(RichText::new(title).font(bold(18.0)));
            if let Some(group) = group.filter(|_| room.can("i_group_modify_power")) {
                if ui.small_button(tr("Rename…")).clicked() {
                    shown.dialog = Some(Dialog::RenameGroup(group.id, group.name.clone()));
                }
                if !group.default && ui.small_button(tr("Delete…")).clicked() {
                    shown.dialog = Some(Dialog::DeleteGroup(group.clone()));
                }
            }
            if let Some(group) = group.filter(|g| g.kind == GroupKind::Server && !g.default) {
                if room.can("b_virtualserver_token_add")
                    && ui
                        .small_button(tr("Create a key"))
                        .on_hover_text(tr("Whoever uses it gets into this group"))
                        .clicked()
                {
                    shared.send(ClientMsg::CreateKey(group.id));
                }
            }
        });
        if group.is_some_and(|g| g.default) {
            let text = match group.map(|g| g.kind) {
                Some(GroupKind::Server) => {
                    tr("Everybody without another server group is in this one.")
                }
                _ => tr("Everybody without another channel group is in this one."),
            };
            ui.label(RichText::new(text).color(palette(ui).dim));
        }
        if group.is_some() && room.has_group_looks() {
            shown.choose_icon = self.looks(ui, shared, room, badges);
        }
        if let Some(problem) = &self.problem {
            ui.colored_label(palette(ui).error, problem);
        }
        // Single channels and users mostly have numbers, so only groups have switches.
        let ts3 = group.is_none() || *ts3_view;
        ui.horizontal(|ui| {
            if group.is_some() {
                ui.selectable_value(ts3_view, false, tr("Simple"));
                ui.selectable_value(ts3_view, true, "TeamSpeak 3")
                    .on_hover_text(tr(
                        "Every right with its name, by the categories of TeamSpeak 3",
                    ));
                ui.add_space(8.0);
            }
            if ts3 {
                ui.checkbox(&mut self.only_granted, tr("Granted only"))
                    .on_hover_text(tr("Only the rights set here"));
                let edit = TextEdit::singleline(&mut self.search).hint_text(tr("Search"));
                ui.add(edit.desired_width(180.0));
            }
        });
        ui.separator();
        egui::ScrollArea::both()
            .auto_shrink(false)
            .show(ui, |ui| match ts3 {
                true => self.tree(ui, shared),
                false => self.simple(ui, shared, room),
            });
        shown
    }

    /// Icon, order and name of a group, as TeamSpeak 3 shows them with the group. Returns
    /// whether the user wants to add an icon.
    fn looks(&mut self, ui: &mut Ui, shared: &Shared, room: &Room, badges: &mut Badges) -> bool {
        let may = room.can("i_permission_modify_power");
        let value = |name: &str| self.values.get(name).map_or(0, |v| v.value);
        let mut icon = value("i_icon_id") as u32;
        let mut sort = value("i_group_sort_id");
        let mut show_name = value("i_group_show_name_in_tree").clamp(0, 2);
        let mut add = false;
        let mut new_icon = None;
        ui.add_space(4.0);
        ui.add_enabled_ui(may, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("Icon"));
                badges.show(ui, shared, icon, 18.0);
                ui.menu_button(tr("Choose"), |ui| {
                    if ui.button(tr("None")).clicked() {
                        new_icon = Some(0);
                    }
                    let mut pick = |ui: &mut Ui, badges: &mut Badges, id: u32, hint: &str| {
                        let picked = ui.add(icon_button(badges, shared, id, id == icon));
                        if picked.on_hover_text(hint).clicked() {
                            new_icon = Some(id);
                        }
                    };
                    ui.label(RichText::new(tr("Of the client")).color(palette(ui).dim));
                    ui.horizontal(|ui| {
                        for (id, name) in badges::OWN {
                            pick(ui, badges, id, tr(name));
                        }
                    });
                    ui.label(RichText::new(tr("Of the server")).color(palette(ui).dim));
                    ui.horizontal_wrapped(|ui| {
                        ui.set_max_width(220.0);
                        for id in &room.icons {
                            pick(ui, badges, *id, tr("Added by an admin"));
                        }
                    });
                    if room.can("b_icon_manage") {
                        if ui.button(tr("Add an icon…")).clicked() {
                            add = true;
                            ui.close_menu();
                        }
                        let on_server = room.icons.contains(&icon);
                        let remove = Button::new(tr("Remove this icon from the server"));
                        if ui.add_enabled(on_server, remove).clicked() {
                            shared.send(ClientMsg::DeleteIcon(icon));
                            ui.close_menu();
                        }
                    }
                    if new_icon.is_some() {
                        ui.close_menu();
                    }
                });
                ui.add_space(12.0);
                ui.label(tr("Order"))
                    .on_hover_text(tr("Lower comes first, as i_group_sort_id"));
                if self.number(ui, "i_group_sort_id", &mut sort) {
                    self.set_number(shared, "i_group_sort_id", sort);
                }
                ui.add_space(12.0);
                ui.label(tr("Name in the list"));
                let texts = [
                    tr("not shown"),
                    tr("before the nickname"),
                    tr("after the nickname"),
                ];
                egui::ComboBox::from_id_salt("show name")
                    .selected_text(texts[show_name as usize])
                    .show_ui(ui, |ui| {
                        for (mode, text) in texts.iter().enumerate() {
                            let mode = mode as i32;
                            if ui.selectable_value(&mut show_name, mode, *text).clicked() {
                                self.set_number(shared, "i_group_show_name_in_tree", mode);
                            }
                        }
                    });
            });
        });
        if let Some(id) = new_icon {
            icon = id;
            self.set_number(shared, "i_icon_id", icon as i32);
        }
        ui.add_space(4.0);
        add
    }

    /// Sets a number, or takes it away at 0.
    fn set_number(&self, shared: &Shared, name: &str, number: i32) {
        let value = (number != 0).then_some(Value {
            value: number,
            ..Value::default()
        });
        self.set(shared, name, value);
        self.refresh(shared);
    }

    fn simple(&mut self, ui: &mut Ui, shared: &Shared, room: &Room) {
        let may_change = room.can("i_permission_modify_power");
        for (title, switches) in SWITCHES {
            ui.label(RichText::new(tr(title)).color(palette(ui).dim));
            for switch in *switches {
                let state = state(&self.values, switch.main);
                let mut on = state == Some(true);
                let checkbox =
                    egui::Checkbox::new(&mut on, tr(switch.text)).indeterminate(state.is_none());
                if !ui.add_enabled(may_change, checkbox).changed() {
                    continue;
                }
                if on {
                    for name in switch.also.iter().chain(switch.main) {
                        if self.values.get(*name).is_none_or(|v| v.value == 0) {
                            let value = value_when_on(&self.values, name, room.right(name));
                            let value = Value {
                                value,
                                ..Value::default()
                            };
                            self.set(shared, name, Some(value));
                        }
                    }
                } else {
                    for name in switch.main {
                        self.set(shared, name, None);
                    }
                }
                self.refresh(shared);
            }
            ui.add_space(6.0);
        }
    }

    /// Every right, in the categories of TeamSpeak 3.
    fn tree(&mut self, ui: &mut Ui, shared: &Shared) {
        let dim = palette(ui).dim;
        let mut idle: Vec<&String> = self
            .values
            .keys()
            .filter(|n| !rights::is_grant(n) && !rights::KNOWN.iter().any(|(k, _)| k == n))
            .collect();
        idle.sort();
        let idle = idle
            .into_iter()
            .map(|n| (n.clone(), tr("Stored, but does nothing in VoxDen yet")));
        let known = rights::KNOWN
            .iter()
            .map(|(n, t)| (n.to_string(), lang::right(t)));
        let search = self.search.to_lowercase();
        let granted = |n: &String| self.values.contains_key(n);
        let shown: Vec<(String, &str)> = known
            .chain(idle)
            .filter(|(n, t)| n.contains(&search) || t.to_lowercase().contains(&search))
            .filter(|(n, _)| !self.only_granted || granted(n))
            .collect();
        if shown.is_empty() {
            ui.label(RichText::new(tr("Nothing is set here.")).color(dim));
            return;
        }
        for category in CATEGORIES {
            let rows: Vec<&(String, &str)> = shown
                .iter()
                .filter(|(n, _)| permissions::category(n) == category)
                .collect();
            if rows.is_empty() {
                continue;
            }
            egui::CollapsingHeader::new(RichText::new(tr(category)).strong())
                .id_salt(category)
                .default_open(true)
                .show(ui, |ui| {
                    egui::Grid::new(category)
                        .num_columns(5)
                        .striped(true)
                        .show(ui, |ui| {
                            for (title, hint) in [
                                (tr("Right"), ""),
                                (tr("Value"), tr("Off or empty: not set here")),
                                ("Skip", tr("Channels and channel groups do not change it")),
                                (
                                    "Negate",
                                    tr("Of several server groups the lowest value counts"),
                                ),
                                ("Grant", tr("Power needed to hand this right out")),
                            ] {
                                let label = ui.label(RichText::new(title).color(dim));
                                if !hint.is_empty() {
                                    label.on_hover_text(hint);
                                }
                            }
                            ui.end_row();
                            for (name, text) in rows {
                                self.row(ui, shared, name, text);
                                ui.end_row();
                            }
                        });
                });
        }
    }

    fn row(&mut self, ui: &mut Ui, shared: &Shared, name: &str, text: &str) {
        ui.label(text).on_hover_text(name);
        let mut value = self.values.get(name).copied();
        let mut changed = false;
        ui.horizontal(|ui| {
            let mut is_set = value.is_some();
            if ui.checkbox(&mut is_set, "").changed() {
                value = is_set.then_some(Value {
                    value: 1,
                    ..Value::default()
                });
                changed = true;
            }
            match &mut value {
                Some(v) if rights::is_switch(name) => {
                    let text = if v.value != 0 { tr("yes") } else { tr("no") };
                    if ui
                        .button(text)
                        .on_hover_text(tr("Click to change"))
                        .clicked()
                    {
                        v.value = i32::from(v.value == 0);
                        changed = true;
                    }
                }
                Some(v) => changed |= self.number(ui, name, &mut v.value),
                None => {}
            }
        });
        match &mut value {
            Some(v) => {
                changed |= ui.checkbox(&mut v.skip, "").changed();
                changed |= ui.checkbox(&mut v.negate, "").changed();
            }
            None => {
                ui.label("");
                ui.label("");
            }
        }
        if changed {
            self.set(shared, name, value);
            self.refresh(shared);
        }

        let grant = rights::grant_of(name);
        let mut power = self.values.get(&grant).map_or(0, |v| v.value);
        if self.number(ui, &grant, &mut power) {
            let value = (power != 0).then_some(Value {
                value: power,
                ..Value::default()
            });
            self.set(shared, &grant, value);
            self.refresh(shared);
        }
    }

    /// Returns whether the user has finished changing it.
    fn number(&mut self, ui: &mut Ui, name: &str, number: &mut i32) -> bool {
        let response = ui.add(egui::DragValue::new(number).range(-1..=i32::MAX));
        if response.changed() {
            self.values.entry(name.to_string()).or_default().value = *number;
            self.changing = Some(name.to_string());
        }
        let busy = response.dragged() || response.has_focus();
        let done = !busy && self.changing.as_deref() == Some(name);
        if done {
            self.changing = None;
        }
        done
    }
}

fn groups(room: &Room, kind: GroupKind) -> impl Iterator<Item = &Group> {
    room.groups.iter().filter(move |g| g.kind == kind)
}

/// The channel before it on the same level.
fn until(seconds: u64) -> String {
    if seconds == 0 {
        return tr("for ever").into();
    }
    let time = UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    let time: chrono::DateTime<chrono::Local> = time.into();
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(18.0)));
    ui.add_space(2.0);
}

/// Type into this field right away, unless the user has gone somewhere else.
fn focus(field: &egui::Response) {
    if field.ctx.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
}

fn line(ui: &mut Ui, text: &mut String, hint: &str, max: usize, secret: bool) -> egui::Response {
    let edit = TextEdit::singleline(text)
        .hint_text(hint)
        .char_limit(max)
        .password(secret)
        .desired_width(f32::INFINITY)
        .margin(Vec2::new(6.0, 5.0));
    ui.add(edit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_token() {
        let day = 24 * 3600;
        let now = 1_800_000_000;
        assert_eq!(Valid::NoEnd.end(now, ""), Some(0));
        assert_eq!(Valid::Days(7).end(now, ""), Some(now + 7 * day));
        let date = |days: u64| until(now + days * day)[..10].to_string();
        // Today still counts, until midnight where the user is.
        let today = Valid::Until.end(now, &date(0)).unwrap();
        assert!(today > now && today - now < day + 2 * 3600);
        assert_eq!(until(today), format!("{} 23:59", date(0)));
        assert!(Valid::Until.end(now, &format!(" {} ", date(3))).unwrap() > now + 2 * day);
        for wrong in ["", "31.12.2030", "2030-02-30", "2020-01-01"] {
            assert_eq!(Valid::Until.end(now, wrong), None, "{wrong}");
        }
    }

    #[test]
    fn switches_use_real_rights() {
        for (_, switches) in SWITCHES {
            for switch in *switches {
                assert!(!switch.main.is_empty());
                for name in switch.main.iter().chain(switch.also) {
                    assert!(rights::is_known(name), "{name}");
                }
            }
        }
    }

    #[test]
    fn switches_show_and_set_powers() {
        let mut values = HashMap::new();
        let names = ["b_client_ban_create", "i_client_ban_power"];
        assert_eq!(state(&values, &names), Some(false));
        assert_eq!(value_when_on(&values, names[0], 1), 1);
        assert_eq!(value_when_on(&values, names[1], 0), 50);
        assert_eq!(value_when_on(&values, names[1], 40), 40, "not above mine");
        let mut set = |name: &str, value| {
            let value = Value {
                value,
                ..Value::default()
            };
            values.insert(name.to_string(), value)
        };
        set("i_client_ban_power", 70);
        set("i_needed_modify_power_client_move_power", 90);
        assert_eq!(state(&values, &names), None);
        assert_eq!(value_when_on(&values, "i_client_move_power", 75), 70);
    }

    #[test]
    fn only_a_changed_password_is_sent() {
        let mut form = ChannelForm {
            id: Some(1),
            had_password: true,
            with_password: true,
            password: String::new(),
            spec: ChannelSpec {
                name: "A".into(),
                ..ChannelSpec::default()
            },
        };
        let sent = |form: &ChannelForm| match form.message() {
            ClientMsg::EditChannel(1, spec) => spec.password,
            other => panic!("{other:?}"),
        };
        assert_eq!(sent(&form), None);
        form.with_password = false;
        assert_eq!(sent(&form), Some(String::new()));
        form.had_password = false;
        assert_eq!(sent(&form), None);
        form.with_password = true;
        assert!(!form.is_ready());
        form.password = "x".into();
        assert_eq!(sent(&form), Some("x".into()));
    }
}
