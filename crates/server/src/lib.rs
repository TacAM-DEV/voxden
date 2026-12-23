//! VoxDen server: keeps the list of channels and users and relays voice packets.
//! It never decodes audio.

mod access;
mod api;
mod auth;
mod config;
mod hub;
mod rights;
pub mod store;
pub mod ts3;
mod ts3_dump;

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use quinn::{
    crypto::rustls::{HandshakeData, QuicServerConfig},
    Endpoint, Incoming, VarInt,
};
use tokio::task::JoinSet;
use tracing::{debug, error, info, warn};
use voxden_proto::{
    alpn_up_to, protocol_of, read_msg, write_msg, ClientMsg, RejectReason, ServerMsg,
    MAX_CLIENT_MSG, PROTOCOL,
};

use config::ApiConfig;
use hub::Hub;
use store::Store;

pub use config::{ChannelConfig, Config, Identity};

/// How often the server makes the client answer, so its measured ping stays current.
const PROBE_INTERVAL: Duration = Duration::from_millis(500);
/// How often the server looks for mutes and releases that are over.
const TICK: Duration = Duration::from_millis(250);
/// How often the server looks for changes in its configuration.
const CONFIG_CHECK: Duration = Duration::from_secs(1);
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Connections that have not logged in yet.
const MAX_PENDING: usize = 64;
/// Of those, from one address, so nobody alone can keep the others out.
const MAX_PENDING_PER_ADDRESS: usize = 4;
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

    fn refill(&mut self) {
        let now = Instant::now();
        let refill = now.duration_since(self.last).as_secs_f32() * self.per_second;
        self.tokens = (self.tokens + refill).min(self.burst);
        self.last = now;
    }

    /// Nothing happened for so long that it is like new.
    fn is_full(&mut self) -> bool {
        self.refill();
        self.tokens >= self.burst
    }

    fn allow(&mut self) -> bool {
        self.refill();
        let ok = self.tokens >= 1.0;
        if ok {
            self.tokens -= 1.0;
        }
        ok
    }
}

/// Counts connections by address, for example those that have not logged in yet.
#[derive(Clone, Default)]
struct Places(Arc<Mutex<HashMap<IpAddr, usize>>>);

/// One of them; given back when dropped.
struct Place {
    places: Places,
    ip: IpAddr,
}

impl Places {
    /// At most `all` together and `each` from one address.
    fn take(&self, ip: IpAddr, all: usize, each: usize) -> Option<Place> {
        let ip = ip.to_canonical();
        let mut counts = self.0.lock().unwrap();
        let taken: usize = counts.values().sum();
        let mine = counts.get(&ip).copied().unwrap_or(0);
        if taken >= all || mine >= each {
            return None;
        }
        *counts.entry(ip).or_default() += 1;
        Some(Place {
            places: self.clone(),
            ip,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut counts = self.places.0.lock().unwrap();
        if let Some(count) = counts.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.ip);
            }
        }
    }
}

pub struct Server {
    endpoint: Endpoint,
    hub: Arc<Hub>,
    api: Option<(TcpListener, ApiConfig)>,
    /// Where the configuration is, to follow its changes.
    dir: Option<PathBuf>,
}

