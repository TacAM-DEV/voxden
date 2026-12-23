use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{atomic::Ordering::Relaxed, Arc, Mutex},
    time::Duration,
};

use eframe::egui::{
    self, Align, Align2, FontId, Frame, Layout, Margin, Rect, RichText, Sense, Stroke,
    TextureHandle, Vec2,
};
use voxden_core::{
    identity::ClientIdentity,
    net::ConnectOptions,
    room::{spacer, Room, Spacer},
};
use voxden_proto::{
    Channel, ChannelId, ClientMsg, GroupKind, User, UserId, APP_NAME, MAX_NICK_CHARS,
};
use voxden_remote::Action;

use crate::{
    actions,
    admin::Admin,
    audio::{self, Direction},
    badges::Badges,
    banner::{self, Banner},
    chat::{LogKind, MuteState, OLD_CLIENT, TOO_OLD},
    controller::{because, Controller, Phase, Shared},
    description::Description,
    drag::{self, Dragged, Drop, Place},
    hotkey::{self, Recorded, Recorder},
    icons::{self, Icon},
    identity::{identity_file, read_small, IdentityUi},
    keys::Keyboard,
    lang::{self, later, tf, tr, Language},
    link::{self, Link, Step, Target},
    profile::{self, Profiles},
    remote, scheme,
    settings::{server_key, Appearance, Bookmark, Settings, TalkMode},
    soundpack::{self, Loaded},
    sounds::Sound,
    theme::{self, bold, palette},
    tray::Tray,
    ts3,
    update::{self, State, Updater},
};

/// What the right side of the window describes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Selection {
    Server,
    Channel(ChannelId),
    User(UserId),
}

/// Double clicks in the server tree, counted here instead of by egui: egui takes a click
/// within twice the double-click time of the click before last as a triple click, so a
/// double click on the next channel right after one on this channel did nothing.
#[derive(Default)]
struct Clicks {
    /// The entry clicked last, and when, unless that click ended a double click.
    last: Option<(Selection, f64)>,
}

impl Clicks {
    /// A click on `what` at `now` (seconds). Returns whether it is the second of a double click:
    /// on the same entry within `delay`.
    fn click(&mut self, what: Selection, now: f64, delay: f64) -> bool {
        let double = matches!(self.last, Some((last, at)) if last == what && now - at <= delay);
        self.last = if double { None } else { Some((what, now)) };
        double
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Sounds,
    Voice,
    Hotkeys,
    Identity,
}

/// A clicked link that waits for the user.
enum LinkQuestion {
    /// Connect to a new server, or leave another one for it?
    Go {
        link: Link,
        nick: String,
        new: bool,
        leaves: bool,
    },
    /// It cannot be read, and why.
    Bad(&'static str),
}

pub struct App {
    controller: Controller,
    shared: Arc<Shared>,
    settings: Settings,
    saved: Settings,
    save_error: Option<String>,
    password: String,
    /// The error says why there is none; without one there is no connection.
    identity: Result<Arc<ClientIdentity>, String>,
    identity_ui: IdentityUi,
    tray: Tray,
    /// The window was hidden in the tray when it was minimized; again only after a restore.
    hidden_minimized: bool,
    admin: Admin,
    profiles: Profiles,
    banner: Banner,
    description: Description,
    badges: Badges,
    updater: Updater,
    logo: TextureHandle,
    selection: Selection,
    clicks: Clicks,
    /// Users picked with Ctrl or Shift, to drag them together.
    picked: BTreeSet<UserId>,
    /// The user clicked last without Shift: where Shift starts.
    anchor: Option<UserId>,
    /// The users in the order of the tree, from the frame before.
    order: Vec<UserId>,
    dragging: Option<Dragged>,
    show_connect: bool,
    link_question: Option<LinkQuestion>,
    /// Connect to this one, with this nickname, as soon as the old connection has ended.
    link_next: Option<(Link, String)>,
    /// The channel of a link, to join once connected to the server with this address.
    link_channel: Option<(String, Target)>,
    /// Whether the system opens links with this program, for the settings.
    link_opens: scheme::Opens,
    link_error: Option<String>,
    show_settings: bool,
    settings_tab: SettingsTab,
    /// The hotkey that is being chosen right now.
    recording: Option<(Action, Recorder)>,
    /// `None` if the system does not tell which keys are down.
    keyboard: Option<Keyboard>,
    show_about: bool,
    licenses: crate::licenses::Licenses,
    inputs: Vec<String>,
    outputs: Vec<String>,
    /// The sound packs on this PC, read when the settings open.
    sound_packs: Vec<soundpack::Info>,
    /// The folder the user is choosing in a dialog of the system.
    sound_folder: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    sound_error: Option<String>,
    /// The pack to delete, while VoxDen asks.
    delete_pack: Option<soundpack::Info>,
    /// Whether there is a TeamSpeak on this PC, read when the settings open.
    teamspeak: bool,
    /// What to take over from it, while the user chooses.
    take_over: Option<Result<ts3::Offer, String>>,
    taken_over: bool,
}

/// Where the source code, the documentation and the issues are.
const GITHUB: &str = env!("CARGO_PKG_REPOSITORY");

/// The logo as window icon.
pub fn logo() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/logo.png"))
        .expect("the built-in logo is a valid PNG")
}

/// How long the second click of a double click may take, as the system says. egui's own 0.3 s
/// is shorter than the 0.5 s of Windows: a calm double click on a channel then did nothing.
fn double_click_seconds() -> f64 {
    #[cfg(windows)]
    {
        // SAFETY: no arguments, it only reads a setting.
        let ms = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
        if (100..=5000).contains(&ms) {
            return f64::from(ms) / 1000.0;
        }
    }
    0.5
}

impl App {
    /// `link` is the one VoxDen was started with.
    pub fn new(ctx: &egui::Context, link: Option<String>) -> anyhow::Result<Self> {
        let mut settings = Settings::load();
        lang::set(settings.language);
        theme::install(ctx);
        theme::set_appearance(ctx, settings.appearance);
        theme::ask_desktop(ctx);
        ctx.options_mut(|o| o.input_options.max_double_click_delay = double_click_seconds());
        let logo = logo();
        let size = [logo.width as usize, logo.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &logo.rgba);
        let options =
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        let saved = settings.clone();
        if !settings.links_decided {
            settings.links_decided = scheme::set_up_if_installed();
        }
        settings.decide_sound_pack(ts3::take_sound_packs);
        let shared = Shared::new(settings.clone());
        *shared.link.lock().unwrap() = link;
        shared.use_sound_pack(settings.sound_pack.clone(), ctx);
        audio::spawn(shared.clone())?;
        hotkey::spawn(shared.clone(), ctx.clone())?;
        if let Err(e) = remote::spawn(shared.clone(), ctx.clone()) {
            shared.log(
                LogKind::Error,
                tf("Stream Deck plugin will not work: {e}", &[&e]),
            );
        }
        let identity = ClientIdentity::load_or_create(&identity_file()).map_err(|e| {
            let text = tf("No identity: {e:#}", &[&format!("{:#}", e)]);
            shared.log(LogKind::Error, text.as_str());
            text
        });
        let tray = Tray::spawn(shared.clone(), ctx.clone());
        let updater = Updater::new(ctx.clone());
        if settings.check_updates {
            updater.check(true);
        }
        Ok(Self {
            controller: Controller::new(shared.clone(), ctx.clone())?,
            shared,
            saved,
            settings,
            save_error: None,
            password: String::new(),
            identity,
            identity_ui: IdentityUi::default(),
            tray,
            hidden_minimized: false,
            admin: Admin::default(),
            profiles: Profiles::default(),
            banner: Banner::default(),
            description: Description::default(),
            badges: Badges::default(),
            updater,
            logo: ctx.load_texture("logo", image, options),
            selection: Selection::Server,
            clicks: Clicks::default(),
            picked: BTreeSet::new(),
            anchor: None,
            order: Vec::new(),
            dragging: None,
            show_connect: true,
            link_question: None,
            link_next: None,
            link_channel: None,
            link_opens: scheme::Opens::No,
            link_error: None,
            show_settings: false,
            settings_tab: SettingsTab::Voice,
            recording: None,
            keyboard: Keyboard::open(),
            show_about: false,
            licenses: Default::default(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            sound_packs: Vec::new(),
            sound_folder: Arc::default(),
            sound_error: None,
            delete_pack: None,
            teamspeak: false,
            take_over: None,
            taken_over: false,
        })
    }

    /// Hands changed settings to the audio threads and saves them.
    fn apply_settings(&mut self, ctx: &egui::Context) {
        if self.settings == self.saved {
            return;
        }
        *self.shared.settings.lock().unwrap() = self.settings.clone();
        // Not on every step of a slider that is being dragged or every typed letter.
        if ctx.input(|i| i.pointer.any_down()) || ctx.wants_keyboard_input() {
            return;
        }
        self.save();
    }

    fn save(&mut self) {
        self.save_error = self
            .settings
            .save()
            .err()
            .map(|e| tf("settings not saved: {e}", &[&e]));
        self.saved = self.settings.clone();
    }

    fn logo(&self, ui: &mut egui::Ui, size: f32) {
        ui.image((self.logo.id(), Vec2::splat(size)));
    }

    fn open_settings(&mut self) {
        self.show_settings = true;
        self.inputs = audio::device_names(Direction::Input);
        self.outputs = audio::device_names(Direction::Output);
        self.link_opens = scheme::opens();
        self.link_error = None;
        self.sound_packs = soundpack::find(&self.settings.deleted_packs);
        self.sound_error = None;
        self.delete_pack = None;
        self.teamspeak = ts3::source().is_some();
        self.take_over = None;
        self.taken_over = false;
    }

    fn join(&self, channel: ChannelId) {
        self.shared.join(channel, None);
    }

    fn is_speaking(&self, room: &Room, user: UserId) -> bool {
        if user == room.my_id {
            self.shared.sending.load(Relaxed)
        } else {
            self.shared.mixer.lock().unwrap().is_speaking(user)
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui, idle: bool, online: bool, room: &Room) {
        let (muted, deafened) = (
            self.shared.muted.load(Relaxed),
            self.shared.deafened.load(Relaxed),
        );
        egui::menu::bar(ui, |ui| {
            ui.menu_button(tr("Connection"), |ui| {
                if ui
                    .add_enabled(idle, egui::Button::new(tr("Connect…")))
                    .clicked()
                {
                    self.show_connect = true;
                    ui.close_menu();
                }
                ui.menu_button(tr("Bookmarks"), |ui| {
                    if let Some(bookmark) = self.bookmark_menu(ui, idle, online, room) {
                        self.connect_to(&bookmark);
                        ui.close_menu();
                    }
                });
                let button = egui::Button::new(tr("Disconnect"));
                if ui.add_enabled(!idle, button).clicked() {
                    self.controller.disconnect();
                    ui.close_menu();
                }
                let button = egui::Button::new(tr("Use a key…"));
                if ui.add_enabled(online, button).clicked() {
                    self.admin.use_key();
                    ui.close_menu();
                }
                ui.separator();
                if ui.button(tr("Quit")).clicked() {
                    self.tray.quit(ui.ctx());
                }
            });
            bar_menu(ui, online, tr("Server"), |ui| {
                self.admin.server_menu(ui, &self.shared, room);
                let button = egui::Button::new(tr("Server picture…"));
                if ui.add_enabled(banner::may_change(room), button).clicked() {
                    self.banner.open(room);
                    ui.close_menu();
                }
                ui.separator();
                self.copy_link(ui, None);
            });
            bar_menu(ui, online, tr("Permissions"), |ui| {
                self.admin.permissions_menu(ui, &self.shared, room)
            });
            ui.menu_button(tr("Self"), |ui| {
                let silenced = silenced(room).filter(|_| online);
                let label =
                    egui::SelectableLabel::new(muted || silenced.is_some(), tr("Mute microphone"));
                let button = ui.add_enabled(silenced.is_none(), label);
                let button = button.on_disabled_hover_text(silenced.unwrap_or_default());
                if button.clicked() {
                    actions::perform(&Action::ToggleMicrophone, &self.shared);
                    ui.close_menu();
                }
                if ui.selectable_label(deafened, tr("Mute speakers")).clicked() {
                    actions::perform(&Action::ToggleSpeakers, &self.shared);
                    ui.close_menu();
                }
                ui.separator();
                let away = self.shared.away.lock().unwrap().is_some();
                let hint = if online {
                    tr(TOO_OLD)
                } else {
                    tr("Not connected")
                };
                let text = if away {
                    tr("Back again")
                } else {
                    tr("Away…")
                };
                let button = ui.add_enabled(online && room.has_chat(), egui::Button::new(text));
                if button.on_disabled_hover_text(hint).clicked() {
                    if away {
                        self.shared.set_away(None);
                    } else {
                        self.admin.away();
                    }
                    ui.close_menu();
                }
                let button = egui::Button::new(tr("Profile picture…"));
                let button = ui.add_enabled(online && room.has_profiles(), button);
                if button.on_disabled_hover_text(hint).clicked() {
                    self.profiles.open_mine();
                    ui.close_menu();
                }
            });
            ui.menu_button(tr("View"), |ui| {
                if self.appearance_choice(ui) {
                    ui.close_menu();
                }
            });
            ui.menu_button(tr("Tools"), |ui| {
                if ui.button(tr("Settings…")).clicked() {
                    self.open_settings();
                    ui.close_menu();
                }
            });
            ui.menu_button(tr("Help"), |ui| {
                if ui.button(tr("Look for a new version")).clicked() {
                    self.updater.check(false);
                    ui.close_menu();
                }
                let github = ui.button(tf("{APP_NAME} on GitHub", &[&APP_NAME]));
                if github.on_hover_text(GITHUB).clicked() {
                    crate::chat::open_link(GITHUB);
                    ui.close_menu();
                }
                if ui.button(tr("Licenses")).clicked() {
                    self.licenses.open = true;
                    ui.close_menu();
                }
                if ui.button(tf("About {APP_NAME}", &[&APP_NAME])).clicked() {
                    self.show_about = true;
                    ui.close_menu();
                }
            });
        });
    }

    /// Returns whether the user changed it.
    fn appearance_choice(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        for (appearance, text) in [
            (Appearance::System, tr("Like the system")),
            (Appearance::Light, tr("Light")),
            (Appearance::Dark, tr("Dark")),
        ] {
            let choice = &mut self.settings.appearance;
            changed |= ui.radio_value(choice, appearance, text).changed();
        }
        if changed {
            theme::set_appearance(ui.ctx(), self.settings.appearance);
        }
        changed
    }

    /// The names of the languages are never translated, so that everybody finds theirs.
    fn language_choice(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        for (language, text) in [
            (Language::System, tr("Like the system")),
            (Language::English, "English"),
            (Language::German, "Deutsch"),
        ] {
            let choice = &mut self.settings.language;
            changed |= ui.radio_value(choice, language, text).changed();
        }
        if changed {
            lang::set(self.settings.language);
        }
    }

    /// Hides the window in the tray instead of closing or minimizing it, if the user wants so.
    fn hide_in_tray(&mut self, ctx: &egui::Context) {
        if !self.tray.shown() {
            return;
        }
        let (close, minimized) =
            ctx.input(|i| (i.viewport().close_requested(), i.viewport().minimized));
        if close && self.settings.close_to_tray && !self.tray.quitting() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_windows(ctx);
        }
        match minimized {
            Some(true) if self.settings.minimize_to_tray && !self.hidden_minimized => {
                self.hidden_minimized = true;
                self.hide_windows(ctx);
            }
            Some(false) => self.hidden_minimized = false,
            _ => {}
        }
    }

    /// Into the tray, together with the windows of their own: a hidden main window draws no
    /// more, and they would stop with it.
    fn hide_windows(&mut self, ctx: &egui::Context) {
        self.show_settings = false;
        self.admin.close_windows();
        self.profiles.close_details();
        self.tray.hide_window(ctx);
    }

    fn poll_updates(&mut self, ctx: &egui::Context) {
        if self.shared.other_version.swap(false, Relaxed) {
            self.updater.check(false);
        }
        if self.updater.state() == State::Done {
            self.tray.quit(ctx);
        }
    }

    /// What there is to say about updates and what the user can do.
    fn update_line(&mut self, ui: &mut egui::Ui, idle: bool) {
        let mut close = false;
        ui.horizontal_wrapped(|ui| match self.updater.state() {
            State::Idle | State::Done => {}
            State::Checking => {
                ui.label(tr("Looking for a new version…"));
            }
            State::Current => {
                let version = update::VERSION;
                ui.label(tf(
                    "{APP_NAME} {version} is the newest version.",
                    &[&APP_NAME, &version],
                ));
                close = ui.button(tr("OK")).clicked();
            }
            State::Available(offer) => {
                ui.label(tf(
                    "{APP_NAME} {} is available.",
                    &[&APP_NAME, &offer.version],
                ));
                // Never in the middle of a conversation.
                let button = egui::Button::new(tr("Update and restart"));
                let response = ui.add_enabled(idle, button);
                if response
                    .on_disabled_hover_text(tr("Disconnect first"))
                    .clicked()
                {
                    self.save();
                    self.close_connect();
                    self.updater.install(offer);
                }
                close = ui.button(tr("Later")).clicked();
            }
            State::Loading(part) => {
                ui.label(tr("Loading the new version…"));
                ui.add(egui::ProgressBar::new(part).desired_width(200.0));
            }
            State::Starting => {
                ui.label(tr("Starting the new version…"));
            }
            State::Failed(error) => {
                ui.label(error);
                close = ui.button(tr("OK")).clicked();
            }
        });
        if close {
            self.updater.forget();
        }
    }

    fn tool_bar(&mut self, ui: &mut egui::Ui, idle: bool, online: bool, room: &Room) {
        let (muted, deafened) = (
            self.shared.muted.load(Relaxed),
            self.shared.deafened.load(Relaxed),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if tool(ui, Icon::Connect, idle, false, tr("Connect")).clicked() {
                self.show_connect = true;
            }
            if tool(ui, Icon::Disconnect, !idle, false, tr("Disconnect")).clicked() {
                self.controller.disconnect();
            }
            ui.separator();
            let text = if muted {
                tr("Unmute microphone")
            } else {
                tr("Mute microphone")
            };
            // Grey and crossed out while the server lets nobody hear us.
            let silenced = silenced(room).filter(|_| online);
            let (enabled, off) = (silenced.is_none(), muted || silenced.is_some());
            let text = silenced.as_deref().unwrap_or(text);
            if tool(ui, Icon::Microphone, enabled, off, text).clicked() {
                actions::perform(&Action::ToggleMicrophone, &self.shared);
            }
            let text = if deafened {
                tr("Unmute speakers")
            } else {
                tr("Mute speakers (also stops your microphone)")
            };
            if tool(ui, Icon::Speaker, true, deafened, text).clicked() {
                actions::perform(&Action::ToggleSpeakers, &self.shared);
            }
            let away = self.shared.away.lock().unwrap().is_some();
            let text = match (online, room.has_chat(), away) {
                (false, ..) => tr("Away"),
                (_, false, _) => tr(TOO_OLD),
                (_, _, true) => tr("You are away. Click when you are back"),
                _ => tr("Away. For a reason see the menu Self"),
            };
            let enabled = online && room.has_chat();
            if tool(ui, Icon::Away, enabled, away && online, text).clicked() {
                self.shared.set_away((!away).then(String::new));
            }
            ui.separator();
            if tool(ui, Icon::Settings, true, false, tr("Settings")).clicked() {
                self.open_settings();
            }
        });
    }

