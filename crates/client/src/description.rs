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
    lang::{tf, tr},
    settings::{server_key, Settings},
    theme::{bold, palette},
};

const MAX_FILE: u64 = 10 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
/// Larger pictures are made smaller, as they never get more room.
const SHOWN_SIDE: u32 = 1024;
const MOVING_SIDE: u32 = 480;
/// Of all frames of one picture together, 4 bytes each. A longer film begins anew there.
const MAX_PIXELS: usize = 20_000_000;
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
        let mut clicked = None;
        for (number, row) in self.rows.iter().enumerate() {
            self.row(ui, number, row, load, &mut clicked);
        }
        if let Some(link) = clicked {
            crate::chat::follow(ui.ctx(), shared, &link);
        }
    }

    fn read(&mut self, text: &str) {
        self.text = text.to_string();
        self.rows = bbcode::parse(text);
        self.wanted = false;
        self.hosts = urls(&self.rows).filter_map(host).collect();
        let mut pictures = self.pictures.lock().unwrap();
        if pictures.len() > KEPT {
            pictures.retain(|_, p| matches!(p, Picture::Loading));
        }
        // Another try for what failed, and nobody waits for the others any more.
        pictures.retain(|_, p| !matches!(p, Picture::Failed(_) | Picture::Waiting));
    }

    fn load(&self, ctx: &egui::Context) {
        let mut pictures = self.pictures.lock().unwrap();
        for url in urls(&self.rows) {
            if !pictures.contains_key(url) {
                pictures.insert(url.to_string(), Picture::Waiting);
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
                let new = match film {
                    Ok(film) => {
                        let first = ImageData::Color(film[0].0.clone());
                        let texture = ctx.load_texture(&url, first, TextureOptions::LINEAR);
                        Picture::Ready(texture, film, 0)
                    }
                    Err(e) => Picture::Failed(format!("{e:#}")),
                };
                all.lock().unwrap().insert(url, new);
                ctx.request_repaint();
            });
        }
    }

    fn row(&self, ui: &mut Ui, number: usize, row: &Row, load: bool, clicked: &mut Option<String>) {
        if let [Item::Rule] = row.items[..] {
            ui.separator();
            return;
        }
        // How large it is shows only when it is there, so the frame before tells.
        let id = ui.id().with(("row", number));
        let known: Option<Vec2> = ui.data(|d| d.get_temp(id));
        let known_size = known.unwrap_or_default();
        let whole = ui.available_width();
        let room = whole - known_size.x;
        let before = match row.align {
            Align::Left => row.indent as f32 * 14.0,
            Align::Center => (room / 2.0).floor(),
            Align::Right => room.floor(),
        };
        // Small text and pictures stand on the same line as large text.
        let layout = Layout::left_to_right(egui::Align::Max).with_main_wrap(true);
        let size = Vec2::new(whole, known_size.y);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            ui.add_space(before.max(0.0));
            if row.items.is_empty() {
                ui.label(" ");
            }
            let mut size = Vec2::ZERO;
            for item in &row.items {
                let response = self.item(ui, item, load);
                size.x += response.rect.width();
                size.y = size.y.max(response.rect.height());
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
            // In more than one line, each is as high as it needs to be.
            if before.max(0.0) + size.x > whole - 1.0 {
                size = Vec2::new(whole, 0.0);
            }
            if known != Some(size) {
                ui.data_mut(|d| d.insert_temp(id, size));
                ui.ctx().request_repaint();
            }
        });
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
            Item::Missing(name) => note(ui, tf("[picture {name}]", &[&name]))
                .on_hover_text(tr("This picture is a file of the old TeamSpeak server.")),
            Item::Rule => ui.separator(),
            Item::Picture { url, .. } if !load => {
                note(ui, tr("[picture]").to_string()).on_hover_text(url)
            }
            Item::Picture { url, link } => match self.pictures.lock().unwrap().get_mut(url) {
                Some(Picture::Ready(texture, film, frame)) => {
                    let mut size = texture.size_vec2();
                    size *= (ui.max_rect().width() / size.x).min(1.0);
                    let sense = match link {
                        Some(_) => Sense::click(),
                        None => Sense::hover(),
                    };
                    let picture = egui::Image::new((texture.id(), size)).sense(sense);
                    let response = ui.add(picture);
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
                Some(Picture::Failed(error)) => note(ui, tr("[picture did not load]").to_string())
                    .on_hover_text(format!("{url}\n{error}")),
                // Not a spinner: it would draw the whole window again all the time.
                _ => note(ui, tr("[picture loading…]").to_string()).on_hover_text(url),
            },
        }
    }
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
        text = text.color(visuals.strong_text_color());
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

    #[test]
    fn colors_stay_readable() {
        let (dark, light) = (Color32::from_rgb(23, 24, 28), Color32::from_gray(250));
        let red = Color32::from_rgb(255, 0, 0);
        assert_eq!(readable(red, dark, Color32::from_gray(220)), red);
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
