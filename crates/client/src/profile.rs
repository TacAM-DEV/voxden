//! Profile pictures and what the server knows about the connections of users.

use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use eframe::egui::{self, Color32, ColorImage, RichText, TextureHandle, Ui, Vec2};
use image::{
    codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageDecoder, ImageFormat,
    ImageReader, Limits, Rgba, RgbaImage,
};
use voxden_core::room::Room;
use voxden_proto::{ClientMsg, Lost, ServerMsg, Stats, UserId, MAX_AVATAR_BYTES, NOT_MEASURED};

use crate::{
    chat::TOO_OLD,
    controller::Shared,
    graph::History,
    lang::{later, tf, tr},
    theme::palette,
};

/// Width and height of the pictures this client sends.
const SIDE: u32 = 256;
/// Other clients may send larger ones, but nothing that fills the memory.
const MAX_SIDE: u32 = 1024;
const MAX_FILE: u64 = 50_000_000;
const ENDINGS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const ASK_AGAIN: Duration = Duration::from_secs(10);

pub fn open(data: &[u8], max_side: u32) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// The middle of the picture as a small square file. Nothing else of the original is in
/// it, such as the place where a photo was taken.
fn prepare(data: &[u8]) -> Result<Vec<u8>> {
    let image = open(data, 16_000).context(tr("this picture cannot be read"))?;
    let side = image.width().min(image.height());
    ensure!(side > 0, tr("this picture is empty"));
    let (x, y) = ((image.width() - side) / 2, (image.height() - side) / 2);
    let square = image.crop_imm(x, y, side, side);
    let size = side.min(SIDE);
    let mut small = square
        .resize_exact(size, size, FilterType::Lanczos3)
        .to_rgba8();
    if small.pixels().any(|p| p.0[3] < 255) {
        let mut png = Vec::new();
        small.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
        if png.len() <= MAX_AVATAR_BYTES {
            return Ok(png);
        }
        on_grey(&mut small);
    }
    let small = as_jpeg(small)?;
    small.context(tr("this picture cannot be made small enough"))
}

/// The whole picture as a small file, for the server. Nothing else of the original is in it.
pub fn prepare_wide(data: &[u8]) -> Result<Vec<u8>> {
    const WIDTH: f32 = 960.0;
    const HEIGHT: f32 = 320.0;
    let image = open(data, 16_000).context(tr("this picture cannot be read"))?;
    let (width, height) = (image.width() as f32, image.height() as f32);
    ensure!(width > 0.0 && height > 0.0, tr("this picture is empty"));
    let largest = (WIDTH / width).min(HEIGHT / height).min(1.0);
    for part in [1.0, 0.7, 0.5, 0.3] {
        let side = |length: f32| ((length * largest * part).round() as u32).max(1);
        let mut small = image
            .resize_exact(side(width), side(height), FilterType::Lanczos3)
            .to_rgba8();
        // Logos stay sharp as PNG, and transparent.
        let mut png = Vec::new();
        small.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
        if png.len() <= MAX_AVATAR_BYTES {
            return Ok(png);
        }
        on_grey(&mut small);
        if let Some(jpeg) = as_jpeg(small)? {
            return Ok(jpeg);
        }
    }
    anyhow::bail!(tr("this picture cannot be made small enough"))
}

/// As good as it fits into a message, `None` if it does not.
fn as_jpeg(image: RgbaImage) -> Result<Option<Vec<u8>>> {
    let small = DynamicImage::from(image).to_rgb8();
    for quality in [90, 75, 60, 40, 20] {
        let mut jpeg = Vec::new();
        small.write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, quality))?;
        if jpeg.len() <= MAX_AVATAR_BYTES {
            return Ok(Some(jpeg));
        }
    }
    Ok(None)
}

