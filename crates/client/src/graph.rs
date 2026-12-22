//! Ping and lost packets of a connection over the last minutes, as graphs with a scale.
//!
//! The numbers are those the window asks the server for anyway while somebody looks at a
//! user, so there are only points for that time. Kept only in memory.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::OnceLock,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Shape, Stroke, Ui, Vec2,
};

use voxden_proto::Lost;

use crate::{
    lang::{tf, tr},
    theme::palette,
};

/// How far back the graphs reach.
pub const SPAN: Duration = Duration::from_secs(5 * 60);
/// Points further apart than this were not watched in between: no line across.
const GAP: Duration = Duration::from_secs(4);
/// Lost packets are counted together for this long: one bar.
const BAR: Duration = Duration::from_secs(5);
/// Percent of the packets. Opus hides the loss of single ones; rules of thumb.
const AUDIBLE: f32 = 1.0;
const GAPS: f32 = 5.0;
const HEIGHT: f32 = 72.0;
/// For the numbers of the scale, left of the graph.
const SCALE: f32 = 38.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: Instant,
    pub ping_ms: u32,
    /// From and to the user since the connection began; older servers do not say it.
    pub lost: Option<[Lost; 2]>,
}

/// The samples of one user, oldest first.
#[derive(Debug, Default)]
pub struct History(VecDeque<Sample>);

/// The bars are counted from here, so that they do not change while they move to the left.
fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

impl History {
    pub fn add(&mut self, ping_ms: u32, lost: Option<[Lost; 2]>) {
        // Before the first sample.
        epoch();
        self.add_at(Instant::now(), ping_ms, lost);
    }