    fn tree(&mut self, ui: &mut egui::Ui, room: &Room) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let colors = palette(ui);
        let row = Row {
            indent: 0.0,
            text: &room.server_name,
            bold: true,
            selected: self.selection == Selection::Server,
            marks: &[],
            note: "",
            right: 0.0,
        };
        let paint = |p: &egui::Painter, r| icons::paint(p, r, Icon::Server, colors.icon, None);
        let response = tree_row(ui, row, paint);
        if response.clicked() || response.secondary_clicked() {
            self.selection = Selection::Server;
            self.picked.clear();
        }
        response.context_menu(|ui| self.copy_link(ui, None));
        self.picked.retain(|id| room.user(*id).is_some());
        let mine = room.me().map(|u| u.channel);
        let mut rows = Vec::new();
        let mut order = Vec::new();
        for channel in &room.channels {
            let indent = 18.0 * (room.depth(channel) + 1) as f32;
            let rect = self.channel_row(ui, room, channel, mine == Some(channel.id), indent);
            rows.push((rect, Hit::Channel(channel.id)));
            for user in room.users_in(channel.id) {
                let rect = self.user_row(ui, room, user, indent + 22.0);
                rows.push((rect, Hit::User(channel.id)));
                order.push(user.id);
            }
        }
        self.order = order;
        self.drag_and_drop(ui, room, &rows);
    }

    /// While something is dragged: shows where it would land, and moves it when dropped.
    fn drag_and_drop(&mut self, ui: &mut egui::Ui, room: &Room, rows: &[(Rect, Hit)]) {
        let Some(dragged) = self.dragging.clone() else {
            return;
        };
        let (escape, released, down, pointer) = ui.input(|i| {
            let p = &i.pointer;
            let escape = i.key_pressed(egui::Key::Escape);
            (
                escape,
                p.primary_released(),
                p.primary_down(),
                p.latest_pos(),
            )
        });
        if escape {
            self.dragging = None;
            return;
        }
        let colors = palette(ui);
        let hit = pointer.and_then(|p| rows.iter().position(|(r, _)| r.contains(p)));
        let row_of = |channel| rows.iter().find(|(_, h)| *h == Hit::Channel(channel));
        let mut target = None;
        if let (Some(i), Some(pointer)) = (hit, pointer) {
            let (rect, hit) = rows[i];
            match (&dragged, hit) {
                (Dragged::Users(users), Hit::Channel(channel) | Hit::User(channel)) => {
                    let found = drag::users_into(room, users, channel);
                    if let (Some((drop, allowed)), Some((rect, _))) = (found, row_of(channel)) {
                        target = Some((drop, allowed, Mark::Frame(*rect)));
                    }
                }
                (Dragged::Channel(id), Hit::Channel(channel)) => {
                    let place = Place::at((pointer.y - rect.top()) / rect.height());
                    if let Some((drop, allowed)) = drag::channel_to(room, *id, channel, place) {
                        let mark = match place {
                            Place::Above => Mark::Line(rect.top()),
                            Place::Inside => Mark::Frame(rect),
                            Place::Below => Mark::Line(below_all_of(room, rows, i)),
                        };
                        target = Some((drop, allowed, mark));
                    }
                }
                _ => {}
            }
        }
        let tree = ui.min_rect();
        let painter = ui.painter();
        let cursor = match &target {
            Some((_, allowed, mark)) => {
                let color = if *allowed { colors.good } else { colors.error };
                let stroke = Stroke::new(2.0_f32, color);
                match mark {
                    Mark::Frame(rect) => {
                        let kind = egui::StrokeKind::Inside;
                        painter.rect_stroke(*rect, 4.0, stroke, kind);
                    }
                    Mark::Line(y) => {
                        painter.hline(tree.x_range(), *y, stroke);
                    }
                }
                if *allowed {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::NoDrop
                }
            }
            None => egui::CursorIcon::Grabbing,
        };
        ui.ctx().set_cursor_icon(cursor);
        if let Some(pointer) = pointer {
            let text = match &dragged {
                Dragged::Users(users) if users.len() == 1 => room
                    .user(users[0])
                    .map_or(String::new(), |u| u.nick.clone()),
                Dragged::Users(users) => tf("{} users", &[&users.len()]),
                Dragged::Channel(id) => room.channel(*id).map_or(String::new(), |c| c.name.clone()),
            };
            dragged_label(ui.ctx(), pointer, &text);
        }
        if released || !down {
            if let Some((drop, true, _)) = target {
                self.drop(room, drop);
            }
            self.dragging = None;
        }
    }

    fn drop(&mut self, room: &Room, drop: Drop) {
        match drop {
            Drop::Users { users, channel } => {
                for user in users.iter().filter(|u| **u != room.my_id) {
                    self.shared.send(ClientMsg::Move {
                        user: *user,
                        channel,
                    });
                }
                // Myself as with a double click, which asks for a password.
                if users.contains(&room.my_id) {
                    self.join(channel);
                }
            }
            Drop::Channel(id, spec) => self.shared.send(ClientMsg::EditChannel(id, spec)),
        }
    }

    /// A click on a user: alone, with Ctrl one more or less, with Shift all from the one before.
    fn pick(&mut self, ui: &egui::Ui, id: UserId) {
        let modifiers = ui.input(click_modifiers);
        if modifiers.shift {
            let range = drag::range(&self.order, self.anchor, id);
            if !modifiers.command {
                self.picked.clear();
            }
            self.picked.extend(range);
        } else if modifiers.command {
            if !self.picked.remove(&id) {
                self.picked.insert(id);
            }
            self.anchor = Some(id);
        } else {
            self.picked = BTreeSet::from([id]);
            self.anchor = Some(id);
        }
        self.selection = Selection::User(id);
    }