/// JPEG knows no transparency. This grey goes with the light and the dark theme.
fn on_grey(image: &mut RgbaImage) {
    for Rgba([r, g, b, a]) in image.pixels_mut() {
        for c in [r, g, b] {
            *c = ((u32::from(*c) * u32::from(*a) + 128 * (255 - u32::from(*a))) / 255) as u8;
        }
        *a = 255;
    }
}

/// A picture from somebody else, so the limits are tight.
fn decode(data: &[u8]) -> Result<ColorImage> {
    let image = open(data, MAX_SIDE)?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, &image))
}

pub fn load(ctx: &egui::Context, name: &str, data: &[u8]) -> Result<TextureHandle> {
    let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    Ok(ctx.load_texture(name, decode(data)?, options))
}

pub fn is_picture(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str());
    ending.is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// Asks the user for a picture. Blocks, so it needs its own thread. `None` = cancelled.
pub fn choose_file(title: &str) -> Result<Option<PathBuf>> {
    crate::files::open(title, (tr("Pictures"), &ENDINGS))
}

#[derive(Default)]
pub enum Choice {
    #[default]
    None,
    /// A file is being chosen or read.
    Busy,
    Ready(Vec<u8>, TextureHandle),
    Failed(String),
}

/// Lets the user choose anew.
pub fn forget(choice: &Mutex<Choice>) {
    let mut choice = choice.lock().unwrap();
    // A dialog for files may still be open, so do not offer a second one.
    if !matches!(*choice, Choice::Busy) {
        *choice = Choice::None;
    }
}

/// Choosing and shrinking a photo take a while, so not in the window's thread.
pub fn read(
    choice: &Arc<Mutex<Choice>>,
    ctx: &egui::Context,
    name: &'static str,
    file: impl FnOnce() -> Result<Option<PathBuf>> + Send + 'static,
    prepare: fn(&[u8]) -> Result<Vec<u8>>,
) {
    *choice.lock().unwrap() = Choice::Busy;
    let (choice, ctx) = (choice.clone(), ctx.clone());
    std::thread::spawn(move || {
        let read = || -> Result<Choice> {
            let Some(path) = file()? else {
                return Ok(Choice::None);
            };
            let size = std::fs::metadata(&path)?.len();
            ensure!(size <= MAX_FILE, tr("this file is too large"));
            let data = prepare(&std::fs::read(&path)?)?;
            let texture = load(&ctx, name, &data)?;
            Ok(Choice::Ready(data, texture))
        };
        let new = read().unwrap_or_else(|e| Choice::Failed(format!("{e:#}")));
        *choice.lock().unwrap() = new;
        ctx.request_repaint();
    });
}

/// Numbers of one user, asked for while somebody looks at them.
struct Watched {
    asked: Instant,
    /// From and to the user; older servers do not say it.
    lost: Option<[Lost; 2]>,
    latest: Option<(Instant, Stats)>,
    /// The answer before, for the speed.
    before: Option<(Instant, Stats)>,
}

/// What the network task hands over to the window.
#[derive(Default)]
pub struct Inbox {
    /// Hash and file.
    pictures: Vec<(String, Vec<u8>)>,
    /// Icons of groups: number and file.
    pub icons: Vec<(u32, Vec<u8>)>,
    /// The picture of the server: hash and file.
    pub banner: Option<(String, Vec<u8>)>,
    stats: HashMap<UserId, Watched>,
    /// Kept also while nobody looks, until the connection ends.
    history: HashMap<UserId, History>,
}

impl Inbox {
    pub fn receive(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::Avatar { hash, data } => self.pictures.push((hash, data)),
            ServerMsg::Icon { id, data } => self.icons.push((id, data)),
            ServerMsg::Banner { hash, data } => self.banner = Some((hash, data)),
            ServerMsg::LostPackets {
                id,
                from_user,
                to_user,
            } => {
                if let Some(watched) = self.stats.get_mut(&id) {
                    watched.lost = Some([from_user, to_user]);
                }
            }
            ServerMsg::Stats(id, stats) => {
                if let Some(watched) = self.stats.get_mut(&id) {
                    let now = Instant::now();
                    let history = self.history.entry(id).or_default();
                    history.add(stats.ping_ms, watched.lost);
                    watched.before = watched.latest.take();
                    watched.latest = Some((now, stats));
                }
            }
            _ => {}
        }
    }

    /// The numbers belong to one connection.
    pub fn clear(&mut self) {
        self.stats.clear();
        self.history.clear();
    }
}

