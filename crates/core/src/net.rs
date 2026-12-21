//! Connection to a server. The server's certificate is self-signed, so the
//! client pins its fingerprint: an unknown or changed one stops the handshake
//! before the password is sent, and the user decides.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use quinn::{
    crypto::rustls::{HandshakeData, QuicClientConfig},
    Connection, Endpoint, VarInt,
};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use tokio::sync::mpsc;
use voxden_proto::{
    alpn_up_to, protocol_of, read_msg, write_msg, ChannelId, ClientMsg, RejectReason, ServerMsg,
    VoicePacket, CLOSE_REMOVED, DEFAULT_PORT, MAX_SERVER_MSG, PROTOCOL,
};

use crate::{identity::ClientIdentity, room::Room};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// `host`, `host:port` or `[ipv6]:port`.
    pub address: String,
    pub nick: String,
    pub password: String,
    /// The fingerprint the user trusted earlier.
    pub trusted: Option<String>,
    pub identity: Arc<ClientIdentity>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Show the fingerprint to the user, then retry with it as `trusted`.
    #[error("the server's fingerprint is not trusted yet")]
    Untrusted { fingerprint: String },
    #[error("{0}")]
    Rejected(#[from] RejectReason),
    #[error("the server runs another version of VoxDen that does not work with this one")]
    OtherVersion,
    #[error("no answer from the server (address, port and firewall correct?)")]
    Timeout,
    #[error("{0}")]
    Failed(String),
}

impl ConnectError {
    /// Whether the same attempt can work later, without the user changing anything.
    pub fn is_temporary(&self) -> bool {
        match self {
            Self::Timeout
            | Self::Failed(_)
            | Self::Rejected(
                RejectReason::ServerFull
                | RejectReason::TooManyFromAddress
                | RejectReason::LockedOut(_),
            ) => true,
            Self::Untrusted { .. } | Self::OtherVersion | Self::Rejected(_) => false,
        }
    }
}

#[derive(Debug)]
pub enum Event {
    Control(ServerMsg),
    Voice(VoicePacket),
    /// Always the last event.
    Disconnected(End),
}

/// Why a connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// By this side.
    Mine,
    /// Kicked or banned: do not connect again without being asked to.
    Removed(String),
    Lost(String),
}

/// Cheap to clone; every method returns at once.
#[derive(Clone)]
pub struct Session {
    conn: Connection,
    control: mpsc::UnboundedSender<ClientMsg>,
    protocol: u8,
}

impl Session {
    pub fn join(&self, channel: ChannelId, password: Option<String>) {
        self.send(ClientMsg::Join { channel, password });
    }

    pub fn send(&self, msg: ClientMsg) {
        // An old server would end the connection over a message it does not know.
        if msg.since() <= self.protocol {
            let _ = self.control.send(msg);
        }
    }

    pub fn set_status(&self, muted: bool, deafened: bool) {
        self.send(ClientMsg::SetStatus { muted, deafened });
    }

    pub fn send_voice(&self, seq: u32, opus: &[u8]) {
        let _ = self
            .conn
            .send_datagram(VoicePacket::encode_upstream(seq, opus).into());
    }

    pub fn ping(&self) -> Duration {
        self.conn.rtt()
    }

    pub fn disconnect(&self) {
        self.conn.close(VarInt::from_u32(0), b"");
    }
}

pub fn with_default_port(address: &str) -> String {
    let a = address.trim();
    let has_port = match a.rfind(']') {
        Some(end) => a[end..].contains(':'),
        None => a.matches(':').count() == 1,
    };
    if has_port {
        a.to_string()
    } else if a.contains(':') && !a.starts_with('[') {
        format!("[{a}]:{DEFAULT_PORT}")
    } else {
        format!("{a}:{DEFAULT_PORT}")
    }
}

pub async fn connect(
    options: &ConnectOptions,
) -> Result<(Session, Room, mpsc::Receiver<Event>), ConnectError> {
    connect_speaking(options, PROTOCOL).await
}

/// Like a client that knows no newer protocol than `newest`, for tests.
pub async fn connect_speaking(
    options: &ConnectOptions,
    newest: u8,
) -> Result<(Session, Room, mpsc::Receiver<Event>), ConnectError> {
    tokio::time::timeout(CONNECT_TIMEOUT, connect_inner(options, newest))
        .await
        .map_err(|_| ConnectError::Timeout)?
}

