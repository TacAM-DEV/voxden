//! State shared by the window, the network task and the audio threads.

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::Duration,
};

use eframe::egui;
use voxden_core::{
    net::{connect, ConnectError, ConnectOptions, Event, Session},
    playback::Mixer,
    room::Room,
};
use voxden_proto::ServerMsg;

use crate::settings::{Settings, TalkMode};

#[derive(Debug, Clone)]
pub enum Phase {
    Offline {
        error: Option<String>,
    },
    Connecting,
    /// Unknown or changed certificate: the user has to decide.
    AskTrust {
        options: ConnectOptions,
        fingerprint: String,
    },
    Online,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Good,
    Error,
}

pub struct LogLine {
    pub time: String,
    pub kind: LogKind,
    pub text: String,
}

const MAX_LOG_LINES: usize = 500;

#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Relaxed);
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
}

pub struct Shared {
    pub phase: Mutex<Phase>,
    pub room: Mutex<Room>,
    pub session: Mutex<Option<Session>>,
    /// What happened, for the lower part of the window.
    pub log: Mutex<VecDeque<LogLine>>,
    pub mixer: Mutex<Mixer>,
    /// What the audio threads use; the window replaces it on every change.
    pub settings: Mutex<Settings>,
    pub muted: AtomicBool,
    pub deafened: AtomicBool,
    /// The talk button in the window is held down.
    pub talk_button: AtomicBool,
    /// The hotkey for talking is held down.
    pub talk_key: AtomicBool,
    /// A new hotkey is being chosen, so ignore them all.
    pub recording: AtomicBool,
    /// The user types into a text field of the window, so only talking may react to keys.
    pub typing: AtomicBool,
    /// Changed by a hotkey; the window takes it over into its settings.
    pub new_talk_mode: Mutex<Option<TalkMode>>,

    // Written by the audio threads for display.
    pub sending: AtomicBool,
    pub level_db: AtomicF32,
    pub input_error: Mutex<Option<String>>,
    pub output_error: Mutex<Option<String>>,
}

impl Shared {
    pub fn new(settings: Settings) -> Arc<Self> {
        let level_db = AtomicF32::default();
        level_db.set(-100.0);
        Arc::new(Self {
            phase: Mutex::new(Phase::Offline { error: None }),
            room: Mutex::default(),
            session: Mutex::default(),
            log: Mutex::default(),
            mixer: Mutex::default(),
            settings: Mutex::new(settings),
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            talk_button: AtomicBool::new(false),
            talk_key: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            typing: AtomicBool::new(false),
            new_talk_mode: Mutex::default(),
            sending: AtomicBool::new(false),
            level_db,
            input_error: Mutex::default(),
            output_error: Mutex::default(),
        })
    }

    pub fn is_online(&self) -> bool {
        self.session.lock().unwrap().is_some()
    }

    pub fn set_status(&self, muted: bool, deafened: bool) {
        self.muted.store(muted, Relaxed);
        self.deafened.store(deafened, Relaxed);
        if let Some(session) = &*self.session.lock().unwrap() {
            session.set_status(muted, deafened);
        }
    }

    pub fn log(&self, kind: LogKind, text: impl Into<String>) {
        let mut log = self.log.lock().unwrap();
        if log.len() == MAX_LOG_LINES {
            log.pop_front();
        }
        log.push_back(LogLine {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            kind,
            text: text.into(),
        });
    }

    fn handle_control(&self, msg: ServerMsg) {
        let mut room = self.room.lock().unwrap();
        let gone = match &msg {
            ServerMsg::UserLeft { id } | ServerMsg::UserMoved { id, .. } => Some(*id),
            _ => None,
        };
        if let Some(text) = describe(&room, &msg) {
            self.log(LogKind::Info, text);
        }
        room.apply(msg);
        if let Some(id) = gone {
            let mut mixer = self.mixer.lock().unwrap();
            if id == room.my_id {
                mixer.clear();
            } else {
                mixer.remove(id);
            }
        }
    }

    fn handle_voice(&self, packet: voxden_proto::VoicePacket) {
        let room = self.room.lock().unwrap();
        // Packets still on their way when somebody changes the channel must not be played.
        let here = room.me().map(|u| u.channel);
        let there = room
            .users
            .iter()
            .find(|u| u.id == packet.sender)
            .map(|u| u.channel);
        if here.is_some() && here == there {
            self.mixer.lock().unwrap().push(packet);
        }
    }
}

pub struct Controller {
    runtime: tokio::runtime::Runtime,
    pub shared: Arc<Shared>,
    ctx: egui::Context,
}

