//! The picture of the server, at the top right as in TeamSpeak 3. There every client loads it
//! from a web address, which tells that host who is on the server; here the server keeps it.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use eframe::egui::{self, Button, CursorIcon, RichText, Sense, TextureHandle, Ui, Vec2};
use voxden_core::room::Room;
use voxden_proto::{is_web_link, ClientMsg, MAX_LINK_CHARS};

use crate::{
    controller::Shared,
    lang::tr,
    profile::{self, Choice},
    theme::palette,
};

/// The most room it takes above the details.
const MAX_HEIGHT: f32 = 160.0;
const ASK_AGAIN: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Banner {
    /// Hash and picture, `None` if the file is broken.
    picture: Option<(String, Option<TextureHandle>)>,
    asked: Option<(String, Instant)>,
    /// The link that is being typed, while the window is open.
    window: Option<String>,
    choice: Arc<Mutex<Choice>>,
}

pub fn may_change(room: &Room) -> bool {
    room.has_banner() && room.can("b_virtualserver_modify_hostbanner")
}

impl Banner {
    /// The connection is gone.
    pub fn close(&mut self) {
        self.window = None;
        self.asked = None;
    }

    pub fn open(&mut self, room: &Room) {
        self.window = Some(room.banner_link.clone());
        profile::forget(&self.choice);
    }

    /// The picture, if the server has one and it has arrived.
    fn picture(
        &mut self,
        ctx: &egui::Context,
        shared: &Shared,
        room: &Room,
    ) -> Option<TextureHandle> {
        if let Some((hash, data)) = shared.inbox.lock().unwrap().banner.take() {
            let picture = profile::load(ctx, "server picture", &data).ok();
            self.picture = Some((hash, picture));
        }
        let hash = room.banner.as_ref()?;
        if let Some((_, picture)) = self.picture.as_ref().filter(|(h, _)| h == hash) {
            return picture.clone();
        }
        let asked = self.asked.as_ref().filter(|(h, _)| h == hash);
        if asked.is_none_or(|(_, at)| at.elapsed() > ASK_AGAIN) {
            self.asked = Some((hash.clone(), Instant::now()));
            shared.send(ClientMsg::GetBanner);
        }
        None
    }

    /// Above the details of what is chosen.
    pub fn show(&mut self, ui: &mut Ui, shared: &Shared, room: &Room) {
        let Some(picture) = self.picture(ui.ctx(), shared, room) else {
            return;
        };
        let clicked = ui
            .vertical_centered(|ui| {
                let response = paint(ui, &picture);
                if room.banner_link.is_empty() {
                    return false;
                }
                let response = response.on_hover_cursor(CursorIcon::PointingHand);
                response.on_hover_text(&room.banner_link).clicked()
            })
            .inner;
        if clicked {
            crate::chat::open_link(&room.banner_link);
        }
        ui.add_space(8.0);
    }

    /// For those who may change it. Called once per frame while connected.
    pub fn window(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        if self.window.is_none() {
            return;
        }
        let current = self.picture(ctx, shared, room);
        let Some(link) = &mut self.window else {
            return;
        };
        let (mut open, mut done, mut choose) = (true, false, false);
        profile::window(tr("Server picture"), ctx)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(400.0);
                let mut choice = self.choice.lock().unwrap();
                let shown = match &*choice {
                    Choice::Ready(_, new) => Some(new),
                    _ => current.as_ref(),
                };
                let dim = palette(ui).dim;
                ui.vertical_centered(|ui| match shown {
                    Some(picture) => {
                        paint(ui, picture);
                    }
                    None => {
                        ui.add_space(20.0);
                        ui.label(RichText::new(tr("This server has no picture yet.")).color(dim));
                        ui.add_space(20.0);
                    }
                });
                let text = tr("Everybody on this server sees it at the top right. \
                    Wide pictures fit best.");
                ui.label(RichText::new(text).color(dim));
                if let Choice::Failed(error) = &*choice {
                    ui.colored_label(palette(ui).error, error);
                }
                ui.add_space(4.0);
                ui.label(tr("Page that a click on it opens, if you like"));
                let field = egui::TextEdit::singleline(link)
                    .hint_text("https://")
                    .char_limit(MAX_LINK_CHARS)
                    .desired_width(f32::INFINITY);
                ui.add(field);
                let typed = link.trim();
                let link_ok = typed.is_empty() || is_web_link(typed);
                if !link_ok {
                    let text = tr("The address has to begin with https:// or http://");
                    ui.colored_label(palette(ui).error, text);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let busy = matches!(*choice, Choice::Busy);
                    choose = ui
                        .add_enabled(!busy, Button::new(tr("Choose a file…")))
                        .clicked();
                    let is_new = matches!(*choice, Choice::Ready(..));
                    let has_one = is_new || room.banner.is_some();
                    let changed = is_new || typed != room.banner_link;
                    let save = Button::new(tr("Save"));
                    if ui
                        .add_enabled(has_one && changed && link_ok && !busy, save)
                        .clicked()
                    {
                        let picture = match &mut *choice {
                            Choice::Ready(data, _) => Some(std::mem::take(data)),
                            _ => None,
                        };
                        let link = typed.to_string();
                        shared.send(ClientMsg::SetBanner { picture, link });
                        done = true;
                    }
                    if room.banner.is_some() && ui.button(tr("Remove")).clicked() {
                        shared.send(ClientMsg::DeleteBanner);
                        done = true;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            });
        if choose {
            profile::read(
                &self.choice,
                ctx,
                "new server picture",
                || profile::choose_file(tr("Server picture")),
                profile::prepare_wide,
            );
        }
        if done || !open || !may_change(room) {
            self.window = None;
        }
    }
}

/// As large as there is room, but never larger than it is.
fn paint(ui: &mut Ui, picture: &TextureHandle) -> egui::Response {
    let size = fit(picture.size_vec2(), ui.available_width());
    let image = egui::Image::new((picture.id(), size)).corner_radius(4.0);
    ui.add(image.sense(Sense::click()))
}

fn fit(size: Vec2, width: f32) -> Vec2 {
    size * (width / size.x).min(MAX_HEIGHT / size.y).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_keeps_its_shape() {
        let fit = |x, y, width| fit(Vec2::new(x, y), width);
        assert_eq!(fit(800.0, 200.0, 400.0), Vec2::new(400.0, 100.0));
        assert_eq!(fit(320.0, 320.0, 400.0), Vec2::new(160.0, 160.0));
        assert_eq!(fit(100.0, 50.0, 400.0), Vec2::new(100.0, 50.0));
    }
}
