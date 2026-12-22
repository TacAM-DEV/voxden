//! The icons of groups, shown next to the names of their members. Numbers below
//! [`OWN_ICONS`] are pictures of the client itself, on the numbers TeamSpeak 3 uses for its
//! own (the pictures are ours); all others are files the server keeps.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, Vec2};
use voxden_proto::{ClientMsg, OWN_ICONS};

use crate::{
    controller::Shared,
    icons::{self, Icon},
    lang::later,
    profile,
};

/// The pictures of the client, for choosing one.
pub const OWN: [(u32, &str); 5] = [
    (100, later("Red shield")),
    (200, later("Amber shield")),
    (300, later("Green shield")),
    (500, later("Person")),
    (600, later("Microphone")),
];

const ASK_AGAIN: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Badges {
    /// `None` if the file is broken.
    files: HashMap<u32, Option<TextureHandle>>,
    asked: HashMap<u32, Instant>,
}

impl Badges {
    /// The files of the server can be others on the next one.
    pub fn close(&mut self) {
        self.files.clear();
        self.asked.clear();
    }

    /// Draws icon `id` into `rect`, if it is known or has arrived. Returns whether there is
    /// something to draw.
    pub fn paint(
        &mut self,
        ctx: &egui::Context,
        painter: &Painter,
        shared: &Shared,
        rect: Rect,
        id: u32,
    ) -> bool {
        if id == 0 {
            return false;
        }
        if id < OWN_ICONS {
            return paint_own(painter, rect, id);
        }
        let arrived = std::mem::take(&mut shared.inbox.lock().unwrap().icons);
        for (id, data) in arrived {
            let texture = profile::load(ctx, &format!("icon-{id}"), &data).ok();
            self.files.insert(id, texture);
        }
        match self.files.get(&id) {
            Some(Some(texture)) => {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                painter.image(
                    texture.id(),
                    fit(rect, texture.size_vec2()),
                    uv,
                    Color32::WHITE,
                );
                true
            }
            Some(None) => false,
            None => {
                let asked = self.asked.get(&id);
                if asked.is_none_or(|at| at.elapsed() > ASK_AGAIN) {
                    self.asked.insert(id, Instant::now());
                    shared.send(ClientMsg::GetIcon(id));
                }
                false
            }
        }
    }

    /// An icon as a widget of its own, with the group name on hover.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Shared,
        id: u32,
        size: f32,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        self.paint(ui.ctx(), &painter, shared, rect, id);
        response
    }
}

/// The largest rectangle of this shape in the middle of `rect`; small files are not blown up
/// beyond twice their size, as they get blurred.
fn fit(rect: Rect, size: Vec2) -> Rect {
    let scale = (rect.width() / size.x).min(rect.height() / size.y).min(2.0);
    Rect::from_center_size(rect.center(), size * scale)
}

/// Returns `false` for numbers the client has no picture for.
fn paint_own(p: &Painter, rect: Rect, id: u32) -> bool {
    let size = rect.width();
    let at = |x: f32, y: f32| rect.min + Vec2::new(x, y) * size;
    let shield = |fill: Color32| {
        let points = vec![
            at(0.5, 0.04),
            at(0.88, 0.16),
            at(0.86, 0.52),
            at(0.72, 0.78),
            at(0.5, 0.96),
            at(0.28, 0.78),
            at(0.14, 0.52),
            at(0.12, 0.16),
        ];
        let outline = Stroke::new(1.0_f32, fill.gamma_multiply(0.6));
        p.add(Shape::convex_polygon(points, fill, outline));
    };
    let star = |color: Color32| {
        // Five points, every second one joined.
        let point = |i: usize| {
            let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 5.0;
            at(0.5 + 0.24 * a.cos(), 0.47 + 0.24 * a.sin())
        };
        let points: Vec<Pos2> = [0, 2, 4, 1, 3, 0].into_iter().map(point).collect();
        p.add(Shape::line(
            points,
            Stroke::new((size * 0.09).max(1.2), color),
        ));
    };
    match id {
        100 => {
            shield(Color32::from_rgb(0xc1, 0x3a, 0x3a));
            star(Color32::WHITE);
        }
        200 => {
            shield(Color32::from_rgb(0xe0, 0xa0, 0x30));
            star(Color32::WHITE);
        }
        300 => shield(Color32::from_rgb(0x4c, 0xbf, 0x6a)),
        500 => {
            let blue = Color32::from_rgb(0x3f, 0x7f, 0xbf);
            p.circle_filled(at(0.5, 0.3), size * 0.2, blue);
            let body = Rect::from_min_max(at(0.18, 0.56), at(0.82, 0.96));
            p.rect_filled(body, size * 0.3, blue);
        }
        600 => {
            let green = Color32::from_rgb(0x4c, 0xbf, 0x6a);
            icons::paint(p, rect, Icon::Microphone, green, None);
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_files_are_not_blown_up_too_much() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(16.0));
        assert_eq!(fit(rect, Vec2::splat(64.0)).size(), Vec2::splat(16.0));
        assert_eq!(fit(rect, Vec2::splat(4.0)).size(), Vec2::splat(8.0));
        assert_eq!(
            fit(rect, Vec2::new(32.0, 16.0)).size(),
            Vec2::new(16.0, 8.0)
        );
    }
}