impl Controller {
    pub fn new(shared: Arc<Shared>, ctx: egui::Context) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        Ok(Self {
            runtime,
            shared,
            ctx,
        })
    }

    pub fn connect(&self, options: ConnectOptions) {
        *self.shared.phase.lock().unwrap() = Phase::Connecting;
        let text = format!("Connecting to {}", options.address);
        self.shared.log(LogKind::Info, text);
        let (shared, ctx) = (self.shared.clone(), self.ctx.clone());
        self.runtime.spawn(async move {
            let end = run_session(&shared, &ctx, options).await;
            *shared.session.lock().unwrap() = None;
            shared.mixer.lock().unwrap().clear();
            match &end {
                Phase::Offline { error: Some(e) } => shared.log(LogKind::Error, e.as_str()),
                Phase::Offline { error: None } => shared.log(LogKind::Info, "Disconnected"),
                _ => {}
            }
            *shared.phase.lock().unwrap() = end;
            ctx.request_repaint();
        });
    }

    pub fn disconnect(&self) {
        if let Some(session) = &*self.shared.session.lock().unwrap() {
            session.disconnect();
        }
    }

    /// Says goodbye, so the others see at once that we left.
    pub fn shutdown(&self) {
        if self.shared.is_online() {
            self.disconnect();
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Runs until the connection ends and returns what to show next.
async fn run_session(shared: &Shared, ctx: &egui::Context, options: ConnectOptions) -> Phase {
    let (session, room, mut events) = match connect(&options).await {
        Ok(connected) => connected,
        Err(ConnectError::Untrusted { fingerprint }) => {
            return Phase::AskTrust {
                options,
                fingerprint,
            };
        }
        Err(e) => {
            return Phase::Offline {
                error: Some(e.to_string()),
            }
        }
    };
    let text = format!("Connected to \"{}\"", room.server_name);
    shared.log(LogKind::Good, text);
    *shared.room.lock().unwrap() = room;
    *shared.session.lock().unwrap() = Some(session);
    // The choice from before the connection still applies.
    shared.set_status(shared.muted.load(Relaxed), shared.deafened.load(Relaxed));
    *shared.phase.lock().unwrap() = Phase::Online;
    ctx.request_repaint();

    while let Some(event) = events.recv().await {
        match event {
            Event::Voice(packet) => shared.handle_voice(packet),
            Event::Control(msg) => {
                shared.handle_control(msg);
                ctx.request_repaint();
            }
            Event::Disconnected(reason) => {
                return Phase::Offline {
                    error: (!reason.is_empty()).then_some(reason),
                };
            }
        }
    }
    Phase::Offline { error: None }
}

/// The log line for a message that is about to be applied to `room`.
fn describe(room: &Room, msg: &ServerMsg) -> Option<String> {
    let channel = |id| {
        let found = room.channels.iter().find(|c| c.id == id);
        found.map_or("?", |c| c.name.as_str())
    };
    let user = |id| room.users.iter().find(|u| u.id == id);
    match msg {
        ServerMsg::UserJoined(u) => Some(format!(
            "\"{}\" connected to \"{}\"",
            u.nick,
            channel(u.channel)
        )),
        ServerMsg::UserLeft { id } => Some(format!("\"{}\" disconnected", user(*id)?.nick)),
        ServerMsg::UserMoved { id, channel: to } if *id == room.my_id => {
            Some(format!("You switched to \"{}\"", channel(*to)))
        }
        ServerMsg::UserMoved { id, channel: to } => {
            let user = user(*id)?;
            Some(format!(
                "\"{}\" switched from \"{}\" to \"{}\"",
                user.nick,
                channel(user.channel),
                channel(*to)
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::{Channel, User};

    #[test]
    fn log_lines() {
        let channel = |id, name: &str| Channel {
            id,
            name: name.into(),
            echo: false,
        };
        let user = |id, nick: &str| User {
            id,
            nick: nick.into(),
            channel: 1,
            muted: false,
            deafened: false,
        };
        let room = Room {
            my_id: 1,
            server_name: "S".into(),
            channels: vec![channel(1, "Lobby"), channel(2, "Game")],
            users: vec![user(1, "Me"), user(2, "Ann")],
        };
        let line = |msg| describe(&room, &msg);
        let moved = |id| ServerMsg::UserMoved { id, channel: 2 };
        assert_eq!(line(moved(1)).unwrap(), "You switched to \"Game\"");
        assert_eq!(
            line(moved(2)).unwrap(),
            "\"Ann\" switched from \"Lobby\" to \"Game\""
        );
        assert_eq!(
            line(ServerMsg::UserLeft { id: 2 }).unwrap(),
            "\"Ann\" disconnected"
        );
        assert_eq!(line(ServerMsg::UserLeft { id: 9 }), None);
    }
}
