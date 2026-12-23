//! The description of a channel with its BBCode. Pictures are on addresses of others, who learn
//! the IP address of everybody that loads them, so the user is asked before.

use std::{
    collections::{BTreeSet, HashMap},
    io::Cursor,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{ensure, Context as _, Result};
use eframe::egui::{
    self, Color32, ColorImage, CursorIcon, FontId, ImageData, Label, Layout, RichText, Sense,
    TextureHandle, TextureOptions, Ui, Vec2,
};
use image::{
    codecs::{gif::GifDecoder, webp::WebPDecoder},
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, Limits, RgbaImage,
};

use crate::{
    bbcode::{self, Align, Item, Row, Style},
    controller::Shared,
    lang::{later, tf, tr},
    settings::{server_key, Settings},
    theme::{bold, palette, strong_color},
};

const MAX_FILE: u64 = 10 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
/// Larger pictures are made smaller, as they never get more room.
const SHOWN_SIDE: u32 = 1024;
const MOVING_SIDE: u32 = 480;
/// Of all frames of one picture together, 4 bytes each. A longer film begins anew there.
const MAX_PIXELS: usize = 20_000_000;
/// Of all pictures together: a text can name hundreds, to fill the memory of whoever reads it.
const MAX_PIXELS_TOGETHER: usize = 100_000_000;
const MAX_PICTURES: usize = 100;
const AT_ONCE: usize = 4;
/// More loaded pictures than this are forgotten with the next channel.
const KEPT: usize = 60;

/// Frames, and the time in ms at which each one ends.
type Film = Vec<(Arc<ColorImage>, u64)>;

enum Picture {
    Waiting,
    Loading,
    /// The number of the frame that the texture has.
    Ready(TextureHandle, Film, usize),
    Failed(String),
}

#[derive(Default)]
pub struct Description {
    text: String,
    rows: Vec<Row>,
    /// Where the pictures of this text are.
    hosts: BTreeSet<String>,
    /// The user wants the pictures of this text, or of this server.
    wanted: bool,
    pictures: Arc<Mutex<HashMap<String, Picture>>>,
}

impl Description {
    pub fn show(&mut self, ui: &mut Ui, shared: &Shared, settings: &mut Settings, text: &str) {
        if self.text != text {
            self.read(text);
        }
        let server = server_key(&settings.address);
        let always = settings.pictures_from.contains(&server);
        if !self.hosts.is_empty() && !always && !self.wanted {
            let hosts: Vec<_> = self.hosts.iter().map(String::as_str).collect();
            let question = tf(
                "With pictures from {hosts}. Whoever runs these addresses sees your IP address when \
                they load.",
                &[&hosts.join(", ")],
            );
            ui.label(RichText::new(question).color(palette(ui).dim));
            ui.horizontal(|ui| {
                self.wanted = ui.button(tr("Show pictures")).clicked();
                if ui.button(tr("Always on this server")).clicked() {
                    settings.pictures_from.insert(server);
                }
            });
            ui.add_space(4.0);
        }
        let load = always || self.wanted;
        if load {
            self.load(ui.ctx());
        }
        if let Some(link) = self.rows(ui, load) {
            crate::chat::follow(ui.ctx(), shared, &link);
        }
    }

    /// Returns the link that was clicked.
    fn rows(&self, ui: &mut Ui, load: bool) -> Option<String> {
        let mut clicked = None;
        ui.scope(|ui| {
            // As close as the lines of a text that wraps.
            ui.spacing_mut().item_spacing.y = 1.0;
            for row in &self.rows {
                self.row(ui, row, load, &mut clicked);
            }
        });
        clicked
    }

    fn read(&mut self, text: &str) {
        self.text = text.to_string();
        self.rows = bbcode::parse(text);
        self.wanted = false;
        self.hosts = urls(&self.rows).filter_map(host).collect();
        let mut pictures = self.pictures.lock().unwrap();
        if pictures.len() > KEPT || pixels_of(&pictures) > MAX_PIXELS_TOGETHER / 2 {
            pictures.retain(|_, p| matches!(p, Picture::Loading));
        }
        // Another try for what failed, and nobody waits for the others any more.
        pictures.retain(|_, p| !matches!(p, Picture::Failed(_) | Picture::Waiting));
    }

    fn load(&self, ctx: &egui::Context) {
        let mut pictures = self.pictures.lock().unwrap();
        for (number, url) in urls(&self.rows).enumerate() {
            if !pictures.contains_key(url) {
                let new = match number < MAX_PICTURES {
                    true => Picture::Waiting,
                    false => Picture::Failed(tr(TOO_MANY).into()),
                };
                pictures.insert(url.to_string(), new);
            }
        }
        let loading = pictures.values().filter(|p| matches!(p, Picture::Loading));
        let free = AT_ONCE.saturating_sub(loading.count());
        let waiting = pictures
            .iter_mut()
            .filter(|(_, p)| matches!(p, Picture::Waiting));
        for (url, picture) in waiting.take(free) {
            *picture = Picture::Loading;
            let (url, all, ctx) = (url.clone(), self.pictures.clone(), ctx.clone());
            std::thread::spawn(move || {
                // Whatever is wrong with the file, the others still load.
                let film = std::panic::catch_unwind(|| fetch(&url).and_then(|d| decode(&d)))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("broken")));
                let mut all = all.lock().unwrap();
                let new = match film {
                    Ok(film) if pixels_of(&all) + pixels(&film) > MAX_PIXELS_TOGETHER => {
                        Picture::Failed(tr(TOO_MANY).into())
                    }
                    Ok(film) => {
                        let first = ImageData::Color(film[0].0.clone());
                        let texture = ctx.load_texture(&url, first, TextureOptions::LINEAR);
                        Picture::Ready(texture, film, 0)
                    }
                    Err(e) => Picture::Failed(format!("{e:#}")),
                };
                all.insert(url, new);
                ctx.request_repaint();
            });
        }
    }

    fn row(&self, ui: &mut Ui, row: &Row, load: bool, clicked: &mut Option<String>) {
        if let [Item::Rule] = row.items[..] {
            ui.separator();
            return;
        }
        let whole = ui.available_width();
        // The size in one line. Not measured from what was drawn: text that wraps would then
        // make its own line higher with every frame.
        let mut size = Vec2::ZERO;
        for item in &row.items {
            let item = self.size(ui, item, load);
            size = Vec2::new(size.x + item.x, size.y.max(item.y));
        }
        let indent = row.indent as f32 * 14.0;
        if indent + size.x > whole {
            // In more than one line, each is as high as it needs to be.
            size = Vec2::new(whole, 0.0);
        }
        let before = match row.align {
            Align::Left => indent,
            Align::Center => ((whole - size.x) / 2.0).floor(),
            Align::Right => (whole - size.x).floor(),
        };
        // Small text and pictures stand on the same line as large text.
        let layout = Layout::left_to_right(egui::Align::Max).with_main_wrap(true);
        ui.allocate_ui_with_layout(Vec2::new(whole, size.y), layout, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
            ui.add_space(before);
            if row.items.is_empty() {
                ui.label(" ");
            }
            for item in &row.items {
                let response = self.item(ui, item, load);
                let link = match item {
                    Item::Text { link, .. } | Item::Picture { link, .. } => link.as_ref(),
                    _ => None,
                };
                if let Some(link) = link {
                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                    if response.on_hover_text(link).clicked() {
                        *clicked = Some(link.clone());
                    }
                }
            }
        });
    }

    fn size(&self, ui: &Ui, item: &Item, load: bool) -> Vec2 {
        let text = match item {
            Item::Text { text, style, link } => styled(ui, text, style, link.is_some()),
            Item::Missing(name) => RichText::new(missing(name)),
            Item::Rule => return Vec2::ZERO,
            Item::Picture { url, .. } => {
                if let Some(Picture::Ready(texture, ..)) = self.pictures.lock().unwrap().get(url) {
                    if load {
                        return shown_size(texture, ui.available_width());
                    }
                }
                RichText::new(self.instead(url, load).0)
            }
        };
        let text = egui::WidgetText::from(text);
        let wrap = Some(egui::TextWrapMode::Extend);
        let galley = text.into_galley(ui, wrap, f32::INFINITY, egui::TextStyle::Body);
        galley.size()
    }

    /// The text for a picture that is not there, and what the mouse shows on it.
    fn instead(&self, url: &str, load: bool) -> (&'static str, String) {
        if !load {
            return (tr("[picture]"), url.to_string());
        }
        match self.pictures.lock().unwrap().get(url) {
            Some(Picture::Failed(e)) => (tr("[picture did not load]"), format!("{url}\n{e}")),
            // Not a spinner: it would draw the whole window again all the time.
            _ => (tr("[picture loading…]"), url.to_string()),
        }
    }

    fn item(&self, ui: &mut Ui, item: &Item, load: bool) -> egui::Response {
        let dim = palette(ui).dim;
        let note = |ui: &mut Ui, text: String| ui.label(RichText::new(text).color(dim));
        match item {
            Item::Text { text, style, link } => {
                let text = styled(ui, text, style, link.is_some());
                match link {
                    // Selecting text would take the click.
                    Some(_) => ui.add(Label::new(text).selectable(false).sense(Sense::click())),
                    None => ui.label(text),
                }
            }
            Item::Missing(name) => note(ui, missing(name))
                .on_hover_text(tr("This picture is a file of the old TeamSpeak server.")),
            Item::Rule => ui.separator(),
            Item::Picture { url, link } => {
                if load {
                    if let Some(Picture::Ready(texture, film, frame)) =
                        self.pictures.lock().unwrap().get_mut(url)
                    {
                        return picture(ui, texture, film, frame, link.is_some());
                    }
                }
                let (text, hint) = self.instead(url, load);
                note(ui, text.to_string()).on_hover_text(hint)
            }
        }
    }
}

