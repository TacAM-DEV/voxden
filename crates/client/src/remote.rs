//! Lets other programs of the same user control the client, see [`voxden_remote`].

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc,
    },
    time::Duration,
};

use eframe::egui;
use voxden_remote::{Action, Endpoint, Request, State};

use crate::{
    actions,
    controller::{Phase, Shared},
    settings::TalkMode,
};

const STATE_INTERVAL: Duration = Duration::from_millis(50);
const MAX_LINE_BYTES: u64 = 4096;

pub fn spawn(shared: Arc<Shared>, ctx: egui::Context) -> io::Result<()> {
    let endpoint = listen(shared, ctx)?;
    endpoint.save()
}

fn listen(shared: Arc<Shared>, ctx: egui::Context) -> io::Result<Endpoint> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let endpoint = Endpoint {
        port: listener.local_addr()?.port(),
        token: token.clone(),
    };
    thread("remote", move || {
        for stream in listener.incoming().flatten() {
            let (token, shared, ctx) = (token.clone(), shared.clone(), ctx.clone());
            let _ = thread("remote client", move || {
                let _ = serve(stream, &token, shared, ctx);
            });
        }
    })?;
    Ok(endpoint)
}

fn thread(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let builder = std::thread::Builder::new().name(name.into());
    builder.spawn(run).map(|_| ())
}

fn serve(
    stream: TcpStream,
    token: &str,
    shared: Arc<Shared>,
    ctx: egui::Context,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut reader = BufReader::new(stream.try_clone()?);
    #[cfg(windows)]
    crate::inherited::keep_private(reader.get_ref());
    // Any program, even a web page, can connect. Without the token it gets nothing. Set on the
    // reading copy: on Windows it is a socket of its own and keeps its own timeout.
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(2)))?;
    let given = read_json::<String>(&mut reader)?.unwrap_or_default();
    // Takes the same time however much of the token is right.
    if aws_lc_rs::constant_time::verify_slices_are_equal(given.as_bytes(), token.as_bytes())
        .is_err()
    {
        return Ok(());
    }
    // Waits for key presses as long as it takes; otherwise Windows dropped the Stream Deck
    // every 2 s and its keys flickered.
    reader.get_ref().set_read_timeout(None)?;

    let closed = Arc::new(AtomicBool::new(false));
    let (reader_closed, reader_shared) = (closed.clone(), shared.clone());
    thread("remote requests", move || {
        while let Ok(Some(line)) = read_line(&mut reader) {
            // A newer plugin may know more than this client: that key does nothing then, but
            // all others go on working.
            let Ok(request) = serde_json::from_slice(&line) else {
                continue;
            };
            match request {
                Request::Press(Action::Talk) => reader_shared.talk_remote.store(true, Relaxed),
                Request::Release(Action::Talk) => reader_shared.talk_remote.store(false, Relaxed),
                Request::Press(action) => actions::perform(&action, &reader_shared),
                Request::Release(_) => {}
                Request::Open(link) => {
                    *reader_shared.link.lock().unwrap() = Some(link);
                    crate::tray::show_window(&ctx);
                }
            }
            ctx.request_repaint();
        }
        // Never leave the microphone open when the other side is gone.
        reader_shared.talk_remote.store(false, Relaxed);
        reader_closed.store(true, Relaxed);
    })?;

    let mut last = None;
    while !closed.load(Relaxed) {
        let state = state(&shared);
        if last.as_ref() != Some(&state) {
            let mut line = serde_json::to_vec(&state)?;
            line.push(b'\n');
            if (&stream).write_all(&line).is_err() {
                break;
            }
            last = Some(state);
        }
        std::thread::sleep(STATE_INTERVAL);
    }
    // Also ends the reading thread.
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// `None` at the end of the stream.
fn read_line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    reader.take(MAX_LINE_BYTES).read_until(b'\n', &mut line)?;
    if !line.is_empty() && !line.ends_with(b"\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((!line.is_empty()).then_some(line))
}

fn read_json<T: serde::de::DeserializeOwned>(reader: &mut impl BufRead) -> io::Result<Option<T>> {
    let line = read_line(reader)?;
    Ok(line.map(|l| serde_json::from_slice(&l)).transpose()?)
}

