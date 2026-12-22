//! Who may knock at the API: which addresses, and how often with a wrong token.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    str::FromStr,
};

use anyhow::{ensure, Context};
use serde::{de, Deserialize, Deserializer};

use crate::{
    hub::{network_of, MAX_REMEMBERED},
    RateLimit,
};

/// Requests without a valid token that one address may send at once, and then per second.
const WRONG_AT_ONCE: f32 = 10.0;
const WRONG_PER_SECOND: f32 = 1.0 / 6.0;

/// An address, or all that begin with the same bits: `192.0.2.7`, `192.0.2.0/24`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Network {
    ip: IpAddr,
    bits: u8,
}

impl Network {
    fn contains(&self, ip: IpAddr) -> bool {
        match (self.ip, ip.to_canonical()) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                let differ = u32::from(a) ^ u32::from(b);
                differ.leading_zeros() >= self.bits.into()
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                let differ = u128::from(a) ^ u128::from(b);
                differ.leading_zeros() >= self.bits.into()
            }
            _ => false,
        }
    }
}

impl FromStr for Network {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> anyhow::Result<Self> {
        let why = || format!("\"{text}\" is no IP address or network such as 192.0.2.0/24");
        let (ip, bits) = match text.split_once('/') {
            Some((ip, bits)) => (ip, Some(bits)),
            None => (text, None),
        };
        let ip: IpAddr = ip.parse().with_context(why)?;
        let all = if ip.is_ipv4() { 32 } else { 128 };
        let bits = bits.map_or(Ok(all), str::parse).with_context(why)?;
        ensure!(bits <= all, why());
        Ok(Self { ip, bits })
    }
}

impl<'de> Deserialize<'de> for Network {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        text.parse().map_err(|e| de::Error::custom(format!("{e}")))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Access {
    /// `None` = everybody.
    pub allow: Option<Vec<Network>>,
    /// Their word counts about whom they ask for.
    pub proxies: Vec<Network>,
}

impl Access {
    pub fn allows(&self, ip: IpAddr) -> bool {
        let Some(allowed) = &self.allow else {
            return true;
        };
        allowed.iter().any(|n| n.contains(ip))
    }

    pub fn is_proxy(&self, ip: IpAddr) -> bool {
        self.proxies.iter().any(|n| n.contains(ip))
    }

    /// Who really asks. `forwarded` are the values of X-Forwarded-For: each proxy adds at the
    /// end whom it got the request from, and what stands before that can be made up. So this
    /// goes from the end to the first one that is not a proxy of ours.
    pub fn client<'a>(
        &self,
        peer: IpAddr,
        forwarded: impl DoubleEndedIterator<Item = &'a str>,
    ) -> IpAddr {
        let mut client = peer.to_canonical();
        let mut before = forwarded.flat_map(|v| v.split(',')).rev().map(str::trim);
        while self.is_proxy(client) {
            match before.next().and_then(address) {
                Some(ip) => client = ip,
                None => break,
            }
        }
        client
    }
}

/// Some proxies add the port.
fn address(text: &str) -> Option<IpAddr> {
    let with_port = || text.parse::<SocketAddr>().map(|a| a.ip());
    let ip = text.parse().or_else(|_| with_port()).ok()?;
    Some(IpAddr::to_canonical(&ip))
}

/// `first` is for the log: it did not happen since the address was quiet the last time.
pub enum Knock {
    Answer { first: bool },
    Refuse { first: bool },
}

/// Slows down addresses that send wrong tokens. Guessing one is hopeless anyway; this is to
/// keep the work for the server and its log small.
#[derive(Default)]
pub struct Brake(HashMap<IpAddr, (RateLimit, bool)>);