fn listen(address: SocketAddr) -> Result<TcpListener> {
    let listener = TcpListener::bind(address)
        .with_context(|| format!("the API cannot listen on {address}"))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// The API, for as long as the result is kept.
fn start_api(hub: &Arc<Hub>, listener: TcpListener, config: &ApiConfig) -> JoinSet<()> {
    if let Ok(address) = listener.local_addr() {
        info!("API listening on http://{address}/api/v1");
        if !address.ip().is_loopback() {
            warn!(
                "the API can be reached from other computers without encryption: see docs/api.md"
            );
        }
    }
    let mut api = JoinSet::new();
    let (hub, access) = (hub.clone(), config.access.clone());
    api.spawn(async move {
        if let Err(e) = api::run(hub, listener, access).await {
            error!("the API stopped: {e:#}");
        }
    });
    api
}

/// Runs the API and follows the configuration in `dir`, so that nobody has to leave their
/// conversation because the API is switched on or off.
async fn keep_api(hub: Arc<Hub>, api: Option<(TcpListener, ApiConfig)>, dir: Option<PathBuf>) {
    let mut current = api.as_ref().map(|(_, config)| config.clone());
    let mut running = api.map(|(listener, config)| start_api(&hub, listener, &config));
    let Some(path) = dir.map(|dir| Config::path(&dir)) else {
        return std::future::pending().await;
    };
    let (mut before, mut done) = (None::<String>, None);
    loop {
        tokio::time::sleep(CONFIG_CHECK).await;
        let text = std::fs::read_to_string(&path).ok();
        // Only when it stays the same for a while: an editor may be writing it right now, and
        // half a file could leave out who is allowed.
        let settled = text == before;
        before = text;
        if !settled || before == done {
            continue;
        }
        done = before.clone();
        let Some(text) = &before else {
            continue;
        };
        let wanted = match Config::parse(text) {
            Ok(config) => config.api(),
            Err(e) => {
                let path = path.display();
                error!("error in {path}, the API goes on as before: {e:#}");
                continue;
            }
        };
        if wanted == current {
            continue;
        }
        // All connections end, also those of programs that may still use it: they connect again.
        if let Some(mut old) = running.take() {
            old.shutdown().await;
        }
        let mut address = None;
        match &wanted {
            None => info!("the API is off now"),
            Some(config) => match listen(config.address) {
                Ok(listener) => {
                    address = listener.local_addr().ok();
                    running = Some(start_api(&hub, listener, config));
                }
                Err(e) => error!("the API is off: {e:#}"),
            },
        }
        hub.state().set_api(address.map(|a| a.to_string()));
        current = wanted;
    }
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
        let api = config.api().map(|c| anyhow::Ok((listen(c.address)?, c)));
        let api = api.transpose()?;
        let address = api.as_ref().map(|(l, _)| l.local_addr()).transpose()?;
        Ok(Self {
            endpoint,
            hub: Arc::new(Hub::new(config, store, address.map(|a| a.to_string()))),
            api,
            dir: None,
        })
    }

    /// Follows changes of the API in the configuration in `dir`.
    pub fn follow_config(&mut self, dir: &Path) {
        self.dir = Some(dir.into());
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.endpoint.local_addr()?)
    }

    /// Where the HTTP API listens, if it is on.
    pub fn api_addr(&self) -> Option<SocketAddr> {
        self.api.as_ref()?.0.local_addr().ok()
    }

    /// A handle that can shut the server down with `close`.
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint.clone()
    }

    pub async fn run(self) {
        // Dropping the set ends them, also when this future itself is dropped. Otherwise they
        // would keep the hub, its connections and so the port.
        let mut helpers = JoinSet::new();
        let hub = self.hub.clone();
        helpers.spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            loop {
                tick.tick().await;
                hub.tick();
            }
        });
        helpers.spawn(keep_api(self.hub.clone(), self.api, self.dir));
        let pending = Places::default();
        while let Some(incoming) = self.endpoint.accept().await {
            // The sender of a first packet can be forged. Until it has proved that it gets
            // what is sent to its address, it gets one small packet and nothing is kept for
            // it, so nobody can use the server against others or fill it with forged
            // connections.
            if !incoming.remote_address_validated() {
                if incoming.may_retry() {
                    let _ = incoming.retry();
                } else {
                    incoming.ignore();
                }
                continue;
            }
            let ip = incoming.remote_address().ip();
            let Some(permit) = pending.take(ip, MAX_PENDING, MAX_PENDING_PER_ADDRESS) else {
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
        drop(helpers);
        self.endpoint.wait_idle().await;
    }
}

async fn serve(hub: Arc<Hub>, incoming: Incoming, pending: Place) -> Result<()> {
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
            if matches!(
                reason,
                RejectReason::WrongPassword | RejectReason::LockedOut(_)
            ) {
                // Holding the pending slot slows down password guessing.
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let reason = reason.for_protocol(protocol);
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
    // The ping shown for a user is QUIC's measurement on the server, and it only learns
    // something new when the client acknowledges a packet the server sent. A user who only
    // talks gets nothing that needs an answer, so the value stayed where it was at the start.
    // An empty datagram does: every client version ignores it as too short for voice.
    let probe = async {
        let mut tick = tokio::time::interval(PROBE_INTERVAL);
        loop {
            tick.tick().await;
            let _ = conn.send_datagram(Vec::new().into());
        }
    };
    let result: Result<()> = tokio::select! {
        r = reader => r,
        r = writer => r,
        r = voice => r,
        r = probe => r,
    };
    hub.leave(id);
    conn.close(VarInt::from_u32(0), b"");
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_cannot_take_all_pending_places() {
        let pending = Places::default();
        let take = |ip| pending.take(ip, MAX_PENDING, MAX_PENDING_PER_ADDRESS);
        let ip = |last| IpAddr::from([192, 0, 2, last]);
        let mine: Vec<_> = (0..10).filter_map(|_| take(ip(1))).collect();
        assert_eq!(mine.len(), MAX_PENDING_PER_ADDRESS);
        // The same address written as IPv6 counts as the same.
        let mapped = IpAddr::from(std::net::Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped());
        assert!(take(mapped).is_none());
        let others: Vec<_> = (0..=255).filter_map(|n| take(ip(n))).collect();
        assert_eq!(mine.len() + others.len(), MAX_PENDING);
        drop(mine);
        assert!(take(ip(1)).is_some());
    }

    #[test]
    fn rate_limit_stops_a_flood() {
        let mut limit = RateLimit::new(1.0, 5.0);
        assert_eq!((0..100).filter(|_| limit.allow()).count(), 5);
    }
}