    fn add_at(&mut self, at: Instant, ping_ms: u32, lost: Option<[Lost; 2]>) {
        self.0.push_back(Sample { at, ping_ms, lost });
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

/// Where a moment is between `SPAN` ago (0) and `now` (1).
fn across(at: Instant, now: Instant) -> f32 {
    1.0 - now.saturating_duration_since(at).as_secs_f32() / SPAN.as_secs_f32()
}

/// The ping as lines of points: how far across, and the milliseconds. A gap in the samples
/// starts a new line.
fn ping_lines(samples: &[Sample], now: Instant) -> Vec<Vec<[f32; 2]>> {
    let mut lines: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut last: Option<Instant> = None;
    for sample in samples {
        let x = across(sample.at, now);
        if x < 0.0 {
            continue;
        }
        let point = [x, sample.ping_ms as f32];
        let joined = last.is_some_and(|l| sample.at.saturating_duration_since(l) <= GAP);
        match lines.last_mut() {
            Some(line) if joined => line.push(point),
            _ => lines.push(vec![point]),
        }
        last = Some(sample.at);
    }
    lines
}

/// How many packets were lost in each [`BAR`], counted from `start`. What was lost while nobody
/// looked belongs to no moment and is left out.
fn lost_bars(samples: &[Sample], start: Instant) -> BTreeMap<u64, [Lost; 2]> {
    let mut bars = BTreeMap::new();
    for pair in samples.windows(2) {
        let (Some(before), Some(after)) = (pair[0].lost, pair[1].lost) else {
            continue;
        };
        if pair[1].at.saturating_duration_since(pair[0].at) > GAP {
            continue;
        }
        let bar = pair[1].at.saturating_duration_since(start).as_secs() / BAR.as_secs();
        let sum: &mut [Lost; 2] = bars.entry(bar).or_default();
        for way in 0..2 {
            // A packet that was only late is taken back.
            sum[way].lost += after[way].lost.saturating_sub(before[way].lost);
            sum[way].all += after[way].all.saturating_sub(before[way].all);
        }
    }
    bars
}

/// `None` if there was nothing to lose, such as from a user who does not talk.
fn percent(lost: &Lost) -> Option<f32> {
    (lost.all > 0).then(|| 100.0 * lost.lost as f32 / lost.all as f32)
}

/// The newest bar and the worst one in words.
fn loss_text(bars: &[(u64, Lost)]) -> String {
    let worst = bars.iter().filter_map(|(_, l)| Some((percent(l)?, l)));
    let Some((worst, l)) = worst.max_by(|a, b| a.0.total_cmp(&b.0)) else {
        return tr("nothing was sent yet").into();
    };
    let now = bars.last().and_then(|(_, l)| percent(l));
    let now = now.map_or("–".into(), |p| format!("{p:.0} %"));
    tf(
        "now {now}, worst {worst:.0} % ({} of {})",
        &[&now, &format!("{:.0}", worst), &l.lost, &l.all],
    )
}

/// The top of the scale: a round number whose half is whole too.
fn top(highest: u64, least: u64) -> u64 {
    let highest = highest.max(least);
    let mut ten = 1;
    loop {
        if let Some(top) = [2, 4, 6, 10]
            .map(|n| n * ten)
            .iter()
            .find(|t| **t >= highest)
        {
            return *top;
        }
        ten *= 10;
    }
}

/// What the ping is most of the time: half of the samples are lower. Peaks do not move it.
fn usual(samples: &[Sample]) -> Option<u32> {
    let mut pings: Vec<u32> = samples.iter().map(|s| s.ping_ms).collect();
    pings.sort_unstable();
    pings.get(pings.len() / 2).copied()
}

pub fn show(ui: &mut Ui, samples: &[Sample]) {
    let colors = palette(ui);
    let ping = colors.ping;
    let now = Instant::now();
    let dim = |text: &str| RichText::new(text).color(colors.dim);
    let name = |text: &str, color| RichText::new(text).color(color).strong();

    let highest = samples.iter().map(|s| s.ping_ms).max().unwrap_or(0);
    let usual = usual(samples);
    ui.horizontal(|ui| {
        ui.label(name(tr("Ping"), ping));
        if let (Some(usual), Some(last)) = (usual, samples.last()) {
            let last = last.ping_ms;
            ui.label(dim(&tf(
                "now {last} ms, usually {usual} ms, highest {highest} ms",
                &[&last, &usual, &highest],
            )));
        }
    });
    let graph = Graph::new(ui, top(highest.into(), 20), " ms");
    if let Some(usual) = usual {
        let y = graph.y(usual as f32);
        let ends = [
            Pos2::new(graph.rect.left(), y),
            Pos2::new(graph.rect.right(), y),
        ];
        let stroke = Stroke::new(1.0_f32, ping.gamma_multiply(0.6));
        ui.painter()
            .extend(Shape::dashed_line(&ends, stroke, 4.0, 4.0));
    }
    for line in ping_lines(samples, now) {
        let points: Vec<Pos2> = line
            .iter()
            .map(|p| Pos2::new(graph.x(p[0]), graph.y(p[1])))
            .collect();
        let shape = match points.as_slice() {
            [point] => Shape::circle_filled(*point, 2.0, ping),
            _ => Shape::line(points, Stroke::new(2.0_f32, ping)),
        };
        ui.painter().add(shape);
    }
    graph.times(ui);
    ui.add_space(6.0);

    if samples.last().is_some_and(|s| s.lost.is_none()) {
        ui.label(dim(tr(
            "The server has to be VoxDen 0.10 or newer to count lost packets.",
        )));
        return;
    }
    let bars = lost_bars(samples, epoch());
    for (way, title) in [(0, tr("Loss from the user")), (1, tr("Loss to the user"))] {
        let bars: Vec<(u64, Lost)> = bars.iter().map(|(bar, lost)| (*bar, lost[way])).collect();
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong());
            ui.label(dim(&loss_text(&bars)));
        });
        let most = bars.iter().filter_map(|(_, l)| percent(l));
        let most = most.fold(0.0, f32::max).ceil() as u64;
        let graph = Graph::new(ui, top(most, 10), " %");
        let painter = ui.painter_at(graph.rect);
        let width = graph.rect.width() * BAR.as_secs_f32() / SPAN.as_secs_f32();
        for (bar, lost) in &bars {
            let Some(percent) = percent(lost) else {
                continue;
            };
            let color = match percent {
                p if p < AUDIBLE => colors.good,
                p if p < GAPS => colors.audible,
                _ => colors.error,
            };
            let x = graph.x(across(epoch() + BAR * *bar as u32, now));
            // Never quite nothing: a green line means measured and fine.
            let y = graph.y(percent).min(graph.rect.bottom() - 2.0);
            let rect = Rect::from_min_max(
                Pos2::new(x, y),
                Pos2::new(x + width - 1.0, graph.rect.bottom()),
            );
            painter.rect_filled(rect, CornerRadius::ZERO, color);
        }
        graph.times(ui);
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        ui.label(name(
            &tf("■ below {AUDIBLE} %: fine", &[&AUDIBLE]),
            colors.good,
        ));
        let text = tf("■ {AUDIBLE} to {GAPS} %: audible", &[&AUDIBLE, &GAPS]);
        ui.label(name(&text, colors.audible));
        ui.label(name(tr("■ more: gaps"), colors.error));
    });
    let text = tr(
        "Each bar is 5 seconds, counted while you look at this user. From the user only \
                their voice counts.",
    );
    ui.label(RichText::new(text).small().color(colors.dim));
}

/// The background with the scale; what is in it is drawn on top.
struct Graph {
    rect: Rect,
    top: f32,
}

