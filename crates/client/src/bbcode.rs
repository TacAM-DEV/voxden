//! Reads the BBCode that TeamSpeak 3 uses in the descriptions of channels.

use eframe::egui::Color32;
use voxden_proto::is_web_link;

/// Font sizes are points as in TeamSpeak, 10 is about normal text.
const POINT: f32 = 4.0 / 3.0;
const NORMAL: f32 = 13.0;
/// Of a font, in pixels.
const SIZES: std::ops::RangeInclusive<f32> = 9.0..=64.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<Color32>,
    /// In pixels.
    pub size: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text {
        text: String,
        style: Style,
        link: Option<String>,
    },
    Picture {
        url: String,
        link: Option<String>,
    },
    /// The name of a picture that only TeamSpeak can load.
    Missing(String),
    /// From one side to the other.
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub align: Align,
    /// How many lists it is in.
    pub indent: usize,
    pub items: Vec<Item>,
}

#[derive(Clone)]
enum Tag {
    Bold,
    Italic,
    Underline,
    Strike,
    Color(Option<Color32>),
    Size(Option<f32>),
    /// `None` = an address that VoxDen does not open.
    Link(Option<String>),
    Align(Align),
    /// The number of its next entry, `None` for dots.
    List(Option<u32>),
}

#[derive(Default)]
struct Reader {
    rows: Vec<Row>,
    row: Row,
    /// Open tags with their names. One that is never closed counts to the end, as in TeamSpeak.
    open: Vec<(String, Tag)>,
}

pub fn parse(text: &str) -> Vec<Row> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut reader = Reader::default();
    let mut rest = text.as_str();
    while let Some(at) = rest.find(['[', '\n']) {
        reader.text(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix('\n') {
            reader.end_row();
            rest = after;
        } else if let Some(after) = reader.tag(rest) {
            rest = after;
        } else {
            reader.text("[");
            rest = &rest[1..];
        }
    }
    reader.text(rest);
    if !reader.row.items.is_empty() {
        reader.end_row();
    }
    reader.rows
}

/// `[name]`, `[name=value]` or `[/name]` at the start: name, value and what follows.
fn split_tag(text: &str) -> Option<(String, Option<&str>, &str)> {
    let end = text
        .find([']', '\n'])
        .filter(|e| text[*e..].starts_with(']'))?;
    let (inside, after) = (&text[1..end], &text[end + 1..]);
    let (name, value) = match inside.split_once('=') {
        Some((name, value)) => (name, Some(value.trim().trim_matches('"'))),
        None => (inside, None),
    };
    Some((name.trim().to_ascii_lowercase(), value, after))
}

/// What is between a tag and its end, and what follows.
fn until_end<'a>(text: &'a str, end: &str) -> Option<(&'a str, &'a str)> {
    let at = text
        .char_indices()
        .map(|(i, _)| i)
        .find(|i| (text.get(*i..i + end.len())).is_some_and(|t| t.eq_ignore_ascii_case(end)))?;
    Some((&text[..at], &text[at + end.len()..]))
}

/// The address to open. TeamSpeak also takes it without `https://`; its own addresses, such as
/// those of users, mean nothing here.
fn address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if is_web_link(text) || crate::link::is_link(text) {
        return Some(text.to_string());
    }
    let host = text.split(['/', '?', '#']).next()?;
    let is_host = host.contains('.') && !host.contains([':', '@']);
    is_host.then(|| format!("https://{text}"))
}

