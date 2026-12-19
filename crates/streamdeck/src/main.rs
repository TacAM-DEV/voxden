//! Stream Deck plugin. The Stream Deck program starts it and talks to it over a local
//! WebSocket; the plugin passes key presses on to the running client and draws the keys.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod client;
mod keys;

use std::collections::HashMap;

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use voxden_remote::{Action, Request, State};

use keys::{Key, Look};

/// The arguments the Stream Deck program starts every plugin with.
struct Arguments {
    port: u16,
    uuid: String,
    register_event: String,
}

impl Arguments {
    fn parse(args: &[String]) -> Result<Self> {
        let get = |name: &str| {
            let at = args.iter().position(|a| a == name);
            let value = at.and_then(|i| args.get(i + 1));
            value.cloned().with_context(|| format!("{name} is missing"))
        };
        Ok(Self {
            port: get("-port")?.parse()?,
            uuid: get("-pluginUUID")?,
            register_event: get("-registerEvent")?,
        })
    }
}

#[derive(Deserialize)]
struct Event {
    event: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    context: String,
    #[serde(default)]
    payload: Value,
}

struct Shown {
    key: Key,
    /// What is on the key now, to send only changes.
    look: Option<Look>,
}

struct Plugin {
    /// Visible keys by the context that identifies them.
    shown: HashMap<String, Shown>,
    /// `None` while the client is not running.
    state: watch::Receiver<Option<State>>,
    requests: mpsc::UnboundedSender<Request>,
}

impl Plugin {
    /// Returns the answers to the Stream Deck program.
    fn handle(&mut self, event: Event) -> Vec<Value> {
        let Event {
            event,
            action,
            context,
            payload,
        } = event;
        match event.as_str() {
            "willAppear" | "didReceiveSettings" => {
                if let Some(key) = Key::new(&action, &payload["settings"]) {
                    self.shown.insert(context, Shown { key, look: None });
                }
            }
            "willDisappear" => {
                // Nobody would tell us that the key was released.
                if let Some(Action::Talk) = self.shown.remove(&context).and_then(|s| s.key.action())
                {
                    let _ = self.requests.send(Request::Release(Action::Talk));
                }
            }
            "keyDown" => {
                let action = Key::new(&action, &payload["settings"]).and_then(|k| k.action());
                let possible = |a: &Action| keys::is_possible(a, self.state.borrow().as_ref());
                match action.filter(possible) {
                    Some(action) => {
                        let _ = self.requests.send(Request::Press(action));
                    }
                    None => return vec![json!({ "event": "showAlert", "context": context })],
                }
            }
            "keyUp" => {
                let key = Key::new(&action, &payload["settings"]);
                if let Some(Action::Talk) = key.and_then(|k| k.action()) {
                    let _ = self.requests.send(Request::Release(Action::Talk));
                }
            }
            // The settings page of the channel key asks for suggestions.
            "sendToPlugin" => {
                let channels = match &*self.state.borrow() {
                    Some(state) => state.channels.clone(),
                    None => Vec::new(),
                };
                return vec![json!({
                    "event": "sendToPropertyInspector",
                    "action": action,
                    "context": context,
                    "payload": { "channels": channels },
                })];
            }
            _ => {}
        }
        Vec::new()
    }

    /// Commands for all keys that have to look different now.
    fn draw(&mut self) -> Vec<Value> {
        let state = self.state.borrow_and_update().clone();
        let mut commands = Vec::new();
        for (context, shown) in &mut self.shown {
            let look = shown.key.look(state.as_ref());
            if shown.look.as_ref() == Some(&look) {
                continue;
            }
            let mut command = |event: &str, payload: Value| {
                let command = json!({ "event": event, "context": context, "payload": payload });
                commands.push(command);
            };
            command("setImage", json!({ "image": look.image(), "target": 0 }));
            if let Some(title) = &look.title {
                command("setTitle", json!({ "title": title, "target": 0 }));
            }
            shown.look = Some(look);
        }
        commands
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let args = Arguments::parse(&args)
        .context("this is a Stream Deck plugin, the Stream Deck program starts it")?;
    let url = format!("ws://127.0.0.1:{}", args.port);
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await?;
    let register = json!({ "event": args.register_event, "uuid": args.uuid });
    socket.send(Message::text(register.to_string())).await?;

    let (state_sender, state) = watch::channel(None);
    let (requests, request_receiver) = mpsc::unbounded_channel();
    tokio::spawn(client::run(state_sender, request_receiver));
    let mut plugin = Plugin {
        shown: HashMap::new(),
        state: state.clone(),
        requests,
    };
    let mut changes = state;
    loop {
        let mut commands = tokio::select! {
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                    Ok(event) => plugin.handle(event),
                    Err(_) => continue,
                },
                Some(Ok(Message::Close(_))) | None => return Ok(()),
                Some(Ok(_)) => continue,
                Some(Err(e)) => bail!(e),
            },
            changed = changes.changed() => {
                changed?;
                Vec::new()
            }
        };
        commands.extend(plugin.draw());
        for command in commands {
            socket.send(Message::text(command.to_string())).await?;
        }
    }
}