impl Brake {
    pub fn wrong_token(&mut self, ip: IpAddr) -> Knock {
        let ip = network_of(ip);
        if self.0.len() >= MAX_REMEMBERED && !self.0.contains_key(&ip) {
            self.0.retain(|_, (limit, _)| !limit.is_full());
            if self.0.len() >= MAX_REMEMBERED {
                // Valid tokens are never held up, so this hits nobody who has one.
                return Knock::Refuse { first: false };
            }
        }
        let fresh = || (RateLimit::new(WRONG_PER_SECOND, WRONG_AT_ONCE), false);
        let (limit, told) = self.0.entry(ip).or_insert_with(fresh);
        let first = limit.is_full();
        if first {
            *told = false;
        }
        if limit.allow() {
            return Knock::Answer { first };
        }
        Knock::Refuse {
            first: !std::mem::replace(told, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn networks(texts: &[&str]) -> Vec<Network> {
        texts.iter().map(|t| t.parse().unwrap()).collect()
    }

    #[test]
    fn networks_contain_their_addresses() {
        let contains = |n: &str, a| n.parse::<Network>().unwrap().contains(ip(a));
        assert!(contains("192.0.2.7", "192.0.2.7"));
        assert!(contains("192.0.2.7", "::ffff:192.0.2.7"));
        assert!(!contains("192.0.2.7", "192.0.2.8"));
        assert!(contains("192.0.2.0/24", "192.0.2.255"));
        assert!(!contains("192.0.2.0/24", "192.0.3.0"));
        assert!(contains("0.0.0.0/0", "203.0.113.9"));
        assert!(!contains("0.0.0.0/0", "2001:db8::1"));
        assert!(contains("2001:db8:0:1::/64", "2001:db8:0:1:ff::2"));
        assert!(!contains("2001:db8:0:1::/64", "2001:db8:0:2::2"));
        for wrong in ["", "example.org", "192.0.2.0/33", "192.0.2.0/", "192.0.2"] {
            assert!(wrong.parse::<Network>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_proxies_are_believed() {
        let access = Access {
            allow: Some(networks(&["203.0.113.7"])),
            proxies: networks(&["127.0.0.1", "10.0.0.0/8"]),
        };
        let client = |peer, forwarded: &[&str]| {
            let found = access.client(ip(peer), forwarded.iter().copied());
            found.to_string()
        };
        // Not from a proxy: whatever it says about itself.
        assert_eq!(client("198.51.100.1", &["203.0.113.7"]), "198.51.100.1");
        assert_eq!(client("127.0.0.1", &["203.0.113.7"]), "203.0.113.7");
        // Made up by the client, the proxy added its real address.
        let forged = ["203.0.113.7, 198.51.100.1"];
        assert_eq!(client("127.0.0.1", &forged), "198.51.100.1");
        let two_lines = ["203.0.113.7", "198.51.100.1"];
        assert_eq!(client("127.0.0.1", &two_lines), "198.51.100.1");
        // Two proxies in a row, and one that adds the port.
        let chain = ["198.51.100.1:4711, 10.1.2.3"];
        assert_eq!(client("::ffff:127.0.0.1", &chain), "198.51.100.1");
        // Nothing or nonsense: the proxy itself, which is not on the list.
        assert_eq!(client("127.0.0.1", &[]), "127.0.0.1");
        assert_eq!(client("127.0.0.1", &["203.0.113.7, unknown"]), "127.0.0.1");
        assert!(!access.allows(ip("127.0.0.1")));
        assert!(access.allows(ip("203.0.113.7")));
    }

    #[test]
    fn wrong_tokens_are_slowed_down_by_address() {
        let mut brake = Brake::default();
        let mut refused = |from: &str| match brake.wrong_token(ip(from)) {
            Knock::Answer { .. } => None,
            Knock::Refuse { first } => Some(first),
        };
        for _ in 0..10 {
            assert_eq!(refused("192.0.2.1"), None);
        }
        assert_eq!(refused("192.0.2.1"), Some(true));
        assert_eq!(refused("192.0.2.1"), Some(false));
        assert_eq!(refused("192.0.2.2"), None);
        // Another address in the same IPv6 network is the same visitor.
        for i in 0..10 {
            assert_eq!(refused(&format!("2001:db8::{i}")), None);
        }
        assert_eq!(refused("2001:db8::ffff"), Some(true));
        assert_eq!(refused("2001:db8:0:1::1"), None);
    }

    #[test]
    fn the_brake_remembers_only_so_many() {
        let mut brake = Brake::default();
        for i in 0..MAX_REMEMBERED as u32 + 50 {
            brake.wrong_token(IpAddr::V4(i.into()));
        }
        assert_eq!(brake.0.len(), MAX_REMEMBERED);
    }
}
