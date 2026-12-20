//! VoxDen server: keeps the list of channels and users and relays voice packets.
//! It never decodes audio.

mod auth;
mod config;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use quinn::{crypto::rustls::QuicServerConfig, Connection, Endpoint, Incoming, VarInt};
use tokio::sync::{mpsc, Semaphore};
use tracing::{debug, info, warn};
use voxden_proto::{
    clean_nick, read_msg, write_msg, Channel, ChannelId, ClientMsg, RejectReason, ServerMsg, Uid,
    User, UserId, VoicePacket, ALPN,
};

pub use config::{ChannelConfig, Config, Identity};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Connections that have not logged in yet.
const MAX_PENDING: usize = 64;
/// A client that is this many control messages behind is dropped.
const CONTROL_QUEUE: usize = 256;
/// Small on purpose: under congestion old voice is worthless, so it must not queue up.
const VOICE_SEND_BUFFER: usize = 16 * 1024;

struct Client {
    user: User,
    conn: Connection,
    control: mpsc::Sender<ServerMsg>,
}

struct Hub {
    name: String,
    password: String,
    max_users: usize,
    channels: Vec<Channel>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    next_id: UserId,
    clients: HashMap<UserId, Client>,
}

impl State {
    fn broadcast(&self, msg: ServerMsg) {
        for client in self.clients.values() {
            if client.control.try_send(msg.clone()).is_err() {
                // Its own task notices the closed connection and cleans up.
                client.conn.close(VarInt::from_u32(1), b"too slow");
            }
        }
    }
}

impl Hub {
    fn join(
        &self,
        uid: &Uid,
        nick: &str,
        password: &str,
        conn: &Connection,
    ) -> Result<(UserId, mpsc::Receiver<ServerMsg>), RejectReason> {
        if !same_password(password, &self.password) {
            return Err(RejectReason::WrongPassword);
        }
        let nick = clean_nick(nick).ok_or(RejectReason::BadNickname)?;

        let mut state = self.state.lock().unwrap();
        if state.clients.len() >= self.max_users {
            return Err(RejectReason::ServerFull);
        }
        let taken = |n: &str| state.clients.values().any(|c| c.user.nick == n);
        let nick = if taken(&nick) {
            (2..)
                .map(|i| format!("{nick} ({i})"))
                .find(|n| !taken(n))
                .expect("there is always a free number")
        } else {
            nick
        };

        state.next_id += 1;
        let user = User {
            id: state.next_id,
            uid: uid.clone(),
            nick,
            channel: self.channels[0].id,
            muted: false,
            deafened: false,
        };
        state.broadcast(ServerMsg::UserJoined(user.clone()));

        let (control, receiver) = mpsc::channel(CONTROL_QUEUE);
        let id = user.id;
        info!(id, nick = %user.nick, uid = %user.uid, "joined");
        state.clients.insert(
            id,
            Client {
                user,
                conn: conn.clone(),
                control,
            },
        );
        // Queued under the lock, so no later change can overtake the snapshot.
        let welcome = ServerMsg::Welcome {
            your_id: id,
            server_name: self.name.clone(),
            channels: self.channels.clone(),
            users: state.clients.values().map(|c| c.user.clone()).collect(),
        };
        let _ = state.clients[&id].control.try_send(welcome);
        Ok((id, receiver))
    }

    fn leave(&self, id: UserId) {
        let mut state = self.state.lock().unwrap();
        if let Some(client) = state.clients.remove(&id) {
            info!(id, nick = %client.user.nick, "left");
            state.broadcast(ServerMsg::UserLeft { id });
        }
    }

    fn handle(&self, id: UserId, msg: ClientMsg) {
        let mut state = self.state.lock().unwrap();
        let Some(client) = state.clients.get_mut(&id) else {
            return;
        };
        let news = match msg {
            ClientMsg::Hello { .. } => return,
            ClientMsg::Join { channel } => {
                let exists = self.channels.iter().any(|c| c.id == channel);
                if !exists || client.user.channel == channel {
                    return;
                }
                client.user.channel = channel;
                ServerMsg::UserMoved { id, channel }
            }
            ClientMsg::SetStatus { muted, deafened } => {
                if (client.user.muted, client.user.deafened) == (muted, deafened) {
                    return;
                }
                client.user.muted = muted;
                client.user.deafened = deafened;
                ServerMsg::UserStatus {
                    id,
                    muted,
                    deafened,
                }
            }
        };
        state.broadcast(news);
    }

    fn relay_voice(&self, sender: UserId, upstream: &[u8]) {
        let Some(packet) = VoicePacket::relay(sender, upstream) else {
            return;
        };
        let packet = bytes::Bytes::from(packet);
        let state = self.state.lock().unwrap();
        let Some(from) = state.clients.get(&sender) else {
            return;
        };
        if from.user.muted {
            return;
        }
        let channel = from.user.channel;
        if self.is_echo(channel) {
            let _ = from.conn.send_datagram(packet);
            return;
        }
        for (id, client) in &state.clients {
            if *id != sender && client.user.channel == channel && !client.user.deafened {
                let _ = client.conn.send_datagram(packet.clone());
            }
        }
    }

    fn is_echo(&self, id: ChannelId) -> bool {
        self.channels.iter().any(|c| c.id == id && c.echo)
    }
}

