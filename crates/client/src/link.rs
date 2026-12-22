//! Links such as `voxden://voice.example.org/12/Squad%201` that open a server and a channel.
//!
//! Any website can offer one, so a link can do nothing but connect and join, and what is not
//! exactly such a link is refused.

use std::{
    fmt::Write as _,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpStream},
    time::Duration,
};

use voxden_core::room::{spacer, Room};
use voxden_proto::{Channel, ChannelId, MAX_CHANNEL_NAME_CHARS};
use voxden_remote::{Endpoint, Request, State};

use crate::{
    controller::Phase,
    lang::{later, tr},
    settings::server_key,
};

const SCHEME: &str = "voxden://";
const MAX_LINK_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// As the user would type it: a name or an IP address, with or without a port.
    pub address: String,
    pub channel: Option<Target>,
}

/// The channel a link leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Stays the same when the channel is renamed. Missing in links written by hand.
    pub id: Option<ChannelId>,
    pub name: String,
}

impl Target {
    /// By number, and by name if there is none with that number.
    pub fn find<'a>(&self, room: &'a Room) -> Option<&'a Channel> {
        let named = |c: &&Channel| c.name == self.name && spacer(c).is_none();
        let numbered = self.id.and_then(|id| room.channel(id));
        numbered.or_else(|| room.channels.iter().find(named))
    }
}

/// Whether `text` wants to be a link of VoxDen, readable or not.
pub fn is_link(text: &str) -> bool {
    let start = text.get(..SCHEME.len());
    start.is_some_and(|s| s.eq_ignore_ascii_case(SCHEME)) && text.len() > SCHEME.len()
}

/// The error is for the user.
pub fn parse(text: &str) -> Result<Link, &'static str> {
    let text = text.trim();
    if text.len() > MAX_LINK_BYTES {
        return Err(tr("It is too long."));
    }
    if !is_link(text) {
        return Err(tr("It is not a link of VoxDen."));
    }
    let rest = &text[SCHEME.len()..];
    if rest.contains(['?', '#']) {
        return Err(tr("It contains more than a server and a channel."));
    }
    let (address, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !is_address(address) {
        return Err(tr("The address of the server in it is not valid."));
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    let channel = match path.split_once('/') {
        None if path.is_empty() => None,
        // A number alone may also be a name, see `Target::find`.
        None => Some(Target {
            id: path.parse().ok(),
            name: decode(path)?,
        }),
        Some((id, name)) => Some(Target {
            id: Some(id.parse().map_err(|_| tr(BAD_CHANNEL))?),
            name: decode(name)?,
        }),
    };
    Ok(Link {
        address: address.to_string(),
        channel,
    })
}

const BAD_CHANNEL: &str = later("The channel in it is not valid.");

fn is_address(address: &str) -> bool {
    let (host, port) = match address.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((ip, port)) if ip.parse::<Ipv6Addr>().is_ok() => ("ip", port),
            _ => return false,
        },
        None => address.split_at(address.find(':').unwrap_or(address.len())),
    };
    let good_host = host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
    let good_port = match port.strip_prefix(':') {
        Some(port) => {
            port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0)
        }
        None => port.is_empty(),
    };
    good_host && good_port
}

/// The name of a channel, `%20` for a space and so on.
fn decode(text: &str) -> Result<String, &'static str> {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'/' {
            return Err(tr(BAD_CHANNEL));
        }
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let mut digit = || rest.next().and_then(|b| (b as char).to_digit(16));
        let (Some(high), Some(low)) = (digit(), digit()) else {
            return Err(tr(BAD_CHANNEL));
        };
        bytes.push((high * 16 + low) as u8);
    }
    let name = String::from_utf8(bytes).map_err(|_| tr(BAD_CHANNEL))?;
    // Characters that turn the direction of a text could make a question say something else.
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if name.is_empty() || name.chars().count() > MAX_CHANNEL_NAME_CHARS || name.contains(hidden) {
        return Err(tr(BAD_CHANNEL));
    }
    Ok(name)
}