async fn connect_inner(
    options: &ConnectOptions,
    newest: u8,
) -> Result<(Session, Room, mpsc::Receiver<Event>), ConnectError> {
    let address = match srv_name(&options.address) {
        Some(name) => look_up_srv(&name).await,
        None => None,
    }
    .unwrap_or_else(|| with_default_port(&options.address));
    let addr = resolve(&address).await?;

    let pin = Arc::new(PinVerifier {
        provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        trusted: options.trusted.clone(),
        untrusted: Mutex::new(None),
    });
    let local: SocketAddr = if addr.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let endpoint = Endpoint::client(local).map_err(failed)?;
    let conn = endpoint
        .connect_with(
            client_config(pin.clone(), &options.identity, newest).map_err(failed)?,
            addr,
            "voxden",
        )
        .map_err(failed)?
        .await
        .map_err(|e| match pin.untrusted.lock().unwrap().take() {
            Some(fingerprint) => ConnectError::Untrusted { fingerprint },
            None if matches!(e, quinn::ConnectionError::TimedOut) => ConnectError::Timeout,
            None if is_other_version(&e) => ConnectError::OtherVersion,
            None => failed(e),
        })?;

    let protocol = conn
        .handshake_data()
        .and_then(|d| d.downcast::<HandshakeData>().ok())
        .and_then(|d| protocol_of(&d.protocol?))
        .ok_or(ConnectError::OtherVersion)?;

    let (mut send, mut recv) = conn.open_bi().await.map_err(failed)?;
    let hello = ClientMsg::Hello {
        nick: options.nick.clone(),
        password: options.password.clone(),
    };
    write_msg(&mut send, &hello).await.map_err(failed)?;
    let mut room = Room {
        protocol,
        ..Room::default()
    };
    let answer = read_msg::<_, ServerMsg>(&mut recv, MAX_SERVER_MSG).await;
    match answer.map_err(failed)? {
        ServerMsg::Rejected(reason) => return Err(reason.into()),
        welcome @ ServerMsg::Welcome { .. } => room.apply(welcome),
        _ => {
            return Err(ConnectError::Failed(
                "unexpected answer from the server".into(),
            ))
        }
    }

    let (control, mut outgoing) = mpsc::unbounded_channel();
    let (events, receiver) = mpsc::channel(1024);
    let task_conn = conn.clone();
    tokio::spawn(async move {
        let reader = async {
            while let Ok(msg) = read_msg(&mut recv, MAX_SERVER_MSG).await {
                if events.send(Event::Control(msg)).await.is_err() {
                    break;
                }
            }
        };
        let writer = async {
            while let Some(msg) = outgoing.recv().await {
                if write_msg(&mut send, &msg).await.is_err() {
                    break;
                }
            }
        };
        let voice = async {
            while let Ok(data) = task_conn.read_datagram().await {
                if let Some(packet) = VoicePacket::decode_downstream(&data) {
                    // Drop voice rather than wait when the client falls behind.
                    let _ = events.try_send(Event::Voice(packet));
                }
            }
        };
        tokio::select! {
            _ = reader => {}
            _ = writer => {}
            _ = voice => {}
        }
        // The streams fail just before the connection knows why; wait for the reason.
        let reason = tokio::time::timeout(Duration::from_secs(1), task_conn.closed()).await;
        let end = match reason {
            Ok(quinn::ConnectionError::LocallyClosed) => End::Mine,
            Ok(quinn::ConnectionError::TimedOut) | Err(_) => End::Lost("connection lost".into()),
            Ok(quinn::ConnectionError::ApplicationClosed(c)) if !c.reason.is_empty() => {
                let reason = String::from_utf8_lossy(&c.reason).into_owned();
                if c.error_code == VarInt::from_u32(CLOSE_REMOVED) {
                    End::Removed(reason)
                } else {
                    End::Lost(reason)
                }
            }
            Ok(e) => End::Lost(e.to_string()),
        };
        task_conn.close(VarInt::from_u32(0), b"");
        let _ = events.send(Event::Disconnected(end)).await;
    });
    let session = Session {
        conn,
        control,
        protocol,
    };
    session.send(ClientMsg::About {
        version: env!("CARGO_PKG_VERSION").into(),
        system: match std::env::consts::OS {
            "windows" => "Windows",
            "linux" => "Linux",
            "macos" => "macOS",
            other => other,
        }
        .into(),
    });
    Ok((session, room, receiver))
}

/// How long the client waits for an SRV record before it tries the name itself.
const SRV_TIMEOUT: Duration = Duration::from_secs(3);

/// For a name without a port, the SRV record that can point to the real server, as
/// `_ts3._udp` does for TeamSpeak: `example.org` → `_voxden._udp.example.org`.
fn srv_name(address: &str) -> Option<String> {
    let a = address.trim().trim_end_matches('.');
    let is_name = !a.is_empty()
        && !a.contains(':')
        && !a.contains('[')
        && a.parse::<std::net::IpAddr>().is_err()
        && a.contains('.');
    is_name.then(|| format!("_voxden._udp.{a}."))
}

/// The record to use: the lowest priority, of those the highest weight.
fn best_srv(records: impl IntoIterator<Item = (u16, u16, u16, String)>) -> Option<String> {
    let (_, _, port, target) = records
        .into_iter()
        .filter(|(_, _, port, target)| *port != 0 && !target.is_empty() && target != ".")
        .min_by_key(|(priority, weight, _, _)| (*priority, std::cmp::Reverse(*weight)))?;
    let target = target.trim_end_matches('.');
    Some(if target.contains(':') {
        format!("[{target}]:{port}")
    } else {
        format!("{target}:{port}")
    })
}

