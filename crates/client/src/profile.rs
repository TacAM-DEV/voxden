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
use voxden_proto::{ClientMsg, ServerMsg, Stats, UserId, MAX_AVATAR_BYTES};

use crate::{chat::TOO_OLD, controller::Shared, theme::palette};

/// Width and height of the pictures this client sends.
const SIDE: u32 = 256;
/// Other clients may send larger ones, but nothing that fills the memory.
const MAX_SIDE: u32 = 1024;
const MAX_FILE: u64 = 50_000_000;
const ENDINGS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const ASK_AGAIN: Duration = Duration::from_secs(10);

fn open(data: &[u8], max_side: u32) -> Result<DynamicImage> {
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
    let image = open(data, 16_000).context("this picture cannot be read")?;
    let side = image.width().min(image.height());
    ensure!(side > 0, "this picture is empty");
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
    let small = DynamicImage::from(small).to_rgb8();
    for quality in [90, 75, 60, 40, 20] {
        let mut jpeg = Vec::new();
        small.write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, quality))?;
        if jpeg.len() <= MAX_AVATAR_BYTES {
            return Ok(jpeg);
        }
    }
    anyhow::bail!("this picture cannot be made small enough")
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

fn load(ctx: &egui::Context, name: &str, data: &[u8]) -> Result<TextureHandle> {
    let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    Ok(ctx.load_texture(name, decode(data)?, options))
}

pub fn is_picture(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str());
    ending.is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// Asks the user for a file. Blocks, so it needs its own thread. `None` = cancelled.
#[cfg(windows)]
fn choose_file() -> Result<Option<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
        OFN_NOCHANGEDIR, OPENFILENAMEW,
    };
    let endings = ENDINGS.map(|e| format!("*.{e}")).join(";");
    let filter: Vec<u16> = format!("Pictures\0{endings}\0\0").encode_utf16().collect();
    let title: Vec<u16> = "Profile picture\0".encode_utf16().collect();
    let mut file = [0u16; 4096];
    // SAFETY: all fields may be zero.
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrFile = file.as_mut_ptr();
    dialog.nMaxFile = file.len() as u32;
    dialog.Flags = OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
    // SAFETY: the strings end with zeros and live until the call returns.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        // SAFETY: no conditions.
        let error = unsafe { CommDlgExtendedError() };
        ensure!(
            error == 0,
            "the dialog for files does not open (error {error})"
        );
        return Ok(None);
    }
    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Ok(Some(std::ffi::OsString::from_wide(&file[..end]).into()))
}

#[cfg(not(windows))]
fn choose_file() -> Result<Option<PathBuf>> {
    let endings = ENDINGS.map(|e| format!("*.{e}")).join(" ");
    let zenity = [
        "--file-selection".into(),
        "--title=Profile picture".into(),
        format!("--file-filter=Pictures | {endings}"),
    ];
    let kdialog = ["--getopenfilename".into(), ".".into(), endings.clone()];
    for (program, arguments) in [("zenity", zenity), ("kdialog", kdialog)] {
        if let Ok(answer) = std::process::Command::new(program).args(arguments).output() {
            let path = String::from_utf8_lossy(&answer.stdout);
            let path = path.trim_end_matches('\n');
            return Ok((!path.is_empty()).then(|| path.into()));
        }
    }
    anyhow::bail!("install zenity or kdialog to choose a file, or drop it onto this window")
}

#[derive(Default)]
enum Choice {
    #[default]
    None,
    /// A file is being chosen or read.
    Busy,
    Ready(Vec<u8>, TextureHandle),
    Failed(String),
}

/// Numbers of one user, asked for while somebody looks at them.
struct Watched {
    asked: Instant,
    latest: Option<(Instant, Stats)>,
    /// The answer before, for the speed.
    before: Option<(Instant, Stats)>,
}

/// What the network task hands over to the window.
#[derive(Default)]
pub struct Inbox {
    /// Hash and file.
    pictures: Vec<(String, Vec<u8>)>,
    stats: HashMap<UserId, Watched>,
}