const TOO_MANY: &str = later("There are too many or too large pictures in this text.");

fn pixels(film: &Film) -> usize {
    film.iter().map(|(image, _)| image.pixels.len()).sum()
}

fn pixels_of(pictures: &HashMap<String, Picture>) -> usize {
    let films = pictures.values().filter_map(|p| match p {
        Picture::Ready(_, film, _) => Some(pixels(film)),
        _ => None,
    });
    films.sum()
}

fn missing(name: &str) -> String {
    tf("[picture {name}]", &[&name])
}

/// Never wider than there is room.
fn shown_size(texture: &TextureHandle, room: f32) -> Vec2 {
    let size = texture.size_vec2();
    size * (room / size.x).min(1.0)
}

fn picture(
    ui: &mut Ui,
    texture: &mut TextureHandle,
    film: &Film,
    frame: &mut usize,
    is_link: bool,
) -> egui::Response {
    let size = shown_size(texture, ui.max_rect().width());
    let sense = match is_link {
        true => Sense::click(),
        false => Sense::hover(),
    };
    let response = ui.add(egui::Image::new((texture.id(), size)).sense(sense));
    if film.len() > 1 && ui.is_rect_visible(response.rect) {
        let (now, left) = frame_at(film, ui.input(|i| i.time));
        if now != *frame {
            *frame = now;
            let new = ImageData::Color(film[now].0.clone());
            texture.set(new, TextureOptions::LINEAR);
        }
        ui.ctx().request_repaint_after(left);
    }
    response
}