/// `None` if there is no record or the lookup fails: then the name itself is tried.
async fn look_up_srv(name: &str) -> Option<String> {
    use hickory_resolver::proto::rr::RData;
    let resolver = hickory_resolver::TokioResolver::builder_tokio()
        .ok()?
        .build()
        .ok()?;
    let lookup = tokio::time::timeout(SRV_TIMEOUT, resolver.srv_lookup(name))
        .await
        .ok()?
        .ok()?;
    best_srv(
        lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::SRV(srv) => Some((srv.priority, srv.weight, srv.port, srv.target.to_utf8())),
                _ => None,
            }),
    )
}

async fn resolve(address: &str) -> Result<SocketAddr, ConnectError> {
    let found: Vec<_> = tokio::net::lookup_host(address)
        .await
        .map_err(|e| ConnectError::Failed(format!("cannot resolve {address}: {e}")))?
        .collect();
    // The server listens on IPv4 by default, so prefer that.
    found
        .iter()
        .find(|a| a.is_ipv4())
        .or(found.first())
        .copied()
        .ok_or_else(|| ConnectError::Failed(format!("{address} has no IP address")))
}

fn failed(e: impl std::fmt::Display) -> ConnectError {
    ConnectError::Failed(e.to_string())
}

/// The protocol version is part of the handshake (ALPN), so it fails with this TLS alert.
fn is_other_version(e: &quinn::ConnectionError) -> bool {
    const NO_APPLICATION_PROTOCOL: u8 = 120;
    let code = match e {
        quinn::ConnectionError::ConnectionClosed(close) => close.error_code,
        quinn::ConnectionError::TransportError(error) => error.code,
        _ => return false,
    };
    code == quinn::TransportErrorCode::crypto(NO_APPLICATION_PROTOCOL)
}

fn client_config(
    pin: Arc<PinVerifier>,
    identity: &ClientIdentity,
    newest: u8,
) -> anyhow::Result<quinn::ClientConfig> {
    let (cert, key) = identity.tls();
    let mut tls = rustls::ClientConfig::builder_with_provider(pin.provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(pin)
        .with_client_auth_cert(cert, key)?;
    tls.alpn_protocols = alpn_up_to(newest);
    let mut transport = quinn::TransportConfig::default();
    transport
        .keep_alive_interval(Some(Duration::from_secs(4)))
        .max_idle_timeout(Some(Duration::from_secs(15).try_into()?))
        .datagram_send_buffer_size(4 * 1024);
    let mut config = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

#[derive(Debug)]
struct PinVerifier {
    provider: Arc<CryptoProvider>,
    trusted: Option<String>,
    untrusted: Mutex<Option<String>>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fingerprint: String = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, end_entity)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if self.trusted.as_ref() == Some(&fingerprint) {
            return Ok(ServerCertVerified::assertion());
        }
        *self.untrusted.lock().unwrap() = Some(fingerprint);
        Err(rustls::Error::General("fingerprint not trusted".into()))
    }

    // These prove that the server really owns the pinned certificate's key.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::{best_srv, srv_name, with_default_port};

    #[test]
    fn srv_only_for_names_without_port() {
        assert_eq!(srv_name("tac.am").as_deref(), Some("_voxden._udp.tac.am."));
        assert_eq!(
            srv_name(" voice.tac.am. ").as_deref(),
            Some("_voxden._udp.voice.tac.am.")
        );
        for no in [
            "tac.am:9990",
            "127.0.0.1",
            "::1",
            "[::1]",
            "[::1]:7",
            "localhost",
            "",
        ] {
            assert_eq!(srv_name(no), None, "{no}");
        }
    }

    #[test]
    fn best_srv_record() {
        let record = |p, w, port, t: &str| (p, w, port, t.to_string());
        let found = best_srv([
            record(10, 50, 9990, "backup.example.org."),
            record(1, 5, 9991, "light.example.org."),
            record(1, 20, 9992, "voice.example.org."),
        ]);
        assert_eq!(found.as_deref(), Some("voice.example.org:9992"));
        // "." means: no such service here.
        assert_eq!(best_srv([record(0, 0, 9990, ".")]), None);
        assert_eq!(best_srv([]), None);
    }

    #[test]
    fn default_port() {
        for (input, want) in [
            ("example.org", "example.org:9990"),
            (" 10.0.0.1:5000 ", "10.0.0.1:5000"),
            ("::1", "[::1]:9990"),
            ("[::1]", "[::1]:9990"),
            ("[::1]:7", "[::1]:7"),
        ] {
            assert_eq!(with_default_port(input), want);
        }
    }
}