    fn channel_row(
        &mut self,
        ui: &mut egui::Ui,
        room: &Room,
        channel: &Channel,
        mine: bool,
        indent: f32,
    ) -> Rect {
        let color = palette(ui).channel;
        let mut text = channel.name.clone();
        if channel.max_users != 0 {
            let users = room.users_in(channel.id).count();
            text += &format!("  ({users}/{})", channel.max_users);
        }
        let spacer = spacer(channel);
        let row = Row {
            indent,
            text: if spacer.is_some() { "" } else { &text },
            bold: false,
            selected: self.selection == Selection::Channel(channel.id),
            marks: if channel.has_password {
                &[Icon::Lock]
            } else {
                &[]
            },
            note: "",
            right: 0.0,
        };
        let response = tree_row(ui, row, |p, r| {
            if spacer.is_none() {
                icons::paint(p, r, Icon::Channel, color, None);
            }
        });
        if let Some(spacer) = spacer {
            paint_spacer(ui, response.rect, spacer);
        }
        if response.clicked() || response.secondary_clicked() {
            self.selection = Selection::Channel(channel.id);
            self.picked.clear();
        }
        if response.drag_started() {
            self.dragging = Some(Dragged::Channel(channel.id));
        }
        if self.double_click(ui, &response, Selection::Channel(channel.id)) && !mine {
            self.join(channel.id);
        }
        response.context_menu(|ui| {
            let button = egui::Button::new(tr("Switch to channel"));
            if ui.add_enabled(!mine, button).clicked() {
                self.join(channel.id);
                ui.close_menu();
            }
            if spacer.is_none() {
                self.copy_link(ui, Some(channel));
            }
            self.admin.channel_menu(ui, &self.shared, room, channel);
        });
        response.rect
    }

    fn user_row(&mut self, ui: &mut egui::Ui, room: &Room, user: &User, indent: f32) -> Rect {
        let colors = palette(ui);
        let speaking = self.is_speaking(room, user.id);
        let mut marks = Vec::new();
        if user.muted || !user.can_talk {
            marks.push(Icon::Microphone);
        }
        if user.deafened {
            marks.push(Icon::Speaker);
        }
        if room.server_locks.contains_key(&user.id) {
            marks.push(Icon::Lock);
        }
        let away = room.away.get(&user.id);
        if away.is_some() {
            marks.push(Icon::Away);
        }
        let blocked = self.settings.is_blocked(&user.uid);
        let nick = room.shown_nick(user);
        // They leave at least half of the row to the name: the first groups count most.
        let mut looks = room.shown_groups(user);
        looks.retain(|(_, look)| look.icon != 0);
        looks.truncate(((ui.available_width() - indent) / 2.0 / BADGE).max(1.0) as usize);
        let row = Row {
            indent,
            text: &nick,
            bold: user.id == room.my_id,
            selected: self.selection == Selection::User(user.id) || self.picked.contains(&user.id),
            marks: &marks,
            note: if blocked {
                tr("blocked")
            } else {
                away.map_or("", String::as_str)
            },
            right: looks.len() as f32 * BADGE,
        };
        let response = tree_row(ui, row, |p, rect| {
            let r = rect.width() / 2.0;
            if speaking {
                let glow = colors.talking.gamma_multiply(0.35);
                p.circle_filled(rect.center(), r + 1.0, glow);
                p.circle_filled(rect.center(), r * 0.72, colors.talking);
            } else {
                p.circle_filled(rect.center(), r * 0.72, colors.idle);
            }
        });
        // As in TeamSpeak 3: the icons of the groups at the right end of the row.
        let painter = ui.painter_at(response.rect);
        let mut right = response.rect.right() - 6.0;
        for (_, look) in looks.iter().rev() {
            let square = Rect::from_min_size(
                egui::pos2(right - 16.0, response.rect.center().y - 8.0),
                Vec2::splat(16.0),
            );
            if self
                .badges
                .paint(ui.ctx(), &painter, &self.shared, square, look.icon)
            {
                right -= BADGE;
            }
        }
        if response.clicked() {
            self.pick(ui, user.id);
        }
        if response.secondary_clicked() {
            if !self.picked.contains(&user.id) {
                self.picked = BTreeSet::from([user.id]);
            }
            self.selection = Selection::User(user.id);
        }
        if response.drag_started() {
            // Several picked ones go together, otherwise only this one.
            if !self.picked.contains(&user.id) {
                self.picked = BTreeSet::from([user.id]);
                self.selection = Selection::User(user.id);
            }
            let users = self.order.iter().filter(|u| self.picked.contains(u));
            let mut users: Vec<UserId> = users.copied().collect();
            if users.is_empty() {
                users.push(user.id);
            }
            self.dragging = Some(Dragged::Users(users));
        }
        if self.double_click(ui, &response, Selection::User(user.id)) && user.id != room.my_id {
            let mut chats = self.shared.chats.lock().unwrap();
            chats.open_person(&user.uid, &user.nick);
        }
        // The middle button opens the details, without the menu.
        if response.clicked_by(egui::PointerButton::Middle) {
            self.selection = Selection::User(user.id);
            if profile::may_see(room, user.id) {
                self.profiles.open_details(user.id);
            }
        }
        let me = user.id == room.my_id;
        response.context_menu(|ui| {
            if !me {
                self.admin.contact_menu(ui, &self.shared, room, user);
            }
            let button = egui::Button::new(tr("Connection details…"));
            let button = ui.add_enabled(profile::may_see(room, user.id), button);
            let hint = profile::hint(room);
            if button.on_disabled_hover_text(hint).clicked() {
                self.profiles.open_details(user.id);
                ui.close_menu();
            }
            if !me {
                ui.separator();
                ui.label(tr("Volume"));
                self.user_volume(ui, user);
                ui.separator();
                if self.block_button(ui, user) {
                    ui.close_menu();
                }
            }
            self.admin.user_menu(ui, &self.shared, room, user);
        });
        response.rect
    }

    /// Whether this click on a row of the tree is the second of a double click, see [`Clicks`].
    fn double_click(&mut self, ui: &egui::Ui, response: &egui::Response, what: Selection) -> bool {
        if !response.clicked() {
            return false;
        }
        let now = ui.input(|i| i.time);
        let delay = ui.ctx().options(|o| o.input_options.max_double_click_delay);
        self.clicks.click(what, now, delay)
    }

    /// How loud this user is for us; nobody else notices.
    fn user_volume(&mut self, ui: &mut egui::Ui, user: &User) {
        let mut volume = self.settings.user_volume(user);
        ui.horizontal(|ui| {
            // Narrow, so that Reset still fits into the smallest window.
            let width = ui.available_width() - 120.0;
            ui.spacing_mut().slider_width = width.clamp(60.0, 100.0);
            let mut changed = volume_slider(ui, &mut volume).changed();
            if ui
                .add_enabled(volume != 1.0, egui::Button::new(tr("Reset")))
                .clicked()
            {
                volume = 1.0;
                changed = true;
            }
            if changed {
                self.settings.set_user_volume(user, volume);
            }
        });
    }

    /// Blocks or unblocks `user` only for us. Returns whether it was clicked.
    fn block_button(&mut self, ui: &mut egui::Ui, user: &User) -> bool {
        let blocked = self.settings.is_blocked(&user.uid);
        let text = if blocked { tr("Unblock") } else { tr("Block") };
        let hint = tr(
            "Only for you: you no longer hear them or see their messages and pokes. \
            Nobody is told, not even the server.",
        );
        let clicked = ui.button(text).on_hover_text(hint).clicked();
        if clicked {
            self.settings.set_blocked(user, !blocked);
            // Stop what is already playing, not only what comes next.
            self.shared.mixer.lock().unwrap().remove(user.id);
        }
        clicked
    }