impl Reader {
    /// Reads the tag at the start of `rest`. `None` if it is none, so it is shown as it is.
    fn tag<'a>(&mut self, rest: &'a str) -> Option<&'a str> {
        let (name, value, after) = split_tag(rest)?;
        if let Some(name) = name.strip_prefix('/') {
            return self.close(name, after);
        }
        let tag = match name.as_str() {
            "b" => Tag::Bold,
            "i" => Tag::Italic,
            "u" => Tag::Underline,
            "s" => Tag::Strike,
            "color" => Tag::Color(value.and_then(color)),
            "size" => Tag::Size(value.and_then(size)),
            "center" => Tag::Align(Align::Center),
            "left" => Tag::Align(Align::Left),
            "right" => Tag::Align(Align::Right),
            "url" => match value {
                Some(value) => Tag::Link(address(value)),
                None => {
                    let Some((inside, after)) = until_end(after, "[/url]") else {
                        return Some(after);
                    };
                    self.add_text(inside.trim(), address(inside));
                    return Some(after);
                }
            },
            "img" => {
                let Some((inside, after)) = until_end(after, "[/img]") else {
                    return Some(after);
                };
                self.picture(inside.trim());
                return Some(after);
            }
            "hr" => {
                self.end_started_row();
                self.row.items.push(Item::Rule);
                self.end_row();
                return Some(after.strip_prefix('\n').unwrap_or(after));
            }
            "list" => {
                self.end_started_row();
                let numbers = value.is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
                self.open.push((name, Tag::List(numbers.then_some(1))));
                return Some(after.strip_prefix('\n').unwrap_or(after));
            }
            "*" => {
                self.end_started_row();
                let list = self.open.iter_mut().rev().find_map(|(_, tag)| match tag {
                    Tag::List(next) => Some(next),
                    _ => None,
                });
                let mark = match list {
                    Some(Some(next)) => {
                        *next += 1;
                        format!("{}. ", *next - 1)
                    }
                    _ => "•  ".to_string(),
                };
                self.row.items.push(Item::Text {
                    text: mark,
                    style: Style::default(),
                    link: None,
                });
                return Some(after.strip_prefix(' ').unwrap_or(after));
            }
            _ => return None,
        };
        if matches!(tag, Tag::Align(_)) {
            self.end_started_row();
        }
        self.open.push((name, tag));
        Some(after)
    }

    fn close<'a>(&mut self, name: &str, after: &'a str) -> Option<&'a str> {
        const KNOWN: [&str; 13] = [
            "b", "i", "u", "s", "color", "size", "center", "left", "right", "url", "img", "list",
            "*",
        ];
        if !KNOWN.contains(&name) {
            return None;
        }
        let Some(at) = self.open.iter().rposition(|(n, _)| n == name) else {
            return Some(after);
        };
        let is_block = matches!(self.open[at].1, Tag::Align(_) | Tag::List(_));
        if is_block {
            self.end_started_row();
        }
        // Tags may overlap: only this one ends.
        self.open.remove(at);
        Some(match is_block {
            true => after.strip_prefix('\n').unwrap_or(after),
            false => after,
        })
    }

    fn style(&self) -> Style {
        let mut style = Style::default();
        for (_, tag) in &self.open {
            match tag {
                Tag::Bold => style.bold = true,
                Tag::Italic => style.italic = true,
                Tag::Underline => style.underline = true,
                Tag::Strike => style.strike = true,
                Tag::Color(color) => style.color = color.or(style.color),
                Tag::Size(size) => style.size = size.or(style.size),
                Tag::Link(_) | Tag::Align(_) | Tag::List(_) => {}
            }
        }
        style
    }

    fn link(&self) -> Option<String> {
        self.open.iter().rev().find_map(|(_, tag)| match tag {
            Tag::Link(link) => link.clone(),
            _ => None,
        })
    }

    /// Text outside of `[url]`: addresses in it can be clicked too.
    fn text(&mut self, text: &str) {
        if let Some(link) = self.link() {
            self.add_text(text, Some(link));
            return;
        }
        for (part, is_link) in crate::chat::parts(text) {
            self.add_text(part, is_link.then(|| part.to_string()));
        }
    }

    fn add_text(&mut self, text: &str, link: Option<String>) {
        if text.is_empty() {
            return;
        }
        // Bytes such as 0 have no picture in any font.
        let text = text.replace('\t', "    ").replace(char::is_control, " ");
        let style = self.style();
        // In one piece, or a line could end after a bracket.
        if let Some(Item::Text {
            text: before,
            style: same_style,
            link: same_link,
        }) = self.row.items.last_mut()
        {
            if *same_style == style && *same_link == link {
                before.push_str(&text);
                return;
            }
        }
        self.row.items.push(Item::Text { text, style, link });
    }

    fn picture(&mut self, url: &str) {
        let url = match url.get(..7) {
            Some(start) if start.eq_ignore_ascii_case("http://") => {
                format!("https://{}", &url[7..])
            }
            _ => url.to_string(),
        };
        self.row.items.push(match url.split_once("://") {
            Some((scheme, _))
                if scheme.eq_ignore_ascii_case("https") && address(&url).is_some() =>
            {
                let link = self.link();
                Item::Picture { url, link }
            }
            // `ts3image://name.png?channel=1&path=/`: files of the TeamSpeak server.
            Some((_, name)) => Item::Missing(name.split('?').next().unwrap_or(name).to_string()),
            None => Item::Missing(url),
        });
    }

    fn end_started_row(&mut self) {
        if !self.row.items.is_empty() {
            self.end_row();
        }
    }

    fn end_row(&mut self) {
        let mut row = std::mem::take(&mut self.row);
        for (_, tag) in &self.open {
            match tag {
                Tag::Align(align) => row.align = *align,
                Tag::List(_) => row.indent += 1,
                _ => {}
            }
        }
        self.rows.push(row);
    }
}

