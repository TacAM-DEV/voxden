//! Backing up, restoring and replacing the identity: who the user is on every server.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use eframe::egui::{self, RichText};
use voxden_core::identity::{ClientIdentity, IdentityError};
use voxden_proto::APP_NAME;

use crate::{
    app::dialog,
    chat::LogKind,
    controller::Shared,
    files,
    lang::{later, tf, tr},
    theme::{bold, palette},
};

const FILTER: files::Filter = (later("VoxDen identity"), &["txt"]);
/// An identity is a few hundred bytes; anything much larger is something else.
const MAX_FILE: u64 = 10_000;

pub fn identity_file() -> PathBuf {
    voxden_remote::config_dir().join("identity.key")
}

enum Dialog {
    Backup {
        password: String,
        repeat: String,
    },
    Restore {
        text: String,
        password: String,
        /// What the text is, once it has been read.
        found: Option<Result<Arc<ClientIdentity>, IdentityError>>,
    },
    New,
}

/// What a file dialog in its own thread came back with.
enum Done {
    Saved(PathBuf),
    Opened(String),
    Failed(String),
}

#[derive(Default)]
pub struct IdentityUi {
    dialog: Option<Dialog>,
    done: Arc<Mutex<Option<Done>>>,
    busy: bool,
    /// The reminder was put off until the next start.
    later: bool,
}

/// What the dialogs changed, for the app to take over.
#[derive(Default)]
pub struct Changes {
    pub identity: Option<Arc<ClientIdentity>>,
    pub backed_up: Option<bool>,
}

impl IdentityUi {
    /// Whether to remind the user to back the identity up.
    pub fn remind(&self, backed_up: bool) -> bool {
        !backed_up && !self.later
    }

