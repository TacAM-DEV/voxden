//! `voxden.log` in the folder of the settings: the events of the log in the window, problems
//! that have no window and the start of each run, so that a problem can be looked at later.
//! Messages of people are not in it. At 1 MB it becomes `voxden.old.log`.

use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
    sync::Mutex,
};

use crate::chat::LogKind;

const NAME: &str = "voxden.log";
const OLD: &str = "voxden.old.log";
const MAX_BYTES: u64 = 1024 * 1024;

static FILE: Mutex<Option<File>> = Mutex::new(None);

/// Called once at the start. Without a file VoxDen works as before.
pub fn open() {
    open_in(&voxden_remote::config_dir());
}

fn open_in(folder: &Path) {
    let path = folder.join(NAME);
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = fs::rename(&path, folder.join(OLD));
    }
    let _ = fs::create_dir_all(folder);
    let file = OpenOptions::new().create(true).append(true).open(path).ok();
    *FILE.lock().unwrap() = file;
    let system = if cfg!(windows) { "Windows" } else { "Linux" };
    write(
        "start",
        &format!("VoxDen {} on {system}", env!("CARGO_PKG_VERSION")),
    );
}

pub fn event(kind: LogKind, text: &str) {
    let kind = match kind {
        LogKind::Info => "info",
        LogKind::Good => "ok",
        LogKind::Error => "error",
    };
    write(kind, text);
}

/// What has no place in the window, such as a missing tray.
pub fn problem(text: &str) {
    eprintln!("{text}");
    write("problem", text);
}

fn write(kind: &str, text: &str) {
    if let Some(file) = FILE.lock().unwrap().as_mut() {
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        // One line per event, whatever the text holds.
        let text = text.replace(['\r', '\n'], " ");
        let _ = writeln!(file, "{time} {kind:<7} {text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_lines_and_starts_over_when_large() {
        let folder = std::env::temp_dir().join(format!("voxden-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(NAME), vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        open_in(&folder);
        event(LogKind::Error, "Connection lost:\nthe server ended");
        let text = fs::read_to_string(folder.join(NAME)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains("start") && lines[0].contains(env!("CARGO_PKG_VERSION")));
        assert!(lines[1].ends_with("error   Connection lost: the server ended"));
        assert!(fs::metadata(folder.join(OLD)).unwrap().len() > MAX_BYTES);
        *FILE.lock().unwrap() = None;
        fs::remove_dir_all(&folder).unwrap();
    }
}
