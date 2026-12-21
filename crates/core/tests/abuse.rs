//! What somebody can do to or with a server without logging in.

use std::time::Duration;

use tokio::{net::UdpSocket, time::timeout};
use voxden_core::{
    identity::ClientIdentity,
    net::{connect, ConnectOptions},
};
use voxden_server::{store::Store, ChannelConfig, Config, Identity, Server};

fn start() -> (String, String) {
    let config = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..Config::default()
    };
    let identity = Identity::generate().unwrap();
    let fingerprint = identity.fingerprint();
    let store = Store::in_memory(&ChannelConfig::defaults()).unwrap();
    let server = Server::bind(&config, identity, store).unwrap();
    let address = server.local_addr().unwrap().to_string();
    tokio::spawn(server.run());
    (address, fingerprint)
}

/// The first packets of a real client, caught on their way. Its greeting does not fit into
/// one packet.
async fn first_packets(fingerprint: String) -> Vec<Vec<u8>> {
    let trap = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let options = ConnectOptions {
        address: trap.local_addr().unwrap().to_string(),
        nick: "client".into(),
        password: String::new(),
        trusted: Some(fingerprint),
        identity: ClientIdentity::generate().unwrap(),
    };
    let client = tokio::spawn(async move { connect(&options).await.map(|_| ()) });
    let mut packets = Vec::new();
    let mut buf = vec![0; 65536];
    while let Ok(Ok((len, _))) = timeout(Duration::from_millis(300), trap.recv_from(&mut buf)).await
    {
        packets.push(buf[..len].to_vec());
    }
    client.abort();
    assert!(!packets.is_empty(), "the client sent nothing");
    packets
}

/// A packet with a forged sender makes the server answer that sender, as in the attacks on
/// TeamSpeak 3 servers. The answer must not be larger than the packet, or the server would
/// multiply what an attacker sends to a victim, and it must not start a handshake there.
#[tokio::test]
async fn forged_senders_get_no_more_than_they_sent() {
    let (address, fingerprint) = start();
    let initial = first_packets(fingerprint).await;
    let sent: usize = initial.iter().map(Vec::len).sum();

    // The victim: the server sees the packet as coming from here.
    let victim = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    for packet in &initial {
        victim.send_to(packet, &address).await.unwrap();
    }
    let mut received = 0;
    let mut packets = 0;
    let mut buf = vec![0; 65536];
    while let Ok(Ok((len, _))) = timeout(Duration::from_secs(2), victim.recv_from(&mut buf)).await {
        received += len;
        packets += 1;
        // Long header, type Retry: no handshake, no certificate.
        assert_eq!(buf[0] & 0xf0, 0xf0, "packet {packets} is not a Retry");
    }
    assert!(packets > 0, "the server did not answer at all");
    assert!(
        received <= sent,
        "the server sent {received} bytes in {packets} packets for {sent} bytes"
    );
}
