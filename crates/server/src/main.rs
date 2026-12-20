use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use voxden_proto::APP_NAME;
use voxden_server::{
    store::{self, Store},
    Config, Identity, Server,
};

const USAGE: &str = "Usage: voxden-server [DATA_DIR] [COMMAND]

Without a command the server starts. DATA_DIR (default: current folder) holds
voxden-server.toml, voxden.db, cert.der and key.der; missing files are created.

Commands:
  admin-key          prints a one-time key that makes its user an admin
  member-key NAME    prints a new key for a member of an imported server";

#[derive(Debug, PartialEq)]
enum Command {
    Run,
    AdminKey,
    MemberKey(String),
    Help,
}

/// `None` if it makes no sense.
fn parse(args: &[&str]) -> Option<(PathBuf, Command)> {
    const COMMANDS: &[&str] = &["admin-key", "member-key"];
    let (dir, rest) = match args {
        [dir, rest @ ..] if !dir.starts_with('-') && !COMMANDS.contains(dir) => (*dir, rest),
        _ => (".", args),
    };
    let command = match rest {
        [] => Command::Run,
        ["--help" | "-h"] => Command::Help,
        ["admin-key"] => Command::AdminKey,
        ["member-key", name] => Command::MemberKey(name.to_string()),
        _ => return None,
    };
    Some((dir.into(), command))
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some((dir, command)) = parse(&args) else {
        bail!("{USAGE}");
    };
    match command {
        Command::Run => run(&dir).await,
        Command::AdminKey => print_key(&dir, None),
        Command::MemberKey(name) => print_key(&dir, Some(&name)),
        Command::Help => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

fn print_key(dir: &Path, person: Option<&str>) -> Result<()> {
    let (what, key) = store::make_key(dir, person)?;
    println!("Key for {what}, works once: {key}");
    println!("Enter it in the client under Connection > Use a key.");
    Ok(())
}

async fn run(dir: &Path) -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(filter)
        .init();

    let config = Config::load_or_create(dir)?;
    let identity = Identity::load_or_create(dir)?;
    let fingerprint = identity.fingerprint();
    let store = Store::open(dir, &config.first_channels())?;
    let first_key = store.first_key.clone();
    if first_key.is_none() && !config.channels.is_empty() {
        info!("the channels in voxden-server.toml are no longer used, change them in the client");
    }
    let server = Server::bind(&config, identity, store)?;
    info!(
        "{APP_NAME} server {} listening on UDP {}",
        env!("CARGO_PKG_VERSION"),
        server.local_addr()?
    );
    info!("fingerprint (clients show it on the first connection): {fingerprint}");
    if let Some(key) = first_key {
        info!("one-time key for the first admin (Connection > Use a key): {key}");
    }
    if config.password.is_empty() {
        warn!("no password set: everybody who can reach this server can join");
    }

    let endpoint = server.endpoint();
    tokio::spawn(async move {
        shutdown_signal().await;
        // First of all: logging fails when nobody reads the output any more.
        endpoint.close(0u8.into(), b"server shutting down");
        info!("shutting down");
    });
    server.run().await;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        // `docker stop` sends SIGTERM.
        let mut term = signal(SignalKind::terminate()).expect("cannot listen for SIGTERM");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let parsed = |args: &[&str]| parse(args).map(|(d, c)| (d.display().to_string(), c));
        assert_eq!(parsed(&[]), Some((".".into(), Command::Run)));
        assert_eq!(parsed(&["/data"]), Some(("/data".into(), Command::Run)));
        let key = |dir: &str| Some((dir.to_string(), Command::AdminKey));
        assert_eq!(parsed(&["admin-key"]), key("."));
        assert_eq!(parsed(&["/data", "admin-key"]), key("/data"));
        assert_eq!(
            parsed(&["member-key", "Ann"]),
            Some((".".into(), Command::MemberKey("Ann".into())))
        );
        assert_eq!(parsed(&["-h"]), Some((".".into(), Command::Help)));
        assert_eq!(parsed(&["/data", "nonsense"]), None);
        assert_eq!(parsed(&["--nonsense"]), None);
    }
}