impl Graph {
    fn new(ui: &mut Ui, top: u64, unit: &str) -> Self {
        let size = Vec2::new(ui.available_width(), HEIGHT);
        let (all, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        // Room for half a line of writing above the highest and below the lowest number.
        let mut rect = all.shrink2(Vec2::new(0.0, 6.0));
        rect.min.x += SCALE;
        let graph = Self {
            rect,
            top: top as f32,
        };
        let dim = palette(ui).dim;
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, dim.gamma_multiply(0.08));
        for value in [0, top / 2, top] {
            let y = graph.y(value as f32);
            let line = Stroke::new(1.0_f32, dim.gamma_multiply(0.3));
            painter.hline(rect.x_range(), y, line);
            graph.write(
                ui,
                Pos2::new(rect.left() - 4.0, y),
                Align2::RIGHT_CENTER,
                &format!("{value}{unit}"),
            );
        }
        graph
    }

    fn x(&self, across: f32) -> f32 {
        self.rect.left() + across * self.rect.width()
    }

    fn y(&self, value: f32) -> f32 {
        self.rect.bottom() - (value / self.top).clamp(0.0, 1.0) * self.rect.height()
    }

    fn write(&self, ui: &Ui, at: Pos2, align: Align2, text: &str) {
        let color: Color32 = palette(ui).dim;
        ui.painter()
            .text(at, align, text, FontId::proportional(10.0), color);
    }

    /// Below the graph: how long ago.
    fn times(&self, ui: &mut Ui) {
        let size = Vec2::new(ui.available_width(), 8.0);
        ui.allocate_exact_size(size, egui::Sense::hover());
        let y = self.rect.bottom() + 2.0;
        for (x, align, text) in [
            (0.0, Align2::LEFT_TOP, tr("5 min ago")),
            (0.5, Align2::CENTER_TOP, tr("2.5 min")),
            (1.0, Align2::RIGHT_TOP, tr("now")),
        ] {
            self.write(ui, Pos2::new(self.x(x), y), align, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(start: Instant, second: u64, ping_ms: u32, lost: [u64; 2]) -> Sample {
        Sample {
            at: start + Duration::from_secs(second),
            ping_ms,
            lost: Some(lost.map(|lost| Lost {
                lost,
                all: lost * 10,
            })),
        }
    }

    #[test]
    fn keeps_only_the_last_minutes() {
        let start = Instant::now();
        let mut history = History::default();
        for second in 0..400 {
            history.add_at(start + Duration::from_secs(second), second as u32, None);
        }
        let samples = history.samples();
        assert_eq!(samples.len(), 301);
        assert_eq!(samples[0].ping_ms, 99);
        assert_eq!(samples[300].ping_ms, 399);
    }

    #[test]
    fn breaks_the_line_where_nobody_looked() {
        let start = Instant::now();
        let samples = [(0, 10), (1, 20), (60, 40)].map(|(s, p)| sample(start, s, p, [0, 0]));
        let lines = ping_lines(&samples, start + Duration::from_secs(60));
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), 2);
        assert_eq!(lines[1], vec![[1.0, 40.0]]);
        assert!(lines[0][0][0] > 0.79 && lines[0][0][0] < 0.81);
    }

    #[test]
    fn counts_lost_packets_when_they_were_lost() {
        let start = Instant::now();
        let samples = [
            // Lost before anybody looked.
            sample(start, 0, 10, [100, 7]),
            sample(start, 1, 10, [103, 7]),
            sample(start, 2, 10, [104, 8]),
            // One was only late.
            sample(start, 3, 10, [103, 8]),
            sample(start, 6, 10, [105, 8]),
            // Nobody looked in between.
            sample(start, 60, 10, [900, 90]),
            sample(start, 61, 10, [900, 91]),
        ];
        let bars = lost_bars(&samples, start);
        let bars: BTreeMap<_, _> = bars.iter().map(|(b, l)| (*b, l.map(|l| l.lost))).collect();
        assert_eq!(bars[&0], [4, 1]);
        assert_eq!(bars[&1], [2, 0]);
        assert_eq!(bars[&12], [0, 1]);
        assert_eq!(bars.len(), 3);
    }

    #[test]
    fn loss_in_words() {
        let bars = [(0, 5, 100), (1, 20, 200), (3, 0, 0)];
        let mut bars = bars
            .map(|(bar, lost, all)| (bar, Lost { lost, all }))
            .to_vec();
        assert_eq!(loss_text(&bars), "now –, worst 10 % (20 of 200)");
        bars.pop();
        assert_eq!(loss_text(&bars), "now 10 %, worst 10 % (20 of 200)");
        assert_eq!(loss_text(&[]), "nothing was sent yet");
    }

    #[test]
    fn scale() {
        for (highest, least, expected) in [
            (0, 4, 4),
            (5, 4, 6),
            (7, 4, 10),
            (11, 4, 20),
            (75, 20, 100),
            (186, 20, 200),
            (201, 20, 400),
        ] {
            assert_eq!(top(highest, least), expected);
        }
    }

    #[test]
    fn a_peak_does_not_change_the_usual_ping() {
        let start = Instant::now();
        let samples = [30, 31, 900, 29, 30].map(|p| sample(start, 0, p, [0, 0]));
        assert_eq!(usual(&samples), Some(30));
        assert_eq!(usual(&[]), None);
    }
}
