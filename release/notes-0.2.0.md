**VoxDen can now take over your TeamSpeak 3 server**: channels, groups, members, rights and
bans, from a copy of its database file. The
[step-by-step guide](https://github.com/TacAM-DEV/voxden/blob/main/docs/teamspeak-import.md)
shows how.

**Update server and clients together:** 0.1.0 and 0.2.0 cannot connect to each other. This
one time the client has to be replaced by hand, from now on it updates itself.

## New

- Import from TeamSpeak 3, with a report before anything changes
- Groups and rights with the structure of TeamSpeak 3; the first start of the server prints
  a one-time key for the first admin
- Kick, ban and move users, choose their groups
- Create, edit and delete channels in the client: channels inside of others, topic,
  description, password, user limit, temporary channels
- An identity instead of only a nickname, without an account
- The client updates itself, after asking; updates are signed

## Downloads

| File | For |
| --- | --- |
| `VoxDen-0.2.0-windows.zip` | Client for Windows 10 and 11 |
| `VoxDen-0.2.0-linux.tar.gz` | Client for Linux (x86-64, X11) |
| `VoxDen-0.2.0.streamDeckPlugin` | Stream Deck plugin, Stream Deck 6.4 or newer |
| `VoxDen-server-0.2.0-windows.zip` | Server for Windows |
| `VoxDen-server-0.2.0-linux.tar.gz` | Server for Linux (x86-64) |

If you only want to join a server, you need the client and nothing else. `update.txt` and
the two `voxden-0.2.0-*` files are for clients that update themselves. `SHA256SUMS` holds
the checksums.

## Good to know

- Channel passwords are not in the TeamSpeak database: set them again after the import.
- The programs are not signed for Windows. It warns at the first start: *More info*, then
  *Run anyway*.
- Use a headset, there is no echo cancellation. There is no text chat yet.
- The server can read the voice data, so this is not end-to-end encryption.

VoxDen is not affiliated with TeamSpeak Systems GmbH.