    fn info(&mut self, ui: &mut egui::Ui, room: &Room) {
        let channel_name = |id| {
            let found = room.channels.iter().find(|c| c.id == id);
            found.map_or("", |c| c.name.as_str())
        };
        match self.selection {
            Selection::Channel(id) => {
                let Some(channel) = room.channels.iter().find(|c| c.id == id) else {
                    self.selection = Selection::Server;
                    return;
                };
                title(ui, &channel.name, tr("Channel"));
                if !channel.topic.is_empty() {
                    ui.label(&channel.topic);
                    ui.add_space(4.0);
                }
                let mut users = room.users_in(id).count().to_string();
                if channel.max_users != 0 {
                    users += &tf(" of {} at most", &[&channel.max_users]);
                }
                let mut list = vec![(tr("Users"), users)];
                if channel.has_password {
                    list.push((tr("Password"), tr("needed").into()));
                }
                if channel.needed_talk_power > 0 {
                    list.push((tr("Talk power"), channel.needed_talk_power.to_string()));
                }
                if channel.temporary {
                    list.push((tr("Temporary"), tr("gone when empty").into()));
                }
                facts(ui, &list);
                if !channel.description.is_empty() {
                    ui.add_space(4.0);
                    let text = &channel.description;
                    self.description
                        .show(ui, &self.shared, &mut self.settings, text);
                }
                if channel.echo {
                    ui.label(tr(
                        "The server sends your voice back to you here, to test your sound.",
                    ));
                }
                ui.add_space(4.0);
                if room.me().is_some_and(|me| me.channel == id) {
                    ui.colored_label(palette(ui).good, tr("You are in this channel."));
                } else if ui.button(tr("Switch to channel")).clicked() {
                    self.join(id);
                }
            }
            Selection::User(id) => {
                let Some(user) = room.users.iter().find(|u| u.id == id) else {
                    self.selection = Selection::Server;
                    return;
                };
                let me = id == room.my_id;
                let kind = if me { tr("You") } else { tr("User") };
                let picture = self.profiles.picture(ui.ctx(), &self.shared, room, id);
                title(ui, &room.shown_nick(user), kind);
                self.group_badges(ui, room, user);
                let on_off = |muted| if muted { tr("muted") } else { tr("on") }.to_string();
                let names = |kind, ids: &[_]| {
                    let all = room.groups.iter().filter(|g| g.kind == kind);
                    let names =
                        all.filter(|g| ids.contains(&g.id) || (ids.is_empty() && g.default));
                    let names: Vec<&str> = names.map(|g| g.name.as_str()).collect();
                    names.join(", ")
                };
                let microphone = if let Some(by) = room.server_mutes.get(&id) {
                    let now = match user.can_talk {
                        true => tr(", may talk for now"),
                        false => "",
                    };
                    let why = match id == room.my_id {
                        true => because(&room.mute_reason),
                        false => String::new(),
                    };
                    tf("muted for everybody by {by}{now}{why}", &[&by, &now, &why])
                } else if user.can_talk {
                    on_off(user.muted)
                } else {
                    tr("may not talk in this channel").into()
                };
                let channel_group = user.channel_group.as_slice();
                let away = match room.away.get(&id).map(String::as_str) {
                    None => tr("no"),
                    Some("") => tr("yes"),
                    Some(text) => text,
                };
                let mut list = profile::facts(&self.shared, room, id);
                list.extend([
                    (tr("Channel"), channel_name(user.channel).to_string()),
                    (tr("Server groups"), names(GroupKind::Server, &user.groups)),
                    (
                        tr("Channel group"),
                        names(GroupKind::Channel, channel_group),
                    ),
                    (tr("Microphone"), microphone),
                    (tr("Speakers"), on_off(user.deafened)),
                    (tr("Away"), away.to_string()),
                    (tr("Identity"), short_uid(&user.uid)),
                ]);
                if let Some(by) = room.server_locks.get(&id) {
                    list.push((tr("Locked"), tf("in this channel by {by}", &[&by])));
                }
                facts(ui, &list);
                if room.cannot_chat.contains(&id) {
                    ui.label(RichText::new(tr(OLD_CLIENT)).color(palette(ui).dim));
                }
                if !me {
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr("Volume, only for you")).color(palette(ui).dim));
                    self.user_volume(ui, user);
                    ui.add_space(4.0);
                    self.block_button(ui, user);
                }
                // Like in TeamSpeak 3: the picture large, below everything else.
                if let Some(picture) = picture {
                    ui.add_space(8.0);
                    profile::image(ui, &picture, ui.available_width().min(256.0));
                }
            }
            Selection::Server => {
                title(ui, &room.server_name, tr("Server"));
                let ping = match &*self.shared.session.lock().unwrap() {
                    Some(session) => format!("{} ms", session.ping().as_millis()),
                    None => String::new(),
                };
                facts(
                    ui,
                    &[
                        (tr("Address"), self.settings.address.trim().to_string()),
                        (tr("Users"), room.users.len().to_string()),
                        (tr("Channels"), room.channels.len().to_string()),
                        (tr("Ping"), ping),
                        (tr("Connection"), tr("encrypted to the server").into()),
                    ],
                );
                ui.add_space(4.0);
                let hint = tr("Double-click a channel to switch to it.");
                ui.label(RichText::new(hint).color(palette(ui).dim));
            }
        }
    }

    /// The groups of a user that have an icon, each with its name.
    fn group_badges(&mut self, ui: &mut egui::Ui, room: &Room, user: &User) {
        let shown = room.shown_groups(user);
        let with_icon: Vec<_> = shown.iter().filter(|(_, l)| l.icon != 0).collect();
        if with_icon.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (group, look) in with_icon {
                self.badges.show(ui, &self.shared, look.icon, 16.0);
                ui.label(RichText::new(&group.name).color(palette(ui).dim));
                ui.add_space(8.0);
            }
        });
        ui.add_space(4.0);
    }

    fn welcome(&mut self, ui: &mut egui::Ui, phase: &Phase) {
        ui.add_space((ui.available_height() / 2.0 - 110.0).max(0.0));
        ui.vertical_centered(|ui| {
            self.logo(ui, 96.0);
            ui.label(RichText::new(APP_NAME).font(bold(26.0)));
            let text = match phase {
                Phase::Offline { .. } => tr("Not connected"),
                Phase::Reconnecting => tr("Connection lost, reconnecting…"),
                _ => tr("Connecting…"),
            };
            ui.label(RichText::new(text).color(palette(ui).dim));
            ui.add_space(4.0);
            match phase {
                Phase::Offline { .. } if ui.button(tr("Connect…")).clicked() => {
                    self.show_connect = true;
                }
                Phase::Reconnecting if ui.button(tr("Cancel")).clicked() => {
                    self.controller.disconnect();
                }
                _ => {}
            }
        });
    }

    /// Inside of the window only, so that it never gets in front of a game.
    fn pokes(&mut self, ctx: &egui::Context) {
        if self.shared.attention.swap(false, Relaxed) {
            let blink = egui::UserAttentionType::Informational;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(blink));
        }
        let mut chats = self.shared.chats.lock().unwrap();
        let top = ctx.screen_rect().center_top();
        if let Some(news) = &chats.mute {
            let title = match news.state {
                MuteState::Muted => tr("You are muted for everybody"),
                MuteState::Released => tr("You may talk for now"),
                MuteState::Over => tr("You are no longer muted for everybody"),
            };
            let text = match news.state {
                MuteState::Released => tr("You are muted again afterwards"),
                _ => &news.reason,
            };
            let mut close = false;
            egui::Window::new(title)
                .id(egui::Id::new("mute news"))
                .collapsible(false)
                .resizable(false)
                .pivot(Align2::CENTER_TOP)
                .default_pos(top + Vec2::new(0.0, 80.0))
                .show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&news.time).color(palette(ui).dim));
                        ui.label(RichText::new(&news.by).strong());
                        ui.label(text);
                    });
                    ui.add_space(4.0);
                    close = ui.button(tr("OK")).clicked();
                });
            if close {
                chats.mute = None;
            }
        }
        if chats.pokes.is_empty() {
            return;
        }
        let (mut answer, mut close) = (None, false);
        egui::Window::new(tr("You were poked"))
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_TOP)
            .default_pos(top + Vec2::new(0.0, 200.0))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for poke in &chats.pokes {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&poke.time).color(palette(ui).dim));
                                ui.label(RichText::new(&poke.nick).strong());
                                ui.label(&poke.text);
                                if ui.small_button(tr("Answer")).clicked() {
                                    answer = Some((poke.uid.clone(), poke.nick.clone()));
                                }
                            });
                        }
                    });
                ui.add_space(4.0);
                close = ui.button(tr("OK")).clicked();
            });
        if let Some((uid, nick)) = &answer {
            chats.open_person(uid, nick);
        }
        if close || answer.is_some() {
            chats.pokes.clear();
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, phase: &Phase, room: &Room) {
        let online = matches!(phase, Phase::Online);
        let reconnecting = matches!(phase, Phase::Reconnecting);
        let colors = palette(ui);
        let problems = [
            (tr("Microphone"), &self.shared.input_error),
            (tr("Speakers"), &self.shared.output_error),
        ];
        for (what, error) in problems {
            if let Some(error) = &*error.lock().unwrap() {
                ui.colored_label(colors.warning, format!("{what}: {error}"));
            }
        }
        if let Some(error) = &self.save_error {
            ui.colored_label(colors.warning, error);
        }
        let mut talking = false;
        ui.horizontal(|ui| {
            let text = match room.me() {
                Some(me) if online => tf("Connected as {}", &[&me.nick]),
                _ if reconnecting => tr("Reconnecting…").into(),
                _ => tr("Not connected").into(),
            };
            ui.label(text);
            if !online {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                level_meter(ui, &self.shared, &mut self.settings.threshold_db, false);
                let silenced = silenced(room);
                let hint = match self.settings.talk_mode {
                    TalkMode::PushToTalk => {
                        let button = egui::Button::new(tr("Hold to talk")).sense(Sense::drag());
                        let button = ui.add_enabled(silenced.is_none(), button);
                        talking = button.is_pointer_button_down_on();
                        match self.settings.keys(&Action::Talk) {
                            Some(keys) if self.keyboard.is_some() => {
                                tf("Push to talk: {}", &[&hotkey::names(keys)])
                            }
                            _ => tr("Push to talk").into(),
                        }
                    }
                    TalkMode::VoiceActivation => tr("Voice activation").into(),
                };
                ui.label(RichText::new(hint).color(colors.dim));
                if let Some(text) = silenced {
                    let text = RichText::new(text).color(colors.warning);
                    ui.add(egui::Label::new(text).truncate());
                }
            });
        });
        self.shared.talk_button.store(talking, Relaxed);
    }

    fn connect_dialog(&mut self, ctx: &egui::Context, error: Option<&str>, busy: bool) {
        let mut submit = false;
        let mut cancel = false;
        let modal = dialog(ctx, "connect").show(ctx, |ui| {
            ui.set_width(340.0);
            ui.horizontal(|ui| {
                self.logo(ui, 36.0);
                ui.label(RichText::new(tr("Connect to a server")).font(bold(18.0)));
            });
            ui.add_space(4.0);
            if !self.settings.bookmarks.is_empty() {
                ui.add_enabled_ui(!busy, |ui| {
                    let (fill, go) = self.bookmark_list(ui);
                    if let Some(bookmark) = fill.or(go.clone()) {
                        self.settings.address = bookmark.address;
                        self.settings.nick = bookmark.nick;
                        self.password.clear();
                    }
                    submit |= go.is_some();
                });
                ui.separator();
            }
            ui.add_enabled_ui(!busy, |ui| {
                let mut field = |label: &str, hint: &str, value: &mut String, secret: bool| {
                    ui.label(label);
                    let edit = egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .password(secret)
                        .char_limit(if label == tr("Nickname") {
                            MAX_NICK_CHARS
                        } else {
                            256
                        })
                        .desired_width(f32::INFINITY)
                        .margin(Vec2::new(6.0, 5.0));
                    let response = ui.add(edit);
                    submit |=
                        response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                };
                let address = &mut self.settings.address;
                field(tr("Server"), tr("address or address:port"), address, false);
                field(
                    tr("Nickname"),
                    tr("your name"),
                    &mut self.settings.nick,
                    false,
                );
                let hint = tr("only if the server has one");
                field(tr("Password"), hint, &mut self.password, true);
            });
            if let Some(error) = error {
                ui.colored_label(palette(ui).error, error);
            }
            if self.updater.state() != State::Idle {
                ui.add_space(4.0);
                self.update_line(ui, !busy);
            }
            ui.add_space(6.0);
            let ready = !busy
                && !self.updater.is_busy()
                && !self.settings.address.trim().is_empty()
                && !self.settings.nick.trim().is_empty();
            ui.horizontal(|ui| {
                let text = if busy {
                    tr("Connecting…")
                } else {
                    tr("Connect")
                };
                let button = theme::primary(text).min_size(Vec2::new(110.0, 28.0));
                submit |= ui.add_enabled(ready, button).clicked();
                let button = egui::Button::new(tr("Cancel")).min_size(Vec2::new(80.0, 28.0));
                cancel = ui.add(button).clicked();
                let (address, nick) = (self.settings.address.trim(), self.settings.nick.trim());
                let can_save = !busy
                    && !address.is_empty()
                    && !nick.is_empty()
                    && !self.settings.has_bookmark(address, nick);
                let button = egui::Button::new(tr("Bookmark")).min_size(Vec2::new(80.0, 28.0));
                let hint = tr(
                    "Keeps server and nickname here and under Connection > Bookmarks. \
                    Never the password.",
                );
                if ui
                    .add_enabled(can_save, button)
                    .on_hover_text(hint)
                    .clicked()
                {
                    let bookmark = Bookmark {
                        name: address.to_string(),
                        address: address.to_string(),
                        nick: nick.to_string(),
                    };
                    self.settings.add_bookmark(bookmark);
                    self.save();
                }
            });
            submit &= ready;
        });
        let identity = match &self.identity {
            Ok(identity) => identity.clone(),
            Err(e) if submit => {
                let error = Some(e.clone());
                *self.shared.phase.lock().unwrap() = Phase::Offline { error };
                return;
            }
            Err(_) if cancel || modal.should_close() => return self.close_connect(),
            Err(_) => return,
        };
        if submit {
            self.save();
            self.controller.connect(ConnectOptions {
                address: self.settings.address.trim().to_string(),
                nick: self.settings.nick.clone(),
                password: self.password.clone(),
                trusted: self.settings.trusted(&self.settings.address),
                identity,
            });
        } else if cancel || (!busy && modal.should_close()) {
            if busy {
                self.controller.disconnect();
            }
            self.close_connect();
        }
    }

    /// The bookmarks in the connect dialog. Returns the one clicked once (to fill the fields)
    /// and the one clicked twice (to connect).
    fn bookmark_list(&mut self, ui: &mut egui::Ui) -> (Option<Bookmark>, Option<Bookmark>) {
        let (mut fill, mut go, mut remove) = (None, None, None);
        ui.label(tr("Bookmarks"));
        egui::ScrollArea::vertical()
            .max_height(120.0)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                for (i, bookmark) in self.settings.bookmarks.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let chosen = self.settings.address.trim() == bookmark.address
                            && self.settings.nick == bookmark.nick;
                        let text = format!("{}  –  {}", bookmark.name, bookmark.nick);
                        let response = ui.selectable_label(chosen, text);
                        let response = response.on_hover_text(&bookmark.address);
                        if response.double_clicked() {
                            go = Some(bookmark.clone());
                        } else if response.clicked() {
                            fill = Some(bookmark.clone());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("✖").on_hover_text(tr("Remove")).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
            });
        if let Some(i) = remove {
            self.settings.bookmarks.remove(i);
            self.save();
        }
        (fill, go)
    }

    /// *Connection > Bookmarks*. Returns the one to connect to.
    fn bookmark_menu(
        &mut self,
        ui: &mut egui::Ui,
        idle: bool,
        online: bool,
        room: &Room,
    ) -> Option<Bookmark> {
        let mut chosen = None;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        for bookmark in &self.settings.bookmarks {
            let text = format!("{}  –  {}", bookmark.name, bookmark.nick);
            let button = ui.add_enabled(idle, egui::Button::new(text));
            let button = button.on_disabled_hover_text(tr("Disconnect first"));
            if button.on_hover_text(&bookmark.address).clicked() {
                chosen = Some(bookmark.clone());
            }
        }
        if self.settings.bookmarks.is_empty() {
            ui.label(RichText::new(tr("No bookmarks yet")).color(palette(ui).dim));
        }
        ui.separator();
        let (address, nick) = (self.settings.address.trim(), self.settings.nick.as_str());
        let new = online && !self.settings.has_bookmark(address, nick);
        if ui
            .add_enabled(new, egui::Button::new(tr("Add this server")))
            .clicked()
        {
            let name = room.server_name.trim();
            let bookmark = Bookmark {
                name: if name.is_empty() { address } else { name }.to_string(),
                address: address.to_string(),
                nick: nick.to_string(),
            };
            self.settings.add_bookmark(bookmark);
            self.save();
            ui.close_menu();
        }
        chosen
    }

    /// Connects with the address and nickname of `bookmark`, showing the connect dialog,
    /// which asks for a password if the server needs one.
    fn connect_to(&mut self, bookmark: &Bookmark) {
        self.connect_as(&bookmark.address, &bookmark.nick);
    }

    fn connect_as(&mut self, address: &str, nick: &str) {
        self.settings.address = address.to_string();
        self.settings.nick = nick.to_string();
        self.password.clear();
        self.show_connect = true;
        let identity = match &self.identity {
            Ok(identity) => identity.clone(),
            Err(e) => {
                let error = Some(e.clone());
                *self.shared.phase.lock().unwrap() = Phase::Offline { error };
                return;
            }
        };
        self.save();
        self.controller.connect(ConnectOptions {
            address: self.settings.address.trim().to_string(),
            nick: self.settings.nick.clone(),
            password: String::new(),
            trusted: self.settings.trusted(&self.settings.address),
            identity,
        });
    }

    /// Also forgets the error, so it is not shown again the next time.
    fn close_connect(&mut self) {
        self.show_connect = false;
        self.link_channel = None;
        let mut phase = self.shared.phase.lock().unwrap();
        if let Phase::Offline { error } = &mut *phase {
            *error = None;
        }
    }

    /// Copies the link to the server or to one of its channels.
    fn copy_link(&self, ui: &mut egui::Ui, channel: Option<&Channel>) {
        let link = link::to(&self.settings.address, channel);
        let button = ui.add_enabled(link.is_some(), egui::Button::new(tr("Copy link")));
        let button =
            button.on_disabled_hover_text(tr("The address of this server fits into no link"));
        if let Some(link) = link {
            if button.on_hover_text(&link).clicked() {
                ui.ctx().copy_text(link);
                ui.close_menu();
            }
        }
    }

    /// Follows a link that was clicked, now or once the old connection has ended.
    fn poll_links(&mut self, phase: &Phase, room: &Room) {
        // The user gave up connecting: a later connection has nothing to do with the link.
        if matches!(phase, Phase::Offline { error: None }) && !self.show_connect {
            self.link_channel = None;
        }
        // An update ends the program in a moment.
        if self.updater.is_busy() {
            return;
        }
        let clicked = self.shared.link.lock().unwrap().take();
        if let Some(text) = clicked {
            match link::parse(&text) {
                Ok(link) => self.open_link(link, phase, room),
                Err(why) => self.link_question = Some(LinkQuestion::Bad(why)),
            }
        }
        let is_free = matches!(phase, Phase::Offline { .. } | Phase::AskTrust { .. });
        if is_free {
            if let Some((link, nick)) = self.link_next.take() {
                self.connect_as(&link.address, &nick);
                self.link_channel = link.channel.map(|c| (link.address, c));
            }
        }
        if matches!(phase, Phase::Online) && self.link_next.is_none() {
            if let Some((address, target)) = self.link_channel.take() {
                if server_key(&address) == server_key(&self.settings.address) {
                    self.join_target(&target, room);
                }
            }
        }
    }

    fn open_link(&mut self, link: Link, phase: &Phase, room: &Room) {
        // The newest click counts.
        self.link_question = None;
        self.link_next = None;
        self.link_channel = None;
        let known = self.settings.trusted(&link.address).is_some();
        let nick = self.settings.nick_for(&link.address).to_string();
        match link::step(&link, phase, &self.settings.address, known) {
            Step::Join => {
                if let Some(target) = &link.channel {
                    self.join_target(target, room);
                }
            }
            Step::JoinLater => self.link_channel = link.channel.map(|c| (link.address, c)),
            Step::Connect if !nick.trim().is_empty() => self.link_next = Some((link, nick)),
            Step::Connect => {
                self.link_question = Some(LinkQuestion::Go {
                    link,
                    nick,
                    new: false,
                    leaves: false,
                })
            }
            Step::Ask { new, leaves } => {
                self.link_question = Some(LinkQuestion::Go {
                    link,
                    nick,
                    new,
                    leaves,
                })
            }
        }
    }

    fn join_target(&self, target: &Target, room: &Room) {
        match target.find(room) {
            Some(channel) if room.me().is_some_and(|me| me.channel == channel.id) => {}
            Some(channel) => self.join(channel.id),
            None => {
                let text = tf(
                    "The channel \"{}\" of the link is not here",
                    &[&target.name],
                );
                self.shared.log(LogKind::Error, text);
            }
        }
    }

    fn link_dialog(&mut self, ctx: &egui::Context, phase: &Phase, room: &Room) {
        let Some(mut question) = self.link_question.take() else {
            return;
        };
        let (mut go, mut close) = (false, false);
        let modal = dialog(ctx, "link").show(ctx, |ui| {
            ui.set_width(360.0);
            let (link, nick, new, leaves) = match &mut question {
                LinkQuestion::Bad(why) => {
                    ui.label(RichText::new(tr("This link does not work")).font(bold(18.0)));
                    ui.label(*why);
                    ui.add_space(6.0);
                    close = ui.button(tr("OK")).clicked();
                    return;
                }
                LinkQuestion::Go {
                    link,
                    nick,
                    new,
                    leaves,
                } => (link, nick, *new, *leaves),
            };
            ui.label(RichText::new(tr("Open this link?")).font(bold(18.0)));
            let mut list = vec![(tr("Server"), link.address.clone())];
            if let Some(channel) = &link.channel {
                list.push((tr("Channel"), channel.name.clone()));
            }
            facts(ui, &list);
            ui.add_space(4.0);
            if new {
                ui.label(tr(
                    "You have not been on this server yet. Connect only if you trust whoever \
                     gave you the link: the server sees your IP address and your nickname.",
                ));
            }
            if leaves {
                let from = match phase {
                    Phase::Online => room.server_name.trim(),
                    _ => "",
                };
                let from = match from {
                    "" => self.settings.address.trim(),
                    name => name,
                };
                let text = tf("It ends your connection to \"{from}\".", &[&from]);
                ui.colored_label(palette(ui).warning, text);
            }
            ui.add_space(4.0);
            ui.label(tr("Nickname"));
            let edit = egui::TextEdit::singleline(nick)
                .hint_text(tr("your name"))
                .char_limit(MAX_NICK_CHARS)
                .desired_width(f32::INFINITY)
                .margin(Vec2::new(6.0, 5.0));
            ui.add(edit);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = !nick.trim().is_empty() && !self.updater.is_busy();
                let button = theme::primary(tr("Connect")).min_size(Vec2::new(110.0, 28.0));
                go = ui.add_enabled(ready, button).clicked();
                let button = egui::Button::new(tr("Cancel")).min_size(Vec2::new(80.0, 28.0));
                close = ui.add(button).clicked();
            });
        });
        if close || modal.should_close() {
            return;
        }
        match question {
            LinkQuestion::Go { link, nick, .. } if go => {
                // `poll_links` goes on when the old connection has ended.
                self.controller.disconnect();
                self.link_channel = None;
                self.link_next = Some((link, nick));
                ctx.request_repaint();
            }
            question => self.link_question = Some(question),
        }
    }

    fn trust_dialog(&mut self, ctx: &egui::Context, options: &ConnectOptions, fingerprint: &str) {
        let changed = options.trusted.is_some();
        dialog(ctx, "trust").show(ctx, |ui| {
            ui.set_width(400.0);
            if changed {
                let text = RichText::new(tr("The server's identity has changed")).font(bold(18.0));
                ui.colored_label(palette(ui).error, text);
                ui.label(tr(
                    "Either the server was set up again, or somebody is intercepting the \
                     connection. Ask the server's owner before you continue.",
                ));
            } else {
                ui.label(RichText::new(tr("First connection to this server")).font(bold(18.0)));
                ui.label(tr(
                    "The server prints its fingerprint when it starts. Compare it to be sure \
                     that you are talking to the right one.",
                ));
            }
            ui.add_space(4.0);
            ui.label(RichText::new(&options.address).font(bold(14.0)));
            ui.label(RichText::new(grouped(fingerprint)).monospace());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let text = if changed {
                    tr("Trust the new identity")
                } else {
                    tr("Trust and connect")
                };
                if ui.button(text).clicked() {
                    self.settings
                        .trust(&options.address, fingerprint.to_string());
                    self.save();
                    self.controller.connect(ConnectOptions {
                        trusted: Some(fingerprint.to_string()),
                        ..options.clone()
                    });
                }
                if ui.button(tr("Cancel")).clicked() {
                    self.link_channel = None;
                    *self.shared.phase.lock().unwrap() = Phase::Offline { error: None };
                }
            });
        });
    }

    fn about_dialog(&mut self, ctx: &egui::Context) {
        let modal = dialog(ctx, "about").show(ctx, |ui| {
            ui.set_width(260.0);
            ui.vertical_centered(|ui| {
                self.logo(ui, 80.0);
                ui.label(RichText::new(APP_NAME).font(bold(22.0)));
                ui.label(tf("Version {}", &[&update::VERSION]));
                ui.label(tr("Self-hosted voice chat for small groups"));
                ui.add_space(4.0);
                ui.button(tr("Close")).clicked()
            })
            .inner
        });
        if modal.inner || modal.should_close() {
            self.show_about = false;
        }
    }

    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let tab = &mut self.settings_tab;
            ui.selectable_value(tab, SettingsTab::General, tr("General"));
            ui.selectable_value(tab, SettingsTab::Sounds, tr("Sounds"));
            ui.selectable_value(tab, SettingsTab::Voice, tr("Voice"));
            ui.selectable_value(tab, SettingsTab::Hotkeys, tr("Hotkeys"));
            ui.selectable_value(tab, SettingsTab::Identity, tr("Identity"));
        });
        ui.separator();
        match self.settings_tab {
            SettingsTab::General if self.take_over.is_some() => self.take_over_choice(ui),
            SettingsTab::General => {
                ui.label(tr("Appearance"));
                self.appearance_choice(ui);
                ui.separator();
                ui.label(tr("Language"));
                self.language_choice(ui);
                ui.separator();
                let tray = self.tray.shown();
                ui.add_enabled_ui(tray, |ui| {
                    let text = tr("Closing the window keeps VoxDen running in the tray");
                    ui.checkbox(&mut self.settings.close_to_tray, text);
                    let text = tr("Minimizing the window hides it in the tray");
                    ui.checkbox(&mut self.settings.minimize_to_tray, text);
                })
                .response
                .on_disabled_hover_text(tr("This desktop shows no icons in the tray"));
                ui.separator();
                ui.horizontal(|ui| {
                    let text = tr("Look for a new version at the start");
                    ui.checkbox(&mut self.settings.check_updates, text);
                    if ui.button(tr("Look now")).clicked() {
                        self.updater.check(false);
                    }
                });
                ui.separator();
                self.link_setting(ui);
                ui.separator();
                if self.teamspeak {
                    self.take_over_button(ui);
                    ui.separator();
                }
                self.blocked_list(ui);
                self.picture_servers(ui);
            }
            SettingsTab::Sounds => self.sound_settings(ui),
            SettingsTab::Voice => self.voice_settings(ui),
            SettingsTab::Hotkeys => self.hotkey_settings(ui),
            SettingsTab::Identity => self.identity_settings(ui),
        }
    }

    fn take_over_button(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let hint = tr("Shows first what would change");
            let button = ui
                .button(tr("Take over from TeamSpeak…"))
                .on_hover_text(hint);
            if button.clicked() {
                let offer = ts3::Offer::look(&self.settings, &self.inputs, &self.outputs);
                self.take_over = Some(offer.map_err(|e| format!("{e:#}")));
                self.taken_over = false;
            }
            if self.taken_over {
                ui.colored_label(palette(ui).good, tr("Done"));
            }
        });
    }

    /// In place of the page *General*: what to take over from TeamSpeak.
    fn take_over_choice(&mut self, ui: &mut egui::Ui) {
        let colors = palette(ui);
        let mut close = false;
        match &mut self.take_over {
            Some(Ok(offer)) => {
                ui.label(
                    RichText::new(tf("From TeamSpeak {}", &[&offer.version])).font(bold(15.0)),
                );
                ui.label(tr(
                    "TeamSpeak stays as it is. What you do not check stays as it is in VoxDen.",
                ));
                ui.add_space(4.0);
                let ts3::Parts {
                    settings,
                    hotkeys,
                    sounds,
                } = &mut offer.chosen;
                let parts = [
                    (tr("Name, devices and voice"), settings, &offer.settings),
                    (tr("Hotkeys"), hotkeys, &offer.hotkeys),
                    (tr("Sounds"), sounds, &offer.sounds),
                ];
                for (name, chosen, changes) in parts {
                    let Some(changes) = changes else { continue };
                    ui.add_enabled(!changes.is_empty(), egui::Checkbox::new(chosen, name));
                    ui.indent(name, |ui| {
                        if changes.is_empty() {
                            ui.label(RichText::new(tr("Nothing new")).small().color(colors.dim));
                        }
                        for change in changes {
                            ui.label(RichText::new(change).small().color(colors.dim));
                        }
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let chosen = offer.chosen;
                    let any = chosen.settings || chosen.hotkeys || chosen.sounds;
                    let button = egui::Button::new(tr("Take over"));
                    if ui.add_enabled(any, button).clicked() {
                        offer.take(&mut self.settings);
                        self.sound_packs = soundpack::find(&self.settings.deleted_packs);
                        let pack = self.settings.sound_pack.clone();
                        self.shared.use_sound_pack(pack, ui.ctx());
                        self.taken_over = true;
                        close = true;
                    }
                    close |= ui.button(tr("Cancel")).clicked();
                });
            }
            Some(Err(error)) => {
                ui.colored_label(colors.error, tf("That did not work: {error}", &[&error]));
                close = ui.button(tr("Back")).clicked();
            }
            None => {}
        }
        if close {
            self.take_over = None;
        }
    }

    fn link_setting(&mut self, ui: &mut egui::Ui) {
        let mut on = self.link_opens != scheme::Opens::No;
        let changeable = self.link_opens != scheme::Opens::ForEveryone;
        let checkbox = egui::Checkbox::new(&mut on, tr("Open voxden:// links with this VoxDen"));
        let response = ui.add_enabled(changeable, checkbox);
        let hint = tr("Set up for everyone on this PC by the installer");
        if response.on_disabled_hover_text(hint).changed() {
            self.link_error = scheme::set(on).err().map(|e| format!("{e:#}"));
            self.link_opens = scheme::opens();
            self.settings.links_decided = true;
        }
        if let Some(error) = &self.link_error {
            ui.colored_label(
                palette(ui).error,
                tf("That did not work: {error}", &[&error]),
            );
        }
    }

    fn picture_servers(&mut self, ui: &mut egui::Ui) {
        if self.settings.pictures_from.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.label(tr("Load pictures in descriptions without asking on"));
        self.settings.pictures_from.retain(|server| {
            let mut keep = true;
            ui.checkbox(&mut keep, server);
            keep
        });
    }

    fn blocked_list(&mut self, ui: &mut egui::Ui) {
        ui.label(tr("Blocked users, only for you"));
        if self.settings.blocked.is_empty() {
            let text = tr("Nobody. Block somebody with a right click on their name.");
            ui.label(RichText::new(text).color(palette(ui).dim));
            return;
        }
        let mut unblock = None;
        // A long list must not push the window off the screen.
        egui::ScrollArea::vertical()
            .max_height(90.0)
            .show(ui, |ui| {
                egui::Grid::new("blocked").num_columns(3).show(ui, |ui| {
                    for (uid, nick) in &self.settings.blocked {
                        ui.label(nick);
                        ui.label(RichText::new(short_uid(uid)).color(palette(ui).dim));
                        if ui.button(tr("Unblock")).clicked() {
                            unblock = Some(uid.clone());
                        }
                        ui.end_row();
                    }
                });
            });
        if let Some(uid) = unblock {
            self.settings.blocked.remove(&uid);
        }
    }

    fn sound_settings(&mut self, ui: &mut egui::Ui) {
        let colors = palette(ui);
        let text = tr("Sounds for connections, channel changes and muting");
        ui.checkbox(&mut self.settings.sounds, text);
        let text = tr("Also when somebody connects or disconnects in another channel");
        let sounds = self.settings.sounds;
        ui.indent("elsewhere", |ui| {
            let elsewhere = egui::Checkbox::new(&mut self.settings.sounds_elsewhere, text);
            ui.add_enabled(sounds, elsewhere);
        });
        let text = tr("Click when you or others start and stop talking");
        ui.checkbox(&mut self.settings.talk_clicks, text);
        let volume = &mut self.settings.sound_volume;
        let slider = ui.horizontal(|ui| {
            setting_label(ui, tr("Volume"));
            volume_slider(ui, volume)
        });
        // Let the user hear the choice.
        let mut preview =
            (slider.inner.drag_stopped() || slider.inner.lost_focus()).then_some(Sound::Switched);
        ui.separator();

        ui.label(tr("Sound pack"));
        let mut chosen = self.settings.sound_pack.clone();
        egui::ScrollArea::vertical()
            .id_salt("packs")
            .max_height(130.0)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ui.radio_value(
                    &mut chosen,
                    None,
                    tf("{APP_NAME}'s own tones", &[&APP_NAME]),
                );
                for pack in &self.sound_packs {
                    let mut text = pack.name.clone();
                    if !pack.author.is_empty() {
                        text += &format!("  –  {}", pack.author);
                    }
                    let folder = Some(pack.folder.clone());
                    let radio = ui
                        .horizontal(|ui| {
                            // First, so that a long name leaves room for it.
                            let right = Layout::right_to_left(Align::Center);
                            ui.with_layout(right, |ui| {
                                if soundpack::deletable(&pack.folder).is_some()
                                    && ui.small_button("✖").on_hover_text(tr("Delete…")).clicked()
                                {
                                    self.delete_pack = Some(pack.clone());
                                }
                                let left = Layout::left_to_right(Align::Center);
                                ui.with_layout(left, |ui| ui.radio_value(&mut chosen, folder, text))
                                    .inner
                            })
                            .inner
                        })
                        .inner;
                    let kind = if pack.for_ts3 {
                        tr("For TeamSpeak 3\n")
                    } else {
                        ""
                    };
                    radio.on_hover_text(format!("{kind}{}", pack.folder.display()));
                }
                // Chosen by hand, or gone.
                if let Some(folder) = &self.settings.sound_pack {
                    if !self.sound_packs.iter().any(|p| p.folder == *folder) {
                        let name = folder.file_name().unwrap_or_default();
                        let name = name.to_string_lossy().into_owned();
                        let radio = ui.radio_value(&mut chosen, Some(folder.clone()), name);
                        radio.on_hover_text(folder.display().to_string());
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            let hint = tr("A .ts3_soundpack of TeamSpeak 3, or a ZIP file with a pack");
            if ui.button(tr("Add a file…")).on_hover_text(hint).clicked() {
                let (answer, ctx) = (self.sound_folder.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    let filter = (tr("Sound packs"), &["ts3_soundpack", "zip"][..]);
                    let file = crate::files::open(tr("Add a sound pack"), filter);
                    let folder = file.and_then(|file| {
                        file.map(|f| soundpack::unpack(&f, &soundpack::folder()))
                            .transpose()
                    });
                    if let Some(result) = folder.map_err(|e| format!("{e:#}")).transpose() {
                        *answer.lock().unwrap() = Some(result);
                        ctx.request_repaint();
                    }
                });
            }
            let hint = tr("The folder of a pack for VoxDen or for TeamSpeak 3");
            if ui
                .button(tr("Choose a folder…"))
                .on_hover_text(hint)
                .clicked()
            {
                let (answer, ctx) = (self.sound_folder.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    let folder = crate::files::open_folder(tr("The folder of a sound pack"));
                    if let Some(result) = folder.map_err(|e| format!("{e:#}")).transpose() {
                        *answer.lock().unwrap() = Some(result);
                        ctx.request_repaint();
                    }
                });
            }
            let hint = tr("Packs in here are in the list above");
            if ui.button(tr("My packs")).on_hover_text(hint).clicked() {
                let folder = soundpack::folder();
                let opened = std::fs::create_dir_all(&folder).and_then(|()| open_folder(&folder));
                self.sound_error = opened.err().map(|e| e.to_string());
            }
            if ui.button(tr("Look again")).clicked() {
                self.sound_packs = soundpack::find(&self.settings.deleted_packs);
                self.shared.use_sound_pack(chosen.clone(), ui.ctx());
            }
        });
        match self.sound_folder.lock().unwrap().take() {
            Some(Ok(folder)) => match soundpack::info(&folder) {
                Ok(pack) => {
                    self.sound_error = None;
                    // One of TeamSpeak that was deleted here is wanted again.
                    if let Some(name) = pack.folder.file_name() {
                        let name = name.to_string_lossy();
                        self.settings.deleted_packs.remove(&*name);
                    }
                    chosen = Some(pack.folder.clone());
                    if !self.sound_packs.contains(&pack) {
                        self.sound_packs.push(pack);
                    }
                }
                Err(e) => self.sound_error = Some(format!("{e:#}")),
            },
            Some(Err(e)) => self.sound_error = Some(e),
            None => {}
        }
        if chosen != self.settings.sound_pack {
            self.settings.sound_pack = chosen.clone();
            self.shared.use_sound_pack(chosen, ui.ctx());
            self.sound_error = None;
        }
        self.delete_pack_dialog(ui.ctx());
        if let Some(error) = &self.sound_error {
            ui.colored_label(colors.error, error);
        }
        let loaded = self.shared.sound_pack();
        match &loaded {
            Loaded::Own => {}
            Loaded::Loading => {
                ui.label(tr("Reading the sounds…"));
            }
            Loaded::Failed(e) => {
                let text = tf(
                    "This pack does not work, {APP_NAME}'s own tones play: {e}",
                    &[&APP_NAME, &e],
                );
                ui.colored_label(colors.error, text);
            }
            Loaded::Pack(pack) if !pack.problems.is_empty() => {
                let text = tf("Not usable: {}", &[&(pack.problems.join(", "))]);
                ui.colored_label(colors.warning, text);
            }
            Loaded::Pack(_) => {}
        }
        ui.separator();
        egui::Grid::new("sounds").num_columns(3).show(ui, |ui| {
            for sound in Sound::ALL {
                if ui.small_button("▶").on_hover_text(tr("Play")).clicked() {
                    preview = Some(sound);
                }
                ui.label(sound.title());
                if let Loaded::Pack(pack) = &loaded {
                    if let Some(text) = pack.text(sound) {
                        let label = ui.label(RichText::new(tr("read aloud")).color(colors.dim));
                        label.on_hover_text(text);
                    } else if pack.samples(sound).is_none() {
                        ui.label(RichText::new(tr("own tone")).color(colors.dim));
                    }
                }
                ui.end_row();
            }
        });
        if let Some(sound) = preview {
            *self.shared.settings.lock().unwrap() = self.settings.clone();
            self.shared.preview(sound);
        }
    }

    fn delete_pack_dialog(&mut self, ctx: &egui::Context) {
        let Some(pack) = &self.delete_pack else {
            return;
        };
        let Some(folder) = soundpack::deletable(&pack.folder) else {
            self.delete_pack = None;
            return;
        };
        let used = self.settings.sound_pack.as_ref();
        let used = used.is_some_and(|p| p.starts_with(&folder));
        let (mut delete, mut close) = (false, false);
        let modal = dialog(ctx, "delete pack").show(ctx, |ui| {
            ui.set_width(380.0);
            let title = tf("Delete \"{}\"?", &[&pack.name]);
            ui.label(RichText::new(title).font(bold(18.0)));
            ui.label(tr("This deletes the folder with everything in it:"));
            let path = RichText::new(folder.display().to_string()).small();
            ui.label(path.color(palette(ui).dim));
            if used {
                let text = tf(
                    "You are using this pack. {APP_NAME}'s own tones play then.",
                    &[&APP_NAME],
                );
                ui.label(text);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                delete = ui.button(tr("Delete")).clicked();
                close = ui.button(tr("Cancel")).clicked();
            });
        });
        if delete {
            self.delete_pack = None;
            self.delete_sound_pack(&folder, used, ctx);
        } else if close || modal.should_close() {
            self.delete_pack = None;
        }
    }

    /// Deletes `folder`, one of VoxDen's own folder for packs.
    fn delete_sound_pack(&mut self, folder: &Path, used: bool, ctx: &egui::Context) {
        let deleted = std::fs::remove_dir_all(folder);
        self.sound_error = deleted.err().map(|e| e.to_string());
        // Whatever is left of it after an error is not a pack to use.
        if used {
            self.settings.sound_pack = None;
            self.shared.use_sound_pack(None, ctx);
        }
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        // Else TeamSpeak's own one would take its place in the list.
        if self.sound_error.is_none() && soundpack::of_ts3(&name).is_some() {
            self.settings.deleted_packs.insert(name.into_owned());
        }
        self.sound_packs = soundpack::find(&self.settings.deleted_packs);
    }

    fn voice_settings(&mut self, ui: &mut egui::Ui) {
        let dim = palette(ui).dim;
        let s = &mut self.settings;
        device_choice(ui, tr("Microphone"), &self.inputs, &mut s.input_device);
        device_choice(ui, tr("Speakers"), &self.outputs, &mut s.output_device);
        ui.horizontal(|ui| {
            setting_label(ui, tr("Volume"));
            volume_slider(ui, &mut s.volume);
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut s.talk_mode, TalkMode::PushToTalk, tr("Push to talk"));
            ui.radio_value(
                &mut s.talk_mode,
                TalkMode::VoiceActivation,
                tr("Voice activation"),
            );
        });
        match s.talk_mode {
            TalkMode::PushToTalk if self.keyboard.is_some() => {
                let text = match s.keys(&Action::Talk) {
                    Some(keys) => tf("Key: {} (change it under Hotkeys)", &[&hotkey::names(keys)]),
                    None => tr("No key chosen yet, see Hotkeys").into(),
                };
                ui.label(RichText::new(text).small().color(dim));
            }
            TalkMode::PushToTalk => {}
            TalkMode::VoiceActivation => {
                level_meter(ui, &self.shared, &mut s.threshold_db, true);
                ui.label(
                    RichText::new(tr("Drag the marker: louder than this is sent. The level shows while connected."))
                        .small()
                        .color(dim),
                );
            }
        }
        ui.checkbox(&mut s.noise_suppression, tr("Noise suppression"));
        ui.label(
            RichText::new(tr("Use a headset: there is no echo cancellation yet."))
                .small()
                .color(dim),
        );
    }

    fn hotkey_settings(&mut self, ui: &mut egui::Ui) {
        if self.keyboard.is_none() {
            ui.label(tr("Hotkeys need Windows or a Linux desktop with X11."));
            return;
        }
        let colors = palette(ui);
        let channels = self.settings.hotkeys.iter().map(|h| h.action.clone());
        let channels = channels.filter(|a| matches!(a, Action::Channel(_)));
        let actions: Vec<Action> = actions::FIXED.into_iter().chain(channels).collect();
        egui::Grid::new("hotkeys").num_columns(3).show(ui, |ui| {
            for action in actions {
                ui.label(actions::name(&action));
                let recording = self.recording.as_ref().is_some_and(|(a, _)| *a == action);
                let keys = self.settings.keys(&action);
                let text = match keys {
                    _ if recording => {
                        RichText::new(tr("Press keys, Esc cancels")).color(colors.good)
                    }
                    Some(keys) => RichText::new(hotkey::names(keys)),
                    None => RichText::new(tr("not set")).color(colors.dim),
                };
                let removable = keys.is_some() || matches!(action, Action::Channel(_));
                let button = egui::Button::new(text).min_size(Vec2::new(170.0, 24.0));
                if ui.add(button).clicked() {
                    self.record(action.clone());
                }
                if removable && ui.small_button("✖").on_hover_text(tr("Remove")).clicked() {
                    self.settings.hotkeys.retain(|h| h.action != action);
                    self.recording = None;
                }
                ui.end_row();
            }
        });
        let names: Vec<Action> = {
            let room = self.shared.room.lock().unwrap();
            let all = room.channels.iter().filter(|c| spacer(c).is_none());
            all.map(|c| Action::Channel(c.name.clone()))
                .filter(|a| !self.settings.hotkeys.iter().any(|h| h.action == *a))
                .collect()
        };
        ui.add_enabled_ui(!names.is_empty(), |ui| {
            ui.menu_button(tr("Add a channel…"), |ui| {
                for action in names {
                    let Action::Channel(name) = &action else {
                        continue;
                    };
                    if ui.button(name).clicked() {
                        self.settings.set_keys(action.clone(), BTreeSet::new());
                        self.record(action);
                        ui.close_menu();
                    }
                }
            });
        });
        let hotkeys = &self.settings.hotkeys;
        for (i, a) in hotkeys.iter().enumerate() {
            let same = |b: &&hotkey::Hotkey| b.keys == a.keys && !a.keys.is_empty();
            if let Some(b) = hotkeys[i + 1..].iter().find(same) {
                let (keys, a, b) = (
                    hotkey::names(&a.keys),
                    actions::name(&a.action),
                    actions::name(&b.action),
                );
                let text = tf("{keys} is used twice: {a}, {b}", &[&keys, &a, &b]);
                ui.colored_label(colors.warning, text);
            }
        }
        let hint = tr("Hotkeys also work while a game has the focus, and the game sees them too.");
        ui.label(RichText::new(hint).small().color(colors.dim));
        if cfg!(not(windows)) && std::env::var_os("WAYLAND_DISPLAY").is_some() {
            let hint = tr("Wayland only lets hotkeys work while an X11 program has the focus.");
            ui.colored_label(colors.warning, hint);
        }
    }

    fn identity_settings(&mut self, ui: &mut egui::Ui) {
        self.identity_ui.page(ui, &self.identity, &self.shared);
    }

    /// A file was dropped onto the window: a profile picture or an identity.
    fn dropped_file(&mut self, ctx: &egui::Context, room: Option<&Room>) {
        let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        let Some(path) = dropped else {
            return;
        };
        if profile::is_picture(&path) {
            match room {
                Some(room) if room.has_profiles() => self.profiles.take_file(ctx, path),
                Some(_) => self.shared.log(LogKind::Error, tr(TOO_OLD)),
                None => {
                    let text = tr("Connect first to set a profile picture");
                    self.shared.log(LogKind::Error, text);
                }
            }
        } else {
            let text = read_small(&path).unwrap_or_default();
            if !self.identity_ui.take_dropped(&text) {
                let text = tr("This is neither a picture nor a VoxDen identity");
                self.shared.log(LogKind::Error, text);
            }
        }
    }

    fn record(&mut self, action: Action) {
        self.recording = Some((action, Recorder::default()));
    }

    fn poll_recording(&mut self, ctx: &egui::Context) {
        if !self.show_settings || self.settings_tab != SettingsTab::Hotkeys {
            self.recording = None;
        }
        if let (Some((action, recorder)), Some(keyboard)) =
            (&mut self.recording, &mut self.keyboard)
        {
            match recorder.poll(keyboard) {
                Recorded::Waiting => ctx.request_repaint_after(Duration::from_millis(15)),
                Recorded::Cancelled => self.recording = None,
                Recorded::Keys(keys) => {
                    self.settings.set_keys(action.clone(), keys);
                    self.recording = None;
                }
            }
        }
        self.shared
            .recording
            .store(self.recording.is_some(), Relaxed);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let phase = self.shared.phase.lock().unwrap().clone();
        let online = matches!(phase, Phase::Online);
        let idle = matches!(phase, Phase::Offline { .. });
        match &phase {
            Phase::Online => {
                self.show_connect = false;
                // Levels and speaking markers change without any event.
                ctx.request_repaint_after(Duration::from_millis(60));
            }
            // Say why the connection failed or ended.
            Phase::Offline { error: Some(_) } => self.show_connect = true,
            _ => {}
        }
        if !online {
            // The numbers belong to one connection.
            self.selection = Selection::Server;
            self.admin.close();
            self.profiles.close();
            self.banner.close();
            self.badges.close();
            self.shared.talk_button.store(false, Relaxed);
        }
        if let Some(mode) = self.shared.new_talk_mode.lock().unwrap().take() {
            self.settings.talk_mode = mode;
        }
        self.poll_recording(ctx);
        self.hide_in_tray(ctx);
        // The user may have changed it in the meantime.
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            theme::ask_desktop(ctx);
        }
        let typing = ctx.wants_keyboard_input() && ctx.input(|i| i.focused);
        self.shared.typing.store(typing, Relaxed);
        let room = self.shared.room.lock().unwrap().clone();
        self.poll_links(&phase, &room);

        egui::TopBottomPanel::top("menu").show(ctx, |ui| self.menu_bar(ui, idle, online, &room));
        egui::TopBottomPanel::top("tools")
            .frame(Frame::side_top_panel(&ctx.style()).inner_margin(Margin::symmetric(8, 4)))
            .show(ctx, |ui| self.tool_bar(ui, idle, online, &room));
        self.poll_updates(ctx);
        // The dialog for connecting covers the bar, so it shows the line itself.
        let is_covered = self.show_connect && !online;
        if self.updater.state() != State::Idle && !is_covered {
            let frame = Frame::side_top_panel(&ctx.style()).inner_margin(Margin::symmetric(8, 4));
            egui::TopBottomPanel::top("update")
                .frame(frame.fill(ctx.style().visuals.selection.bg_fill))
                .show(ctx, |ui| self.update_line(ui, idle));
        }
        if self.identity.is_ok()
            && self.identity_ui.remind(self.settings.identity_backed_up)
            && !is_covered
        {
            let frame = Frame::side_top_panel(&ctx.style()).inner_margin(Margin::symmetric(8, 4));
            egui::TopBottomPanel::top("identity")
                .frame(frame)
                .show(ctx, |ui| self.identity_ui.reminder(ui));
        }
        egui::TopBottomPanel::bottom("status")
            .frame(Frame::side_top_panel(&ctx.style()).inner_margin(Margin::symmetric(8, 4)))
            .show(ctx, |ui| self.status_bar(ui, &phase, &room));
        // The lists have the background of a text field, like in other desktop programs.
        let list = Frame::new()
            .fill(ctx.style().visuals.extreme_bg_color)
            .inner_margin(Margin::same(6));
        egui::TopBottomPanel::bottom("log")
            .resizable(true)
            .default_height(170.0)
            .height_range(90.0..=400.0)
            .frame(list)
            .show(ctx, |ui| {
                let mut chats = self.shared.chats.lock().unwrap();
                chats.ui(ui, &self.shared, online.then_some(&room));
            });
        if online {
            egui::SidePanel::left("tree")
                .resizable(true)
                .default_width(400.0)
                .width_range(200.0..=ctx.screen_rect().width() - 220.0)
                .frame(list)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .show(ui, |ui| self.tree(ui, &room));
                });
        }
        egui::CentralPanel::default()
            .frame(list.inner_margin(Margin::same(14)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        if online {
                            self.banner.show(ui, &self.shared, &room);
                            self.info(ui, &room);
                        } else {
                            self.welcome(ui, &phase);
                        }
                    });
            });

        match &phase {
            // One question at a time.
            _ if self.link_question.is_some() => self.link_dialog(ctx, &phase, &room),
            Phase::AskTrust {
                options,
                fingerprint,
            } => self.trust_dialog(ctx, options, fingerprint),
            Phase::Offline { error } if self.show_connect => {
                let error = error.as_deref().map(lang::of_server);
                self.connect_dialog(ctx, error.as_deref(), false)
            }
            Phase::Connecting if self.show_connect => self.connect_dialog(ctx, None, true),
            _ => {}
        }
        if self.show_settings {
            let mut open = true;
            let size = Vec2::new(440.0, 640.0);
            crate::window::show(ctx, later("Settings"), size, &mut open, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.settings_panel(ui));
            });
            self.show_settings = open;
        }
        if online {
            self.admin.ts3_view = self.settings.ts3_rights;
            self.admin.show(ctx, &self.shared, &room, &mut self.badges);
            self.settings.ts3_rights = self.admin.ts3_view;
            self.profiles.show(ctx, &self.shared, &room);
            self.banner.window(ctx, &self.shared, &room);
        }
        self.pokes(ctx);
        if self.licenses.open {
            let mut open = true;
            let size = Vec2::new(720.0, 600.0);
            crate::window::show(ctx, later("Licenses"), size, &mut open, |ui| {
                self.licenses.ui(ui)
            });
            self.licenses.open = open;
        }
        if self.show_about {
            self.about_dialog(ctx);
        }
        self.dropped_file(ctx, online.then_some(&room));
        let changes = self
            .identity_ui
            .show(ctx, &self.identity, &self.shared, idle);
        if let Some(identity) = changes.identity {
            self.identity = Ok(identity);
        }
        if let Some(backed_up) = changes.backed_up {
            self.settings.identity_backed_up = backed_up;
        }
        self.apply_settings(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.settings != self.saved {
            self.save();
        }
        self.controller.shutdown();
    }
}

