//! What happened and what was written, in tabs: the server with its events, the channel and
//! one for each person. Only in memory; it is gone when the program ends.

use std::collections::VecDeque;

use eframe::egui::{self, Align, Key, Layout, RichText, TextEdit, Ui, Vec2};
use voxden_core::room::Room;
use voxden_proto::{ChatTo, ClientMsg, ServerMsg, Uid, UserId, MAX_CHAT_CHARS};

use crate::{controller::Shared, theme::palette};

const MAX_LINES: usize = 500;
/// The ones nobody wrote in for the longest time are closed first.
const MAX_PEOPLE: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Good,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Server,
    Channel,
    /// By identity, so it goes on when the person connects again.
    Person(Uid),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Content {
    Event(LogKind),
    /// Who wrote it, and whether that was this user.
    Message {
        nick: String,
        mine: bool,
    },
}

#[derive(Debug, Clone)]
struct Line {
    time: String,
    content: Content,
    text: String,
}

#[derive(Default)]
struct Lines {
    lines: VecDeque<Line>,
    unread: bool,
    /// Typed but not sent. Each tab has its own, so nothing goes to the wrong people.
    draft: String,
}

impl Lines {
    fn add(&mut self, content: Content, text: String) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(Line {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            content,
            text,
        });
    }
}

struct Person {
    uid: Uid,
    nick: String,
    lines: Lines,
}

pub struct Poke {
    pub uid: Uid,
    pub nick: String,
    pub time: String,
    pub text: String,
}

/// Why a program muted the user for everybody.
pub struct Muted {
    pub by: String,
    pub time: String,
    pub reason: String,
}

#[derive(Default)]
pub struct Chats {
    server: Lines,
    channel: Lines,
    /// In the order of their tabs.
    people: Vec<Person>,
    open: Tab,
    focus: bool,
    /// Not seen by the user yet.
    pub pokes: Vec<Poke>,
    /// Not seen either; gone by itself as soon as the user may talk.
    pub muted: Option<Muted>,
}

impl Chats {
    pub fn log(&mut self, kind: LogKind, text: String) {
        self.server.add(Content::Event(kind), text);
    }

    /// Another server: what was written there does not belong here.
    pub fn forget_messages(&mut self) {
        self.channel = Lines::default();
        self.people.clear();
        self.pokes.clear();
        self.muted = None;
        self.open = Tab::Server;
    }

    /// A line in the tab of the channel, so it is clear who could read what.
    pub fn now_in(&mut self, channel: &str) {
        let text = format!("You are in \"{channel}\"");
        if self.channel.lines.back().map(|l| &l.text) != Some(&text) {
            self.channel.add(Content::Event(LogKind::Info), text);
        }
    }

    /// In the tab of the channel too: it is about what is written there.
    pub fn api_reads(&mut self, reads: bool) {
        let text = match reads {
            true => "A program of this server can read messages in channels",
            false => "Programs can no longer read messages in channels",
        };
        self.channel.add(Content::Event(LogKind::Info), text.into());
    }

    fn lines(&mut self, tab: &Tab) -> Option<&mut Lines> {
        match tab {
            Tab::Server => Some(&mut self.server),
            Tab::Channel => Some(&mut self.channel),
            Tab::Person(uid) => {
                let person = self.people.iter_mut().find(|p| p.uid == *uid);
                person.map(|p| &mut p.lines)
            }
        }
    }

    fn person(&mut self, uid: &Uid, nick: &str) -> &mut Lines {
        let at = match self.people.iter().position(|p| p.uid == *uid) {
            Some(at) => at,
            None => {
                if self.people.len() == MAX_PEOPLE {
                    let open = &self.open;
                    let oldest = (0..self.people.len())
                        .filter(|i| *open != Tab::Person(self.people[*i].uid.clone()))
                        .min_by_key(|i| {
                            let last = self.people[*i].lines.lines.back();
                            last.map(|l| l.time.clone())
                        });
                    self.people.remove(oldest.unwrap_or(0));
                }
                self.people.push(Person {
                    uid: uid.clone(),
                    nick: String::new(),
                    lines: Lines::default(),
                });
                self.people.len() - 1
            }
        };
        self.people[at].nick = nick.into();
        &mut self.people[at].lines
    }

