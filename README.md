<p align="center"><img src="assets/logo.svg" alt="VoxDen logo: a speech bubble as the lit entrance of a den" width="128"></p>

<h1 align="center">VoxDen</h1>

Self-hosted voice chat for small groups, written in Rust: one server, one small
desktop client. **Status: early version (0.4.0).**

- **[Takes over your TeamSpeak 3 server](#move-from-teamspeak-3)**: channels, groups,
  members, rights and bans
- Groups and rights like in TeamSpeak 3; kick, ban and move users, manage channels
- Channels, push to talk or voice activation
- Hotkeys that work while a game has the focus
- Stream Deck plugin whose keys show the state
- Client and server for Windows and Linux
- Volume for each user: select the user or right-click
- Text messages to the channel, to single users or to the whole server; poke users, and be
  away with a reason
- Profile pictures, and details about the connection of each user: version, ping, packet loss
- Mute, deafen, noise suppression, choice of microphone and speakers
- Opus voice over QUIC. The connection to the server is always encrypted (TLS 1.3);
  the server itself can read the voice data, so this is not end-to-end encryption
- Optional server password
- Sounds for connecting, disconnecting, channel changes, messages and muting, and a warning when you
  talk while muted
- Reconnects by itself and returns to the same channel
- The client updates itself, after asking
- Server tree, details, events and messages in one window, light or dark like the system
  (*View* or *Settings > General* to choose)

<p align="center"><img src="docs/images/client.png" alt="The VoxDen client on a server taken over from TeamSpeak 3: channels and users on the left, a user with a profile picture on the right, the messages in the channel below" width="820"></p>

VoxDen uses its own protocol. TeamSpeak or Mumble clients cannot connect.

## Move from TeamSpeak 3

Copy `ts3server.sqlitedb` from your TeamSpeak 3 server and look at what VoxDen can take
over. This only prints a report:

```
voxden-server import-ts3 ts3server.sqlitedb
```

With `--apply` it takes over the channel tree, all groups with their members, all rights
and bans by IP address. Everybody with a group gets a one-time key that gives them their
old rights back.

<p align="center"><img src="docs/images/rights.png" alt="The groups of an imported server and what they may do" width="820"></p>

**[The whole move, step by step](docs/teamspeak-import.md)**

## Try it on one PC

1. Start `voxden-server.exe`. It creates its configuration in the folder it is started from
   and prints its fingerprint.
2. Start `voxden.exe`, connect to `127.0.0.1`, compare the fingerprint, trust it.
3. Double-click **Echo test**, hold the talk key (mouse button 4, see *Settings*) and speak:
   you hear yourself.

<p align="center"><img src="docs/images/trust.png" alt="The first connection to a server: the client shows the server's fingerprint and asks whether to trust it" width="820"></p>

## Messages

The lower part of the window has tabs: *Server* with what happens there, the channel you are
in, and one for each person you write with. Double-click a user to write to them. An orange
tab has something new.

- Nobody stores messages, neither the server nor the client. Who comes later does not see
  what was written before, and the tabs are empty after a restart.
- They are encrypted on their way, also those to a single user, but like voice they pass
  through the server in readable form.
- Addresses with `http://` or `https://` can be clicked. VoxDen never loads anything from them
  by itself.

Right-click a user to **poke** them: they hear a sound, see your text in a small window inside
VoxDen, and the task bar blinks. It never gets in front of a game. **Away** is the clock in the
tool bar, or with a reason *Self > Away*. It does not mute you.

<p align="center"><img src="docs/images/messages.png" alt="A poke from Alice in a small window, her away reason next to her name, and the tab with her messages; the channel tab is orange as it has something new" width="820"></p>

## Profile pictures and connection details

*Self > Profile picture…* or a picture file dropped onto the window. The client cuts out the
middle, makes it small (256 x 256) and sends only that, without what a photo tells about the
place and the camera. Like in TeamSpeak 3 the picture belongs to one server, which keeps it,
also while you are away. Everybody on the server can see it; select a user to do so.

Select a user to see the version of their client and how long they have been connected.
Right-click and *Connection details…* shows more:

<p align="center"><img src="docs/images/details.png" alt="The details of a connection: version, time, ping, IP address, packet loss and traffic" width="820"></p>

The IP address is only shown to those who have the right to see it, and your own to you. The
version is what the other client says about itself.

## Hotkeys

*Settings > Hotkeys*: push to talk, mute microphone, mute speakers, switch between push
to talk and voice activation, next and previous channel, and switching to a certain
channel. A hotkey is one key, a mouse button or a combination such as Ctrl + M.

<p align="center"><img src="docs/images/hotkeys.png" alt="The hotkey settings with a key or combination for each action" width="820"></p>

VoxDen only looks at the keys, so the game gets them as well.

## Stream Deck

`./build-streamdeck.sh` builds `dist/streamdeck/VoxDen.streamDeckPlugin`. Double-click it
to install the plugin in the Stream Deck program (Windows, 6.4 or newer). The same file
is meant for [OpenDeck](https://github.com/nekename/OpenDeck) on Linux.

<p align="center"><img src="docs/images/streamdeck.png" alt="Keys: talking, microphone on, microphone muted, speakers, current channel, next channel" width="432"></p>

The keys do the same as the hotkeys and show whether you are talking or muted and which
channel you are in. A key is dim while it cannot work, for example when VoxDen is not
running or not connected.

The plugin finds the running client by itself. The client only accepts connections from
the same PC, and only with a token that changes on every start and that it keeps in its
configuration folder (`remote.json`).

## Run a server

Linux, in a container (only Docker is needed):

```
./start-server.sh          # builds, starts, prints address and fingerprint
docker compose logs -f     # who joins and leaves
docker compose down        # stops; configuration and identity are kept
```

The container starts again after a crash or a reboot. If the server runs in WSL, connect
to the printed address, not to `127.0.0.1`: Windows does not forward UDP from there to
WSL. The address can change when WSL restarts, and other PCs cannot reach it.

Without Docker: `voxden-server [DATA_DIR]`.

Clients need **UDP port 9990**: open it in the firewall and forward it in the router.

On its first start the server prints a **one-time key for the first admin**: connect, then
enter it under *Connection > Use a key*. Lost it? `voxden-server [DATA_DIR] admin-key`
prints a new one, in Docker `docker compose exec voxden voxden-server /data admin-key`.

`voxden-server.toml` in the data folder holds name, address, password and user limit;
restart the server after a change. Channels, groups, rights, bans and profile pictures are in `voxden.db`
and changed in the client. **Set a password before you open the port
to the internet.** Keep `cert.der` and `key.der` (the server's identity, `key.der` is
secret): with new ones every client warns that the server has changed.

In Docker the files are in the volume `data`:

```
docker compose cp voxden:/data/voxden-server.toml .
# edit it, then
docker compose cp voxden-server.toml voxden:/data/ && docker compose restart
```

## Your identity

On the first start the client makes a key pair, `identity.key` in its folder (see below).
There is no account: servers know you by this key, whatever your nickname is. Keep a copy
in a safe place, as nobody can restore it, and give it to nobody. To use it on another PC,
drop the file onto the VoxDen window there. *Settings > Identity* shows the public part.

## Groups and rights

The rights work like those of TeamSpeak 3 and have the same names:

- **Server groups** count on the whole server, and a user can be in several. New servers
  have *Guest* (everybody without another group), *Member* and *Admin*.
- **Channel groups** count in one channel and the channels inside of it. Who creates a
  channel is *Channel Admin* there.
- Single users and channels can have rights of their own.
- A right is a switch (`b_...`) or a number (`i_...`). To kick somebody, for example, your
  kick power has to be at least as high as the power that user's groups ask for.
- Later layers override earlier ones: server groups, user, channel, channel group, user in
  this channel. *Skip* protects a value from the channel and its groups; *negate* makes the
  lowest value of several server groups count instead of the highest.

Everything is done in the client: right-click a channel or a user, or open *Server > Groups
and rights*. That window shows switches such as *Kick from the server*; *Advanced* shows every
right with its number, skip, negate and grant. You only see what you may do.

Profile pictures and connection details have the rights of TeamSpeak 3 as well: everybody may
have a picture and see the details, admins also remove pictures of others and see IP
addresses.

Messages and pokes have the rights of TeamSpeak 3 too: switches for writing to the channel
(everybody) and to the whole server (*Admin*), and a power for writing to single users and
for poking them. Equal power is enough there, so without any numbers everybody reaches
everybody; -1 takes it away.

A ban is for the identity and, if wanted, the IP address. Anybody can make a new identity,
so against strangers set a server password as well.

## Updates

At the start the client looks for a new version in the releases on GitHub and offers it.
*Update and restart* loads it, replaces the program and starts it; that is only possible
while you are not connected. Updates are signed, and the client only accepts those signed
with the project's key. If the new version does not start, the old one comes back.

<p align="center"><img src="docs/images/update.png" alt="A client of version 0.3.0 offers VoxDen 0.4.0 with Update and restart or Later" width="820"></p>

*Settings > General* turns the question at the start off, *Help > Look for a new version*
asks by hand. The folder of the program has to be writable for you. The server does not
update itself: `git pull && ./start-server.sh`, or replace the program.

Server and clients do not have to be updated together: each version also speaks the protocol
of the version before. What only one side knows is not available until both do.

## Client files

`%APPDATA%\VoxDen\settings.json` (Linux: `~/.config/VoxDen/settings.json`) holds the settings and the trusted fingerprints. The
password is not stored. If the client crashes, the reason is in `crash.log` next to it.

## Known limits

- No echo cancellation: use a headset.
- Windows: hotkeys do not work while a program running **as administrator** has the
  focus, unless VoxDen runs as administrator too.
- Linux: the theme follows the desktop if it has a settings portal and `dbus-send` is
  installed, otherwise it is dark.
- Linux: hotkeys need X11. Under Wayland they only work while an X11 program (many games
  are) has the focus; otherwise use the button or voice activation.
- Messages are only text, and nothing keeps them (see [Messages](#messages)).
- The programs are not signed, so Windows SmartScreen warns on the first start.

## Development

Only Docker is needed; `dev.sh` runs a command in the toolchain container.

```
./dev.sh cargo test --workspace
./dev.sh cargo clippy --workspace --all-targets -- -D warnings
./build-windows.sh         # dist/windows/voxden.exe and voxden-server.exe
./build-linux.sh           # dist/linux/voxden and voxden-server
./build-streamdeck.sh      # dist/streamdeck/VoxDen.streamDeckPlugin
./build-release.sh         # tests, then packs all downloads into dist/release
```

`build-release.sh` signs the update with a key that is not in the repository
(`~/.config/voxden-release/update-key.pem`); `release/update-key.pub` is its public part. A
fork needs its own: delete the public part, run `release/new-update-key.sh` and change the
address in `crates/client/src/update.rs`. Running clients only see a release that is public,
not marked as a pre-release and has `update.txt` and both `voxden-*` programs.

`assets/render.sh` renders the PNG, the Windows icon and the plugin's icon after a change of `assets/logo.svg`.

| Crate | Content |
| --- | --- |
| `crates/proto` | Wire protocol: control messages and voice packets |
| `crates/server` | Server: users, channels, relaying voice (never decodes it) |
| `crates/core` | Client without window and sound card: connection, Opus, jitter buffer, mixing |
| `crates/client` | Desktop client: window (egui), sound cards (cpal), hotkeys |
| `crates/remote` | How other programs on the same PC control the client |
| `crates/streamdeck` | Stream Deck plugin; its manifest and images are in `streamdeck` |

A new message goes to the end of its enum in `crates/proto` and raises `PROTOCOL`; released
messages never change, or older versions could not connect any more.

`crates/core/tests/end_to_end.rs` runs real clients against a real server over localhost.
`cargo run -p voxden-core --example tone -- ADDRESS FINGERPRINT [PASSWORD] [NICK]` joins a
server and plays a tone, to test alone what others would hear.

## License

VoxDen is free software under the [GNU General Public License, version 3](LICENSE): you may
use, change and share it, and whoever passes on a changed version has to publish its source
code as well. The libraries in it have their own licenses, listed in `THIRD-PARTY.txt` in the
downloads of client and server.