/// A fingerprint in lines of 16 characters, easier to compare.
fn grouped(hex: &str) -> String {
    let lines: Vec<String> = hex
        .as_bytes()
        .chunks(16)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    lines.join("\n")
}

/// Enough to tell people with the same nickname apart.
fn short_uid(uid: &str) -> String {
    uid.chars().take(16).collect()
}

pub fn open_folder(path: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(path).spawn()?;
    Ok(())
}

pub fn dialog(ctx: &egui::Context, id: &'static str) -> egui::Modal {
    let frame = Frame::window(&ctx.style());
    egui::Modal::new(id.into()).frame(frame)
}

/// Why the server lets nobody hear us now, whatever our own microphone does.
fn silenced(room: &Room) -> Option<String> {
    let me = room.me().filter(|me| !me.can_talk)?;
    Some(match room.server_mutes.contains_key(&me.id) {
        true => tf(
            "You are muted for everybody{}",
            &[&because(&room.mute_reason)],
        ),
        false => tr("You may not talk in this channel").into(),
    })
}

/// A button of the tool bar. `off` keeps the button pressed and crosses sounds out.
fn tool(ui: &mut egui::Ui, icon: Icon, enabled: bool, off: bool, text: &str) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    let colors = palette(ui);
    let style = ui.style().interact(&response);
    if off {
        ui.painter().rect_filled(rect, 5.0, colors.off);
    } else if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 5.0, style.bg_fill);
    }
    let color = if enabled {
        colors.icon
    } else {
        colors.dim.gamma_multiply(0.45)
    };
    let slash = (off && icon != Icon::Away).then_some(colors.error);
    icons::paint(ui.painter(), rect.shrink(6.0), icon, color, slash);
    response.on_hover_text(text)
}

