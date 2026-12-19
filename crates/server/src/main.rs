use std::path::PathBuf;

use anyhow::{bail, Result};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use voxden_proto::APP_NAME;
use voxden_server::{Config, Identity, Server};

const USAGE: &str = "Usage: voxden-server [DATA_DIR]

DATA_DIR holds voxden-server.toml, cert.der and key.der (default: current folder).
Missing files are created on the first start.";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = match args.as_slice() {
        [] => PathBuf::from("."),
        [arg] if !arg.starts_with('-') => PathBuf::from(arg),
        [arg] if arg == "--help" || arg == "-h" => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => bail!("{USAGE}"),
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(filter)
        .init();

    let config = Config::load_or_create(&dir)?;
    let identity = Identity::load_or_create(&dir)?;
    let fingerprint = identity.fingerprint();
    let server = Server::bind(&config, identity)?;
    info!(
        "{APP_NAME} server {} listening on UDP {}",
        env!("CARGO_PKG_VERSION"),
        server.local_addr()?
    );
    info!("fingerprint (clients show it on the first connection): {fingerprint}");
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
