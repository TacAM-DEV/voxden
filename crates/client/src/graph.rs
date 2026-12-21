//! Ping and packet loss of a connection over the last minutes, as small graphs.
//!
//! The numbers are those the window asks the server for anyway while somebody looks at a
//! user, so there are only points for that time. Kept only in memory.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Shape, Stroke, Ui, Vec2};
use voxden_proto::{Stats, NOT_MEASURED};

use crate::theme::palette;

/// How far back the graphs reach.
pub const SPAN: Duration = Duration::from_secs(5 * 60);
/// Points further apart than this were not watched in between: no line across.
const GAP: Duration = Duration::from_secs(4);
const HEIGHT: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: Instant,
    pub ping_ms: u32,
    /// From and to the user, in hundredths of a percent, since the connection began.
    pub loss: [u32; 2],
}

/// The samples of one user, oldest first.
#[derive(Debug, Default)]
pub struct History(VecDeque<Sample>);

impl History {
    pub fn add(&mut self, at: Instant, stats: &Stats) {
        self.0.push_back(Sample {
            at,
            ping_ms: stats.ping_ms,
            // Not measured yet: nothing was lost either.
            loss: [stats.from_user.loss, stats.to_user.loss].map(|l| match l {
                NOT_MEASURED => 0,
                l => l,
            }),
        });
        while self
            .0
            .front()
            .is_some_and(|s| at.saturating_duration_since(s.at) > SPAN)
        {
            self.0.pop_front();
        }
    }

    pub fn samples(&self) -> Vec<Sample> {
        self.0.iter().copied().collect()
    }
}

/// Lines from 0 to 1 in both directions: x from `SPAN` ago to `now`, y from 0 to `top`.
/// A gap in the samples starts a new line.
fn lines(
    samples: &[Sample],
    now: Instant,
    top: f32,
    value: impl Fn(&Sample) -> f32,
) -> Vec<Vec<[f32; 2]>> {
    let mut lines: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut last: Option<Instant> = None;
    for sample in samples {
        let age = now.saturating_duration_since(sample.at);
        if age > SPAN {
            continue;
        }
        let x = 1.0 - age.as_secs_f32() / SPAN.as_secs_f32();
        let y = (value(sample) / top).clamp(0.0, 1.0);
        let joined = last.is_some_and(|l| sample.at.saturating_duration_since(l) <= GAP);
        match lines.last_mut() {
            Some(line) if joined => line.push([x, y]),
            _ => lines.push(vec![[x, y]]),
        }
        last = Some(sample.at);
    }
    lines
}

/// The top of the scale: a little above the highest value, never below `least`.
fn top(values: impl Iterator<Item = f32>, least: f32) -> f32 {
    values.fold(least, f32::max) * 1.2
}

/// Ping, and packet loss in both directions, over the last minutes, side by side.
pub fn show(ui: &mut Ui, samples: &[Sample]) {
    let colors = palette(ui);
    let now = Instant::now();
    let ping = |s: &Sample| s.ping_ms as f32;
    let ping_top = top(samples.iter().map(ping), 20.0);
    let highest = samples.iter().map(|s| s.ping_ms).max().unwrap_or(0);
    let loss = |way: usize| move |s: &Sample| s.loss[way] as f32 / 100.0;
    let loss_top = top(
        samples
            .iter()
            .flat_map(|s| s.loss.map(|l| l as f32 / 100.0)),
        1.0,
    );
    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(width);
            let text = format!("Ping, highest {highest} ms");
            ui.label(RichText::new(text).color(colors.dim));
            draw(ui, &[(lines(samples, now, ping_top, ping), colors.talking)]);
        });
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(RichText::new("Packet loss since connecting").color(colors.dim));
            let from = (lines(samples, now, loss_top, loss(0)), colors.talking);
            let to = (lines(samples, now, loss_top, loss(1)), colors.warning);
            draw(ui, &[from, to]);
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let small = |text: &str, color| RichText::new(text).small().color(color);
        ui.label(small(
            "The last 5 minutes while you look at this user. Loss ",
            colors.dim,
        ));
        ui.label(small("from", colors.talking));
        ui.label(small(" and ", colors.dim));
        ui.label(small("to the user", colors.warning));
        ui.label(small(
            ": a rising line means packets are being lost now. Loss from the user is counted \
             from their voice, so it shows – (older servers: 0 %) until they talk.",
            colors.dim,
        ));
    });
}

fn draw(ui: &mut Ui, series: &[(Vec<Vec<[f32; 2]>>, Color32)]) {
    let size = Vec2::new(ui.available_width(), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let dim = palette(ui).dim;
    painter.rect_filled(rect, 3.0, dim.gamma_multiply(0.08));
    let at = |p: [f32; 2], rect: Rect| {
        Pos2::new(
            rect.left() + p[0] * rect.width(),
            rect.bottom() - p[1] * (rect.height() - 4.0) - 2.0,
        )
    };
    for (lines, color) in series {
        for line in lines {
            let points: Vec<Pos2> = line.iter().map(|p| at(*p, rect)).collect();
            if let [point] = points.as_slice() {
                painter.circle_filled(*point, 1.5, *color);
            } else {
                painter.add(Shape::line(points, Stroke::new(1.5_f32, *color)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::Traffic;

    fn stats(ping_ms: u32, loss: u32) -> Stats {
        Stats {
            ping_ms,
            from_user: Traffic {
                loss,
                ..Traffic::default()
            },
            ..Stats::default()
        }
    }

    #[test]
    fn keeps_only_the_last_minutes() {
        let start = Instant::now();
        let mut history = History::default();
        for second in 0..400 {
            history.add(
                start + Duration::from_secs(second),
                &stats(second as u32, 0),
            );
        }
        let samples = history.samples();
        assert_eq!(samples.len(), 301);
        assert_eq!(samples[0].ping_ms, 99);
        assert_eq!(samples[300].ping_ms, 399);
    }

    #[test]
    fn breaks_the_line_where_nobody_looked() {
        let start = Instant::now();
        let sample = |second, ping_ms| Sample {
            at: start + Duration::from_secs(second),
            ping_ms,
            loss: [0, 0],
        };
        let samples = [sample(0, 10), sample(1, 20), sample(60, 40)];
        let now = start + Duration::from_secs(60);
        let lines = lines(&samples, now, 40.0, |s| s.ping_ms as f32);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), 2);
        assert_eq!(lines[1], vec![[1.0, 1.0]]);
        assert_eq!(lines[0][1][1], 0.5);
        assert!(lines[0][0][0] > 0.79 && lines[0][0][0] < 0.81);
    }

    #[test]
    fn scale() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.001;
        assert!(near(top([].into_iter(), 20.0), 24.0));
        assert!(near(top([50.0, 10.0].into_iter(), 20.0), 60.0));
    }
}