/// The newest numbers and the bytes per second from and to the user.
fn watch(shared: &Shared, id: UserId) -> Option<(Stats, Option<[u64; 2]>)> {
    const EVERY: Duration = Duration::from_secs(1);
    let mut inbox = shared.inbox.lock().unwrap();
    inbox.stats.retain(|_, w| w.asked.elapsed() < EVERY * 3);
    let ask = inbox
        .stats
        .get(&id)
        .is_none_or(|w| w.asked.elapsed() >= EVERY);
    let watched = inbox.stats.entry(id).or_insert_with(|| Watched {
        asked: Instant::now(),
        lost: None,
        latest: None,
        before: None,
    });
    if ask {
        watched.asked = Instant::now();
        shared.send(ClientMsg::GetStats(id));
    }
    let (at, now) = watched.latest.as_ref()?;
    let speed = watched.before.as_ref().map(|(before_at, before)| {
        let seconds = at.duration_since(*before_at).as_secs_f64().max(0.1);
        let speed = |now: u64, before: u64| (now.saturating_sub(before) as f64 / seconds) as u64;
        [
            speed(now.from_user.bytes, before.from_user.bytes),
            speed(now.to_user.bytes, before.to_user.bytes),
        ]
    });
    Some((now.clone(), speed))
}

#[derive(Default)]
pub struct Profiles {
    /// By hash; `None` if the file is broken.
    pictures: HashMap<String, Option<TextureHandle>>,
    asked: HashMap<String, Instant>,
    show_mine: bool,
    choice: Arc<Mutex<Choice>>,
    details: Option<UserId>,
}

impl Profiles {
    /// The connection is gone. The pictures stay, as the next one needs them again.
    pub fn close(&mut self) {
        self.show_mine = false;
        self.details = None;
        self.asked.clear();
    }

    /// The picture of a user, if there is one and it has arrived.
    pub fn picture(
        &mut self,
        ctx: &egui::Context,
        shared: &Shared,
        room: &Room,
        id: UserId,
    ) -> Option<TextureHandle> {
        let arrived = std::mem::take(&mut shared.inbox.lock().unwrap().pictures);
        for (hash, data) in arrived {
            if self.pictures.len() > 200 {
                self.pictures.clear();
            }
            let picture = load(ctx, &hash, &data).ok();
            self.pictures.insert(hash, picture);
        }
        let hash = room.avatars.get(&id)?;
        if let Some(picture) = self.pictures.get(hash) {
            return picture.clone();
        }
        let asked = self.asked.get(hash);
        if asked.is_none_or(|at| at.elapsed() > ASK_AGAIN) {
            self.asked.insert(hash.clone(), Instant::now());
            shared.send(ClientMsg::GetAvatar(id));
        }
        None
    }

    pub fn open_mine(&mut self) {
        self.show_mine = true;
        forget(&self.choice);
    }

    pub fn open_details(&mut self, id: UserId) {
        self.details = Some(id);
    }

    /// Closes the details, which have a window of their own.
    pub fn close_details(&mut self) {
        self.details = None;
    }