    pub fn open_person(&mut self, uid: &Uid, nick: &str) {
        self.person(uid, nick);
        self.show(Tab::Person(uid.clone()));
        self.focus = true;
    }

    fn show(&mut self, tab: Tab) {
        if let Some(lines) = self.lines(&tab) {
            lines.unread = false;
            self.open = tab;
        }
    }

    fn close(&mut self, uid: &Uid) {
        self.people.retain(|p| p.uid != *uid);
        if self.open == Tab::Person(uid.clone()) {
            self.open = Tab::Server;
        }
    }

    /// Takes over what the server says about messages. Returns whether somebody else wrote.
    pub fn receive(&mut self, room: &Room, msg: ServerMsg) -> bool {
        match msg {
            ServerMsg::Said { from, to, text } => {
                let Some(sender) = room.user(from) else {
                    return false;
                };
                let mine = from == room.my_id;
                let Some(tab) = self.tab(room, from, to) else {
                    return false;
                };
                let nick = sender.nick.clone();
                let is_open = tab == self.open;
                if let Some(lines) = self.lines(&tab) {
                    lines.add(Content::Message { nick, mine }, text);
                    lines.unread |= !mine && !is_open;
                }
                !mine
            }
            ServerMsg::NotSaid { to, why } => {
                let text = format!("Not sent: {why}");
                let tab = self.tab(room, room.my_id, to);
                // The other one may be gone, but then that tab is most likely still open.
                let tab = tab.unwrap_or_else(|| self.open.clone());
                if let Some(lines) = self.lines(&tab) {
                    lines.add(Content::Event(LogKind::Error), text);
                }
                false
            }
            ServerMsg::Poked { from, text } => {
                let Some(sender) = room.user(from) else {
                    return false;
                };
                let nick = &sender.nick;
                let because = if text.is_empty() { "" } else { ": " };
                self.log(
                    LogKind::Good,
                    format!("\"{nick}\" poked you{because}{text}"),
                );
                self.pokes.push(Poke {
                    uid: sender.uid.clone(),
                    nick: nick.clone(),
                    time: chrono::Local::now().format("%H:%M").to_string(),
                    text,
                });
                true
            }
            _ => false,
        }
    }

    /// Before `msg` is applied to `room`. Returns whether there is something new to show.
    pub fn note_mute(&mut self, room: &Room, msg: &ServerMsg) -> bool {
        match msg {
            ServerMsg::ServerMute { id, by } if *id == room.my_id => {
                let by = by.as_ref().filter(|_| !room.mute_reason.is_empty());
                self.muted = by.map(|by| Muted {
                    by: by.clone(),
                    time: chrono::Local::now().format("%H:%M").to_string(),
                    reason: room.mute_reason.clone(),
                });
                self.muted.is_some()
            }
            ServerMsg::UserChanged(me) if me.id == room.my_id && me.can_talk => {
                self.muted = None;
                false
            }
            _ => false,
        }
    }

    /// Where a message belongs; for one to a single user that is the tab of the other one.
    fn tab(&mut self, room: &Room, from: UserId, to: ChatTo) -> Option<Tab> {
        Some(match to {
            ChatTo::Server => Tab::Server,
            ChatTo::Channel => Tab::Channel,
            ChatTo::User(to) => {
                let other = room.user(if from == room.my_id { to } else { from })?;
                self.person(&other.uid, &other.nick);
                Tab::Person(other.uid.clone())
            }
        })
    }