fn urls(rows: &[Row]) -> impl Iterator<Item = &str> {
    rows.iter()
        .flat_map(|r| &r.items)
        .filter_map(|item| match item {
            Item::Picture { url, .. } => Some(url.as_str()),
            _ => None,
        })
}

fn host(url: &str) -> Option<String> {
    let host = url.split("://").nth(1)?.split(['/', '?', '#']).next()?;
    // The part before an @ is a name and only looks like an address.
    Some(host.rsplit('@').next()?.to_lowercase())
}

/// Not into the network of the user: the channel's text is by others.
fn is_public(host: &str) -> bool {
    let name = host.split(':').next().unwrap_or_default();
    let last = name.rsplit('.').next().unwrap_or_default();
    name.contains('.')
        && last.starts_with(|c: char| c.is_ascii_alphabetic())
        && !["local", "lan", "home", "internal", "localhost", "arpa"].contains(&last)
}

fn fetch(url: &str) -> Result<Vec<u8>> {
    ensure!(host(url).is_some_and(|h| is_public(&h)), "not on the web");
    let agent = crate::update::agent(true, Duration::from_secs(30));
    let mut response = agent.get(url).call()?;
    let body = response.body_mut().with_config().limit(MAX_FILE);
    Ok(body.read_to_vec()?)
}

fn decode(data: &[u8]) -> Result<Film> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    let film = match image::guess_format(data).context(tr("this is not a picture"))? {
        ImageFormat::Gif => {
            let mut gif = GifDecoder::new(Cursor::new(data))?;
            gif.set_limits(limits)?;
            film(gif.into_frames())
        }
        ImageFormat::WebP => {
            let mut webp = WebPDecoder::new(Cursor::new(data))?;
            webp.set_limits(limits)?;
            match webp.has_animation() {
                true => film(webp.into_frames()),
                false => Vec::new(),
            }
        }
        _ => Vec::new(),
    };
    if film.len() > 1 {
        return Ok(film);
    }
    let image = crate::profile::open(data, MAX_SIDE)?.to_rgba8();
    Ok(vec![(shrunk(image, SHOWN_SIDE), 0)])
}