/// The keys held with the click of this frame. On Windows the click knows them even when the
/// state of the frame does not yet (seen with Ctrl in Windows Sandbox).
fn click_modifiers(input: &egui::InputState) -> egui::Modifiers {
    let click = input.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton {
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers,
            ..
        } => Some(*modifiers),
        _ => None,
    });
    let modifiers = click.unwrap_or_default();
    egui::Modifiers {
        alt: modifiers.alt || input.modifiers.alt,
        ctrl: modifiers.ctrl || input.modifiers.ctrl,
        shift: modifiers.shift || input.modifiers.shift,
        mac_cmd: modifiers.mac_cmd || input.modifiers.mac_cmd,
        command: modifiers.command || input.modifiers.command,
    }
}

/// A row of the tree, for finding what is under the pointer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Channel(ChannelId),
    /// A user, in this channel.
    User(ChannelId),
}

/// Where a dragged thing would land.
enum Mark {
    Frame(Rect),
    /// A line at this height.
    Line(f32),
}

/// The bottom of the channel in row `i` with all that is inside it.
fn below_all_of(room: &Room, rows: &[(Rect, Hit)], i: usize) -> f32 {
    let Hit::Channel(top) = rows[i].1 else {
        return rows[i].0.bottom();
    };
    let inside = |mut channel: ChannelId| {
        while let Some(c) = room.channel(channel) {
            if c.id == top {
                return true;
            }
            channel = c.parent;
        }
        false
    };
    let rest = rows[i + 1..].iter().take_while(|(_, hit)| match hit {
        Hit::Channel(c) | Hit::User(c) => inside(*c),
    });
    rest.last().unwrap_or(&rows[i]).0.bottom()
}