    /// The line at the top that reminds of the backup.
    pub fn reminder(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(
                "Back up your identity: without it you lose your rights on every server, and \
                 nobody can restore it.",
            ));
            if ui.button(tr("Back up now")).clicked() {
                self.backup();
            }
            self.later |= ui.button(tr("Later")).clicked();
        });
    }

    pub fn backup(&mut self) {
        self.dialog = Some(Dialog::Backup {
            password: String::new(),
            repeat: String::new(),
        });
    }

    /// Opens the dialog to restore, with what came from a file or the clipboard.
    pub fn restore(&mut self, text: String) {
        let found = (!text.trim().is_empty()).then(|| ClientIdentity::parse(&text, None));
        self.dialog = Some(Dialog::Restore {
            text,
            password: String::new(),
            found,
        });
    }

    /// Whether a dropped file is an identity; then the dialog to restore opens with it.
    pub fn take_dropped(&mut self, text: &str) -> bool {
        match ClientIdentity::parse(text, None) {
            Ok(_) | Err(IdentityError::NeedsPassword) => {
                self.restore(text.to_string());
                true
            }
            Err(IdentityError::WrongPassword | IdentityError::Invalid) => false,
        }
    }

    /// The page in the settings.
    pub fn page(
        &mut self,
        ui: &mut egui::Ui,
        identity: &Result<Arc<ClientIdentity>, String>,
        shared: &Shared,
    ) {
        let dim = palette(ui).dim;
        match identity {
            Ok(identity) => {
                ui.label(tr("Servers know you by this, not by your nickname:"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(short(identity.uid())).monospace());
                    if ui.small_button(tr("Copy")).clicked() {
                        ui.ctx().copy_text(identity.uid().clone());
                    }
                });
            }
            Err(e) => {
                ui.colored_label(palette(ui).error, e);
            }
        }
        ui.separator();
        ui.label(tr(
            "Your rights on every server belong to your identity. Keep a backup in a safe \
             place, such as a password manager: nobody can restore it for you.",
        ));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(identity.is_ok(), egui::Button::new(tr("Back up…")))
                .clicked()
            {
                self.backup();
            }
            if ui.button(tr("Restore…")).clicked() {
                self.restore(String::new());
            }
            if ui.button(tr("New identity…")).clicked() {
                self.dialog = Some(Dialog::New);
            }
        });
        ui.add_space(4.0);
        let hint = tr(
            "Lost it? An admin of the server can give you a key that brings your \
                    groups to a new identity: Server > Members.",
        );
        ui.label(RichText::new(hint).color(dim));
        if ui.link(tr("Show the folder")).clicked() {
            if let Err(e) = crate::app::open_folder(&voxden_remote::config_dir()) {
                shared.log(LogKind::Error, tf("Cannot open the folder: {e}", &[&e]));
            }
        }
    }

    /// The open dialog, if any. `idle`: not connected, so the identity may change.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        identity: &Result<Arc<ClientIdentity>, String>,
        shared: &Shared,
        idle: bool,
    ) -> Changes {
        let mut changes = Changes::default();
        let done = self.done.lock().unwrap().take();
        if let Some(done) = done {
            self.busy = false;
            match done {
                Done::Saved(path) => {
                    shared.log(
                        LogKind::Good,
                        tf("Identity saved to {}", &[&path.display()]),
                    );
                    changes.backed_up = Some(true);
                    self.dialog = None;
                }
                Done::Opened(text) => self.restore(text),
                // Empty: the user cancelled.
                Done::Failed(e) if e.is_empty() => {}
                Done::Failed(e) => shared.log(LogKind::Error, e),
            }
        }
        let Some(mut open) = self.dialog.take() else {
            return changes;
        };
        let mut close = false;
        dialog(ctx, "identity").show(ctx, |ui| {
            ui.set_width(440.0);
            match &mut open {
                Dialog::Backup { password, repeat } => {
                    let Ok(me) = identity else {
                        close = true;
                        return;
                    };
                    close = self.backup_dialog(ui, me, password, repeat, shared, &mut changes);
                }
                Dialog::Restore {
                    text,
                    password,
                    found,
                } => {
                    close =
                        self.restore_dialog(ui, text, password, found, idle, shared, &mut changes);
                }
                Dialog::New => {
                    ui.label(RichText::new(tr("Make a new identity?")).font(bold(18.0)));
                    ui.label(tr(
                        "Servers will not know you any more: your groups and rights stay with \
                         the identity you have now. It is kept in the folder of VoxDen, so you \
                         can restore it later.",
                    ));
                    if !idle {
                        ui.colored_label(palette(ui).warning, tr("Disconnect first."));
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(idle, egui::Button::new(tr("Make a new one")))
                            .clicked()
                        {
                            match ClientIdentity::generate().and_then(|new| {
                                ClientIdentity::use_instead(&identity_file(), &new)?;
                                Ok(new)
                            }) {
                                Ok(new) => {
                                    shared.log(LogKind::Good, tr("New identity made"));
                                    changes.identity = Some(new);
                                    changes.backed_up = Some(false);
                                    self.later = false;
                                }
                                Err(e) => shared.log(
                                    LogKind::Error,
                                    tf("No new identity: {e:#}", &[&format!("{:#}", e)]),
                                ),
                            }
                            close = true;
                        }
                        close |= ui.button(tr("Cancel")).clicked();
                    });
                }
            }
        });
        if !close {
            self.dialog = Some(open);
        }
        changes
    }

    fn backup_dialog(
        &mut self,
        ui: &mut egui::Ui,
        me: &Arc<ClientIdentity>,
        password: &mut String,
        repeat: &mut String,
        shared: &Shared,
        changes: &mut Changes,
    ) -> bool {
        ui.label(RichText::new(tr("Back up your identity")).font(bold(18.0)));
        ui.label(tr(
            "With a password the backup is encrypted: whoever finds it cannot use it without \
             the password. Without one, the backup itself is your identity.",
        ));
        ui.add_space(4.0);
        egui::Grid::new("backup").num_columns(2).show(ui, |ui| {
            ui.label(tr("Password"));
            ui.add(egui::TextEdit::singleline(password).password(true));
            ui.end_row();
            ui.label(tr("Again"));
            ui.add(egui::TextEdit::singleline(repeat).password(true));
            ui.end_row();
        });
        let same = password == repeat;
        let colors = palette(ui);
        if !same {
            ui.colored_label(colors.error, tr("The passwords are not the same."));
        } else if password.is_empty() {
            ui.colored_label(
                colors.warning,
                tr("Without a password: keep it where nobody else can read it."),
            );
        }
        ui.add_space(6.0);
        let mut close = false;
        ui.horizontal(|ui| {
            let can = same && !self.busy;
            let text = || me.to_text(Some(password.as_str()));
            if ui
                .add_enabled(can, egui::Button::new(tr("Save as file…")))
                .clicked()
            {
                match text() {
                    Ok(text) => self.save_file(text, ui.ctx()),
                    Err(e) => shared.log(
                        LogKind::Error,
                        tf("Not saved: {e:#}", &[&format!("{:#}", e)]),
                    ),
                }
            }
            if ui
                .add_enabled(can, egui::Button::new(tr("Copy as text")))
                .clicked()
            {
                match text() {
                    Ok(text) => {
                        ui.ctx().copy_text(text);
                        shared.log(
                            LogKind::Good,
                            tr("Identity copied: paste it into your password manager"),
                        );
                        changes.backed_up = Some(true);
                        close = true;
                    }
                    Err(e) => shared.log(
                        LogKind::Error,
                        tf("Not copied: {e:#}", &[&format!("{:#}", e)]),
                    ),
                }
            }
            close |= ui.button(tr("Cancel")).clicked();
        });
        close
    }

    #[allow(clippy::too_many_arguments)]
    fn restore_dialog(
        &mut self,
        ui: &mut egui::Ui,
        text: &mut String,
        password: &mut String,
        found: &mut Option<Result<Arc<ClientIdentity>, IdentityError>>,
        idle: bool,
        shared: &Shared,
        changes: &mut Changes,
    ) -> bool {
        ui.label(RichText::new(tr("Restore an identity")).font(bold(18.0)));
        ui.label(tr("Paste the text of your backup, or open the file."));
        let edit = egui::TextEdit::multiline(text)
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .font(egui::TextStyle::Monospace)
            .hint_text("VOXDEN-IDENTITY-…");
        if ui.add(edit).changed() {
            *found = (!text.trim().is_empty()).then(|| ClientIdentity::parse(text, None));
        }
        if ui
            .add_enabled(!self.busy, egui::Button::new(tr("Open file…")))
            .clicked()
        {
            self.open_file(ui.ctx());
        }
        let colors = palette(ui);
        if matches!(
            found,
            Some(Err(
                IdentityError::NeedsPassword | IdentityError::WrongPassword
            ))
        ) {
            ui.horizontal(|ui| {
                ui.label(tr("Password"));
                let field = ui.add(egui::TextEdit::singleline(password).password(true));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button(tr("Unlock")).clicked() || enter {
                    *found = Some(ClientIdentity::parse(text, Some(password.as_str())));
                }
            });
        }
        match found {
            Some(Ok(identity)) => {
                ui.label(tr("Servers will know you as this from now on:"));
                ui.label(RichText::new(short(identity.uid())).monospace());
                ui.label(
                    RichText::new(tr(
                        "The identity you use now is kept in the folder of VoxDen.",
                    ))
                    .color(colors.dim),
                );
            }
            Some(Err(IdentityError::WrongPassword)) => {
                ui.colored_label(colors.error, tr("The password is wrong."));
            }
            Some(Err(IdentityError::Invalid)) => {
                ui.colored_label(
                    colors.error,
                    tf("This is not a {APP_NAME} identity.", &[&APP_NAME]),
                );
            }
            _ => {}
        }
        if !idle {
            ui.colored_label(colors.warning, tr("Disconnect first."));
        }
        ui.add_space(6.0);
        let mut close = false;
        ui.horizontal(|ui| {
            let ready = matches!(found, Some(Ok(_)));
            if ui
                .add_enabled(ready && idle, egui::Button::new(tr("Use it")))
                .clicked()
            {
                if let Some(Ok(identity)) = found {
                    match ClientIdentity::use_instead(&identity_file(), identity) {
                        Ok(()) => {
                            shared.log(LogKind::Good, tr("Identity restored"));
                            changes.identity = Some(identity.clone());
                            // It came from a backup, so there is one.
                            changes.backed_up = Some(true);
                        }
                        Err(e) => shared.log(
                            LogKind::Error,
                            tf("Identity not changed: {e:#}", &[&format!("{:#}", e)]),
                        ),
                    }
                }
                close = true;
            }
            close |= ui.button(tr("Cancel")).clicked();
        });
        close
    }

    fn save_file(&mut self, text: String, ctx: &egui::Context) {
        self.busy = true;
        let (done, ctx) = (self.done.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = match files::save(
                tr("Back up your identity"),
                (tr(FILTER.0), FILTER.1),
                "voxden-identity.txt",
            ) {
                Ok(Some(path)) => match std::fs::write(&path, text + "\n") {
                    Ok(()) => Some(Done::Saved(path)),
                    Err(e) => Some(Done::Failed(tf("Not saved: {e}", &[&e]))),
                },
                Ok(None) => None,
                Err(e) => Some(Done::Failed(format!("{e:#}"))),
            };
            *done.lock().unwrap() = Some(result.unwrap_or(Done::Failed(String::new())));
            ctx.request_repaint();
        });
    }

    fn open_file(&mut self, ctx: &egui::Context) {
        self.busy = true;
        let (done, ctx) = (self.done.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result =
                match files::open(tr("Restore an identity"), (tr("Identity"), &["txt", "key"])) {
                    Ok(Some(path)) => read_small(&path)
                        .map(Done::Opened)
                        .unwrap_or_else(Done::Failed),
                    Ok(None) => Done::Failed(String::new()),
                    Err(e) => Done::Failed(format!("{e:#}")),
                };
            *done.lock().unwrap() = Some(result);
            ctx.request_repaint();
        });
    }
}

/// A file that may be an identity.
pub fn read_small(path: &std::path::Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE {
        return Err(tf("This is not a {APP_NAME} identity.", &[&APP_NAME]));
    }
    std::fs::read_to_string(path)
        .map_err(|_| tf("This is not a {APP_NAME} identity.", &[&APP_NAME]))
}

/// The ID in groups of four, easier to read out and compare.
fn short(uid: &str) -> String {
    let chars: Vec<char> = uid.chars().take(32).collect();
    let groups: Vec<String> = chars.chunks(4).map(|c| c.iter().collect()).collect();
    groups.join(" ")
}
