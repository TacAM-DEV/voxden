# Using the client

[← Back to the README](../README.md)

- [Install](#install)
- [Messages, pokes and away](#messages-pokes-and-away)
- [Profile pictures and connection details](#profile-pictures-and-connection-details)
- [Hotkeys](#hotkeys)
- [Stream Deck](#stream-deck)
- [Your identity](#your-identity)
- [Updates](#updates)
- [Files and settings](#files-and-settings)

Server tree, details, events and messages are in one window, light or dark like the system
(*View* or *Settings > General* to choose). Select a user or right-click them to change their
volume. Mute, deafen, noise suppression and the choice of microphone and speakers are in the
tool bar and in *Settings*. Sounds tell you about connecting, disconnecting, channel changes,
messages and muting, and warn you when you talk while muted.

<img src="images/client.png" alt="The VoxDen client on a server taken over from TeamSpeak 3: channels and users on the left, a user with a profile picture on the right, the messages in the channel below" width="820">

## Install

**Windows:** `VoxDen-…-setup.exe` from the [releases](https://github.com/zGLados/voxden/releases/latest).
It installs VoxDen for you only, so it needs no administrator rights, and adds a shortcut in the
start menu and, if you like, on the desktop. Remove it under *Settings > Apps*; your settings and
identity stay in `%APPDATA%\VoxDen`. Windows warns because the installer is not signed: *More
info*, then *Run anyway*. Without installer: `voxden.exe` from the `.zip` runs from any folder.

**Take over TeamSpeak 3 settings** is on in the installer when TeamSpeak 3 is installed: your
nickname, microphone, speakers, push to talk or voice activation, noise suppression and volumes.
It only fills a VoxDen that has no settings yet and never changes TeamSpeak. Hotkeys, bookmarks,
identities and the level of the voice activation are not taken over. What it took is in
`%APPDATA%\VoxDen\ts3-settings.txt`; `voxden --take-over-ts3` does the same by hand.

**Linux:** unpack `VoxDen-…-linux.tar.gz` and start `./voxden`.

## Messages, pokes and away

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

<img src="images/messages.png" alt="A poke from Alice in a small window, her away reason next to her name, and the tab with her messages; the channel tab is orange as it has something new" width="820">

## Profile pictures and connection details

*Self > Profile picture…* or a picture file dropped onto the window. The client cuts out the
middle, makes it small (256 x 256) and sends only that, without what a photo tells about the
place and the camera. Like in TeamSpeak 3 the picture belongs to one server, which keeps it,
also while you are away. Everybody on the server can see it; select a user to do so.

Select a user to see the version of their client and how long they have been connected.
Right-click and *Connection details…* shows more:

<img src="images/details.png" alt="The details of a connection: version, time, ping, IP address, packet loss and traffic" width="820">

The IP address is only shown to those who have the right to see it, and your own to you. The
version is what the other client says about itself.

## Hotkeys

*Settings > Hotkeys*: push to talk, mute microphone, mute speakers, switch between push
to talk and voice activation, next and previous channel, and switching to a certain
channel. A hotkey is one key, a mouse button or a combination such as Ctrl + M.

<img src="images/hotkeys.png" alt="The hotkey settings with a key or combination for each action" width="820">

VoxDen only looks at the keys, so the game gets them as well.

- Windows: hotkeys do not work while a program running **as administrator** has the focus,
  unless VoxDen runs as administrator too.
- Linux: hotkeys need X11. Under Wayland they only work while an X11 program (many games are)
  has the focus; otherwise use the button or voice activation.

## Stream Deck

Install `VoxDen-….streamDeckPlugin` from the
[releases](https://github.com/zGLados/voxden/releases/latest) with a double-click (Stream Deck
program for Windows, 6.4 or newer). The same file is meant for
[OpenDeck](https://github.com/nekename/OpenDeck) on Linux.

<img src="images/streamdeck.png" alt="Keys: talking, microphone on, microphone muted, speakers, current channel, next channel" width="432">

The keys do the same as the hotkeys and show whether you are talking or muted and which
channel you are in. A key is dim while it cannot work, for example when VoxDen is not
running or not connected.

The plugin finds the running client by itself. The client only accepts connections from
the same PC, and only with a token that changes on every start and that it keeps in its
configuration folder (`remote.json`).

## Your identity

On the first start the client makes a key pair, `identity.key` in its folder (see below).
There is no account: servers know you by this key, whatever your nickname is. Keep a copy
in a safe place, as nobody can restore it, and give it to nobody. To use it on another PC,
drop the file onto the VoxDen window there. *Settings > Identity* shows the public part.

## Updates

At the start the client looks for a new version in the releases on GitHub and offers it.
*Update and restart* loads it, replaces the program and starts it; that is only possible
while you are not connected. Updates are signed, and the client only accepts those signed
with the project's key. If the new version does not start, the old one comes back.

<img src="images/update.png" alt="A client of version 0.3.0 offers VoxDen 0.4.0 with Update and restart or Later" width="820">

*Settings > General* turns the question at the start off, *Help > Look for a new version*
asks by hand. The folder of the program has to be writable for you.

## Files and settings

`%APPDATA%\VoxDen\settings.json` (Linux: `~/.config/VoxDen/settings.json`) holds the settings
and the trusted fingerprints. The password is not stored. If the client crashes, the reason is
in `crash.log` next to it.

Linux: the theme follows the desktop if it has a settings portal and `dbus-send` is installed,
otherwise it is dark.
