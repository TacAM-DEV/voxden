//! Small icons, drawn as vectors so they stay sharp at every size and fit both themes.

use std::f32::consts::{PI, TAU};

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Connect,
    Disconnect,
    Microphone,
    Speaker,
    Settings,
    Server,
    Channel,
    Lock,
    Away,
}

/// Draws `icon` into the square `rect`. `slash` crosses it out in that color.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32, slash: Option<Color32>) {
    let size = rect.width();
    // Coordinates from 0 to 1 inside the square.
    let at = |x: f32, y: f32| rect.min + Vec2::new(x, y) * size;
    let area = |x0, y0, x1, y1| Rect::from_min_max(at(x0, y0), at(x1, y1));
    let stroke = Stroke::new((size * 0.085).max(1.2), color);
    let line = |points: Vec<Pos2>| {
        p.add(Shape::line(points, stroke));
    };
    let arc = |x: f32, y: f32, r: f32, from: f32, to: f32| {
        let points = (0..=16).map(|i| {
            let a = from + (to - from) * i as f32 / 16.0;
            at(x + r * a.cos(), y + r * a.sin())
        });
        line(points.collect());
    };
    match icon {
        Icon::Connect | Icon::Disconnect => {
            // A plug with its cable.
            p.rect_filled(area(0.28, 0.36, 0.72, 0.62), size * 0.08, color);
            line(vec![at(0.39, 0.12), at(0.39, 0.38)]);
            line(vec![at(0.61, 0.12), at(0.61, 0.38)]);
            line(vec![at(0.5, 0.6), at(0.5, 0.9)]);
        }
        Icon::Microphone => {
            p.rect_filled(area(0.37, 0.08, 0.63, 0.58), size * 0.13, color);
            arc(0.5, 0.46, 0.27, 0.0, PI);
            line(vec![at(0.5, 0.73), at(0.5, 0.92)]);
            line(vec![at(0.33, 0.92), at(0.67, 0.92)]);
        }
        Icon::Speaker => {
            p.rect_filled(area(0.08, 0.36, 0.3, 0.64), 0.0, color);
            let cone = vec![at(0.2, 0.5), at(0.5, 0.16), at(0.5, 0.84)];
            p.add(Shape::convex_polygon(cone, color, Stroke::NONE));
            arc(0.5, 0.5, 0.2, -PI / 3.0, PI / 3.0);
            arc(0.5, 0.5, 0.38, -PI / 3.0, PI / 3.0);
        }
        Icon::Settings => {
            for i in 0..8 {
                let (sin, cos) = (i as f32 * TAU / 8.0).sin_cos();
                let tooth = |r: f32| at(0.5 + r * cos, 0.5 + r * sin);
                p.line_segment([tooth(0.3), tooth(0.44)], Stroke::new(size * 0.15, color));
            }
            p.circle_stroke(at(0.5, 0.5), size * 0.24, Stroke::new(size * 0.17, color));
        }
        Icon::Server => {
            for y in [0.14, 0.54] {
                let unit = area(0.1, y, 0.9, y + 0.32);
                p.rect_stroke(unit, size * 0.07, stroke, StrokeKind::Inside);
                p.circle_filled(at(0.28, y + 0.16), size * 0.065, color);
                line(vec![at(0.48, y + 0.16), at(0.74, y + 0.16)]);
            }
        }
        Icon::Channel => {
            // The speech bubble of the logo.
            p.rect_filled(area(0.1, 0.14, 0.9, 0.72), size * 0.2, color);
            let tail = vec![at(0.25, 0.66), at(0.55, 0.66), at(0.25, 0.93)];
            p.add(Shape::convex_polygon(tail, color, Stroke::NONE));
        }
        Icon::Lock => {}
        Icon::Away => {
            // A clock.
            arc(0.5, 0.5, 0.38, 0.0, TAU);
            line(vec![at(0.5, 0.26), at(0.5, 0.5), at(0.68, 0.6)]);
        }
    }
    if icon == Icon::Lock {
        p.rect_filled(area(0.2, 0.45, 0.8, 0.9), size * 0.08, color);
        arc(0.5, 0.42, 0.2, PI, TAU);
        line(vec![at(0.3, 0.42), at(0.3, 0.5)]);
        line(vec![at(0.7, 0.42), at(0.7, 0.5)]);
    }
    let slash = slash.or((icon == Icon::Disconnect).then_some(color));
    if let Some(color) = slash {
        let stroke = Stroke::new((size * 0.11).max(1.6), color);
        p.line_segment([at(0.1, 0.9), at(0.9, 0.1)], stroke);
    }
}
