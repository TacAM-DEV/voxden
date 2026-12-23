//! The real plugin program between a fake Stream Deck and a fake client.

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::{tungstenite::Message, WebSocketStream};
use voxden_remote::{Action, Request, State};

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn next(deck: &mut WebSocketStream<tokio::net::TcpStream>) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(10), deck.next());
    let message = message.await.expect("no message").unwrap().unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

struct Client {
    stream: TcpStream,
    reader: BufReader<TcpStream>,
}

impl Client {
    fn line(&mut self) -> String {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        line
    }

    fn request(&mut self) -> Request {
        serde_json::from_str(&self.line()).unwrap()
    }

    fn send(&mut self, state: &State) {
        writeln!(self.stream, "{}", serde_json::to_string(state).unwrap()).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_control_the_client_and_show_its_state() {
    let dir = std::env::temp_dir().join(format!("voxden-streamdeck-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("VoxDen")).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let child = Command::new(env!("CARGO_BIN_EXE_voxden-streamdeck"))
        .args([
            "-port",
            &port,
            "-pluginUUID",
            "U",
            "-registerEvent",
            "registerPlugin",
        ])
        .args(["-info", "{}"])
        .env("XDG_CONFIG_HOME", &dir)
        .env("APPDATA", &dir)
        .spawn()
        .unwrap();
    let mut child = KillOnDrop(child);
    let stream = listener.accept().await.unwrap().0;
    let mut deck = tokio_tungstenite::accept_async(stream).await.unwrap();
    assert_eq!(
        next(&mut deck).await,
        json!({ "event": "registerPlugin", "uuid": "U" })
    );
    let event = |event: &str, kind: &str, settings: Value| {
        let message = json!({
            "event": event,
            "action": format!("io.github.tacam-dev.voxden.{kind}"),
            "context": kind,
            "payload": { "settings": settings },
        });
        Message::text(message.to_string())
    };
    let none = || json!({});

    // Without a client the key is dim, and pressing it warns.
    deck.send(event("willAppear", "microphone", none()))
        .await
        .unwrap();
    let dim = next(&mut deck).await;
    assert_eq!(
        (&dim["event"], &dim["context"]),
        (&json!("setImage"), &json!("microphone"))
    );
    deck.send(event("keyDown", "microphone", none()))
        .await
        .unwrap();
    assert_eq!(next(&mut deck).await["event"], "showAlert");

    // The client starts later.
    let remote = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = json!({ "port": remote.local_addr().unwrap().port(), "token": "secret" });
    std::fs::write(dir.join("VoxDen/remote.json"), endpoint.to_string()).unwrap();
    let stream = remote.accept().unwrap().0;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let reader = BufReader::new(stream.try_clone().unwrap());
    let mut client = Client { stream, reader };
    assert_eq!(client.line(), "\"secret\"\n");
    let mut state = State {
        online: true,
        channel: Some("Lobby".into()),
        channels: vec!["Lobby".into(), "Game".into()],
        ..State::default()
    };
    client.send(&state);
    let on = next(&mut deck).await;
    assert_ne!(on["payload"]["image"], dim["payload"]["image"]);

    deck.send(event("keyDown", "microphone", none()))
        .await
        .unwrap();
    // The press from before the client was there is gone.
    assert_eq!(client.request(), Request::Press(Action::ToggleMicrophone));
    state.muted = true;
    client.send(&state);
    let off = next(&mut deck).await;
    assert_ne!(off["payload"]["image"], on["payload"]["image"]);

    let game = || json!({ "channel": "Game" });
    deck.send(event("willAppear", "channel", game()))
        .await
        .unwrap();
    assert_eq!(next(&mut deck).await["event"], "setImage");
    assert_eq!(next(&mut deck).await["payload"]["title"], "Game");
    deck.send(event("keyDown", "channel", game()))
        .await
        .unwrap();
    let channel = Action::Channel("Game".into());
    assert_eq!(client.request(), Request::Press(channel));
    deck.send(event("sendToPlugin", "channel", none()))
        .await
        .unwrap();
    let answer = next(&mut deck).await;
    assert_eq!(answer["payload"]["channels"], json!(["Lobby", "Game"]));

    deck.send(event("keyDown", "talk", none())).await.unwrap();
    assert_eq!(client.request(), Request::Press(Action::Talk));
    deck.send(event("keyUp", "talk", none())).await.unwrap();
    assert_eq!(client.request(), Request::Release(Action::Talk));

    // A new client is there, but the connection to the old one stays open: both keys become
    // dim, and the plugin changes over by itself.
    let remote = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = json!({ "port": remote.local_addr().unwrap().port(), "token": "new" });
    std::fs::write(dir.join("VoxDen/remote.json"), endpoint.to_string()).unwrap();
    let old_client = client;
    let stream = remote.accept().unwrap().0;
    let timeout = Some(Duration::from_secs(10));
    stream.set_read_timeout(timeout).unwrap();
    let reader = BufReader::new(stream.try_clone().unwrap());
    let mut client = Client { stream, reader };
    assert_eq!(client.line(), "\"new\"\n");
    client.send(&state);
    for _ in 0..6 {
        next(&mut deck).await;
    }
    deck.send(event("keyDown", "microphone", none()))
        .await
        .unwrap();
    assert_eq!(client.request(), Request::Press(Action::ToggleMicrophone));
    drop(old_client);

    // The client ends: both keys become dim.
    drop(client);
    let mut dimmed = [
        next(&mut deck).await,
        next(&mut deck).await,
        next(&mut deck).await,
    ];
    dimmed.sort_by_key(|m| (m["context"].to_string(), m["event"].to_string()));
    assert_eq!(dimmed[2]["context"], "microphone");

    // The Stream Deck program ends, and the plugin with it.
    deck.close(None).await.unwrap();
    drop(deck);
    for _ in 0..250 {
        if child.0.try_wait().unwrap().is_some() {
            let _ = std::fs::remove_dir_all(dir);
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the plugin keeps running");
}