/// Points, or with `+` and `-` the difference to normal text.
fn size(value: &str) -> Option<f32> {
    let points: f32 = value
        .trim_end_matches("pt")
        .trim_end_matches("px")
        .parse()
        .ok()?;
    if !points.is_finite() {
        return None;
    }
    let pixels = match value.starts_with(['+', '-']) {
        true => NORMAL + points * POINT,
        false => points * POINT,
    };
    Some(pixels.clamp(*SIZES.start(), *SIZES.end()))
}

/// `#rgb`, `#rrggbb` or a name.
fn color(value: &str) -> Option<Color32> {
    if let Some(hex) = value.strip_prefix('#') {
        // The parser of numbers would take a sign.
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let number = u32::from_str_radix(hex, 16).ok()?;
        let byte = |shift: u32| (number >> shift) as u8;
        let wide = |shift: u32| (byte(shift) & 15) * 17;
        return match hex.len() {
            3 => Some(Color32::from_rgb(wide(8), wide(4), wide(0))),
            6 => Some(Color32::from_rgb(byte(16), byte(8), byte(0))),
            _ => None,
        };
    }
    let name = value.to_ascii_lowercase();
    let (_, rgb) = COLORS.iter().find(|(known, _)| *known == name)?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Some(Color32::from_rgb(r, g, b))
}