fn state(shared: &Shared) -> State {
    let mut state = State {
        online: matches!(*shared.phase.lock().unwrap(), Phase::Online),
        muted: shared.muted.load(Relaxed),
        deafened: shared.deafened.load(Relaxed),
        voice_activation: shared.settings.lock().unwrap().talk_mode == TalkMode::VoiceActivation,
        ..State::default()
    };
    if state.online {
        let room = shared.room.lock().unwrap();
        let mine = room.me().map(|me| me.channel);
        let channel = room.channels.iter().find(|c| Some(c.id) == mine);
        state.talking = shared.sending.load(Relaxed);
        state.channel = channel.map(|c| c.name.clone());
        state.channels = room.channels.iter().map(|c| c.name.clone()).collect();
        let last = shared.last_channel.lock().unwrap();
        let last = actions::last_channel(&room, last.as_ref());
        state.last_channel = last.map(|c| c.name.clone());
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    struct Client {
        stream: TcpStream,
        reader: BufReader<TcpStream>,
    }

    impl Client {
        fn new(endpoint: &Endpoint, token: &str) -> Self {
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, endpoint.port)).unwrap();
            let timeout = Some(Duration::from_secs(5));
            stream.set_read_timeout(timeout).unwrap();
            let reader = BufReader::new(stream.try_clone().unwrap());
            let mut client = Self { stream, reader };
            client.send(&token);
            client
        }

        fn send(&mut self, value: &impl serde::Serialize) {
            let line = serde_json::to_string(value).unwrap() + "\n";
            self.stream.write_all(line.as_bytes()).unwrap();
        }

        fn state(&mut self) -> Option<State> {
            read_json(&mut self.reader).unwrap()
        }
    }

    fn push_to_talk() -> Settings {
        Settings {
            talk_mode: TalkMode::PushToTalk,
            ..Settings::default()
        }
    }

    #[test]
    fn controls_the_client() {
        let shared = Shared::new(push_to_talk());
        let endpoint = listen(shared.clone(), egui::Context::default()).unwrap();

        assert_eq!(Client::new(&endpoint, "wrong").state(), None);

        let mut client = Client::new(&endpoint, &endpoint.token);
        assert_eq!(client.state(), Some(State::default()));
        client.send(&Request::Press(Action::ToggleMicrophone));
        assert!(client.state().unwrap().muted);
        client.send(&Request::Press(Action::ToggleTalkMode));
        assert!(client.state().unwrap().voice_activation);

        let talks = |want| {
            for _ in 0..250 {
                if shared.talk_remote.load(Relaxed) == want {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        client.send(&Request::Press(Action::Talk));
        assert!(talks(true));
        client.send(&Request::Release(Action::Talk));
        assert!(talks(false));
        client.send(&Request::Press(Action::Talk));
        assert!(talks(true));
        client.stream.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(talks(false), "the microphone must not stay open");
    }

    #[test]
    fn a_request_it_does_not_know_changes_nothing() {
        let shared = Shared::new(push_to_talk());
        let endpoint = listen(shared, egui::Context::default()).unwrap();
        let mut client = Client::new(&endpoint, &endpoint.token);
        assert_eq!(client.state(), Some(State::default()));
        client.send(&serde_json::json!({ "Press": "MakeCoffee" }));
        client.send(&serde_json::json!({ "Dance": 3 }));
        client.send(&Request::Press(Action::ToggleMicrophone));
        assert!(client.state().unwrap().muted);
    }

    #[test]
    fn takes_links_of_a_second_start() {
        let shared = Shared::new(Settings::default());
        let endpoint = listen(shared.clone(), egui::Context::default()).unwrap();
        let link = "voxden://tac.am/12/Squad%201";
        crate::link::send(&endpoint, link).unwrap();
        assert_eq!(shared.link.lock().unwrap().take().as_deref(), Some(link));

        let wrong = Endpoint {
            token: "wrong".into(),
            ..endpoint
        };
        assert!(crate::link::send(&wrong, link).is_err());
        assert_eq!(*shared.link.lock().unwrap(), None);
    }

    #[test]
    fn a_quiet_stream_deck_stays_connected() {
        let shared = Shared::new(push_to_talk());
        let endpoint = listen(shared, egui::Context::default()).unwrap();
        let mut client = Client::new(&endpoint, &endpoint.token);
        assert_eq!(client.state(), Some(State::default()));
        // Longer than the time a program has to give the token.
        std::thread::sleep(Duration::from_millis(2500));
        client.send(&Request::Press(Action::ToggleMicrophone));
        assert!(
            client.state().unwrap().muted,
            "the client dropped the connection"
        );
    }
}