    /// A picture was dropped onto the window.
    pub fn take_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.open_mine();
        if matches!(*self.choice.lock().unwrap(), Choice::Busy) {
            return;
        }
        read(
            &self.choice,
            ctx,
            "new picture",
            move || Ok(Some(path)),
            prepare,
        );
    }

    /// Shows what is open. Called once per frame while connected.
    pub fn show(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        self.mine_window(ctx, shared, room);
        self.details_window(ctx, shared, room);
    }

    fn mine_window(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        if !self.show_mine {
            return;
        }
        let current = self.picture(ctx, shared, room, room.my_id);
        let allowed = room.right("i_client_max_avatar_filesize") != 0;
        let has_one = room.avatars.contains_key(&room.my_id);
        let (mut open, mut done, mut choose) = (true, false, false);
        window(tr("Profile picture"), ctx)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(300.0);
                let mut choice = self.choice.lock().unwrap();
                let shown = match &*choice {
                    Choice::Ready(_, new) => Some(new),
                    _ => current.as_ref(),
                };
                ui.vertical_centered(|ui| match shown {
                    Some(picture) => image(ui, picture, 192.0),
                    None => placeholder(ui, 192.0),
                });
                ui.add_space(4.0);
                let dim = palette(ui).dim;
                if !allowed {
                    ui.label(tr(
                        "You do not have the right to have a picture on this server.",
                    ));
                } else {
                    let text = tr("Everybody on this server can see it. The server keeps it. \
                        You can also drop a file onto this window.");
                    ui.label(RichText::new(text).color(dim));
                }
                if let Choice::Failed(error) = &*choice {
                    ui.colored_label(palette(ui).error, error);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let busy = matches!(*choice, Choice::Busy);
                    if let Choice::Ready(data, _) = &mut *choice {
                        if ui.button(tr("Use this picture")).clicked() {
                            let data = std::mem::take(data);
                            shared.send(ClientMsg::SetAvatar(Some(data)));
                            done = true;
                        }
                    }
                    let button = egui::Button::new(tr("Choose a file…"));
                    choose = ui.add_enabled(allowed && !busy, button).clicked();
                    if has_one && ui.button(tr("Remove")).clicked() {
                        shared.send(ClientMsg::SetAvatar(None));
                        done = true;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            });
        if choose {
            let file = || choose_file(tr("Profile picture"));
            read(&self.choice, ctx, "new picture", file, prepare);
        }
        if done || !open {
            self.show_mine = false;
        }
    }

    fn details_window(&mut self, ctx: &egui::Context, shared: &Shared, room: &Room) {
        let Some(user) = self.details.and_then(|id| room.user(id)) else {
            self.details = None;
            return;
        };
        let mut open = true;
        // The same window for everybody, so it stays where the user put it.
        let size = Vec2::new(400.0, 740.0);
        crate::window::show(ctx, later("Connection details"), size, &mut open, |ui| {
            ui.set_width(ui.available_width().max(340.0));
            ui.label(RichText::new(&user.nick).strong());
            let Some((stats, speed)) = watch(shared, user.id) else {
                ui.label(tr("Waiting for the server…"));
                return;
            };
            let mut rows = vec![
                (tr("Version"), about(room, user.id)),
                (tr("Connected for"), duration(stats.connected_seconds)),
                (tr("Idle for"), duration(stats.idle_seconds)),
                (tr("Ping"), format!("{} ms", stats.ping_ms)),
            ];
            if let Some(address) = &stats.address {
                rows.push((tr("IP address"), address.clone()));
            }
            let dim = palette(ui).dim;
            egui::Grid::new("details")
                .spacing([14.0, 4.0])
                .min_row_height(crate::app::FACT_ROW)
                .show(ui, |ui| {
                    for (name, value) in rows {
                        ui.label(RichText::new(name).color(dim));
                        ui.label(value);
                        ui.end_row();
                    }
                });
            ui.separator();
            let samples = {
                let inbox = shared.inbox.lock().unwrap();
                inbox.history.get(&user.id).map(History::samples)
            };
            let samples = samples.unwrap_or_default();
            let lost = samples.last().and_then(|s| s.lost);
            let ways = [stats.from_user, stats.to_user];
            let speed = speed.map(|s| s.map(|s| format!("{}/s", bytes(s))));
            let rows = [
                (
                    tr("Packet loss"),
                    ways.map(|t| match t.loss {
                        NOT_MEASURED => "–".into(),
                        loss => format!("{:.2} %", f64::from(loss) / 100.0),
                    }),
                ),
                (
                    tr("Lost packets"),
                    lost.map_or(["–".into(), "–".into()], |l| {
                        l.map(|l| l.lost.to_string())
                    }),
                ),
                (tr("Packets"), ways.map(|t| t.packets.to_string())),
                (tr("Data"), ways.map(|t| bytes(t.bytes))),
                (tr("Right now"), speed.unwrap_or_default()),
            ];
            egui::Grid::new("traffic")
                .spacing([14.0, 4.0])
                .min_row_height(crate::app::FACT_ROW)
                .min_col_width(90.0)
                .show(ui, |ui| {
                    ui.label("");
                    ui.label(RichText::new(tr("From the user")).color(dim));
                    ui.label(RichText::new(tr("To the user")).color(dim));
                    ui.end_row();
                    for (name, values) in rows {
                        ui.label(RichText::new(name).color(dim));
                        for value in values {
                            ui.label(value);
                        }
                        ui.end_row();
                    }
                });
            ui.separator();
            crate::graph::show(ui, &samples);
        });
        if !open {
            self.details = None;
        }
    }
}