/// The usual ones of the web.
const COLORS: &[(&str, u32)] = &[
    ("aqua", 0x00ffff),
    ("beige", 0xf5f5dc),
    ("black", 0x000000),
    ("blue", 0x0000ff),
    ("brown", 0xa52a2a),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkmagenta", 0x8b008b),
    ("darkorange", 0xff8c00),
    ("darkred", 0x8b0000),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gold", 0xffd700),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("grey", 0x808080),
    ("hotpink", 0xff69b4),
    ("indigo", 0x4b0082),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lightblue", 0xadd8e6),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("navy", 0x000080),
    ("olive", 0x808000),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("pink", 0xffc0cb),
    ("purple", 0x800080),
    ("red", 0xff0000),
    ("royalblue", 0x4169e1),
    ("salmon", 0xfa8072),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slategray", 0x708090),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("white", 0xffffff),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows as text: links as `<text|address>`, pictures as `{address}`.
    fn plain(text: &str) -> Vec<String> {
        let item = |item: &Item| match item {
            Item::Text { text, link, .. } => match link {
                Some(link) => format!("<{text}|{link}>"),
                None => text.clone(),
            },
            Item::Picture { url, link } => {
                let link = link.as_ref().map(|l| format!("|{l}")).unwrap_or_default();
                format!("{{{url}{link}}}")
            }
            Item::Missing(name) => format!("?{name}?"),
            Item::Rule => "---".to_string(),
        };
        let rows = parse(text);
        let row = |r: &Row| r.items.iter().map(item).collect::<String>();
        rows.iter().map(row).collect()
    }

    fn styles(text: &str) -> Vec<(String, Style)> {
        let items = parse(text).into_iter().flat_map(|r| r.items);
        let text = |item| match item {
            Item::Text { text, style, .. } => Some((text, style)),
            _ => None,
        };
        items.filter_map(text).collect()
    }

    #[test]
    fn links() {
        for (text, shown) in [
            ("[URL]tac.am/w2g[/URL]", "<tac.am/w2g|https://tac.am/w2g>"),
            (
                "[url=https://a.b/c?d=e]x [b]y[/b][/url]!",
                "<x |https://a.b/c?d=e><y|https://a.b/c?d=e>!",
            ),
            ("see https://a.b, ok", "see <https://a.b|https://a.b>, ok"),
            ("[URL=client://0/abc=~Ann]Ann[/URL]", "Ann"),
            ("[url]file:///etc/passwd[/url]", "file:///etc/passwd"),
            ("[url=javascript:alert.x]a[/url]", "a"),
            ("[url]a.b", "a.b"),
            // Not a tag, but in brackets.
            ("[URL=https://a.b][SHORT][/URL]", "<[SHORT]|https://a.b>"),
        ] {
            assert_eq!(plain(text), [shown], "{text}");
        }
    }

    #[test]
    fn pictures() {
        for (text, shown) in [
            (
                "a [img]https://a.b/c.png[/IMG] d",
                "a {https://a.b/c.png} d",
            ),
            ("[img]http://a.b/c.png[/img]", "{https://a.b/c.png}"),
            (
                "[url=https://x.y][img]https://a.b/c[/img][/url]",
                "{https://a.b/c|https://x.y}",
            ),
            (
                "[img]ts3image://L u.gif?channel=1&path=/[/img]",
                "?L u.gif?",
            ),
            ("[img]file:///a.png[/img]", "?/a.png?"),
            ("[img]a.png[/img]", "?a.png?"),
        ] {
            assert_eq!(plain(text), [shown], "{text}");
        }
    }

    #[test]
    fn styles_can_overlap_and_stay_open() {
        let red = Some(Color32::from_rgb(255, 0, 0));
        let found = styles("[size=12][COLOR=red]a[b]b[/size]c[/b][/color]d[u][s][i]e");
        let style = |size: bool, color, bold| Style {
            size: size.then_some(16.0),
            color,
            bold,
            ..Style::default()
        };
        let end = Style {
            underline: true,
            strike: true,
            italic: true,
            ..Style::default()
        };
        assert_eq!(
            found,
            [
                ("a".into(), style(true, red, false)),
                ("b".into(), style(true, red, true)),
                ("c".into(), style(false, red, true)),
                ("d".into(), Style::default()),
                ("e".into(), end),
            ]
        );
    }

    #[test]
    fn rows() {
        assert_eq!(plain("a\r\n\nb\n"), ["a", "", "b"]);
        assert_eq!(plain("a[hr]\nb"), ["a", "---", "b"]);
        assert_eq!(
            plain("[list]\n[*]a\n[*] b\n[/list]\nc"),
            ["•  a", "•  b", "c"]
        );
        assert_eq!(plain("[list=1][*]a[*]b[/list]"), ["1. a", "2. b"]);
        let rows = parse("a[center]b\nc[/center]d[list][*]e[/list]");
        let shape: Vec<_> = rows.iter().map(|r| (r.align, r.indent)).collect();
        use Align::*;
        assert_eq!(
            shape,
            [(Left, 0), (Center, 0), (Center, 0), (Left, 0), (Left, 1)]
        );
    }

    #[test]
    fn everything_else_stays_as_it_is() {
        for text in [
            "[Nicht Stören!]",
            "a [ b",
            "[",
            "[]",
            "[/x]",
            "[onair] x",
            "ä[ö=ü]ß",
        ] {
            assert_eq!(plain(text), [text]);
        }
        assert_eq!(plain("[/b]a[/url]"), ["a"]);
        assert_eq!(plain("[a\nb]"), ["[a", "b]"]);
        assert_eq!(plain(""), [""; 0]);
    }

    #[test]
    fn colors_and_sizes() {
        assert_eq!(color("#F06cbb"), Some(Color32::from_rgb(0xf0, 0x6c, 0xbb)));
        assert_eq!(color("#f0b"), Some(Color32::from_rgb(255, 0, 0xbb)));
        assert_eq!(color("Orange"), Some(Color32::from_rgb(255, 165, 0)));
        for wrong in ["", "#", "#12", "#+12", "#gggggg", "nice"] {
            assert_eq!(color(wrong), None, "{wrong}");
        }
        assert_eq!(size("+3"), Some(17.0));
        assert_eq!(size("1000000"), Some(64.0));
        assert_eq!(size("1"), Some(9.0));
        for wrong in ["", "big", "NaN", "inf"] {
            assert_eq!(size(wrong), None, "{wrong}");
        }
    }
}