    /// Who gets what is typed in the open tab, or why nobody does.
    fn receiver(&self, room: Option<&Room>) -> Result<ChatTo, &'static str> {
        let room = room.ok_or("Not connected")?;
        if !room.has_chat() {
            return Err(TOO_OLD);
        }
        match &self.open {
            Tab::Server if room.can("b_client_server_textmessage_send") => Ok(ChatTo::Server),
            Tab::Server => Err("You may not write to the whole server"),
            Tab::Channel if room.can("b_client_channel_textmessage_send") => Ok(ChatTo::Channel),
            Tab::Channel => Err("You may not write to this channel"),
            Tab::Person(uid) => {
                let mut same = room.users.iter().filter(|u| u.uid == *uid);
                let found = same.find(|u| u.id != room.my_id);
                let user = found.ok_or("This user is not connected")?;
                if room.cannot_chat.contains(&user.id) {
                    return Err(OLD_CLIENT);
                }
                Ok(ChatTo::User(user.id))
            }
        }
    }

    /// The lower part of the window. `room` only while connected.
    pub fn ui(&mut self, ui: &mut Ui, shared: &Shared, room: Option<&Room>) {
        self.tabs(ui, room);
        ui.add_space(2.0);
        let receiver = self.receiver(room);
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.input(ui, shared, receiver);
            ui.add_space(2.0);
            let layout = Layout::top_down(Align::Min);
            ui.with_layout(layout, |ui| self.show_lines(ui, shared));
        });
    }

    fn tabs(&mut self, ui: &mut Ui, room: Option<&Room>) {
        let channel = room.and_then(|r| r.channel(r.me()?.channel));
        let mut tabs = vec![(Tab::Server, "Server".to_string(), self.server.unread)];
        let name = channel.map_or("Channel".into(), |c| format!("Channel: {}", c.name));
        tabs.push((Tab::Channel, name, self.channel.unread));
        let people = self.people.iter();
        tabs.extend(people.map(|p| (Tab::Person(p.uid.clone()), p.nick.clone(), p.lines.unread)));
        let mut clicked = None;
        let mut closed = None;
        let warning = palette(ui).warning;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
            for (tab, name, unread) in tabs {
                let mut text = RichText::new(name);
                if unread {
                    text = text.strong().color(warning);
                }
                let mut response = ui.selectable_label(self.open == tab, text);
                if unread {
                    response = response.on_hover_text("Unread messages");
                }
                if response.clicked() {
                    clicked = Some(tab.clone());
                }
                if let Tab::Person(uid) = &tab {
                    let close = egui::Button::new("×").small().frame(false);
                    let close = ui.add(close).on_hover_text("Close");
                    if close.clicked() || response.middle_clicked() {
                        closed = Some(uid.clone());
                    }
                }
            }
        });
        if let Some(tab) = clicked {
            self.show(tab);
            self.focus = true;
        }
        if let Some(uid) = closed {
            self.close(&uid);
        }
    }

    fn input(&mut self, ui: &mut Ui, shared: &Shared, receiver: Result<ChatTo, &str>) {
        let hint = match (&receiver, &self.open) {
            (Err(why), _) => why.to_string(),
            (_, Tab::Server) => "Write to everybody on the server".into(),
            (_, Tab::Channel) => "Write to the channel".into(),
            (_, Tab::Person(uid)) => {
                let person = self.people.iter().find(|p| p.uid == *uid);
                format!("Write to {}", person.map_or("", |p| p.nick.as_str()))
            }
        };
        let open = self.open.clone();
        let focus = std::mem::take(&mut self.focus) && receiver.is_ok();
        let Some(Lines { draft, .. }) = self.lines(&open) else {
            return;
        };
        let edit = TextEdit::singleline(draft)
            .id(egui::Id::new(format!("chat {open:?}")))
            .hint_text(hint)
            .char_limit(MAX_CHAT_CHARS)
            .desired_width(f32::INFINITY)
            .margin(Vec2::new(6.0, 4.0));
        let field = ui.add_enabled(receiver.is_ok(), edit);
        if focus {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Ok(to) = receiver {
                let text = std::mem::take(draft);
                if !text.trim().is_empty() {
                    shared.send(ClientMsg::Say { to, text });
                }
            }
            field.request_focus();
        }
    }

    fn show_lines(&mut self, ui: &mut Ui, shared: &Shared) {
        let colors = palette(ui);
        let open = self.open.clone();
        let Some(lines) = self.lines(&open) else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt(format!("{open:?}"))
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 0.0;
                for line in &lines.lines {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&line.time).color(colors.dim));
                        match &line.content {
                            Content::Event(kind) => {
                                let text = RichText::new(&line.text);
                                ui.label(match kind {
                                    LogKind::Info => text,
                                    LogKind::Good => text.color(colors.good),
                                    LogKind::Error => text.color(colors.error),
                                });
                            }
                            Content::Message { nick, mine } => {
                                let color = if *mine { colors.dim } else { colors.icon };
                                ui.label(RichText::new(format!("{nick}:")).strong().color(color));
                                message(ui, shared, &line.text);
                            }
                        }
                    });
                }
            });
    }
}