/// Compares digests, so the time taken says nothing about the password.
fn same_password(a: &str, b: &str) -> bool {
    use aws_lc_rs::digest::{digest, SHA256};
    let (a, b) = (digest(&SHA256, a.as_bytes()), digest(&SHA256, b.as_bytes()));
    a.as_ref()
        .iter()
        .zip(b.as_ref())
        .fold(0, |acc, (x, y)| acc | (x ^ y))
        == 0
}

/// Token bucket against clients that flood the server.
struct RateLimit {
    per_second: f32,
    burst: f32,
    tokens: f32,
    last: Instant,
}

impl RateLimit {
    fn new(per_second: f32, burst: f32) -> Self {
        Self {
            per_second,
            burst,
            tokens: burst,
            last: Instant::now(),
        }
    }

    fn allow(&mut self) -> bool {
        let now = Instant::now();
        let refill = now.duration_since(self.last).as_secs_f32() * self.per_second;
        self.tokens = (self.tokens + refill).min(self.burst);
        self.last = now;
        let ok = self.tokens >= 1.0;
        if ok {
            self.tokens -= 1.0;
        }
        ok
    }
}

pub struct Server {
    endpoint: Endpoint,
    hub: Arc<Hub>,
}

impl Server {
    /// Must be called inside a tokio runtime.
    pub fn bind(config: &Config, identity: Identity) -> Result<Self> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut tls = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(auth::AnyKey::new(provider))
            .with_single_cert(vec![identity.cert], identity.key)?;
        tls.alpn_protocols = vec![ALPN.to_vec()];

        let mut transport = quinn::TransportConfig::default();
        transport
            .max_idle_timeout(Some(Duration::from_secs(15).try_into()?))
            .max_concurrent_bidi_streams(1u8.into())
            .max_concurrent_uni_streams(0u8.into())
            .datagram_send_buffer_size(VOICE_SEND_BUFFER);
        let mut quic = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
        quic.transport_config(Arc::new(transport));

        let endpoint = Endpoint::server(quic, config.bind)
            .with_context(|| format!("cannot listen on {}", config.bind))?;
        let channels = config
            .channels
            .iter()
            .zip(1..)
            .map(|(c, id)| Channel {
                id,
                name: c.name.clone(),
                echo: c.echo,
            })
            .collect();
        Ok(Self {
            endpoint,
            hub: Arc::new(Hub {
                name: config.name.clone(),
                password: config.password.clone(),
                max_users: config.max_users,
                channels,
                state: Mutex::default(),
            }),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.endpoint.local_addr()?)
    }

    /// A handle that can shut the server down with `close`.
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint.clone()
    }

    pub async fn run(self) {
        let pending = Arc::new(Semaphore::new(MAX_PENDING));
        while let Some(incoming) = self.endpoint.accept().await {
            let Ok(permit) = pending.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let hub = self.hub.clone();
            tokio::spawn(async move {
                let peer = incoming.remote_address();
                if let Err(e) = serve(hub, incoming, permit).await {
                    debug!(%peer, "connection ended: {e:#}");
                }
            });
        }
        self.endpoint.wait_idle().await;
    }
}

async fn serve(
    hub: Arc<Hub>,
    incoming: Incoming,
    pending: tokio::sync::OwnedSemaphorePermit,
) -> Result<()> {
    let peer = incoming.remote_address();
    let login = async {
        let conn = incoming.await?;
        let (send, mut recv) = conn.accept_bi().await?;
        let hello: ClientMsg = read_msg(&mut recv).await?;
        anyhow::Ok((conn, send, recv, hello))
    };
    let (conn, mut send, mut recv, hello) = tokio::time::timeout(HELLO_TIMEOUT, login).await??;
    let ClientMsg::Hello { nick, password } = hello else {
        anyhow::bail!("expected Hello");
    };

    let uid = auth::uid(&conn)?;

    let (id, mut control) = match hub.join(&uid, &nick, &password, &conn) {
        Ok(joined) => joined,
        Err(reason) => {
            warn!(%peer, "rejected: {reason}");
            if reason == RejectReason::WrongPassword {
                // Holding the pending slot slows down password guessing.
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            write_msg(&mut send, &ServerMsg::Rejected(reason)).await?;
            send.finish()?;
            // Give the client time to read the reason before the connection goes away.
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
            return Ok(());
        }
    };
    drop(pending);

    let reader = async {
        let mut limit = RateLimit::new(10.0, 30.0);
        loop {
            let msg = read_msg::<_, ClientMsg>(&mut recv).await?;
            anyhow::ensure!(limit.allow(), "too many control messages");
            hub.handle(id, msg);
        }
    };
    let writer = async {
        while let Some(msg) = control.recv().await {
            write_msg(&mut send, &msg).await?;
        }
        anyhow::Ok(())
    };
    let voice = async {
        // A talking client sends 50 packets per second.
        let mut limit = RateLimit::new(75.0, 50.0);
        loop {
            let packet = conn.read_datagram().await?;
            if limit.allow() {
                hub.relay_voice(id, &packet);
            }
        }
    };
    let result: Result<()> = tokio::select! {
        r = reader => r,
        r = writer => r,
        r = voice => r,
    };
    hub.leave(id);
    conn.close(VarInt::from_u32(0), b"");
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        assert!(same_password("", ""));
        assert!(same_password("geheim", "geheim"));
        assert!(!same_password("geheim", "geheiM"));
        assert!(!same_password("", "geheim"));
    }

    #[test]
    fn rate_limit_stops_a_flood() {
        let mut limit = RateLimit::new(1.0, 5.0);
        assert_eq!((0..100).filter(|_| limit.allow()).count(), 5);
    }
}