/// The link to a server or one of its channels. `None` if the address does not fit into one.
pub fn to(address: &str, channel: Option<&Channel>) -> Option<String> {
    let address = address.trim();
    let mut link = match address.parse::<Ipv6Addr>() {
        Ok(ip) => format!("{SCHEME}[{ip}]"),
        Err(_) => format!("{SCHEME}{address}"),
    };
    if let Some(channel) = channel {
        let _ = write!(link, "/{}/", channel.id);
        for byte in channel.name.bytes() {
            // Also the dot, which would not count as part of the link at the end of a sentence.
            if byte.is_ascii_alphanumeric() || b"-_~".contains(&byte) {
                link.push(byte as char);
            } else {
                let _ = write!(link, "%{byte:02X}");
            }
        }
    }
    parse(&link).is_ok().then_some(link)
}

/// What a click on a link does, depending on where the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Already on that server.
    Join,
    /// Already on the way to that server.
    JoinLater,
    Connect,
    Ask {
        /// The user has never trusted this server.
        new: bool,
        /// There is another connection, which would end.
        leaves: bool,
    },
}

/// `current` is the address of the connection, if there is one; `known` = the user trusts the
/// server of the link.
pub fn step(link: &Link, phase: &Phase, current: &str, known: bool) -> Step {
    let same = server_key(current) == server_key(&link.address);
    match phase {
        Phase::Online if same => Step::Join,
        Phase::Connecting | Phase::Reconnecting | Phase::AskTrust { .. } if same => Step::JoinLater,
        Phase::Offline { .. } if known => Step::Connect,
        Phase::Offline { .. } | Phase::AskTrust { .. } => Step::Ask {
            new: !known,
            leaves: false,
        },
        Phase::Online | Phase::Connecting | Phase::Reconnecting => Step::Ask {
            new: !known,
            leaves: true,
        },
    }
}

/// Gives the link to the VoxDen that is already running. `false` if there is none.
pub fn hand_over(link: &str) -> bool {
    Endpoint::load().is_ok_and(|endpoint| send(&endpoint, link).is_ok())
}

