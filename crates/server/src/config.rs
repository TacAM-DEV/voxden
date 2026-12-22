use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context, Result};
use aws_lc_rs::digest;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::Deserialize;

use crate::access::{Access, Network};

const CONFIG_FILE: &str = "voxden-server.toml";

/// Written on the first start, so there is something to edit.
const DEFAULT_CONFIG: &str = r#"# VoxDen server configuration. Restart the server after a change. Only changes of the lines
# with "api" need no restart: the server follows them within seconds.

name = "VoxDen server"

# UDP address and port.
bind = "0.0.0.0:9990"

# Everyone needs this password to connect. Empty = open to everybody.
password = ""

max_users = 64

# Users connected at the same time from one address (IPv6: from one /64 network), for
# example several people behind one router. Members do not count. 0 = no limit.
max_users_per_address = 8

# Lets programs on this computer control the server over HTTP (TCP), see docs/api.md.
# They need a token, made in the client under Server > API tokens. Off without this line.
# api = "127.0.0.1:9991"

# Only these addresses may use the API, for example the server of your tournament tool.
# Without this line all may who have a token.
# api_allow = ["203.0.113.7", "2001:db8::/64"]

# Reverse proxies in front of the API: they tell who is asking (X-Forwarded-For). Without
# this line only those on this computer are believed.
# api_proxy = ["127.0.0.1", "::1"]

# Channels, groups and rights are changed in the client and stored in voxden.db.
"#;

/// Off, as in `DEFAULT_CONFIG`.
const API_LINE: &str = "\n# api = \"127.0.0.1:9991\"\n";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub bind: SocketAddr,
    #[serde(default)]
    pub password: String,
    pub max_users: usize,
    /// Missing in configurations from before 0.6.
    #[serde(default = "default_max_users_per_address")]
    pub max_users_per_address: usize,
    /// Where the HTTP API listens, `None` = nowhere.
    #[serde(default)]
    pub api: Option<SocketAddr>,
    /// Who may use it, `None` = everybody with a token.
    #[serde(default)]
    pub api_allow: Option<Vec<Network>>,
    #[serde(default = "default_api_proxy")]
    pub api_proxy: Vec<Network>,
    /// From 0.1.0: only used to fill a new database.
    #[serde(default)]
    pub channels: Vec<ChannelConfig>,
}

fn default_max_users_per_address() -> usize {
    8
}

fn default_api_proxy() -> Vec<Network> {
    let local = ["127.0.0.0/8", "::1"];
    local.map(|n| n.parse().expect("a network")).into()
}

/// The part of the configuration that counts at once.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiConfig {
    pub address: SocketAddr,
    pub access: Access,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelConfig {
    pub name: String,
    #[serde(default)]
    pub echo: bool,
}

impl ChannelConfig {
    /// New users start in the first one.
    pub fn defaults() -> Vec<Self> {
        let channel = |name: &str, echo| Self {
            name: name.into(),
            echo,
        };
        vec![
            channel("Lobby", false),
            channel("Game 1", false),
            channel("Game 2", false),
            channel("Echo test", true),
        ]
    }
}

impl Config {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(CONFIG_FILE)
    }

    pub fn load_or_create(dir: &Path) -> Result<Self> {
        if !Self::path(dir).exists() {
            Self::create(dir, None)?;
        }
        Self::load(dir)
    }

    /// For a new server; `api`: where the API listens.
    pub fn create(dir: &Path, api: Option<SocketAddr>) -> Result<()> {
        let path = Self::path(dir);
        let text = match api {
            Some(api) => DEFAULT_CONFIG.replace(API_LINE, &format!("\napi = \"{api}\"\n")),
            None => DEFAULT_CONFIG.into(),
        };
        fs::create_dir_all(dir)?;
        fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let path = Self::path(dir);
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("error in {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        ensure!(
            config.api_allow.as_ref().is_none_or(|a| !a.is_empty()),
            "api_allow is empty: name the addresses that may use the API, or remove the line"
        );
        Ok(config)
    }

    pub fn api(&self) -> Option<ApiConfig> {
        Some(ApiConfig {
            address: self.api?,
            access: Access {
                allow: self.api_allow.clone(),
                proxies: self.api_proxy.clone(),
            },
        })
    }

    /// The channels of a new server.
    pub fn first_channels(&self) -> Vec<ChannelConfig> {
        if self.channels.is_empty() {
            ChannelConfig::defaults()
        } else {
            self.channels.clone()
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::parse(DEFAULT_CONFIG).expect("the built-in configuration is valid")
    }
}

/// The server's self-signed certificate. Clients remember its fingerprint.
pub struct Identity {
    pub cert: CertificateDer<'static>,
    pub key: PrivateKeyDer<'static>,
}

impl Identity {
    pub fn generate() -> Result<Self> {
        let generated = rcgen::generate_simple_self_signed(vec!["voxden".to_string()])?;
        Ok(Self {
            cert: generated.cert.der().clone(),
            key: PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()).into(),
        })
    }

    pub fn load_or_create(dir: &Path) -> Result<Self> {
        let (cert_path, key_path) = (dir.join("cert.der"), dir.join("key.der"));
        // Never replace half of an identity silently: every client would see a changed server.
        ensure!(
            cert_path.exists() == key_path.exists(),
            "only one of cert.der and key.der exists in {}",
            dir.display()
        );
        if !cert_path.exists() {
            let identity = Self::generate()?;
            write_private(&key_path, identity.key.secret_der())?;
            fs::write(&cert_path, &identity.cert)?;
            return Ok(identity);
        }
        Ok(Self {
            cert: fs::read(cert_path)?.into(),
            key: PrivatePkcs8KeyDer::from(fs::read(key_path)?).into(),
        })
    }

    pub fn fingerprint(&self) -> String {
        digest::digest(&digest::SHA256, &self.cert)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_server_has_the_api_off_or_on() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::load_or_create(dir.path()).unwrap().api(), None);
        let address = "127.0.0.1:9991".parse().unwrap();
        Config::create(dir.path(), Some(address)).unwrap();
        let api = Config::load(dir.path()).unwrap().api().unwrap();
        assert_eq!((api.address, api.access.allow), (address, None));
    }

    #[test]
    fn a_wrong_list_of_addresses_is_an_error() {
        let parse = |line: &str| Config::parse(&format!("{DEFAULT_CONFIG}\n{line}"));
        let config = parse(r#"api_allow = ["203.0.113.7", "2001:db8::/64"]"#).unwrap();
        assert_eq!(config.api_allow.unwrap().len(), 2);
        assert!(parse(r#"api_allow = ["203.0.113"]"#).is_err());
        assert!(parse(r#"api_allow = "203.0.113.7""#).is_err());
        assert!(parse("api_allow = []").is_err());
        assert!(parse(r#"api_alow = ["203.0.113.7"]"#).is_err());
    }
}
