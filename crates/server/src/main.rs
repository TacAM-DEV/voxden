use std::{
    io::{BufRead, IsTerminal, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{bail, Result};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use voxden_proto::APP_NAME;
use voxden_server::{
    store::{self, Store},
    ts3, Config, Identity, Server,
};

const USAGE: &str = "Usage: voxden-server [DATA_DIR] [COMMAND]

Without a command the server starts. DATA_DIR (default: current folder) holds
voxden-server.toml, voxden.db, cert.der and key.der; missing files are created.

Options for the first start:
  --api [ADDRESS]    switches on the API for programs, usually on 127.0.0.1:9991.
                     Later this is changed in voxden-server.toml.

Commands:
  admin-key          prints a one-time key that makes its user an admin
  member-key NAME    prints a new key for a member of an imported server
  import-ts3 FILE [--server ID] [--icons FOLDER] [--apply]
                     shows what can be taken over from a TeamSpeak 3 server;
                     FILE is a copy of its ts3server.sqlitedb. With --apply
                     it replaces the channels, groups and rights in DATA_DIR.
                     FOLDER holds the icons of the groups, for example
                     files/virtualserver_1/internal/icons.";

const API_ADDRESS: &str = "127.0.0.1:9991";

#[derive(Debug, PartialEq)]
enum Command {
    Run {
        api: Option<SocketAddr>,
    },
    AdminKey,
    MemberKey(String),
    ImportTs3 {
        file: PathBuf,
        server: Option<i64>,
        icons: Option<PathBuf>,
        apply: bool,
    },
    Help,
}

/// `None` if it makes no sense.
fn parse(args: &[&str]) -> Option<(PathBuf, Command)> {
    const COMMANDS: &[&str] = &["admin-key", "member-key", "import-ts3"];
    let (dir, rest) = match args {
        [dir, rest @ ..] if !dir.starts_with('-') && !COMMANDS.contains(dir) => (*dir, rest),
        _ => (".", args),
    };
    let command = match rest {
        [] => Command::Run { api: None },
        ["--api"] => Command::Run {
            api: API_ADDRESS.parse().ok(),
        },
        ["--api", address] => Command::Run {
            api: Some(address.parse().ok()?),
        },
        ["--help" | "-h"] => Command::Help,
        ["admin-key"] => Command::AdminKey,
        ["member-key", name] => Command::MemberKey(name.to_string()),
        ["import-ts3", options @ ..] => {
            let (mut file, mut server, mut icons, mut apply) = (None, None, None, false);
            let mut options = options.iter();
            while let Some(option) = options.next() {
                match *option {
                    "--apply" => apply = true,
                    "--server" => server = Some(options.next()?.parse().ok()?),
                    "--icons" => icons = Some(options.next()?.into()),
                    path if file.is_none() && !path.starts_with('-') => file = Some(path.into()),
                    _ => return None,
                }
            }
            Command::ImportTs3 {
                file: file?,
                server,
                icons,
                apply,
            }
        }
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
        Command::Run { api } => run(&dir, api).await,
        Command::AdminKey => print_key(&dir, None),
        Command::MemberKey(name) => print_key(&dir, Some(&name)),
        Command::ImportTs3 {
            file,
            server,
            icons,
            apply,
        } => import(&dir, &file, server, icons.as_deref(), apply),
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

fn import(
    dir: &Path,
    file: &Path,
    server: Option<i64>,
    icons: Option<&Path>,
    apply: bool,
) -> Result<()> {
    let ts3 = ts3::read(file, server)?;
    println!("{}", ts3.report());
    let icons = icons.map(ts3::read_icons).transpose()?;
    if let Some((files, skipped)) = &icons {
        println!(
            "Icons: {} taken over, {skipped} skipped (no small PNG, or more than 100).",
            files.len()
        );
    }
    if !apply {
        println!("Nothing has been changed. Add --apply to take it over.");
        return Ok(());
    }
    let config = Config::load_or_create(dir)?;
    let is_new = !dir.join(store::DB_FILE).exists();
    let mut store = Store::open(dir, &config.first_channels())?;
    if !is_new {
        let backup = store::backup(&store, dir)?;
        println!("What VoxDen had before is saved in {}.", backup.display());
    }
    let keys = ts3.apply(&mut store)?;
    for data in icons.into_iter().flat_map(|(files, _)| files) {
        if store.add_icon(&data)?.is_none() {
            println!("There is no room for more icons, the others are left out.");
            break;
        }
    }
    let path = ts3::write_keys(dir, &keys)?;
    println!(
        "Done. The keys for you and all members are in {}.",
        path.display()
    );
    println!("Hand them out in private, then delete the file.");
    Ok(())
}

/// Writes the configuration on the first start. Whoever sits in front of it is asked about
/// the API; in a container or as a service it stays off without `--api`.
fn first_start(dir: &Path, api: Option<SocketAddr>) -> Result<()> {
    if Config::path(dir).exists() {
        if api.is_some() && Config::load(dir)?.api.is_none() {
            warn!("--api counts only for the first start: set api in voxden-server.toml");
        }
        return Ok(());
    }
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let asks = api.is_none() && stdin.is_terminal() && stdout.is_terminal();
    let api = if asks && wants_api(stdin.lock(), stdout.lock())? {
        API_ADDRESS.parse().ok()
    } else {
        api
    };
    Config::create(dir, api)
}

fn wants_api(mut answers: impl BufRead, mut out: impl Write) -> Result<bool> {
    writeln!(
        out,
        "Programs such as bots and tournament tools can control the server over HTTP (API).\n\
         You can change this at any time in voxden-server.toml."
    )?;
    loop {
        write!(out, "Switch on the API? [y/N] ")?;
        out.flush()?;
        let mut answer = String::new();
        let end = answers.read_line(&mut answer)? == 0;
        match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => return Ok(true),
            "" | "n" | "no" => return Ok(false),
            _ if end => return Ok(false),
            _ => {}
        }
    }
}

async fn run(dir: &Path, api: Option<SocketAddr>) -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(filter)
        .init();

    first_start(dir, api)?;
    let config = Config::load(dir)?;
    let identity = Identity::load_or_create(dir)?;
    let fingerprint = identity.fingerprint();
    let store = Store::open(dir, &config.first_channels())?;
    let first_key = store.first_key.clone();
    if first_key.is_none() && !config.channels.is_empty() {
        info!("the channels in voxden-server.toml are no longer used, change them in the client");
    }
    let mut server = Server::bind(&config, identity, store)?;
    server.follow_config(dir);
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
    fn the_question_about_the_api() {
        let answer = |text: &str| {
            let mut out = Vec::new();
            let wants = wants_api(text.as_bytes(), &mut out).unwrap();
            let asked = String::from_utf8(out).unwrap();
            (wants, asked.matches("[y/N]").count())
        };
        assert_eq!(answer("y\n"), (true, 1));
        assert_eq!(answer("YES\r\n"), (true, 1));
        assert_eq!(answer("\n"), (false, 1));
        assert_eq!(answer("no\n"), (false, 1));
        assert_eq!(answer("what?\ny\n"), (true, 2));
        assert_eq!(answer(""), (false, 1));
        assert_eq!(answer("what?"), (false, 2));
    }

    #[test]
    fn the_first_start_decides_about_the_api() {
        // Tests have no terminal, like a container or a service.
        let dir = tempfile::tempdir().unwrap();
        let api = || Config::load(dir.path()).unwrap().api;
        first_start(dir.path(), None).unwrap();
        assert_eq!(api(), None);
        // Not for a server that is there already.
        first_start(dir.path(), Some(API_ADDRESS.parse().unwrap())).unwrap();
        assert_eq!(api(), None);
        std::fs::remove_file(Config::path(dir.path())).unwrap();
        first_start(dir.path(), Some(API_ADDRESS.parse().unwrap())).unwrap();
        assert_eq!(api(), Some(API_ADDRESS.parse().unwrap()));
    }

    #[test]
    fn arguments() {
        let parsed = |args: &[&str]| parse(args).map(|(d, c)| (d.display().to_string(), c));
        let run = |dir: &str, api: Option<&str>| {
            let api = api.map(|a| a.parse().unwrap());
            Some((dir.to_string(), Command::Run { api }))
        };
        assert_eq!(parsed(&[]), run(".", None));
        assert_eq!(parsed(&["/data"]), run("/data", None));
        assert_eq!(parsed(&["--api"]), run(".", Some("127.0.0.1:9991")));
        let docker = ["/data", "--api", "0.0.0.0:9991"];
        assert_eq!(parsed(&docker), run("/data", Some("0.0.0.0:9991")));
        assert_eq!(parsed(&["--api", "yes"]), None);
        let key = |dir: &str| Some((dir.to_string(), Command::AdminKey));
        assert_eq!(parsed(&["admin-key"]), key("."));
        assert_eq!(parsed(&["/data", "admin-key"]), key("/data"));
        assert_eq!(
            parsed(&["member-key", "Ann"]),
            Some((".".into(), Command::MemberKey("Ann".into())))
        );
        let import = |apply, server| Command::ImportTs3 {
            file: "ts.db".into(),
            server,
            icons: None,
            apply,
        };
        assert_eq!(
            parsed(&["import-ts3", "ts.db"]),
            Some((".".into(), import(false, None)))
        );
        assert_eq!(
            parsed(&["/data", "import-ts3", "--server", "2", "ts.db", "--apply"]),
            Some(("/data".into(), import(true, Some(2))))
        );
        assert_eq!(
            parsed(&["import-ts3", "ts.db", "--icons", "i"]),
            Some((
                ".".into(),
                Command::ImportTs3 {
                    file: "ts.db".into(),
                    server: None,
                    icons: Some("i".into()),
                    apply: false,
                }
            ))
        );
        assert_eq!(parsed(&["import-ts3", "ts.db", "--icons"]), None);
        assert_eq!(parsed(&["import-ts3"]), None);
        assert_eq!(parsed(&["import-ts3", "a", "b"]), None);
        assert_eq!(parsed(&["-h"]), Some((".".into(), Command::Help)));
        assert_eq!(parsed(&["/data", "nonsense"]), None);
        assert_eq!(parsed(&["--nonsense"]), None);
    }
}