/// The name of what is dragged, beside the pointer.
fn dragged_label(ctx: &egui::Context, pointer: egui::Pos2, text: &str) {
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("dragged"));
    let painter = ctx.layer_painter(layer);
    let visuals = ctx.style().visuals.clone();
    let galley = painter.layout_no_wrap(
        text.to_string(),
        FontId::proportional(13.0),
        visuals.text_color(),
    );
    let at = pointer + Vec2::new(16.0, 10.0);
    let rect = Rect::from_min_size(at, galley.size()).expand2(Vec2::new(8.0, 4.0));
    painter.rect_filled(rect, 4.0, visuals.window_fill);
    let stroke = visuals.window_stroke;
    painter.rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
    painter.galley(at, galley, visuals.text_color());
}

/// Width of the icon of a group in the tree, with the gap.
const BADGE: f32 = 20.0;

struct Row<'a> {
    indent: f32,
    text: &'a str,
    bold: bool,
    selected: bool,
    /// Icons after the text. Those for sound are crossed out.
    marks: &'a [Icon],
    /// Small text behind the icons.
    note: &'a str,
    /// Room to leave free at the right end.
    right: f32,
}

/// One line of the server tree, clickable over its full width.
fn tree_row(
    ui: &mut egui::Ui,
    row: Row,
    paint_icon: impl FnOnce(&egui::Painter, Rect),
) -> egui::Response {
    let size = Vec2::new(ui.available_width(), 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response.widget_info(|| {
        let kind = egui::WidgetType::SelectableLabel;
        egui::WidgetInfo::selected(kind, true, row.selected, row.text)
    });
    let painter = ui.painter_at(rect);
    let colors = palette(ui);
    // As the active entry in TacAM's control panel: a lighter row with a red bar.
    if row.selected {
        painter.rect_filled(rect, 4.0, colors.row_selected);
        let bar = Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height()));
        painter.rect_filled(bar, 1.5, colors.accent);
    } else if response.hovered() {
        painter.rect_filled(rect, 4.0, colors.row_hovered);
    }
    let left = rect.left_center() + Vec2::new(4.0 + row.indent, 0.0);
    let square = |x: f32| Rect::from_center_size(left + Vec2::new(x, 1.0), Vec2::splat(15.0));
    paint_icon(&painter, square(7.5));
    let font = if row.bold {
        bold(14.0)
    } else {
        FontId::proportional(14.0)
    };
    let at = left + Vec2::new(22.0, 0.0);
    let end = rect.right() - 6.0 - row.right;
    let color = ui.visuals().text_color();
    let mut job = egui::text::LayoutJob::simple_singleline(row.text.into(), font, color);
    let space = end - at.x - row.marks.len() as f32 * 20.0;
    job.wrap = egui::text::TextWrapping::truncate_at_width(space.max(0.0));
    let galley = painter.layout_job(job);
    let text = Align2::LEFT_CENTER.anchor_size(at, galley.size());
    painter.galley(text.min, galley, color);
    for (i, icon) in row.marks.iter().enumerate() {
        let x = text.right() - left.x + 16.0 + i as f32 * 20.0;
        let is_sound = matches!(icon, Icon::Microphone | Icon::Speaker);
        let slash = is_sound.then_some(colors.error);
        icons::paint(&painter, square(x), *icon, colors.dim, slash);
    }
    let x = text.right() + 10.0 + row.marks.len() as f32 * 20.0;
    let at = egui::pos2(x, rect.center().y);
    let font = FontId::proportional(13.0);
    let free = Rect::everything_left_of(end).intersect(rect);
    let painter = painter.with_clip_rect(free);
    painter.text(at, Align2::LEFT_CENTER, row.note, font, colors.dim);
    response
}

