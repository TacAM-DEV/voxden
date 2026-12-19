use std::{
    sync::{atomic::Ordering::Relaxed, Arc},
    time::Duration,
};

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Stroke, Vec2};
use voxden_core::net::ConnectOptions;
use voxden_proto::{User, APP_NAME, MAX_NICK_CHARS};

use crate::{
    audio::{self, Direction},
    controller::{Controller, Phase, Shared},
    hotkey::{self, Binding},
    settings::{Settings, TalkMode},
};

const GREEN: Color32 = Color32::from_rgb(76, 201, 120);
const RED: Color32 = Color32::from_rgb(230, 90, 90);
const YELLOW: Color32 = Color32::from_rgb(235, 190, 80);
const DIM: Color32 = Color32::from_gray(110);

pub struct App {
    controller: Controller,
    shared: Arc<Shared>,
    settings: Settings,
    saved: Settings,
    save_error: Option<String>,
    password: String,
    show_settings: bool,
    inputs: Vec<String>,
    outputs: Vec<String>,
}

impl App {
    pub fn new(ctx: &egui::Context) -> anyhow::Result<Self> {
        ctx.set_visuals(egui::Visuals::dark());
        ctx.style_mut(|s| {
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.button_padding = Vec2::new(10.0, 6.0);
        });
        let settings = Settings::load();
        let shared = Shared::new(settings.clone());
        audio::spawn(shared.clone())?;
        Ok(Self {
            controller: Controller::new(shared.clone(), ctx.clone())?,
            shared,
            saved: settings.clone(),
            settings,
            save_error: None,
            password: String::new(),
            show_settings: false,
            inputs: Vec::new(),
            outputs: Vec::new(),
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
            .map(|e| format!("settings not saved: {e}"));
        self.saved = self.settings.clone();
    }

    fn connect_screen(&mut self, ui: &mut egui::Ui, error: Option<&str>, busy: bool) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(APP_NAME).size(34.0).strong());
            ui.label(RichText::new("Voice chat for your crew").color(DIM));
        });
        ui.add_space(24.0);
        let mut submit = false;
        ui.add_enabled_ui(!busy, |ui| {
            let mut field = |label: &str, hint: &str, value: &mut String, secret: bool| {
                ui.label(label);
                let edit = egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .password(secret)
                    .char_limit(if label == "Nickname" {
                        MAX_NICK_CHARS
                    } else {
                        256
                    })
                    .desired_width(f32::INFINITY)
                    .margin(Vec2::new(8.0, 6.0));
                let response = ui.add(edit);
                submit |= response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            };
            field(
                "Server",
                "address or address:port",
                &mut self.settings.address,
                false,
            );
            field("Nickname", "your name", &mut self.settings.nick, false);
            field(
                "Password",
                "only if the server has one",
                &mut self.password,
                true,
            );
            ui.add_space(8.0);
            let ready =
                !self.settings.address.trim().is_empty() && !self.settings.nick.trim().is_empty();
            let text = if busy { "Connecting…" } else { "Connect" };
            let button =
                egui::Button::new(RichText::new(text).size(16.0)).min_size(Vec2::new(0.0, 38.0));
            ui.vertical_centered_justified(|ui| {
                submit |= ui.add_enabled(ready, button).clicked();
            });
            submit &= ready;
        });
        if let Some(error) = error {
            ui.add_space(8.0);
            ui.colored_label(RED, error);
        }
        if submit && !busy {
            self.save();
            self.controller.connect(ConnectOptions {
                address: self.settings.address.trim().to_string(),
                nick: self.settings.nick.clone(),
                password: self.password.clone(),
                trusted: self.settings.trusted(&self.settings.address),
            });
        }
    }

    fn trust_screen(&mut self, ui: &mut egui::Ui, options: &ConnectOptions, fingerprint: &str) {
        ui.add_space(40.0);
        let changed = options.trusted.is_some();
        if changed {
            ui.colored_label(
                RED,
                RichText::new("The server's identity has changed").size(20.0),
            );
            ui.label(
                "Either the server was set up again, or somebody is intercepting the \
                 connection. Ask the server's owner before you continue.",
            );
        } else {
            ui.label(RichText::new("First connection to this server").size(20.0));
            ui.label(
                "The server prints its fingerprint when it starts. Compare it to be sure \
                 that you are talking to the right one.",
            );
        }
        ui.add_space(8.0);
        ui.label(RichText::new(&options.address).strong());
        let grouped: Vec<&str> = (0..fingerprint.len())
            .step_by(16)
            .map(|i| &fingerprint[i..i + 16])
            .collect();
        ui.label(RichText::new(grouped.join("\n")).monospace());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let text = if changed {
                "Trust the new identity"
            } else {
                "Trust and connect"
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
            if ui.button("Cancel").clicked() {
                *self.shared.phase.lock().unwrap() = Phase::Offline { error: None };
            }
        });
    }

    fn room_screen(&mut self, ui: &mut egui::Ui) {
        let room = self.shared.room.lock().unwrap().clone();
        let my_channel = room.me().map(|u| u.channel);
        for channel in &room.channels {
            let mine = my_channel == Some(channel.id);
            let mut title = RichText::new(&channel.name).size(15.0);
            if mine {
                title = title.strong();
            }
            let count = room.users_in(channel.id).count();
            let row = ui
                .horizontal(|ui| {
                    let response = ui.selectable_label(mine, title);
                    if channel.echo {
                        ui.label(RichText::new("you hear yourself").small().color(DIM));
                    }
                    if count > 0 {
                        ui.label(RichText::new(count.to_string()).small().color(DIM));
                    }
                    response
                })
                .inner;
            if row.on_hover_text("Click to join").clicked() && !mine {
                if let Some(session) = &*self.shared.session.lock().unwrap() {
                    session.join(channel.id);
                }
            }
            for user in room.users_in(channel.id) {
                let me = user.id == room.my_id;
                let speaking = if me {
                    self.shared.sending.load(Relaxed)
                } else {
                    self.shared.mixer.lock().unwrap().is_speaking(user.id)
                };
                user_row(ui, user, me, speaking);
            }
            ui.add_space(4.0);
        }
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        for (what, error) in [
            ("Microphone", &self.shared.input_error),
            ("Speakers", &self.shared.output_error),
        ] {
            if let Some(error) = &*error.lock().unwrap() {
                ui.colored_label(YELLOW, format!("{what}: {error}"));
            }
        }
        level_meter(ui, &self.shared, &mut self.settings);

        let (muted, deafened) = (
            self.shared.muted.load(Relaxed),
            self.shared.deafened.load(Relaxed),
        );
        let mut talking = false;
        ui.horizontal(|ui| {
            if toggle(ui, muted, "Mute", "Muted").clicked() {
                self.shared.set_status(!muted, deafened);
            }
            if toggle(ui, deafened, "Deafen", "Deafened")
                .on_hover_text("Hear nobody; also stops your microphone")
                .clicked()
            {
                self.shared.set_status(muted, !deafened);
            }
            if self.settings.talk_mode == TalkMode::PushToTalk {
                let button = ui.add(egui::Button::new("Hold to talk").sense(Sense::drag()));
                talking = button.is_pointer_button_down_on();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .selectable_label(self.show_settings, "Settings")
                    .clicked()
                {
                    self.show_settings = !self.show_settings;
                    if self.show_settings {
                        self.inputs = audio::device_names(Direction::Input);
                        self.outputs = audio::device_names(Direction::Output);
                    }
                }
            });
        });
        self.shared.talk_button.store(talking, Relaxed);
        let hint = match self.settings.talk_mode {
            TalkMode::PushToTalk if hotkey::SUPPORTED => {
                format!("Push to talk: {}", hotkey::name(self.settings.talk_key))
            }
            TalkMode::PushToTalk => "Push to talk: use the button".into(),
            TalkMode::VoiceActivation => "Voice activation".into(),
        };
        ui.label(RichText::new(hint).small().color(DIM));
    }

    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        let s = &mut self.settings;
        device_choice(ui, "Microphone", &self.inputs, &mut s.input_device);
        device_choice(ui, "Speakers", &self.outputs, &mut s.output_device);
        ui.horizontal(|ui| {
            ui.label("Volume");
            let slider = egui::Slider::new(&mut s.volume, 0.0..=2.0)
                .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                .custom_parser(|t| {
                    t.trim_end_matches([' ', '%'])
                        .parse::<f64>()
                        .ok()
                        .map(|v| v / 100.0)
                });
            ui.add(slider);
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut s.talk_mode, TalkMode::PushToTalk, "Push to talk");
            ui.radio_value(
                &mut s.talk_mode,
                TalkMode::VoiceActivation,
                "Voice activation",
            );
        });
        match s.talk_mode {
            TalkMode::PushToTalk if hotkey::SUPPORTED => {
                let binding = self.shared.binding.load(Relaxed);
                ui.horizontal(|ui| {
                    ui.label("Key");
                    let text = if binding {
                        "Press a key or mouse button (Esc cancels)".into()
                    } else {
                        hotkey::name(s.talk_key)
                    };
                    if ui.button(text).clicked() {
                        self.shared.binding.store(true, Relaxed);
                    }
                });
            }
            TalkMode::PushToTalk => {}
            TalkMode::VoiceActivation => {
                ui.label(
                    RichText::new("Drag the marker in the level bar to set the threshold.")
                        .small()
                        .color(DIM),
                );
            }
        }
        ui.checkbox(&mut s.noise_suppression, "Noise suppression");
        ui.label(
            RichText::new("Use a headset: there is no echo cancellation yet.")
                .small()
                .color(DIM),
        );
    }

    fn poll_binding(&mut self, ctx: &egui::Context) {
        if !self.shared.binding.load(Relaxed) {
            return;
        }
        match hotkey::poll_binding() {
            Binding::Waiting => {
                ctx.request_repaint_after(Duration::from_millis(15));
                return;
            }
            Binding::Cancelled => {}
            Binding::Key(key) => self.settings.talk_key = key,
        }
        self.shared.binding.store(false, Relaxed);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let phase = self.shared.phase.lock().unwrap().clone();
        let online = matches!(phase, Phase::Online);
        if online {
            self.poll_binding(ctx);
            // Levels and speaking markers change without any event.
            ctx.request_repaint_after(Duration::from_millis(60));
            egui::TopBottomPanel::top("top").show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let name = self.shared.room.lock().unwrap().server_name.clone();
                    ui.label(RichText::new(name).size(17.0).strong());
                    if let Some(session) = &*self.shared.session.lock().unwrap() {
                        let ping = format!("{} ms", session.ping().as_millis());
                        ui.label(RichText::new(ping).small().color(DIM));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Disconnect").clicked() {
                            self.controller.disconnect();
                        }
                    });
                });
                ui.add_space(2.0);
            });
            egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
                ui.add_space(6.0);
                self.bottom_bar(ui);
                ui.add_space(4.0);
            });
            if self.show_settings {
                egui::TopBottomPanel::bottom("settings").show(ctx, |ui| {
                    ui.add_space(6.0);
                    self.settings_panel(ui);
                    ui.add_space(6.0);
                });
            }
        } else {
            self.shared.binding.store(false, Relaxed);
            self.shared.talk_button.store(false, Relaxed);
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    if let Some(error) = &self.save_error {
                        ui.colored_label(YELLOW, error);
                    }
                    match &phase {
                        Phase::Offline { error } => {
                            self.connect_screen(ui, error.as_deref(), false)
                        }
                        Phase::Connecting => self.connect_screen(ui, None, true),
                        Phase::AskTrust {
                            options,
                            fingerprint,
                        } => self.trust_screen(ui, options, fingerprint),
                        Phase::Online => self.room_screen(ui),
                    }
                });
        });
        self.apply_settings(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.settings != self.saved {
            self.save();
        }
        self.controller.shutdown();
    }
}

