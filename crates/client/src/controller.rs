//! State shared by the window, the network task and the audio threads.

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

use eframe::egui;
use tokio::sync::{mpsc, Notify};
use voxden_core::{
    net::{connect, ConnectError, ConnectOptions, End, Event, Session},
    playback::Mixer,
    room::Room,
};
use voxden_proto::{ChannelId, ChatTo, ClientMsg, LeftWhy, ServerMsg};

use crate::{
    chat::{Chats, LogKind},
    lang::{self, tf, tr},
    profile::Inbox,
    settings::{Settings, TalkMode},
    soundpack::{self, Loaded},
    sounds::Sound,
    speech::Words,
};

#[derive(Debug, Clone)]
pub enum Phase {
    Offline {
        error: Option<String>,
    },
    Connecting,
    /// The connection broke and is being restored.
    Reconnecting,
    /// Unknown or changed certificate: the user has to decide.
    AskTrust {
        options: ConnectOptions,
        fingerprint: String,
    },
    Online,
}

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
    /// The server speaks another version, so a new one of this program may help.
    pub other_version: AtomicBool,
    /// Answers of the server that only concern the window.
    pub answers: Mutex<VecDeque<ServerMsg>>,
    /// Passwords of channels that were entered since the start, never saved.
    channel_passwords: Mutex<HashMap<ChannelId, String>>,
    /// The channel the user was in before the current one, with its name in case the
    /// number changes on a reconnect. See [`crate::actions::last_channel`].
    pub last_channel: Mutex<Option<(ChannelId, String)>>,
    /// The channel a reconnect is taking the user back to: that move is no channel change.
    returning_to: Mutex<Option<ChannelId>>,
    /// What happened and what was written, for the lower part of the window.
    pub chats: Mutex<Chats>,
    /// Pictures and numbers that arrived.
    pub inbox: Mutex<Inbox>,
    /// Somebody poked the user: the window has to show it in the task bar.
    pub attention: AtomicBool,
    /// A `voxden://` link that was clicked, as it came: the window reads it.
    pub link: Mutex<Option<String>>,
    /// `Some` = away, with a reason or without.
    pub away: Mutex<Option<String>>,
    pub mixer: Mutex<Mixer>,
    /// The chosen folder with sounds, and what became of it.
    sound_pack: Mutex<(Option<PathBuf>, Loaded)>,
    /// For the thread that reads aloud.
    me: Weak<Self>,
    /// One text at a time, and how many were asked for: a newer one makes an older one stale.
    speaking: Mutex<()>,
    asked_to_speak: AtomicU32,
    /// Also after the connection is gone, to say what was left.
    last_server: Mutex<String>,
    /// What the audio threads use; the window replaces it on every change.
    pub settings: Mutex<Settings>,
    pub muted: AtomicBool,
    /// Muted for everybody, but a program lets us talk for a while.
    released: AtomicBool,
    pub deafened: AtomicBool,
    /// The talk button in the window is held down.
    pub talk_button: AtomicBool,
    /// The hotkey for talking is held down.
    pub talk_key: AtomicBool,
    /// The talk key of another program, such as a Stream Deck, is held down.
    pub talk_remote: AtomicBool,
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
        Arc::new_cyclic(|me| Self {
            phase: Mutex::new(Phase::Offline { error: None }),
            room: Mutex::default(),
            session: Mutex::default(),
            other_version: AtomicBool::new(false),
            answers: Mutex::default(),
            channel_passwords: Mutex::default(),
            last_channel: Mutex::default(),
            returning_to: Mutex::default(),
            chats: Mutex::default(),
            inbox: Mutex::default(),
            attention: AtomicBool::new(false),
            link: Mutex::default(),
            away: Mutex::default(),
            mixer: Mutex::default(),
            sound_pack: Mutex::default(),
            me: me.clone(),
            speaking: Mutex::default(),
            asked_to_speak: AtomicU32::new(0),
            last_server: Mutex::default(),
            settings: Mutex::new(settings),
            muted: AtomicBool::new(false),
            released: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            talk_button: AtomicBool::new(false),
            talk_key: AtomicBool::new(false),
            talk_remote: AtomicBool::new(false),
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

    /// Without a password the one entered before is used.
    pub fn join(&self, channel: ChannelId, password: Option<String>) {
        let mut known = self.channel_passwords.lock().unwrap();
        if let Some(password) = &password {
            known.insert(channel, password.clone());
        }
        let password = password.or_else(|| known.get(&channel).cloned());
        if let Some(session) = &*self.session.lock().unwrap() {
            session.join(channel, password);
        }
    }

    pub fn send(&self, msg: ClientMsg) {
        if let Some(session) = &*self.session.lock().unwrap() {
            session.send(msg);
        }
    }

    pub fn set_status(&self, muted: bool, deafened: bool) {
        self.muted.store(muted, Relaxed);
        self.deafened.store(deafened, Relaxed);
        if let Some(session) = &*self.session.lock().unwrap() {
            session.set_status(muted, deafened);
        }
    }

    pub fn set_away(&self, away: Option<String>) {
        *self.away.lock().unwrap() = away.clone();
        self.send(ClientMsg::SetAway(away));
    }

    pub fn log(&self, kind: LogKind, text: impl Into<String>) {
        let text = text.into();
        crate::logfile::event(kind, &text);
        self.chats.lock().unwrap().log(kind, text);
    }

    fn drop_session(&self) -> Option<Session> {
        self.mixer.lock().unwrap().clear();
        self.inbox.lock().unwrap().clear();
        self.chats.lock().unwrap().mute = None;
        self.session.lock().unwrap().take()
    }

    fn handle_control(&self, msg: ServerMsg) {
        match &msg {
            ServerMsg::Notice { good, text } => {
                let kind = if *good { LogKind::Good } else { LogKind::Error };
                self.log(kind, lang::of_server(text));
                return;
            }
            ServerMsg::Said { .. } | ServerMsg::NotSaid { .. } | ServerMsg::Poked { .. } => {
                let is_poke = matches!(msg, ServerMsg::Poked { .. });
                let room = self.room.lock().unwrap();
                if is_from_blocked(&self.settings.lock().unwrap(), &room, &msg) {
                    return;
                }
                let words = words_for(&room, &msg);
                let sound = match &msg {
                    ServerMsg::Poked { .. } => Sound::Poked,
                    ServerMsg::Said { to, .. } => match to {
                        ChatTo::Server => Sound::ServerMessage,
                        ChatTo::Channel => Sound::ChannelMessage,
                        ChatTo::User(_) => Sound::Message,
                    },
                    _ => Sound::Message,
                };
                if self.chats.lock().unwrap().receive(&room, msg) {
                    self.attention.fetch_or(is_poke, Relaxed);
                    self.play_about(sound, words);
                }
                return;
            }
            ServerMsg::Avatar { .. }
            | ServerMsg::Stats(..)
            | ServerMsg::LostPackets { .. }
            | ServerMsg::Banner { .. }
            | ServerMsg::Icon { .. } => {
                self.inbox.lock().unwrap().receive(msg);
                return;
            }
            ServerMsg::Rights(..)
            | ServerMsg::Bans(_)
            | ServerMsg::NewKey { .. }
            | ServerMsg::Members(_)
            | ServerMsg::MemberKey { .. }
            | ServerMsg::ApiTokens { .. }
            | ServerMsg::NewApiToken { .. }
            | ServerMsg::ApiTokenEnds(_)
            | ServerMsg::NeedPassword { .. } => {
                self.answers.lock().unwrap().push_back(msg);
                return;
            }
            _ => {}
        }
        let mut room = self.room.lock().unwrap();
        let gone = match &msg {
            ServerMsg::UserLeft { id, .. } | ServerMsg::UserMoved { id, .. } => Some(*id),
            _ => None,
        };
        if let Some(text) = describe(&room, &msg) {
            self.log(LogKind::Info, text);
        }
        if let Some(text) = self.describe_release(&room, &msg) {
            self.log(LogKind::Info, text);
        }
        if let ServerMsg::ApiReadsChat(reads) = msg {
            self.chats.lock().unwrap().api_reads(reads);
        }
        if self.chats.lock().unwrap().note_mute(&room, &msg) {
            self.attention.store(true, Relaxed);
        }
        let sound = Sound::for_message(&room, &msg);
        let words = words_for(&room, &msg);
        self.remember_last_channel(&room, &msg);
        room.apply(msg);
        if gone == Some(room.my_id) {
            self.now_in(&room);
        }
        if let Some(id) = gone {
            let mut mixer = self.mixer.lock().unwrap();
            if id == room.my_id {
                mixer.clear();
            } else {
                mixer.remove(id);
            }
        }
        if let Some(sound) = sound {
            self.play_about(sound, words);
        }
    }

    /// Whether the server passes our voice on. Also `true` while not connected.
    pub fn may_talk(&self) -> bool {
        let online = self.session.lock().unwrap().is_some();
        !online || self.room.lock().unwrap().me().is_none_or(|me| me.can_talk)
    }

    /// A program lets somebody it muted talk for a while. Before `msg` is applied to `room`.
    fn describe_release(&self, room: &Room, msg: &ServerMsg) -> Option<&'static str> {
        match msg {
            ServerMsg::ServerMute { id, .. } if *id == room.my_id => {
                self.released.store(false, Relaxed);
                None
            }
            ServerMsg::UserChanged(user) if user.id == room.my_id => {
                let by = room.server_mutes.contains_key(&user.id);
                if !by || user.can_talk == room.me()?.can_talk {
                    return None;
                }
                let was_released = self.released.swap(user.can_talk, Relaxed);
                match user.can_talk {
                    true => Some(tr("You may talk for now, you are muted again afterwards")),
                    false => was_released.then_some(tr("You are muted for everybody again")),
                }
            }
            _ => None,
        }
    }

    /// Before `msg` is applied to `room`.
    fn remember_last_channel(&self, room: &Room, msg: &ServerMsg) {
        let (id, to) = match msg {
            ServerMsg::UserMoved { id, channel, .. } => (*id, *channel),
            _ => return,
        };
        if id != room.my_id {
            return;
        }
        // Only the first move after a reconnect can be that one.
        if self.returning_to.lock().unwrap().take() == Some(to) {
            return;
        }
        let left = room.me().and_then(|me| room.channel(me.channel));
        if let Some(left) = left.filter(|c| c.id != to) {
            *self.last_channel.lock().unwrap() = Some((left.id, left.name.clone()));
        }
    }

    fn now_in(&self, room: &Room) {
        if let Some(channel) = room.me().and_then(|me| room.channel(me.channel)) {
            self.chats.lock().unwrap().now_in(&channel.name);
        }
    }

    /// Reads the sound pack in `folder` in the background; `None` = the own tones.
    pub fn use_sound_pack(self: &Arc<Self>, folder: Option<PathBuf>, ctx: &egui::Context) {
        let mut pack = self.sound_pack.lock().unwrap();
        let Some(path) = folder.clone() else {
            *pack = (None, Loaded::Own);
            return;
        };
        *pack = (folder.clone(), Loaded::Loading);
        drop(pack);
        let (shared, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            // The files come from anywhere: a decoder that panics must not matter.
            let result = std::thread::spawn(move || soundpack::load(&path)).join();
            let loaded = match result {
                Ok(Ok(pack)) => Loaded::Pack(Arc::new(pack)),
                Ok(Err(e)) => Loaded::Failed(format!("{e:#}")),
                Err(_) => Loaded::Failed(tr("one of its files is broken").into()),
            };
            let mut pack = shared.sound_pack.lock().unwrap();
            // The user may have chosen another one in the meantime.
            if pack.0 == folder {
                pack.1 = loaded;
            }
            drop(pack);
            ctx.request_repaint();
        });
    }

    pub fn sound_pack(&self) -> Loaded {
        self.sound_pack.lock().unwrap().1.clone()
    }

    /// Plays it now, whatever is switched off, for the settings.
    pub fn preview(&self, sound: Sound) {
        let volume = self.settings.lock().unwrap().sound_volume;
        let example = Words {
            client: "Alex".into(),
            channel: "Lobby".into(),
            server: "VoxDen".into(),
        };
        self.play_at(sound, example, volume, true);
    }

    fn play_at(&self, sound: Sound, words: Words, volume: f32, urgent: bool) {
        let pack = match self.sound_pack() {
            Loaded::Pack(pack) => Some(pack),
            _ => None,
        };
        if let Some(text) = pack.as_ref().and_then(|p| p.text(sound)) {
            self.say(sound, words.fill(text), volume, urgent);
            return;
        }
        let samples = pack.and_then(|p| p.samples(sound).map(<[f32]>::to_vec));
        self.play_samples(samples.unwrap_or_else(|| sound.samples()), volume, urgent);
    }

    /// Reads `text` aloud. Making the sound takes a moment, so in a thread.
    fn say(&self, sound: Sound, text: String, volume: f32, urgent: bool) {
        // As with sounds: the less important ones do not wait for their turn.
        let busy = self.speaking.try_lock().is_err() || self.mixer.lock().unwrap().has_sound();
        let Some(shared) = self.me.upgrade().filter(|_| urgent || !busy) else {
            return;
        };
        let number = self.asked_to_speak.fetch_add(1, Relaxed) + 1;
        std::thread::spawn(move || {
            let turn = shared.speaking.lock().unwrap_or_else(|e| e.into_inner());
            let is_newest = || shared.asked_to_speak.load(Relaxed) == number;
            if !is_newest() {
                return;
            }
            let samples = soundpack::speak(&text).unwrap_or_else(|_| sound.samples());
            // Muted while it was being made.
            let audible = sound == Sound::SpeakersMuted || !shared.deafened.load(Relaxed);
            if is_newest() && audible {
                shared.play_samples(samples, volume, urgent);
            }
            drop(turn);
        });
    }

    fn play_samples(&self, mut samples: Vec<f32>, volume: f32, urgent: bool) {
        for s in &mut samples {
            *s *= volume;
        }
        self.mixer.lock().unwrap().play(samples, urgent);
    }

    pub fn play(&self, sound: Sound) {
        self.play_about(sound, Words::default());
    }

    /// `words` are the names in it, if the sound pack reads them aloud.
    fn play_about(&self, sound: Sound, mut words: Words) {
        words.server = self.last_server.lock().unwrap().clone();
        let (wanted, volume) = {
            let settings = self.settings.lock().unwrap();
            let wanted = match sound {
                Sound::TalkStart | Sound::TalkEnd => settings.talk_clicks,
                Sound::UserConnected | Sound::UserDisconnected => {
                    settings.sounds && settings.sounds_elsewhere
                }
                _ => settings.sounds,
            };
            (wanted, settings.sound_volume)
        };
        // With muted speakers only the answer to muting them can be heard.
        let audible = sound == Sound::SpeakersMuted || !self.deafened.load(Relaxed);
        if wanted && audible {
            self.play_at(sound, words, volume, sound.is_urgent());
        }
    }

    fn handle_voice(&self, packet: voxden_proto::VoicePacket) {
        let room = self.room.lock().unwrap();
        // Packets still on their way when somebody changes the channel must not be played.
        let (Some(me), Some(sender)) =
            (room.me(), room.users.iter().find(|u| u.id == packet.sender))
        else {
            return;
        };
        let volume = {
            let settings = self.settings.lock().unwrap();
            // Blocked: not played, so not shown as talking either.
            (!settings.is_blocked(&sender.uid)).then(|| settings.user_volume(sender))
        };
        if let Some(volume) = volume.filter(|_| me.channel == sender.channel) {
            let change = self.mixer.lock().unwrap().push(packet, volume);
            // Not for the echo of our own voice.
            match change.filter(|_| sender.id != me.id) {
                Some(true) => self.play(Sound::TalkStart),
                Some(false) => self.play(Sound::TalkEnd),
                None => {}
            }
        }
    }
}