fn paint_spacer(ui: &egui::Ui, rect: Rect, spacer: Spacer) {
    let font = FontId::proportional(14.0);
    let painter = ui.painter_at(rect);
    let inner = rect.shrink2(Vec2::new(6.0, 0.0));
    let (at, align, text) = match spacer {
        Spacer::Left(t) => (inner.left_center(), Align2::LEFT_CENTER, t.to_string()),
        Spacer::Center(t) => (inner.center(), Align2::CENTER_CENTER, t.to_string()),
        Spacer::Right(t) => (inner.right_center(), Align2::RIGHT_CENTER, t.to_string()),
        Spacer::Fill(t) => {
            let width = painter
                .layout_no_wrap(t.into(), font.clone(), palette(ui).dim)
                .size()
                .x;
            let count = if width >= 1.0 {
                (inner.width() / width).ceil() as usize
            } else {
                0
            };
            (inner.left_center(), Align2::LEFT_CENTER, t.repeat(count))
        }
    };
    painter.text(at, align, text, font, palette(ui).dim);
}

fn title(ui: &mut egui::Ui, text: &str, kind: &str) {
    name(ui, text, kind);
    ui.separator();
}

fn name(ui: &mut egui::Ui, text: &str, kind: &str) {
    ui.label(RichText::new(kind).color(palette(ui).dim));
    ui.label(RichText::new(text).font(bold(20.0)));
}

/// Lines of facts sit close together, like in TeamSpeak 3, not as far apart as buttons.
pub const FACT_ROW: f32 = 16.0;

fn facts(ui: &mut egui::Ui, facts: &[(&str, String)]) {
    egui::Grid::new("facts")
        .num_columns(2)
        .spacing([14.0, 4.0])
        .min_row_height(FACT_ROW)
        .show(ui, |ui| {
            for (name, value) in facts {
                ui.label(RichText::new(*name).color(palette(ui).dim));
                // In a grid text does not wrap by itself.
                ui.add(egui::Label::new(value).wrap());
                ui.end_row();
            }
        });
}

/// The microphone level; with `marker` also the draggable threshold.
fn level_meter(ui: &mut egui::Ui, shared: &Shared, threshold_db: &mut f32, marker: bool) {
    const LOW: f32 = -70.0;
    let colors = palette(ui);
    let sense = if marker {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let width = if marker { ui.available_width() } else { 120.0 };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 12.0), sense);
    let x_of = |db: f32| egui::remap_clamp(db, LOW..=0.0, rect.x_range());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, ui.visuals().widgets.inactive.bg_fill);
    let mut filled = rect;
    filled.set_right(x_of(shared.level_db.get()));
    let color = if shared.sending.load(Relaxed) {
        colors.good
    } else {
        colors.dim
    };
    painter.rect_filled(filled, 3.0, color);
    if marker {
        if let Some(pos) = response.interact_pointer_pos() {
            *threshold_db = egui::remap_clamp(pos.x, rect.x_range(), LOW..=0.0).round();
        }
        let x = x_of(*threshold_db);
        painter.vline(x, rect.y_range(), Stroke::new(3.0_f32, colors.warning));
        response.on_hover_text(tr("Voice above the marker is sent"));
    }
}

fn volume_slider(ui: &mut egui::Ui, volume: &mut f32) -> egui::Response {
    let slider = egui::Slider::new(volume, 0.0..=2.0)
        .step_by(0.01)
        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
        .custom_parser(|t| {
            let number = t.trim_end_matches([' ', '%']).parse::<f64>();
            number.ok().map(|v| v / 100.0)
        });
    ui.add(slider)
}

/// A label of fixed width, so the controls behind it line up.
fn setting_label(ui: &mut egui::Ui, text: &str) {
    let layout = Layout::left_to_right(Align::Center);
    ui.allocate_ui_with_layout(Vec2::new(80.0, 24.0), layout, |ui| {
        ui.set_min_width(80.0);
        ui.label(text);
    });
}

fn device_choice(ui: &mut egui::Ui, label: &str, names: &[String], choice: &mut Option<String>) {
    ui.horizontal(|ui| {
        setting_label(ui, label);
        egui::ComboBox::from_id_salt(label)
            .width(ui.available_width() - 10.0)
            .truncate()
            .selected_text(choice.as_deref().unwrap_or(tr("System default")))
            .show_ui(ui, |ui| {
                ui.selectable_value(choice, None, tr("System default"));
                for name in names {
                    ui.selectable_value(choice, Some(name.clone()), name);
                }
            });
    });
}

/// A menu of the menu bar that can be greyed out. Not with `add_enabled_ui`: that is a bar of its
/// own for egui, so the menus would not follow the mouse from one to the other.
fn bar_menu(ui: &mut egui::Ui, enabled: bool, title: &str, contents: impl FnOnce(&mut egui::Ui)) {
    if enabled {
        ui.menu_button(title, contents);
        return;
    }
    let button = ui.add_enabled(false, egui::Button::new(title));
    // It was open when the connection ended: do not open it again with the next one.
    let bar = egui::menu::BarState::load(ui.ctx(), ui.id());
    if bar.as_ref().is_some_and(|open| open.id == button.id) {
        egui::menu::BarState::default().store(ui.ctx(), ui.id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens a menu with a click, then only moves the mouse over the others.
    #[test]
    fn menus_follow_the_mouse() {
        let ctx = egui::Context::default();
        let titles = ["Connection", "Server", "Self"];
        let frame = |events: Vec<egui::Event>, online: bool| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let (mut open, mut places) = (None, Vec::new());
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::menu::bar(ui, |ui| {
                        for title in titles {
                            let left = ui.cursor().left();
                            let enabled = online || title != "Server";
                            bar_menu(ui, enabled, title, |ui| {
                                ui.label("x");
                                open = Some(title);
                            });
                            places.push(egui::pos2(left + 8.0, ui.max_rect().center().y));
                        }
                    });
                });
            });
            (open, places)
        };
        let (_, places) = frame(Vec::new(), true);
        let move_to = |i: usize| vec![egui::Event::PointerMoved(places[i])];
        let press = |pressed| egui::Event::PointerButton {
            pos: places[0],
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(move_to(0), true);
        frame(vec![press(true)], true);
        frame(vec![press(false)], true);
        assert_eq!(frame(Vec::new(), true).0, Some("Connection"));
        for i in [1, 2, 1, 0, 1] {
            frame(move_to(i), true);
            frame(Vec::new(), true);
            assert_eq!(frame(Vec::new(), true).0, Some(titles[i]));
        }
        // Grey when the connection ends, and closed when it is back.
        assert_eq!(frame(Vec::new(), false).0, None);
        frame(vec![egui::Event::PointerGone], true);
        assert_eq!(frame(Vec::new(), true).0, None);
    }

    #[test]
    fn a_click_brings_its_own_keys() {
        let modifiers = |click: egui::Modifiers, held: egui::Modifiers| {
            let raw = egui::RawInput {
                modifiers: held,
                events: vec![egui::Event::PointerButton {
                    pos: egui::pos2(1.0, 1.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: click,
                }],
                ..egui::RawInput::default()
            };
            let ctx = egui::Context::default();
            let mut got = egui::Modifiers::NONE;
            let _ = ctx.run(raw, |ctx| got = ctx.input(click_modifiers));
            got
        };
        let none = egui::Modifiers::NONE;
        assert!(modifiers(egui::Modifiers::CTRL, none).ctrl, "as on Windows");
        assert!(modifiers(none, egui::Modifiers::SHIFT).shift, "as on Linux");
        assert_eq!(modifiers(none, none), none);
    }

    #[test]
    fn channels_can_be_double_clicked_one_after_the_other() {
        let mut clicks = Clicks::default();
        let delay = 0.5;
        let (one, two, three) = (
            Selection::Channel(1),
            Selection::Channel(2),
            Selection::Channel(3),
        );
        // 100 ms within a double click, 400 ms to the next: egui counted the third and fourth
        // click as a triple click.
        assert!(!clicks.click(one, 0.0, delay));
        assert!(clicks.click(one, 0.1, delay));
        assert!(!clicks.click(two, 0.5, delay));
        assert!(clicks.click(two, 0.6, delay));
        assert!(!clicks.click(three, 1.0, delay));
        assert!(clicks.click(three, 1.1, delay));
    }

    #[test]
    fn a_double_click_needs_the_same_entry_in_time() {
        let mut clicks = Clicks::default();
        let delay = 0.5;
        assert!(!clicks.click(Selection::Channel(1), 0.0, delay));
        assert!(
            !clicks.click(Selection::Channel(2), 0.1, delay),
            "another channel"
        );
        assert!(!clicks.click(Selection::Channel(2), 0.7, delay), "too late");
        assert!(clicks.click(Selection::Channel(2), 0.8, delay));
        assert!(
            !clicks.click(Selection::Channel(2), 0.9, delay),
            "a third click starts anew"
        );
        assert!(!clicks.click(Selection::User(1), 2.0, delay));
        assert!(
            !clicks.click(Selection::Channel(1), 2.1, delay),
            "a user is not a channel"
        );
    }
}