fn toggle(ui: &mut egui::Ui, active: bool, off: &str, on: &str) -> egui::Response {
    let button = if active {
        egui::Button::new(RichText::new(on).color(Color32::WHITE)).fill(RED.gamma_multiply(0.6))
    } else {
        egui::Button::new(off)
    };
    ui.add(button)
}

fn user_row(ui: &mut egui::Ui, user: &User, me: bool, speaking: bool) {
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
        let painter = ui.painter();
        if speaking {
            painter.circle_filled(rect.center(), 5.0, GREEN);
        } else {
            painter.circle_stroke(rect.center(), 4.5, Stroke::new(1.5_f32, DIM));
        }
        let mut name = RichText::new(&user.nick);
        if me {
            name = name.strong();
        }
        ui.label(name);
        if user.deafened {
            ui.label(RichText::new("deafened").small().color(RED));
        } else if user.muted {
            ui.label(RichText::new("muted").small().color(RED));
        }
    });
}

/// The microphone level; with voice activation also the draggable threshold.
fn level_meter(ui: &mut egui::Ui, shared: &Shared, settings: &mut Settings) {
    const LOW: f32 = -70.0;
    let voice = settings.talk_mode == TalkMode::VoiceActivation;
    let sense = if voice {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), sense);
    let x_of = |db: f32| egui::remap_clamp(db, LOW..=0.0, rect.x_range());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, Color32::from_gray(45));
    let mut filled = rect;
    filled.set_right(x_of(shared.level_db.get()));
    let color = if shared.sending.load(Relaxed) {
        GREEN
    } else {
        DIM
    };
    painter.rect_filled(filled, 3.0, color);
    if voice {
        if let Some(pos) = response.interact_pointer_pos() {
            settings.threshold_db = egui::remap_clamp(pos.x, rect.x_range(), LOW..=0.0).round();
        }
        let x = x_of(settings.threshold_db);
        painter.vline(x, rect.y_range(), Stroke::new(3.0_f32, YELLOW));
        response.on_hover_text("Voice above the marker is sent");
    }
}

fn device_choice(ui: &mut egui::Ui, label: &str, names: &[String], choice: &mut Option<String>) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .width(ui.available_width() - 10.0)
            .truncate()
            .selected_text(choice.as_deref().unwrap_or("System default"))
            .show_ui(ui, |ui| {
                ui.selectable_value(choice, None, "System default");
                for name in names {
                    ui.selectable_value(choice, Some(name.clone()), name);
                }
            });
    });
}