pub const TOO_OLD: &str = "The server is too old for this";
pub const OLD_CLIENT: &str = "This user has an old version that cannot show messages";

fn message(ui: &mut Ui, shared: &Shared, text: &str) {
    ui.spacing_mut().item_spacing.x = 0.0;
    for (part, is_link) in parts(text) {
        if !is_link {
            ui.label(part);
        } else if ui.link(part).clicked() {
            if crate::link::is_link(part) {
                *shared.link.lock().unwrap() = Some(part.to_string());
                ui.ctx().request_repaint();
            } else {
                open_link(part);
            }
        }
    }
}

/// Splits a text into addresses that can be clicked and the rest.
fn parts(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    for word in text.split_inclusive(' ') {
        let start = at;
        at += word.len();
        let word = word.trim_end();
        let skipped = word.len() - word.trim_start_matches(['(', '<', '"', '\'']).len();
        let link = word[skipped..].trim_end_matches(|c| ".,;:!?)>\"'".contains(c));
        if is_web(link) || crate::link::is_link(link) {
            let start = start + skipped;
            if plain < start {
                parts.push((&text[plain..start], false));
            }
            parts.push((link, true));
            plain = start + link.len();
        }
    }
    if plain < text.len() {
        parts.push((&text[plain..], false));
    }
    parts
}

fn is_web(link: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        let start = link.get(..scheme.len());
        start.is_some_and(|s| s.eq_ignore_ascii_case(scheme)) && link.len() > scheme.len()
    })
}

