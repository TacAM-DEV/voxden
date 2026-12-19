First test version of VoxDen, a self-hosted voice chat for small groups. It is meant for
trying it out together: expect bugs, and update server and clients at the same time.

## Downloads

| File | For |
| --- | --- |
| `VoxDen-0.1.0-windows.zip` | Client for Windows 10 and 11 |
| `VoxDen-0.1.0-linux.tar.gz` | Client for Linux (x86-64, X11) |
| `VoxDen-0.1.0.streamDeckPlugin` | Stream Deck plugin, Stream Deck 6.4 or newer |
| `VoxDen-server-0.1.0-windows.zip` | Server for Windows |
| `VoxDen-server-0.1.0-linux.tar.gz` | Server for Linux (x86-64) |

If you only want to join a server, you need the client and nothing else. `SHA256SUMS`
holds the checksums. A `README.txt` in each archive explains the first start.

## What it can do

- Channels, push to talk or voice activation, noise suppression
- Hotkeys that work while a game has the focus, and a Stream Deck plugin whose keys show
  the state
- A volume for each user, mute for microphone and speakers
- Reconnects by itself and returns to the same channel
- Sounds for connecting, channel changes and muting
- Light or dark like the system
- Encrypted connection to the server, optional server password

## Good to know

- The programs are not signed. Windows warns at the first start: *More info*, then *Run
  anyway*.
- Use a headset, there is no echo cancellation.
- On Windows, hotkeys do not work while a program running as administrator has the focus.
  Under Wayland they only work while an X11 program has it.
- The server can read the voice data, so this is not end-to-end encryption.
- There is no text chat yet, and there are no permissions or channel passwords: whoever
  can join the server can enter every channel.