pub(crate) fn send(endpoint: &Endpoint, link: &str) -> io::Result<()> {
    let wait = Duration::from_secs(2);
    let address = (Ipv4Addr::LOCALHOST, endpoint.port).into();
    let mut stream = TcpStream::connect_timeout(&address, wait)?;
    stream.set_read_timeout(Some(wait))?;
    let line = |json: serde_json::Result<String>| json.map(|j| j + "\n");
    stream.write_all(line(serde_json::to_string(&endpoint.token))?.as_bytes())?;
    // Only VoxDen answers the token with its state. The file with the port may be an old one.
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut state = String::new();
    reader.by_ref().take(1024 * 1024).read_line(&mut state)?;
    serde_json::from_str::<State>(&state)?;
    // The click was for this program, so only it can allow the other one to come to the front.
    #[cfg(windows)]
    // SAFETY: takes only a number.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        AllowSetForegroundWindow(ASFW_ANY);
    }
    let request = Request::Open(link.to_string());
    stream.write_all(line(serde_json::to_string(&request))?.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    // Until the other side hangs up: closing with something unread could drop the request.
    let _ = io::copy(&mut reader.take(1024 * 1024), &mut io::sink());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(address: &str, channel: Option<(Option<ChannelId>, &str)>) -> Link {
        Link {
            address: address.into(),
            channel: channel.map(|(id, name)| Target {
                id,
                name: name.into(),
            }),
        }
    }

    #[test]
    fn reads_links() {
        for (text, want) in [
            ("voxden://tac.am", link("tac.am", None)),
            ("VoxDen://tac.am/", link("tac.am", None)),
            (" voxden://tac.am:9991 ", link("tac.am:9991", None)),
            ("voxden://[::1]:9991/", link("[::1]:9991", None)),
            (
                "voxden://voice.example.org/12/Squad%201",
                link("voice.example.org", Some((Some(12), "Squad 1"))),
            ),
            (
                "voxden://a/12/B%C3%BCro%2f1/",
                link("a", Some((Some(12), "Büro/1"))),
            ),
            ("voxden://a/Büro", link("a", Some((None, "Büro")))),
            ("voxden://a/12", link("a", Some((Some(12), "12")))),
        ] {
            assert_eq!(parse(text), Ok(want), "{text}");
        }
    }

    #[test]
    fn refuses_everything_else() {
        let long = format!("voxden://a/{}", "x".repeat(41));
        let longer = format!("voxden://a/1/{}", "%20".repeat(400));
        for text in [
            "",
            "voxden://",
            "voxden:a",
            "https://tac.am",
            "voxden:///12",
            "voxden://user:secret@tac.am",
            "voxden://tac.am:0",
            "voxden://tac.am:+80",
            "voxden://tac.am:99999",
            "voxden://tac.am:",
            "voxden://-tac.am",
            "voxden://tac am",
            "voxden://täc.am",
            "voxden://[tac.am]",
            "voxden://[::1",
            "voxden://a/x/Squad",
            "voxden://a/12/Squad/1",
            "voxden://a/12?password=x",
            "voxden://a/12#x",
            "voxden://a/%2",
            "voxden://a/%zz",
            "voxden://a/%ff",
            "voxden://a/a%0Ab",
            "voxden://a/a%E2%80%AEb",
            &long,
            &longer,
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn makes_links_it_can_read() {
        let channel = |id, name: &str| Channel {
            id,
            name: name.into(),
            ..Channel::default()
        };
        let squad = channel(12, "Squad 1");
        assert_eq!(
            to("voice.example.org", Some(&squad)).unwrap(),
            "voxden://voice.example.org/12/Squad%201"
        );
        assert_eq!(to(" ::1 ", None).unwrap(), "voxden://[::1]");
        assert_eq!(to("not an address", None), None);
        for name in ["Büro/1", "100 % \"fun\"?", "(a) b.", "🎮", "12"] {
            let text = to("tac.am:9991", Some(&channel(7, name))).unwrap();
            assert!(text.is_ascii());
            assert_eq!(
                parse(&text),
                Ok(link("tac.am:9991", Some((Some(7), name)))),
                "{text}"
            );
        }
    }

    #[test]
    fn finds_the_channel() {
        let channel = |id, name: &str| Channel {
            id,
            name: name.into(),
            ..Channel::default()
        };
        let room = Room {
            channels: vec![channel(1, "Lobby"), channel(2, "New name"), channel(3, "7")],
            ..Room::default()
        };
        let find = |id, name: &str| {
            let name = name.into();
            Target { id, name }.find(&room).map(|c| c.id)
        };
        assert_eq!(find(Some(2), "Old name"), Some(2), "renamed");
        assert_eq!(find(Some(9), "Lobby"), Some(1), "made again");
        assert_eq!(find(None, "Lobby"), Some(1));
        assert_eq!(find(Some(7), "7"), Some(3), "a number as name");
        assert_eq!(find(Some(9), "Gone"), None);
    }

    #[test]
    fn asks_before_it_goes_somewhere_new_or_leaves() {
        let to = link("tac.am", None);
        let offline = Phase::Offline { error: None };
        let ask = |new, leaves| Step::Ask { new, leaves };
        assert_eq!(step(&to, &offline, "", true), Step::Connect);
        assert_eq!(step(&to, &offline, "tac.am", false), ask(true, false));
        assert_eq!(step(&to, &Phase::Online, "TAC.am:9990", true), Step::Join);
        assert_eq!(step(&to, &Phase::Online, "b", true), ask(false, true));
        assert_eq!(step(&to, &Phase::Online, "b", false), ask(true, true));
        assert_eq!(
            step(&to, &Phase::Online, "tac.am:1", true),
            ask(false, true)
        );
        let reconnecting = Phase::Reconnecting;
        assert_eq!(step(&to, &reconnecting, "tac.am", true), Step::JoinLater);
        assert_eq!(step(&to, &reconnecting, "b", true), ask(false, true));
    }
}
