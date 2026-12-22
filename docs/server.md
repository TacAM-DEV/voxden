# Run a server

[← Back to the README](../README.md)

- [Download or Docker](#download-or-docker)
- [The first admin](#the-first-admin)
- [Configuration](#configuration)
- [A name for your server](#a-name-for-your-server)
- [Before you open the port](#before-you-open-the-port)
- [Programs and bots (API)](#programs-and-bots-api)
- [Updates](#updates)

## Download or Docker

**Download:** `VoxDen-server-…-windows.zip` or `VoxDen-server-…-linux.tar.gz` from the
[releases](https://github.com/TacAM-DEV/voxden/releases/latest). Start `voxden-server` in a folder
of its own, or give it one: `voxden-server [DATA_DIR]`. It prints its address and fingerprint.

**Linux, in a container** (only Docker is needed):

```
./start-server.sh          # builds, starts, prints address and fingerprint
docker compose logs -f     # who joins and leaves
docker compose down        # stops; configuration and identity are kept
```

The container starts again after a crash or a reboot. If the server runs in WSL, connect
to the printed address, not to `127.0.0.1`: Windows does not forward UDP from there to
WSL. The address can change when WSL restarts, and other PCs cannot reach it.

Clients need **UDP port 9990**: open it in the firewall and forward it in the router.

## The first admin

On its first start the server prints a **one-time key for the first admin**: connect, then
enter it under *Connection > Use a key*.

<img src="images/usekey.png" alt="The window to enter a one-time key" width="600">

Lost it? `voxden-server [DATA_DIR] admin-key` prints a new one, in Docker
`docker compose exec voxden voxden-server /data admin-key`.

Coming from TeamSpeak 3? The import makes keys for everybody who had a group there:
[Move from TeamSpeak 3](teamspeak-import.md).

## Configuration

The server keeps everything in its data folder:

| File | Holds |
| --- | --- |
| `voxden-server.toml` | name, address, password, user limits and the API; restart the server after a change, except for the lines of the API |
| `voxden.db` | channels, groups, rights, bans, mutes, locks, API tokens (hashes) and profile pictures; changed in the client |
| `cert.der`, `key.der` | the server's identity; `key.der` is secret |

Keep `cert.der` and `key.der`: with new ones every client warns that the server has changed.

In Docker the files are in the volume `data`:

```
docker compose cp voxden:/data/voxden-server.toml .
# edit it, then
docker compose cp voxden-server.toml voxden:/data/ && docker compose restart
```

## A name for your server

Users can connect with a name instead of the IP address. If the name of your website is taken
by another server, an SRV record lets users type it anyway, as `_ts3._udp` does for TeamSpeak:

| Type | Name | Value |
| --- | --- | --- |
| A | `voice.example.org` | the IPv4 address of the VoxDen server |
| AAAA | `voice.example.org` | its IPv6 address, if it has one |
| SRV | `_voxden._udp.example.org` | priority `0`, weight `5`, port `9990`, target `voice.example.org` |

Then `example.org` connects to `voice.example.org:9990`, and `voice.example.org` works as well.
The client only looks for the SRV record when the address has no port. In Cloudflare, set the
A and AAAA records to *DNS only*: its proxy does not forward UDP.

## Before you open the port

- **Set a password** in `voxden-server.toml` before the server can be reached from the internet.
  A ban holds an identity and, if wanted, an IP address, but anybody can make a new identity.
- The server answers a connection attempt with a forged sender with one small packet only, so it
  cannot be used to flood others (a problem TeamSpeak 3 servers have). One address can have 4
  connections at a time that have not logged in yet, all together 64.
- After **10 wrong passwords in 10 minutes** an address has to wait 10 minutes, even with the
  right password. At most **8 users** from one address can be connected at a time
  (`max_users_per_address`, 0 = no limit), for example several people behind one router. With
  IPv6 a whole /64 network counts as one address. Members, whom the server knows by their key,
  are not held by either: nobody else at their address can use the key.
- More on this: [Protection against misuse](protocol.md#protection-against-misuse).
- Give your users the address, the password and the fingerprint the server prints at the start.
  The client shows the fingerprint on the first connection, so they can check it.

<img src="images/trust.png" alt="The first connection to a server: the client shows the server's fingerprint and asks whether to trust it" width="820">

## Programs and bots (API)

Tournament tools, bots and websites can create channels, move and mute users and follow what
happens on the server over HTTP. It is off unless you want it: the server asks on its first
start, and you can change it at any time in `voxden-server.toml`, also who may use it:
[Control the server from outside](api.md).

## Updates

The server does not update itself: `git pull && ./start-server.sh`, or replace the program.
Server and clients do not have to be updated together: each version also speaks the protocol
of the version before. What only one side knows is not available until both do.
