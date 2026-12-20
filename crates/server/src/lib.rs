//! VoxDen server: keeps the list of channels and users and relays voice packets.
//! It never decodes audio.

mod auth;
mod config;
mod hub;
mod rights;
pub mod store;
pub mod ts3;

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use quinn::{
    crypto::rustls::{HandshakeData, QuicServerConfig},
    Endpoint, Incoming, VarInt,
};
use tokio::sync::Semaphore;
use tracing::{debug, warn};
use voxden_proto::{
    alpn_up_to, protocol_of, read_msg, write_msg, ClientMsg, RejectReason, ServerMsg,
    MAX_CLIENT_MSG, PROTOCOL,
};

use hub::Hub;
use store::Store;

pub use config::{ChannelConfig, Config, Identity};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Connections that have not logged in yet.
const MAX_PENDING: usize = 64;
/// Small on purpose: under congestion old voice is worthless, so it must not queue up.
const VOICE_SEND_BUFFER: usize = 16 * 1024;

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
    pub fn bind(config: &Config, identity: Identity, store: Store) -> Result<Self> {
        Self::bind_speaking(config, identity, store, PROTOCOL)
    }

    /// With an older protocol, to test newer clients against it.
    pub fn bind_speaking(
        config: &Config,
        identity: Identity,
        store: Store,
        newest: u8,
    ) -> Result<Self> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut tls = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(auth::AnyKey::new(provider))
            .with_single_cert(vec![identity.cert], identity.key)?;
        tls.alpn_protocols = alpn_up_to(newest);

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
        Ok(Self {
            endpoint,
            hub: Arc::new(Hub::new(
                config.name.clone(),
                config.password.clone(),
                config.max_users,
                store,
            )),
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
        let hello: ClientMsg = read_msg(&mut recv, MAX_CLIENT_MSG).await?;
        anyhow::Ok((conn, send, recv, hello))
    };
    let (conn, mut send, mut recv, hello) = tokio::time::timeout(HELLO_TIMEOUT, login).await??;
    let ClientMsg::Hello { nick, password } = hello else {
        anyhow::bail!("expected Hello");
    };

    let uid = auth::uid(&conn)?;
    let protocol = conn
        .handshake_data()
        .and_then(|d| d.downcast::<HandshakeData>().ok())
        .and_then(|d| protocol_of(&d.protocol?))
        .context("no protocol")?;

    let (id, mut control) = match hub.join(&uid, &nick, &password, &conn, protocol) {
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
            let msg = read_msg::<_, ClientMsg>(&mut recv, MAX_CLIENT_MSG).await?;
            anyhow::ensure!(limit.allow(), "too many control messages");
            anyhow::ensure!(msg.since() <= protocol, "message of a newer protocol");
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
    fn rate_limit_stops_a_flood() {
        let mut limit = RateLimit::new(1.0, 5.0);
        assert_eq!((0..100).filter(|_| limit.allow()).count(), 5);
    }
}