/// Stops at a frame that is broken: what came before can still be shown.
fn film(frames: image::Frames) -> Film {
    let (mut film, mut end, mut pixels) = (Vec::new(), 0, 0);
    for frame in frames.map_while(Result::ok) {
        let (ms, parts) = frame.delay().numer_denom_ms();
        let ms = u64::from(ms / parts.max(1));
        // Like browsers do: files without a time mean the usual one.
        end += if ms < 20 { 100 } else { ms };
        let image = shrunk(frame.into_buffer(), MOVING_SIDE);
        pixels += image.pixels.len();
        if pixels > MAX_PIXELS {
            break;
        }
        film.push((image, end));
    }
    film
}

fn shrunk(image: RgbaImage, side: u32) -> Arc<ColorImage> {
    let image = match image.width().max(image.height()) > side {
        true => DynamicImage::from(image).thumbnail(side, side).into_rgba8(),
        false => image,
    };
    let size = [image.width() as usize, image.height() as usize];
    Arc::new(ColorImage::from_rgba_unmultiplied(size, &image))
}

/// The frame to show at a time in seconds, and how long it stays.
fn frame_at(film: &Film, time: f64) -> (usize, Duration) {
    let length = film.last().map_or(1, |(_, end)| *end).max(1);
    let now = (time * 1000.0) as u64 % length;
    let frame = film.iter().position(|(_, end)| now < *end).unwrap_or(0);
    let left = film[frame].1.saturating_sub(now).max(1);
    (frame, Duration::from_millis(left))
}

fn styled(ui: &Ui, text: &str, style: &Style, is_link: bool) -> RichText {
    let visuals = ui.visuals();
    let size = style
        .size
        .unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()).size);
    let font = match style.bold {
        true => bold(size),
        false => FontId::proportional(size),
    };
    let mut text = RichText::new(text).font(font);
    // Linux has no bold font for it.
    if style.bold {
        text = text.color(strong_color(visuals));
    }
    if is_link {
        text = text.color(visuals.hyperlink_color);
    }
    if let Some(color) = style.color {
        text = text.color(readable(color, visuals.panel_fill, visuals.text_color()));
    }
    if style.italic {
        text = text.italics();
    }
    if style.underline || is_link {
        text = text.underline();
    }
    if style.strike {
        text = text.strikethrough();
    }
    text
}

/// Texts were written for the light window of TeamSpeak: black would be invisible on black.
fn readable(color: Color32, behind: Color32, text: Color32) -> Color32 {
    // Nearly the background: meant as normal text in a window of the other kind.
    if contrast(color, behind) < 1.5 {
        return text;
    }
    let mix = |part: f32| {
        let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - part) + f32::from(b) * part) as u8;
        let (c, t) = (color, text);
        Color32::from_rgb(mix(c.r(), t.r()), mix(c.g(), t.g()), mix(c.b(), t.b()))
    };
    (0..=10)
        .map(|step| mix(step as f32 / 10.0))
        .find(|c| contrast(*c, behind) >= 3.0)
        .unwrap_or(text)
}

