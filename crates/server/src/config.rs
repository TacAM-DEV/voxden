use std::{fs, net::SocketAddr, path::Path};

use anyhow::{ensure, Context, Result};
use aws_lc_rs::digest;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::Deserialize;

const CONFIG_FILE: &str = "voxden-server.toml";

/// Written on the first start, so there is something to edit.
const DEFAULT_CONFIG: &str = r#"# VoxDen server configuration. Restart the server after a change.

name = "VoxDen server"

# UDP address and port.
bind = "0.0.0.0:9990"

# Everyone needs this password to connect. Empty = open to everybody.
password = ""

max_users = 64

# New users start in the first channel.
[[channels]]
name = "Lobby"

[[channels]]
name = "Game 1"

[[channels]]
name = "Game 2"

# An echo channel sends your own voice back to you, for testing alone.
[[channels]]
name = "Echo test"
echo = true
"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub bind: SocketAddr,
    #[serde(default)]
    pub password: String,
    pub max_users: usize,
    pub channels: Vec<ChannelConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelConfig {
    pub name: String,
    #[serde(default)]
    pub echo: bool,
}

impl Config {
    pub fn load_or_create(dir: &Path) -> Result<Self> {
        let path = dir.join(CONFIG_FILE);
        if !path.exists() {
            fs::create_dir_all(dir)?;
            fs::write(&path, DEFAULT_CONFIG)
                .with_context(|| format!("cannot write {}", path.display()))?;
        }
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("error in {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        ensure!(
            !config.channels.is_empty(),
            "at least one channel is needed"
        );
        Ok(config)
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