/// The first lines on the right side of the main window; the window for details has more.
pub fn facts(shared: &Shared, room: &Room, id: UserId) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    if room.about.contains_key(&id) {
        facts.push((tr("Version"), about(room, id)));
    }
    if may_see(room, id) {
        // Keep the lines while the answer is on its way, so nothing jumps.
        let text = watch(shared, id).map(|(stats, _)| duration(stats.connected_seconds));
        facts.push((tr("Connected for"), text.unwrap_or("…".into())));
    }
    facts
}

pub fn may_see(room: &Room, id: UserId) -> bool {
    room.has_profiles() && (id == room.my_id || room.can("b_client_info_view"))
}

/// Why the menu entries for this are greyed out.
pub fn hint(room: &Room) -> &'static str {
    if room.has_profiles() {
        tr("You do not have the right to do that")
    } else {
        tr(TOO_OLD)
    }
}

fn about(room: &Room, id: UserId) -> String {
    match room.about.get(&id) {
        None => tr("not known").into(),
        Some((version, system)) if system.is_empty() => version.clone(),
        Some((version, system)) => tf("{version} on {system}", &[&version, &system]),
    }
}

pub fn window<'a>(title: &'a str, ctx: &egui::Context) -> egui::Window<'a> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_TOP)
        .default_pos(ctx.screen_rect().center_top() + Vec2::new(0.0, 80.0))
}

pub fn image(ui: &mut Ui, picture: &TextureHandle, side: f32) {
    let image = egui::Image::new((picture.id(), Vec2::splat(side))).corner_radius(side / 12.0);
    let response = ui.add(image);
    if side < 100.0 {
        response.on_hover_ui(|ui| {
            ui.image((picture.id(), Vec2::splat(SIDE as f32)));
        });
    }
}

fn placeholder(ui: &mut Ui, side: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    let colors = palette(ui);
    let painter = ui.painter();
    painter.rect_filled(rect, side / 12.0, colors.dim.gamma_multiply(0.15));
    let color: Color32 = colors.dim.gamma_multiply(0.5);
    let at = |x: f32, y: f32| rect.min + Vec2::new(x, y) * side;
    painter.circle_filled(at(0.5, 0.38), side * 0.15, color);
    let shoulders = egui::Rect::from_min_max(at(0.24, 0.6), at(0.76, 0.82));
    painter.rect_filled(shoulders, side * 0.11, color);
}

fn duration(seconds: u64) -> String {
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    match () {
        _ if days > 0 => tf("{days} d {} h", &[&days, &(hours % 24)]),
        _ if hours > 0 => format!("{hours} h {} min", minutes % 60),
        _ if minutes > 0 => format!("{minutes} min {} s", seconds % 60),
        _ => format!("{seconds} s"),
    }
}