/// As WCAG measures it, from 1 to 21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use image::{codecs::gif::GifEncoder, Delay, Frame, Rgba};

    use super::*;

    /// Draws it some times, as the window does, and returns its height each time.
    fn heights(text: &str, width: f32) -> Vec<f32> {
        let mut description = Description::default();
        description.read(text);
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let draw = |_| {
            let mut height = 0.0;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::Area::new("test".into()).show(ctx, |ui| {
                    ui.set_width(width);
                    height = ui
                        .scope(|ui| description.rows(ui, false))
                        .response
                        .rect
                        .height();
                });
            });
            height
        };
        // The first time egui only measures.
        (0..6).map(draw).skip(1).collect()
    }

    #[test]
    fn rows_keep_their_height() {
        let words = "some words that need more than one line here ";
        let long = words.repeat(4);
        let one = heights("x", 300.0)[0];
        for (text, lines) in [
            (long.clone(), 3.0..12.0),
            (format!("[center]{long}[/center]"), 3.0..12.0),
            (format!("[list][*]{long}[*][b]{long}[/b][/list]"), 6.0..24.0),
            (
                format!("a [url=https://a.b]{long}[/url] [i]{long}[/i]"),
                6.0..24.0,
            ),
            (
                "[size=40]A[/size] [img]https://a.b/c[/img] d".into(),
                2.0..6.0,
            ),
            ("a\n\nb".into(), 2.5..4.0),
        ] {
            let heights = heights(&text, 300.0);
            let same = heights.iter().all(|h| (h - heights[0]).abs() < 0.5);
            assert!(same, "{text}: {heights:?}");
            assert!(
                lines.contains(&(heights[0] / one)),
                "{text}: {heights:?} of {one}"
            );
        }
    }

    #[test]
    fn colors_stay_readable() {
        let (dark, light) = (Color32::from_rgb(23, 24, 28), Color32::from_gray(250));
        let red = Color32::from_rgb(255, 0, 0);
        assert_eq!(readable(red, dark, Color32::from_gray(220)), red);
        let white = Color32::from_gray(220);
        assert_eq!(readable(Color32::BLACK, dark, white), white);
        for color in [
            Color32::BLACK,
            Color32::BLUE,
            Color32::WHITE,
            Color32::YELLOW,
        ] {
            for (behind, text) in [
                (dark, Color32::from_gray(220)),
                (light, Color32::from_gray(40)),
            ] {
                assert!(contrast(readable(color, behind, text), behind) >= 3.0);
            }
        }
    }

    #[test]
    fn only_addresses_on_the_web() {
        assert_eq!(host("https://a@B.c:1/d").unwrap(), "b.c:1");
        for good in ["i.imgur.com", "a.b:8443"] {
            assert!(is_public(good), "{good}");
        }
        for wrong in [
            "localhost",
            "192.168.1.1",
            "127.0.0.1:80",
            "[::1]",
            "nas.local",
            "router",
            "",
        ] {
            assert!(!is_public(wrong), "{wrong}");
        }
        assert!(fetch("https://192.168.1.1/a.png").is_err());
    }

    #[test]
    fn a_text_cannot_fill_the_memory() {
        let ctx = egui::Context::default();
        let mut description = Description::default();
        // Addresses that are never asked.
        let many = |n: usize| -> String {
            let picture = |i| format!("[img]https://192.168.1.1/{i}[/img]");
            (0..n).map(picture).collect()
        };
        description.read(&many(MAX_PICTURES + 5));
        description.load(&ctx);
        let too_many = |p: &&Picture| matches!(p, Picture::Failed(e) if e == tr(TOO_MANY));
        let pictures = description.pictures.clone();
        let left_out = pictures.lock().unwrap().values().filter(too_many).count();
        assert_eq!(left_out, 5);

        let image = Arc::new(ColorImage::new([1000, 1000], Color32::RED));
        let film: Film = (0..60).map(|i| (image.clone(), i)).collect();
        assert_eq!(pixels(&film), 60_000_000);
        let texture = ctx.load_texture("a", image, TextureOptions::LINEAR);
        let ready = Picture::Ready(texture, film, 0);
        pictures.lock().unwrap().insert("a".into(), ready);
        assert_eq!(pixels_of(&pictures.lock().unwrap()), 60_000_000);
        description.read("another channel");
        assert_eq!(pixels_of(&pictures.lock().unwrap()), 0, "room for new ones");
    }

    #[test]
    fn films() {
        let mut data = Vec::new();
        let mut gif = GifEncoder::new(&mut data);
        for (color, ms) in [(10, 50), (200, 0)] {
            let image = RgbaImage::from_pixel(600, 300, Rgba([color, 0, 0, 255]));
            let delay = Delay::from_numer_denom_ms(ms, 1);
            gif.encode_frame(Frame::from_parts(image, 0, 0, delay))
                .unwrap();
        }
        drop(gif);
        let film = decode(&data).unwrap();
        assert_eq!(film[0].0.size, [480, 240]);
        assert_eq!([film[0].1, film[1].1], [50, 150]);
        let at = |time| frame_at(&film, time);
        assert_eq!(at(0.049), (0, Duration::from_millis(1)));
        assert_eq!(at(0.06), (1, Duration::from_millis(90)));
        assert_eq!(at(0.15).0, 0);
        assert!(decode(b"<html>").is_err());
        assert!(decode(&data[..20]).is_err());
    }

    #[test]
    fn still_pictures() {
        let mut data = Cursor::new(Vec::new());
        let image = RgbaImage::from_pixel(2048, 100, Rgba([1, 2, 3, 255]));
        image.write_to(&mut data, ImageFormat::Png).unwrap();
        let film = decode(data.get_ref()).unwrap();
        assert_eq!((film.len(), film[0].0.size), (1, [1024, 50]));
    }
}