/// A message or poke of somebody the user blocked: nobody else notices that it is dropped.
fn is_from_blocked(settings: &Settings, room: &Room, msg: &ServerMsg) -> bool {
    let from = match msg {
        ServerMsg::Said { from, .. } | ServerMsg::Poked { from, .. } => *from,
        _ => return false,
    };
    let sender = room.user(from);
    sender.is_some_and(|u| u.id != room.my_id && settings.is_blocked(&u.uid))
}

pub struct Controller {
    runtime: tokio::runtime::Runtime,
    pub shared: Arc<Shared>,
    ctx: egui::Context,
    /// Ends the current connection or the attempts to get one.
    cancel: Mutex<Arc<Notify>>,
    /// Where the messages in the window come from.
    last_address: Mutex<String>,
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
            cancel: Mutex::default(),
            last_address: Mutex::default(),
        })
    }

    pub fn connect(&self, options: ConnectOptions) {
        *self.shared.phase.lock().unwrap() = Phase::Connecting;
        // Never send a password to another server than the one it was entered for.
        self.shared.channel_passwords.lock().unwrap().clear();
        *self.shared.last_channel.lock().unwrap() = None;
        self.shared.answers.lock().unwrap().clear();
        *self.shared.away.lock().unwrap() = None;
        let mut last = self.last_address.lock().unwrap();
        if *last != options.address {
            self.shared.chats.lock().unwrap().forget_messages();
            last.clone_from(&options.address);
        }
        drop(last);
        let text = tf("Connecting to {}", &[&options.address]);
        self.shared.log(LogKind::Info, text);
        let cancel = Arc::new(Notify::new());
        *self.cancel.lock().unwrap() = cancel.clone();
        let (shared, ctx) = (self.shared.clone(), self.ctx.clone());
        self.runtime.spawn(async move {
            let end = tokio::select! {
                end = stay_connected(&shared, &ctx, options) => end,
                _ = cancel.notified() => Phase::Offline { error: None },
            };
            let session = shared.drop_session();
            // Kicked or banned, as opposed to not getting in at all.
            let was_online = matches!(*shared.phase.lock().unwrap(), Phase::Online);
            let was_connected =
                session.is_some() || matches!(*shared.phase.lock().unwrap(), Phase::Reconnecting);
            if let Some(session) = session {
                session.disconnect();
            }
            match &end {
                Phase::Offline { error: Some(e) } => {
                    shared.log(LogKind::Error, lang::of_server(e));
                    if was_online {
                        let by = e.split_once(" kicked you").or(e.split_once(" banned you"));
                        let client = by.map(|(by, _)| by.to_string()).unwrap_or_default();
                        let words = Words {
                            client,
                            ..Default::default()
                        };
                        shared.play_about(Sound::Kicked, words);
                    } else {
                        shared.play(Sound::Error);
                    }
                }
                Phase::Offline { error: None } => {
                    shared.log(LogKind::Info, tr("Disconnected"));
                    if was_connected {
                        shared.play(Sound::Disconnected);
                    }
                }
                _ => {}
            }
            *shared.phase.lock().unwrap() = end;
            ctx.request_repaint();
        });
    }

    pub fn disconnect(&self) {
        self.cancel.lock().unwrap().notify_one();
    }

    /// Says goodbye, so the others see at once that we left.
    pub fn shutdown(&self) {
        if self.shared.is_online() {
            self.disconnect();
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Connects and, when the connection breaks, connects again until the user cancels.
/// Returns what to show next.
async fn stay_connected(shared: &Shared, ctx: &egui::Context, options: ConnectOptions) -> Phase {
    let mut connected = match connect(&options).await {
        Ok(connected) => connected,
        Err(e) => {
            let other = matches!(e, ConnectError::OtherVersion);
            shared.other_version.store(other, Relaxed);
            return give_up(e, options);
        }
    };
    loop {
        let reason = match run_session(shared, ctx, connected).await {
            End::Mine => return Phase::Offline { error: None },
            End::Removed(reason) => {
                return Phase::Offline {
                    error: Some(reason),
                }
            }
            End::Lost(reason) => reason,
        };
        let channel = {
            let room = shared.room.lock().unwrap();
            let channel = room.me().and_then(|me| room.channel(me.channel));
            channel.map(|c| (c.id, c.name.clone()))
        };
        shared.drop_session();
        *shared.phase.lock().unwrap() = Phase::Reconnecting;
        shared.log(
            LogKind::Error,
            tf("{reason}, reconnecting…", &[&lang::of_server(&reason)]),
        );
        shared.play(Sound::ConnectionLost);
        ctx.request_repaint();

        let mut attempt = 0;
        connected = loop {
            tokio::time::sleep(retry_delay(attempt)).await;
            attempt += 1;
            match connect(&options).await {
                Ok(connected) => break connected,
                // Never trust a new identity without asking, not even here.
                Err(e) if !e.is_temporary() => {
                    let other = matches!(e, ConnectError::OtherVersion);
                    shared.other_version.store(other, Relaxed);
                    return give_up(e, options);
                }
                Err(_) => {}
            }
        };
        // Back to where the user was. By name if the channel was made again.
        let (session, room, _) = &connected;
        if let Some((id, name)) = channel {
            let named = || room.channels.iter().find(|c| c.name == name);
            let found = room.channel(id).filter(|c| c.name == name).or_else(named);
            if let Some(c) = found.filter(|c| !c.default) {
                let password = shared.channel_passwords.lock().unwrap().get(&c.id).cloned();
                *shared.returning_to.lock().unwrap() = Some(c.id);
                session.join(c.id, password);
            }
        }
    }
}

fn give_up(error: ConnectError, options: ConnectOptions) -> Phase {
    match error {
        ConnectError::Untrusted { fingerprint } => Phase::AskTrust {
            options,
            fingerprint,
        },
        e => Phase::Offline {
            error: Some(e.to_string()),
        },
    }
}

fn retry_delay(attempt: u32) -> Duration {
    Duration::from_secs(match attempt {
        0 => 1,
        1 => 2,
        2 => 5,
        _ => 10,
    })
}

/// Runs until the connection ends; returns why.
async fn run_session(
    shared: &Shared,
    ctx: &egui::Context,
    (session, room, mut events): (Session, Room, mpsc::Receiver<Event>),
) -> End {
    let text = tf("Connected to \"{}\"", &[&room.server_name]);
    shared.log(LogKind::Good, text);
    *shared.last_server.lock().unwrap() = room.server_name.clone();
    shared.play(Sound::Connected);
    shared.now_in(&room);
    *shared.room.lock().unwrap() = room;
    *shared.session.lock().unwrap() = Some(session);
    // The choice from before the connection still applies.
    shared.set_status(shared.muted.load(Relaxed), shared.deafened.load(Relaxed));
    let away = shared.away.lock().unwrap().clone();
    if away.is_some() {
        shared.set_away(away);
    }
    *shared.phase.lock().unwrap() = Phase::Online;
    ctx.request_repaint();

    while let Some(event) = events.recv().await {
        match event {
            Event::Voice(packet) => shared.handle_voice(packet),
            Event::Control(msg) => {
                shared.handle_control(msg);
                ctx.request_repaint();
            }
            Event::Disconnected(end) => return end,
        }
    }
    End::Mine
}

/// The names in the sound for a message that is about to be applied to `room`.
fn words_for(room: &Room, msg: &ServerMsg) -> Words {
    let channel = |id| room.channel(id).map_or(String::new(), |c| c.name.clone());
    let nick = |id| room.user(id).map_or(String::new(), |u| u.nick.clone());
    let place = |id| room.user(id).map_or(String::new(), |u| channel(u.channel));
    let (client, channel) = match msg {
        ServerMsg::UserJoined(user) => (user.nick.clone(), channel(user.channel)),
        ServerMsg::UserLeft { id, .. } => (nick(*id), place(*id)),
        // Of oneself one wants to know who did it.
        ServerMsg::UserMoved {
            id,
            channel: to,
            by,
            ..
        } if *id == room.my_id => (by.clone().unwrap_or_default(), channel(*to)),
        ServerMsg::UserMoved {
            id, channel: to, ..
        } => (nick(*id), channel(*to)),
        ServerMsg::Said { from, .. } | ServerMsg::Poked { from, .. } => (nick(*from), place(*from)),
        _ => Default::default(),
    };
    Words {
        client,
        channel,
        server: String::new(),
    }
}

/// The log line for a message that is about to be applied to `room`.
fn describe(room: &Room, msg: &ServerMsg) -> Option<String> {
    let channel = |id| {
        let found = room.channels.iter().find(|c| c.id == id);
        found.map_or("?", |c| c.name.as_str())
    };
    let user = |id| room.users.iter().find(|u| u.id == id);
    match msg {
        ServerMsg::UserJoined(u) => Some(tf(
            "\"{}\" connected to \"{}\"",
            &[&u.nick, &channel(u.channel)],
        )),
        ServerMsg::UserLeft { id, why } => {
            let nick = &user(*id)?.nick;
            Some(match why {
                LeftWhy::Left => tf("\"{nick}\" disconnected", &[&nick]),
                LeftWhy::Kicked { by, reason } => tf(
                    "\"{nick}\" was kicked by \"{by}\"{}",
                    &[&nick, &by, &because(reason)],
                ),
                LeftWhy::Banned { by, reason } => tf(
                    "\"{nick}\" was banned by \"{by}\"{}",
                    &[&nick, &by, &because(reason)],
                ),
            })
        }
        ServerMsg::UserMoved {
            id,
            channel: to,
            by: Some(by),
            kicked,
        } => {
            let who = if *id == room.my_id {
                tr("You were").into()
            } else {
                tf("\"{}\" was", &[&(user(*id)?.nick)])
            };
            Some(match kicked {
                Some(reason) => tf(
                    "{who} kicked out of the channel by \"{by}\"{}",
                    &[&who, &by, &because(reason)],
                ),
                None => tf(
                    "{who} moved to \"{}\" by \"{by}\"",
                    &[&who, &(channel(*to)), &by],
                ),
            })
        }
        ServerMsg::UserMoved {
            id, channel: to, ..
        } if *id == room.my_id => Some(tf("You switched to \"{}\"", &[&(channel(*to))])),
        ServerMsg::UserMoved {
            id, channel: to, ..
        } => {
            let user = user(*id)?;
            Some(tf(
                "\"{}\" switched from \"{}\" to \"{}\"",
                &[&user.nick, &channel(user.channel), &(channel(*to))],
            ))
        }
        // Of the others only the mark in the tree tells, as this also comes for each of them
        // when connecting.
        ServerMsg::ServerMute { id, by } if *id == room.my_id => Some(match by {
            Some(by) => tf(
                "You were muted for everybody by \"{by}\"{}",
                &[&by, &because(&room.mute_reason)],
            ),
            None => tr("You are no longer muted for everybody").into(),
        }),
        ServerMsg::ServerLock { id, by } if *id == room.my_id => Some(match by {
            Some(by) => tf("You were locked in your channel by \"{by}\"", &[&by]),
            None => tr("You can switch channels again").into(),
        }),
        _ => None,
    }
}

pub fn because(reason: &str) -> String {
    if reason.is_empty() {
        String::new()
    } else {
        format!(": {reason}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_core::identity::ClientIdentity;
    use voxden_proto::{Channel, User};

    #[test]
    fn drops_what_blocked_users_send() {
        let user = |id, uid: &str| User {
            id,
            uid: uid.into(),
            nick: uid.into(),
            ..User::default()
        };
        let room = Room {
            my_id: 1,
            users: vec![user(1, "me"), user(2, "ann"), user(3, "ben")],
            ..Room::default()
        };
        let mut settings = Settings::default();
        settings.set_blocked(&room.users[1], true);
        let said = |from| ServerMsg::Said {
            from,
            to: voxden_proto::ChatTo::Channel,
            text: "hi".into(),
        };
        let poked = |from| ServerMsg::Poked {
            from,
            text: String::new(),
        };
        assert!(is_from_blocked(&settings, &room, &said(2)));
        assert!(is_from_blocked(&settings, &room, &poked(2)));
        assert!(!is_from_blocked(&settings, &room, &said(3)));
        assert!(!is_from_blocked(&settings, &room, &poked(3)));
        // Our own messages always come through, even if we once blocked our identity.
        settings.set_blocked(&room.users[0], true);
        assert!(!is_from_blocked(&settings, &room, &said(1)));
    }

    #[test]
    fn log_lines() {
        let channel = |id, name: &str| Channel {
            id,
            name: name.into(),
            ..Channel::default()
        };
        let user = |id, nick: &str| User {
            id,
            uid: nick.into(),
            nick: nick.into(),
            channel: 1,
            ..User::default()
        };
        let room = Room {
            my_id: 1,
            server_name: "S".into(),
            channels: vec![channel(1, "Lobby"), channel(2, "Game")],
            users: vec![user(1, "Me"), user(2, "Ann")],
            ..Room::default()
        };
        let line = |msg| describe(&room, &msg);
        let moved = |id| ServerMsg::UserMoved {
            id,
            channel: 2,
            by: None,
            kicked: None,
        };
        let kicked = ServerMsg::UserMoved {
            id: 1,
            channel: 1,
            by: Some("Ann".into()),
            kicked: Some("too loud".into()),
        };
        assert_eq!(
            line(kicked).unwrap(),
            "You were kicked out of the channel by \"Ann\": too loud"
        );
        let left = |id| ServerMsg::UserLeft {
            id,
            why: LeftWhy::Left,
        };
        assert_eq!(line(moved(1)).unwrap(), "You switched to \"Game\"");
        assert_eq!(
            line(moved(2)).unwrap(),
            "\"Ann\" switched from \"Lobby\" to \"Game\""
        );
        assert_eq!(line(left(2)).unwrap(), "\"Ann\" disconnected");

        let muted = ServerMsg::ServerMute {
            id: 1,
            by: Some("Cup".into()),
        };
        let plain = "You were muted for everybody by \"Cup\"";
        assert_eq!(line(muted.clone()).unwrap(), plain);
        let mut room = room.clone();
        room.apply(ServerMsg::MuteReason("Match is live".into()));
        let why = describe(&room, &muted).unwrap();
        assert_eq!(why, format!("{plain}: Match is live"));
        assert_eq!(line(left(9)), None);
    }

    fn wait_for(what: &str, check: impl Fn() -> bool) {
        for _ in 0..1000 {
            if check() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("{what} did not happen");
    }

    #[test]
    fn reconnects_to_the_same_channel() {
        use voxden_server::{store::Store, Config, Identity, Server};
        let dir = std::env::temp_dir().join(format!("voxden-reconnect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let start = |bind: std::net::SocketAddr| {
            let _guard = runtime.enter();
            let identity = Identity::load_or_create(&dir).unwrap();
            let fingerprint = identity.fingerprint();
            let config = Config {
                bind,
                ..Config::default()
            };
            let store = Store::open(&dir, &config.first_channels()).unwrap();
            let server = Server::bind(&config, identity, store).unwrap();
            let (address, endpoint) = (server.local_addr().unwrap(), server.endpoint());
            (address, endpoint, fingerprint, runtime.spawn(server.run()))
        };
        let (address, endpoint, fingerprint, task) = start("127.0.0.1:0".parse().unwrap());

        let shared = Shared::new(Settings::default());
        let controller = Controller::new(shared.clone(), egui::Context::default()).unwrap();
        controller.connect(ConnectOptions {
            address: address.to_string(),
            nick: "Ann".into(),
            password: String::new(),
            trusted: Some(fingerprint),
            identity: ClientIdentity::generate().unwrap(),
        });
        let is = |name: &str| {
            let room = shared.room.lock().unwrap();
            let mine = room.me().map(|me| me.channel);
            let found = room.channels.iter().find(|c| c.name == name);
            found.is_some() && found.map(|c| c.id) == mine
        };
        let online = || matches!(*shared.phase.lock().unwrap(), Phase::Online);
        wait_for("connecting", online);
        let (first, id, name) = {
            let room = shared.room.lock().unwrap();
            let last = room.channels.last().unwrap();
            (room.channels[1].clone(), last.id, last.name.clone())
        };
        let last_channel = || shared.last_channel.lock().unwrap().clone().map(|(_, n)| n);
        shared.join(first.id, None);
        wait_for("changing the channel", || is(&first.name));
        shared.join(id, None);
        wait_for("changing the channel again", || is(&name));
        assert_eq!(last_channel().as_ref(), Some(&first.name));
        // The hotkey goes back and forth between the two.
        crate::actions::perform(&voxden_remote::Action::LastChannel, &shared);
        wait_for("going back", || is(&first.name));
        assert_eq!(last_channel().as_ref(), Some(&name));
        crate::actions::perform(&voxden_remote::Action::LastChannel, &shared);
        wait_for("going back again", || is(&name));
        shared.set_away(Some("lunch".into()));
        let is_away = || {
            let room = shared.room.lock().unwrap();
            room.away.get(&room.my_id).is_some_and(|t| t == "lunch")
        };
        wait_for("being away", is_away);

        endpoint.close(0u8.into(), b"server shutting down");
        runtime.block_on(task).unwrap();
        drop(endpoint);
        wait_for("noticing", || {
            matches!(*shared.phase.lock().unwrap(), Phase::Reconnecting)
        });
        // The old server gives it back a moment after its end.
        wait_for("a free port", || std::net::UdpSocket::bind(address).is_ok());
        let (_, endpoint, _, _) = start(address);
        wait_for("reconnecting", || online() && is(&name));
        // Being taken back after the reconnect is no channel change of the user.
        assert_eq!(last_channel(), Some(first.name.clone()));
        wait_for("being away still", is_away);

        // Leaving on purpose must not reconnect, neither online nor between two attempts.
        endpoint.close(0u8.into(), b"server shutting down");
        wait_for("noticing again", || {
            matches!(*shared.phase.lock().unwrap(), Phase::Reconnecting)
        });
        controller.disconnect();
        wait_for("giving up", || {
            matches!(
                *shared.phase.lock().unwrap(),
                Phase::Offline { error: None }
            )
        });
        let _ = std::fs::remove_dir_all(dir);
    }
}
