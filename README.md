<p align="center"><img src="assets/logo.svg" alt="VoxDen logo: a speech bubble as the lit entrance of a den" width="128"></p>

<h1 align="center">VoxDen</h1>

<p align="center">
  <b>Self-hosted voice chat for small groups.</b><br>
  One server, one small desktop client, written in Rust. Takes over your TeamSpeak 3 server.
</p>

<p align="center">
  <a href="https://github.com/TacAM-DEV/voxden/releases/latest"><img src="https://img.shields.io/github/v/release/TacAM-DEV/voxden?label=download" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/TacAM-DEV/voxden" alt="License: GPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux-informational" alt="Windows and Linux">
</p>

<p align="center"><img src="docs/images/client.png" alt="The VoxDen client: channels and users on the left; on the right a user, her profile picture large below the lines about her; the messages in the channel below" width="820"></p>

> **Early version (0.13.2):** expect changes. VoxDen uses its own protocol, so TeamSpeak or
> Mumble clients cannot connect.

## Features

**Talk**
- Channels, push to talk or voice activation, an echo channel to hear yourself
- Opus voice, always encrypted on the way (QUIC, TLS 1.3); not end to end
- Mute, deafen, noise suppression, volume for each user
- Block a user just for yourself: no voice, messages or pokes from them
- Reconnects by itself and returns to the same channel
- [Sound packs](docs/client.md#sounds), also those made for TeamSpeak 3
- Bookmarks to connect with one click, [links](docs/client.md#links-to-a-server-or-channel) for
  websites and messages that open a channel

**Play**
- Hotkeys that work while a game has the focus
- Stream Deck plugin whose keys show the state
- Pokes never get in front of a game

**Run your server**
- Takes over a TeamSpeak 3 server, with SQLite or MariaDB: channels, groups, members, rights and bans
- Groups and rights like in TeamSpeak 3; kick, ban and move users, manage channels
- [HTTP API](docs/api.md) for tournament tools, bots and websites
- Optional server password; Windows, Linux or Docker

**Chat**
- Text messages to the channel, to single users or to the whole server; nothing is stored
- Profile pictures, a [picture for the server](docs/client.md#the-picture-of-the-server), away with a reason, connection details such as ping and packet loss
- In English and German
- Installer for Windows that takes over your settings, hotkeys and sounds from TeamSpeak
- The client updates itself, after asking, with signed updates

## Quick start

1. **Download** from the [latest release](https://github.com/TacAM-DEV/voxden/releases/latest):
   on Windows `VoxDen-…-setup.exe`, which can also take over your TeamSpeak 3 settings, and the
   server; on Linux `VoxDen-…-x86_64.AppImage` for the client and the server's `.tar.gz`.
2. **Start `voxden-server`.** It creates its configuration in the folder it is started from
   and prints its fingerprint and a one-time key for the first admin.
3. **Start `voxden`**, connect to `127.0.0.1`, compare the fingerprint and trust it.
4. **Double-click *Echo test***, hold the talk key (mouse button 4, see *Settings*) and speak:
   you hear yourself.

For friends to join, open UDP port 9990 and set a password first:
[Run a server](docs/server.md).

## Move from TeamSpeak 3

Copy `ts3server.sqlitedb` from your TeamSpeak 3 server and see what VoxDen can take over.
This only prints a report:

```
voxden-server import-ts3 ts3server.sqlitedb
```

If it uses MariaDB, a [dump](docs/teamspeak-import.md#servers-with-mariadb) works just as well.

With `--apply` it takes over the channel tree, all groups with their members, all rights and
bans by IP address. Everybody with a group gets a one-time key that gives them their old rights
back. **[The whole move, step by step](docs/teamspeak-import.md)**

## A closer look

<table>
  <tr>
    <td width="33%"><a href="docs/client.md#messages-pokes-and-away"><img src="docs/images/messages.png" alt="Messages in tabs and a poke"></a><br><b>Messages and pokes</b></td>
    <td width="33%"><a href="docs/client.md#hotkeys"><img src="docs/images/hotkeys.png" alt="The hotkey settings"></a><br><b>Hotkeys</b></td>
    <td width="33%"><a href="docs/client.md#stream-deck"><img src="docs/images/streamdeck.png" alt="Stream Deck keys showing the state"></a><br><b>Stream Deck</b></td>
  </tr>
  <tr>
    <td><a href="docs/rights.md"><img src="docs/images/rights.png" alt="The window Permissions with the server groups and what Admin may do"></a><br><b>Groups and rights</b></td>
    <td><a href="docs/client.md#profile-pictures-and-connection-details"><img src="docs/images/details.png" alt="Connection details of a user"></a><br><b>Connection details</b></td>
    <td><a href="docs/client.md#updates"><img src="docs/images/update.png" alt="The client offers a new version"></a><br><b>Signed updates</b></td>
  </tr>
</table>

## Documentation

| Page | What is in it |
| --- | --- |
| [Using the client](docs/client.md) | links, messages, profile pictures, sounds, hotkeys, Stream Deck, tray icon, identity, updates, files |
| [Run a server](docs/server.md) | download or Docker, the first admin, configuration, before you open the port |
| [Control the server from outside (API)](docs/api.md) | tokens, tournaments, requests, events |
| [Groups and rights](docs/rights.md) | server and channel groups, how a right is worked out |
| [Move from TeamSpeak 3](docs/teamspeak-import.md) | the import step by step, what is taken over |
| [How the protocol works](docs/protocol.md) | connecting, voice, messages, versions, protection against misuse, with diagrams |
| [Development](docs/development.md) | build and test with Docker, crates, protocol, releases |
| [Contributing](CONTRIBUTING.md) | how to work on an issue: claim, branch, test, comment – for people and LLM agents |
| [Changelog](CHANGELOG.md) | what changed in each version |

## Known limits

- No echo cancellation: use a headset.
- Messages are only text, and nothing keeps them.
- Hotkeys: not while a program running as administrator has the focus (Windows); X11 only (Linux).
- The programs are not signed, so Windows SmartScreen warns on the first start.

## License

VoxDen is free software under the [GNU General Public License, version 3](LICENSE): you may
use, change and share it, and whoever passes on a changed version has to publish its source
code as well. The libraries in it have their own licenses, listed in `THIRD-PARTY.txt` in the
downloads of client and server.
