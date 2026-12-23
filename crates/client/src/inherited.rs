//! Connections must not pass from one start of the program to the next.
//!
//! On Windows a program that is started takes over all handles marked for it, and the sockets
//! that `try_clone` returns are. After an update the new version, started by the old one, so held
//! the old connection to the Stream Deck plugin open without knowing it: the plugin saw no end
//! and never looked for the new version, until it was installed again.

use std::{net::TcpStream, os::windows::io::AsRawSocket};

use windows_sys::Win32::{
    Foundation::{GetHandleInformation, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT},
    Networking::WinSock::{closesocket, getsockname, WSAStartup, SOCKADDR_STORAGE, WSADATA},
    Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE},
};

/// Programs started from now on do not get this connection.
pub fn keep_private(stream: &TcpStream) {
    // SAFETY: the socket is open as long as `stream` is.
    unsafe { SetHandleInformation(stream.as_raw_socket() as HANDLE, HANDLE_FLAG_INHERIT, 0) };
}

/// Closes the sockets that a version up to 0.13.2 has passed on. Only for the very start: it
/// takes every socket that is marked to be passed on.
pub fn close_sockets() {
    // Handles are multiples of 4 and keep their number; a client has a few hundred.
    const LAST_HANDLE: usize = 0x1_0000;
    // SAFETY: all calls only fail for numbers that are no handle, or not one of a socket.
    unsafe {
        let mut data: WSADATA = std::mem::zeroed();
        if WSAStartup(0x0202, &mut data) != 0 {
            return;
        }
        for number in (4..LAST_HANDLE).step_by(4) {
            let handle = number as HANDLE;
            let mut flags = 0;
            if GetHandleInformation(handle, &mut flags) == 0
                || flags & HANDLE_FLAG_INHERIT == 0
                || GetFileType(handle) != FILE_TYPE_PIPE
            {
                continue;
            }
            let mut address: SOCKADDR_STORAGE = std::mem::zeroed();
            let mut length = size_of::<SOCKADDR_STORAGE>() as i32;
            if getsockname(number as _, (&raw mut address).cast(), &mut length) == 0 {
                closesocket(number as _);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{ErrorKind, Read},
        net::TcpListener,
        path::Path,
        process::Command,
        time::Duration,
    };

    /// The tests start themselves as the old and the new version, with this as the part to play.
    const PART: &str = "VOXDEN_TEST_PART";
    const PORT_FILE: &str = "VOXDEN_TEST_PORT_FILE";

    fn play(part: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "inherited::tests::a_version", "--ignored"]);
        command.env(PART, part);
        command
    }

    /// Not a test, see [`PART`].
    #[test]
    #[ignore]
    fn a_version() {
        let part = std::env::var(PART).unwrap_or_default();
        if let Some(new_version) = part.strip_prefix("old ") {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port().to_string();
            let file = std::env::var(PORT_FILE).unwrap();
            let unfinished = Path::new(&file).with_extension("new");
            fs::write(&unfinished, port).unwrap();
            fs::rename(unfinished, file).unwrap();
            let plugin = listener.accept().unwrap().0;
            let copy = plugin.try_clone().unwrap();
            if new_version == "private" {
                keep_private(&copy);
            }
            play(new_version).spawn().unwrap();
            // Long enough for the new version to run, then the end without closing anything.
            std::thread::sleep(Duration::from_millis(500));
            std::process::exit(0);
        }
        if part == "closes" {
            close_sockets();
        }
        if !part.is_empty() {
            std::thread::sleep(Duration::from_secs(5));
        }
    }

    /// Whether the plugin notices that the old version has ended while the new one runs.
    fn plugin_sees_the_end(new_version: &str) -> bool {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("port");
        let mut old = play(&format!("old {new_version}"))
            .env(PORT_FILE, &file)
            .spawn()
            .unwrap();
        let port = (0..500).find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            fs::read_to_string(&file).ok()?.parse::<u16>().ok()
        });
        let mut plugin = TcpStream::connect(("127.0.0.1", port.unwrap())).unwrap();
        old.wait().unwrap();
        plugin
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        // Nothing was sent, so all but a timeout is the end.
        let end = plugin.read_exact(&mut [0; 1]).unwrap_err().kind();
        !matches!(end, ErrorKind::TimedOut | ErrorKind::WouldBlock)
    }

    #[test]
    fn a_new_version_does_not_hold_the_old_connection() {
        assert!(!plugin_sees_the_end("holds"), "the test shows nothing");
        assert!(plugin_sees_the_end("private"), "it was passed on");
        assert!(plugin_sees_the_end("closes"), "it was not closed");
    }
}