fn bytes(n: u64) -> String {
    let n = n as f64;
    match n {
        _ if n >= 1e9 => format!("{:.2} GB", n / 1e9),
        _ if n >= 1e6 => format!("{:.1} MB", n / 1e6),
        _ if n >= 1e3 => format!("{:.1} KB", n / 1e3),
        _ => format!("{n} B"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxden_proto::is_avatar;

    fn file(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut data = Vec::new();
        let image = DynamicImage::from(image.clone());
        let image = match format {
            ImageFormat::Jpeg => image.to_rgb8().into(),
            _ => image,
        };
        image.write_to(&mut Cursor::new(&mut data), format).unwrap();
        data
    }

    /// Nothing is harder to make small than noise.
    fn noise(width: u32, height: u32, alpha: bool) -> RgbaImage {
        let mut x = 1u32;
        RgbaImage::from_fn(width, height, |_, _| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [r, g, b, a] = x.to_be_bytes();
            Rgba([r, g, b, if alpha { a } else { 255 }])
        })
    }

    #[test]
    fn every_picture_becomes_a_small_square() {
        for (image, format) in [
            (noise(900, 400, false), ImageFormat::Jpeg),
            (noise(300, 800, true), ImageFormat::Png),
            (noise(256, 256, false), ImageFormat::Bmp),
            (noise(40, 30, true), ImageFormat::WebP),
        ] {
            let side = image.width().min(image.height()).min(SIDE) as usize;
            let small = prepare(&file(&image, format)).unwrap();
            assert!(is_avatar(&small), "{format:?}: {} bytes", small.len());
            assert_eq!(decode(&small).unwrap().size, [side, side]);
        }
        assert!(prepare(b"not a picture").is_err());
    }

    #[test]
    fn the_middle_is_kept_and_stays_transparent() {
        let image = RgbaImage::from_fn(300, 100, |x, _| match x {
            100..200 => Rgba([200, 0, 0, 100]),
            _ => Rgba([0, 0, 255, 255]),
        });
        let small = prepare(&file(&image, ImageFormat::Png)).unwrap();
        let small = open(&small, SIDE).unwrap().to_rgba8();
        assert_eq!(small.dimensions(), (100, 100));
        let Rgba([r, _, b, a]) = *small.get_pixel(50, 50);
        assert!(r.abs_diff(200) < 4 && b < 4 && a.abs_diff(100) < 2);
    }

    #[test]
    fn the_picture_of_the_server_keeps_its_shape() {
        for (image, format, ratio) in [
            (noise(1920, 480, false), ImageFormat::Jpeg, 4.0),
            (noise(600, 1200, true), ImageFormat::Png, 0.5),
        ] {
            let small = prepare_wide(&file(&image, format)).unwrap();
            assert!(is_avatar(&small), "{} bytes", small.len());
            let [width, height] = decode(&small).unwrap().size;
            assert!(width <= 960 && height <= 320);
            assert!((width as f32 / height as f32 - ratio).abs() < 0.05);
        }
        let logo = RgbaImage::from_pixel(400, 100, Rgba([200, 0, 0, 100]));
        let small = prepare_wide(&file(&logo, ImageFormat::Png)).unwrap();
        let small = open(&small, 960).unwrap().to_rgba8();
        assert_eq!(small.dimensions(), (400, 100), "not made larger");
        assert_eq!(small.get_pixel(5, 5).0[3], 100, "still transparent");
        assert!(prepare_wide(b"not a picture").is_err());
    }

    #[test]
    fn huge_pictures_of_others_are_refused() {
        let data = file(&RgbaImage::new(MAX_SIDE + 1, 1), ImageFormat::Png);
        assert!(decode(&data).is_err());
    }

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!(duration(59), "59 s");
        assert_eq!(duration(3 * 3600 + 125), "3 h 2 min");
        assert_eq!(duration(90_000), "1 d 1 h");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1_234_567), "1.2 MB");
    }
}
