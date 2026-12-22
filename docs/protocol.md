# How the protocol works

[← Back to the README](../README.md)

- [Connecting](#connecting)
- [Voice](#voice)
- [Control messages](#control-messages)
- [Versions](#versions)
- [Protection against misuse](#protection-against-misuse)

VoxDen uses its own protocol on top of **QUIC** (UDP, port 9990). QUIC brings TLS 1.3, so
everything is always encrypted between a client and the server. The server can read voice and
messages, though, because it has to pass them on. This is not end-to-end encryption. The code is
in `crates/proto` (messages), `crates/core/src/net.rs` (client) and `crates/server` (server).

## Connecting

```mermaid
sequenceDiagram
    participant C as Client
    participant S as Server
    C->>S: QUIC Initial, UDP port 9990
    S-->>C: Retry with a token, one small packet
    C->>S: Initial again, with the token
    Note over C,S: TLS 1.3 handshake
    S-->>C: server certificate
    Note left of C: fingerprint known?<br/>if not, the user is asked
    C->>S: client certificate = the identity
    Note right of S: uid = SHA-256 of the public key
    Note over C,S: ALPN picks the newest protocol<br/>both know (voxden/11 … voxden/2)
    C->>S: Hello: nickname, server password
    alt accepted
        S-->>C: Welcome: your id, channels, groups, users, your rights
    else refused
        S-->>C: Rejected: wrong password, full, banned, too many from your address, locked out
    end
```

1. **Address check.** The first packet of a connection can come with a forged sender. So the
   server answers it only with a small *Retry* packet that holds a token. Only a client that
   really gets packets at its address can send the token back. The server keeps nothing for
   the first packet, so it cannot be used to flood somebody else.
2. **Server identity.** The server has a self-signed certificate. The client remembers its
   fingerprint at the first connection, after the user has checked it, and refuses a server
   whose fingerprint has changed.
3. **Client identity.** The client logs in with a certificate of its own key pair, made on its
   first start. The handshake proves that the client has the private key. The **uid**, the
   SHA-256 hash of the public key, is what groups, rights and bans refer to. There are no
   accounts and no passwords per user.
4. **Login.** On the one control stream the client sends `Hello`. The server checks the
   password, bans and limits, and answers with `Welcome` (everything the client has to show)
   or with `Rejected` and the reason.

## Voice

```mermaid
flowchart LR
    mic["🎙️ Speaker's client<br/>20 ms frames, Opus"]
    srv{"Server<br/>muted? may talk?<br/>which channel?"}
    l1["🎧 Listener 1<br/>jitter buffer, decode,<br/>mix with own volume"]
    l2["🎧 Listener 2"]
    mic -- "seq + Opus" --> srv
    srv -- "sender + seq + Opus" --> l1
    srv -- "sender + seq + Opus" --> l2
```

Voice travels in **QUIC datagrams**, which are encrypted but never sent again when they get
lost: a late voice frame is worth nothing. One frame is 20 ms of mono audio.

| Way | Bytes |
| --- | --- |
| Client → server | `seq` (4, big-endian) · Opus (at most 1000) |
| Server → client | `sender` (4, the user id) · `seq` (4) · Opus |
| Server → client | empty, twice a second |

The empty datagram carries nothing. The client acknowledges it like every QUIC packet, and
that keeps the server's measurement of the ping current: without it, a user who only talks
never had to answer the server, and *Connection details* kept showing the ping from the start.
Every client ignores it, as a voice packet has at least 8 bytes.

The server never decodes the audio. It only puts the sender's id in front, so nobody can speak
as somebody else, and it sends the packet to the right people. In the echo channel your own
voice comes back to you. The client keeps a small jitter buffer for every speaker, finds lost
packets from the gaps in `seq`, and mixes everybody with the volume you set for them.

## Control messages

Everything else (channels, moving, chat, poke, rights, pictures) goes over **one reliable,
ordered stream** per connection. Each message is a 4-byte big-endian length followed by the
message encoded with [postcard](https://docs.rs/postcard):

| Direction | Type | Examples |
| --- | --- | --- |
| Client → server | `ClientMsg` | `Hello`, `Join` (a channel), `Say`, `Poke`, `SetMember`, `UseKey` |
| Server → client | `ServerMsg` | `Welcome`, `UserJoined`, `UserMoved`, `Said`, `Rights`, `Members` |

The server checks the rights for **every** message that changes something. What the client
shows or hides is only for comfort. The client sends a keep-alive every 4 s. A connection that
is quiet for 15 s is gone.

## Versions

Both sides offer their protocols in the TLS handshake (ALPN, `voxden/11` down to `voxden/2`), and
the newest one both know is used. A message that a released protocol already has never
changes, and `crates/proto/tests/old_protocols.rs` checks that. New messages are added at the
end and raise the number. The server sends nothing to an older client that it would not
understand, and it tells a reason in words that client knows. That is why server and clients can
be updated one after the other.

## Protection against misuse

| Against | How |
| --- | --- |
| Using the server to flood others (reflection) | QUIC Retry: unchecked addresses get one packet smaller than theirs |
| Blocking logins with many half-open connections | at most 4 per address and 64 in all that have not logged in yet, 5 s to log in |
| Guessing the server password | 1 s wait after a wrong one; after 10 wrong ones in 10 minutes the address waits 10 minutes |
| One person taking all places | at most `max_users_per_address` (8) users at a time from one address; IPv6 counts by /64 network |
| Floods after the login | limits for control messages (10/s), voice (75/s), chat, pokes and pictures; size limits on every message |
| Speaking as somebody else | the server sets the sender of every voice packet |
| Using the HTTP API | off by default, only on this computer unless changed; tokens of 256 random bits, stored as a hash, with the rights of a group and an end if wanted; 20 requests/s per token, wrong tokens 10 and then one in 6 s per address; `api_allow` names the only addresses that may use it |
| A false server | the client checks the fingerprint, and the identity never leaves the PC |

Members (everybody with a group or rights of their own) are known by their key, which nobody else
at the same address can use, so the limits per address do not hold them. Attacks that only send a lot of data to the host cannot be stopped by a program. That is
a job for the hoster's protection.