impl Inbox {
    pub fn receive(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::Avatar { hash, data } => self.pictures.push((hash, data)),
            ServerMsg::Stats(id, stats) => {
                if let Some(watched) = self.stats.get_mut(&id) {
                    watched.before = watched.latest.take();
                    watched.latest = Some((Instant::now(), stats));
                }
            }
            _ => {}
        }
    }

    /// The numbers belong to one connection.
    pub fn clear(&mut self) {
        self.stats.clear();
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
        let mut choice = self.choice.lock().unwrap();
        // A dialog for files may still be open, so do not offer a second one.
        if !matches!(*choice, Choice::Busy) {
            *choice = Choice::None;
        }
    }

    pub fn open_details(&mut self, id: UserId) {
        self.details = Some(id);
    }

    /// A picture was dropped onto the window.
    pub fn take_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.open_mine();
        if matches!(*self.choice.lock().unwrap(), Choice::Busy) {
            return;
        }
        self.read(ctx, move || Ok(Some(path)));
    }

    /// Choosing and shrinking a photo take a while, so not in the window's thread.
    fn read(
        &self,
        ctx: &egui::Context,
        file: impl FnOnce() -> Result<Option<PathBuf>> + Send + 'static,
    ) {
        *self.choice.lock().unwrap() = Choice::Busy;
        let (choice, ctx) = (self.choice.clone(), ctx.clone());
        std::thread::spawn(move || {
            let read = || -> Result<Choice> {
                let Some(path) = file()? else {
                    return Ok(Choice::None);
                };
                let size = std::fs::metadata(&path)?.len();
                ensure!(size <= MAX_FILE, "this file is too large");
                let data = prepare(&std::fs::read(&path)?)?;
                let texture = load(&ctx, "new picture", &data)?;
                Ok(Choice::Ready(data, texture))
            };
            let new = read().unwrap_or_else(|e| Choice::Failed(format!("{e:#}")));
            *choice.lock().unwrap() = new;
            ctx.request_repaint();
        });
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
        window("Profile picture", ctx)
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
                    ui.label("You do not have the right to have a picture on this server.");
                } else {
                    let text = "Everybody on this server can see it. The server keeps it. \
                        You can also drop a file onto this window.";
                    ui.label(RichText::new(text).color(dim));
                }
                if let Choice::Failed(error) = &*choice {
                    ui.colored_label(palette(ui).error, error);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let busy = matches!(*choice, Choice::Busy);
                    if let Choice::Ready(data, _) = &mut *choice {
                        if ui.button("Use this picture").clicked() {
                            let data = std::mem::take(data);
                            shared.send(ClientMsg::SetAvatar(Some(data)));
                            done = true;
                        }
                    }
                    let button = egui::Button::new("Choose a file…");
                    choose = ui.add_enabled(allowed && !busy, button).clicked();
                    if has_one && ui.button("Remove").clicked() {
                        shared.send(ClientMsg::SetAvatar(None));
                        done = true;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            });
        if choose {
            self.read(ctx, choose_file);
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
        window("Connection details", ctx)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(RichText::new(&user.nick).strong());
                let Some((stats, speed)) = watch(shared, user.id) else {
                    ui.label("Waiting for the server…");
                    return;
                };
                let mut rows = vec![
                    ("Version", about(room, user.id)),
                    ("Connected for", duration(stats.connected_seconds)),
                    ("Idle for", duration(stats.idle_seconds)),
                    ("Ping", format!("{} ms", stats.ping_ms)),
                ];
                if let Some(address) = &stats.address {
                    rows.push(("IP address", address.clone()));
                }
                let dim = palette(ui).dim;
                egui::Grid::new("details")
                    .spacing([16.0, 6.0])
                    .show(ui, |ui| {
                        for (name, value) in rows {
                            ui.label(RichText::new(name).color(dim));
                            ui.label(value);
                            ui.end_row();
                        }
                    });
                ui.separator();
                let ways = [stats.from_user, stats.to_user];
                let speed = speed.map(|s| s.map(|s| format!("{}/s", bytes(s))));
                let rows = [
                    (
                        "Packet loss",
                        ways.map(|t| format!("{:.2} %", f64::from(t.loss) / 100.0)),
                    ),
                    ("Packets", ways.map(|t| t.packets.to_string())),
                    ("Data", ways.map(|t| bytes(t.bytes))),
                    ("Right now", speed.unwrap_or_default()),
                ];
                egui::Grid::new("traffic")
                    .spacing([16.0, 6.0])
                    .min_col_width(90.0)
                    .show(ui, |ui| {
                        ui.label("");
                        ui.label(RichText::new("From the user").color(dim));
                        ui.label(RichText::new("To the user").color(dim));
                        ui.end_row();
                        for (name, values) in rows {
                            ui.label(RichText::new(name).color(dim));
                            for value in values {
                                ui.label(value);
                            }
                            ui.end_row();
                        }
                    });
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
        facts.push(("Version", about(room, id)));
    }
    if may_see(room, id) {
        // Keep the lines while the answer is on its way, so nothing jumps.
        let text = watch(shared, id).map(|(stats, _)| duration(stats.connected_seconds));
        facts.push(("Connected for", text.unwrap_or("…".into())));
    }
    facts
}

pub fn may_see(room: &Room, id: UserId) -> bool {
    room.has_profiles() && (id == room.my_id || room.can("b_client_info_view"))
}

/// Why the menu entries for this are greyed out.
pub fn hint(room: &Room) -> &'static str {
    if room.has_profiles() {
        "You do not have the right to do that"
    } else {
        TOO_OLD
    }
}

fn about(room: &Room, id: UserId) -> String {
    match room.about.get(&id) {
        None => "not known".into(),
        Some((version, system)) if system.is_empty() => version.clone(),
        Some((version, system)) => format!("{version} on {system}"),
    }
}

fn window<'a>(title: &'a str, ctx: &egui::Context) -> egui::Window<'a> {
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
        _ if days > 0 => format!("{days} d {} h", hours % 24),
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