/// In the browser. Only for addresses that `is_web` accepts: others could start programs.
pub fn open_link(link: &str) {
    if !is_web(link) {
        return;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, link) = (wide("open"), wide(link));
        let none = std::ptr::null;
        // SAFETY: both texts end with 0 and live until the call returns.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                link.as_ptr(),
                none(),
                none(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    if let Ok(mut child) = std::process::Command::new("xdg-open").arg(link).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::User;

    #[test]
    fn links() {
        let links = |text| {
            let parts = parts(text);
            let whole: String = parts.iter().map(|(p, _)| *p).collect();
            assert_eq!(whole, text, "nothing is lost");
            let links = parts.into_iter().filter(|(_, l)| *l).map(|(p, _)| p);
            links.collect::<Vec<_>>()
        };
        assert_eq!(
            links("see https://a.example/x?y=1, (http://b.example) or HTTPS://C.example!"),
            [
                "https://a.example/x?y=1",
                "http://b.example",
                "HTTPS://C.example"
            ]
        );
        assert_eq!(links("https://a.example"), ["https://a.example"]);
        assert_eq!(links("Join voxden://a/1/B%20c."), ["voxden://a/1/B%20c"]);
        for text in [
            "",
            " ",
            "file:///etc/passwd",
            "https://",
            "ä http:/x",
            "javascript:x",
        ] {
            assert!(links(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_mute_is_shown_until_it_is_over() {
        let (mut chats, mut room) = (Chats::default(), room());
        let mute = |by: Option<&str>| ServerMsg::ServerMute {
            id: 1,
            by: by.map(String::from),
        };
        assert!(!chats.note_mute(&room, &mute(Some("Cup"))), "no reason");
        room.mute_reason = "Match is live".into();
        let of_ann = ServerMsg::ServerMute {
            id: 2,
            by: Some("Cup".into()),
        };
        assert!(!chats.note_mute(&room, &of_ann));
        let may_talk = |can_talk| {
            ServerMsg::UserChanged(User {
                can_talk,
                ..room.me().unwrap().clone()
            })
        };
        for (end, name) in [(may_talk(true), "a timeout"), (mute(None), "the end")] {
            assert!(chats.note_mute(&room, &mute(Some("Cup"))));
            chats.note_mute(&room, &may_talk(false));
            assert_eq!(chats.muted.as_ref().unwrap().reason, "Match is live");
            assert!(!chats.note_mute(&room, &end));
            assert!(chats.muted.is_none(), "{name}");
        }
    }

    fn room() -> Room {
        let user = |id, nick: &str| User {
            id,
            uid: nick.to_lowercase(),
            nick: nick.into(),
            channel: 1,
            ..User::default()
        };
        Room {
            my_id: 1,
            protocol: 3,
            users: vec![user(1, "Me"), user(2, "Ann")],
            ..Room::default()
        }
    }

    fn said(from: UserId, to: ChatTo) -> ServerMsg {
        let text = "hi".into();
        ServerMsg::Said { from, to, text }
    }

    #[test]
    fn messages_go_to_their_tabs() {
        let mut chats = Chats::default();
        let room = room();
        let ann = Tab::Person("ann".into());
        assert!(chats.receive(&room, said(2, ChatTo::User(1))));
        assert!(!chats.receive(&room, said(1, ChatTo::User(2))));
        assert_eq!(chats.people.len(), 1, "both sides in one tab");
        assert_eq!(chats.lines(&ann).unwrap().lines.len(), 2);
        assert!(chats.lines(&ann).unwrap().unread);
        assert_eq!(chats.open, Tab::Server, "nothing opens by itself");
        chats.show(ann.clone());
        assert!(!chats.lines(&ann).unwrap().unread);
        chats.receive(&room, said(2, ChatTo::User(1)));
        assert!(!chats.lines(&ann).unwrap().unread, "already looking at it");

        chats.receive(&room, said(1, ChatTo::Channel));
        assert!(!chats.channel.unread, "own messages are read");
        chats.receive(&room, said(2, ChatTo::Channel));
        assert!(chats.channel.unread);
        assert!(!chats.receive(&room, said(9, ChatTo::Channel)), "unknown");

        assert_eq!(chats.receiver(Some(&room)), Ok(ChatTo::User(2)));
        assert!(chats.receiver(None).is_err());
        let mut old = room.clone();
        old.protocol = 2;
        assert_eq!(chats.receiver(Some(&old)), Err(TOO_OLD));
        let mut alone = room.clone();
        alone.users.pop();
        assert!(chats.receiver(Some(&alone)).is_err());

        chats.close(&"ann".into());
        assert_eq!((chats.people.len(), &chats.open), (0, &Tab::Server));
    }

    #[test]
    fn only_so_many_are_kept() {
        let mut chats = Chats::default();
        for i in 0..MAX_PEOPLE + 5 {
            chats.open_person(&i.to_string(), "x");
        }
        assert_eq!(chats.people.len(), MAX_PEOPLE);
        for _ in 0..MAX_LINES + 5 {
            chats.log(LogKind::Info, "x".into());
        }
        assert_eq!(chats.server.lines.len(), MAX_LINES);
    }
}
