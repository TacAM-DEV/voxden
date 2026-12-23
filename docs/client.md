# Using the client

[← Back to the README](../README.md)

- [Install](#install)
- [Bookmarks](#bookmarks)
- [Links to a server or channel](#links-to-a-server-or-channel)
- [Messages, pokes and away](#messages-pokes-and-away)
- [Icons of groups](#icons-of-groups)
- [Descriptions of channels](#descriptions-of-channels)
- [The picture of the server](#the-picture-of-the-server)
- [Profile pictures and connection details](#profile-pictures-and-connection-details)
- [Sounds](#sounds)
- [Hotkeys](#hotkeys)
- [Stream Deck](#stream-deck)
- [Your identity](#your-identity)
- [Updates](#updates)
- [Files and settings](#files-and-settings)

Server tree, details, events and messages are in one window, light or dark like the system
(*View* or *Settings > General* to choose). Select a user or right-click them to change their
volume. Mute, deafen, noise suppression and the choice of microphone and speakers are in the
tool bar and in *Settings*. [Sounds](#sounds) tell you about connecting, disconnecting, channel
changes, messages and muting, and warn you when you talk while muted.

Drag users onto a channel to move them, yourself included: Ctrl-click picks several, Shift-click
all from the one clicked before. Drag a channel onto another one to put it inside, or onto the
upper or lower edge of a row to put it above or below. A green frame or line shows where it
lands, a red one that the server would refuse; Escape cancels. A password and a full channel
count as with a double-click, and moving others or channels needs the rights for it.

<img src="images/drag.png" alt="Alice and Bob dragged together onto the channel Squad 1, which has a green frame" width="400">

*Settings*, *Connection details* and, for admins, *Permissions*, *Members* and *Bans* open
as windows of their own: move them next to the main window or onto another screen, and they stay
open while you use it. Short questions, like a password or "Really delete?", stay inside the main
window.

<img src="images/client.png" alt="The VoxDen client: channels and users on the left; on the right a user, her profile picture large below the lines about her; the messages in the channel below" width="820">

## Install

**Windows:** `VoxDen-…-setup.exe` from the [releases](https://github.com/TacAM-DEV/voxden/releases/latest).
It asks who uses VoxDen:

- **Only for me** (recommended): in `%LOCALAPPDATA%\Programs\VoxDen`, without administrator
  rights. VoxDen updates itself without asking.
- **For everyone on this PC:** in `Program Files`. Windows asks for administrator rights when
  you click *Install* and at every update, which runs the new setup. Each user keeps their own
  settings and identity. A VoxDen installed for you only goes away, so there is just one.

It adds a shortcut in the start menu and, if you like, on the desktop. If VoxDen is running, the
setup closes it first. Remove it under *Settings > Apps*; your settings and identity stay in
`%APPDATA%\VoxDen`. Windows warns because the installer is not signed: *More
info*, then *Run anyway*. Without installer: `voxden-…-windows.exe` runs from any folder.

**Coming from TeamSpeak?** If the setup finds TeamSpeak and VoxDen has no settings yet, it asks what
to take over, and its last page says what it took:

<img src="images/setup.png" alt="The page of the setup with check boxes for name, devices and voice, for hotkeys and for sounds" width="581">

- **Name, devices and voice:** nickname, microphone, speakers, push to talk or voice activation,
  noise suppression and volume. Only from TeamSpeak 3.
- **Hotkeys**, from TeamSpeak 3 or 6.
- **Sounds:** the sound pack and its volume, see [Sounds](#sounds). The number differs from the
  one in TeamSpeak, because VoxDen brings all packs to the same loudness; it sounds as loud.

It never changes TeamSpeak. Installed for everyone, VoxDen takes over the same parts for each user at
their own first start. TeamSpeak bookmarks, identities and the level of the voice activation are not
taken over. What it took is in `%APPDATA%\VoxDen\ts3-settings.txt`; `voxden --take-over-ts3` does the
same by hand, with a list such as `hotkeys,sounds` behind it only those parts.

**Later, in a VoxDen you use already:** *Settings > General > Take over from TeamSpeak…* shows what
each part would change, and takes over the parts you check.

<img src="images/take-over.png" alt="The choice in the settings: each part with what would change and what it is now" width="442">

The **hotkeys** it takes are those for push to talk, muting the microphone, muting the speakers and
the next channel, from the profile in use and only on Windows. VoxDen has one hotkey per action:
with several it takes the first one that acts when the key goes down. Mouse buttons 4 and 5 work,
other buttons and gamepads are left out. All others you choose under [Hotkeys](#hotkeys).

**Linux:** `VoxDen-…-x86_64.AppImage` is one file that runs on most desktops (glibc 2.35 or
newer: Ubuntu 22.04, Debian 12, Fedora, Arch and newer): make it executable (`chmod +x`, or
*Properties > Permissions* in the file manager) and start it. It updates itself as a whole.
Where the system has no FUSE (some containers and minimal systems), take
`voxden-…-linux` instead, make it executable and start it.

## Bookmarks

*Connection > Bookmarks > Add this server* keeps the server you are on, with your nickname,
under its name; *Bookmark* in the connect window keeps what you typed there. A click on a
bookmark in *Connection > Bookmarks* connects at once; in the connect window one click fills
in the fields and a double-click connects. ✖ removes it.

<img src="images/bookmarks.png" alt="The connect window with two bookmarks above the fields for server, nickname and password" width="820">

The server password is never stored. If a server has one, VoxDen asks for it when you
connect, as before. Passwords of channels are a different thing: VoxDen remembers those
until it is closed, also on a bookmarked server.

## Links to a server or channel

A click on a link such as `voxden://voice.example.org/12/Squad%201` opens VoxDen, connects to the
server and joins the channel. If VoxDen is already running, it uses that one, and if you are on
that server, it only switches the channel. Links work on websites, in e-mails and in messages in
VoxDen.

**Make a link:** right-click a channel or the server at the top of the tree and choose *Copy
link*; for the server it is also in the menu *Server*. By hand:

| Link | Opens |
| --- | --- |
| `voxden://voice.example.org` | the server |
| `voxden://voice.example.org:9991` | the server on another port |
| `voxden://voice.example.org/Lobby` | the channel with this name |
| `voxden://voice.example.org/12/Squad%201` | channel number 12, also after it was renamed; by its name only if there is no number 12 |

In the name, `%20` stands for a space. *Copy link* writes other special characters for you.

**What a link cannot do**, as any website can offer one:

- VoxDen asks before it connects to a server you have not trusted yet, and before it ends another
  connection. The fingerprint of a new server is checked as always.
- A link gives no rights: a full, locked or protected channel stays that way. It never contains a
  password; VoxDen asks for it if one is needed.
- It can only connect and join. VoxDen refuses links that contain anything else.

<img src="images/link.png" alt="VoxDen asks before it opens a link: server, channel, a note that the server is new, the nickname, Connect and Cancel" width="820">

**Which program opens them:** the Windows setup takes care of it, and removing VoxDen undoes it.
For the AppImage on Linux and for programs that run without installing, switch on *Settings >
General > Open voxden:// links with this VoxDen*, and again if you move the file.

## Messages, pokes and away

The lower part of the window has tabs: *Server* with what happens there, the channel you are
in, and one for each person you write with. Double-click a user to write to them. An orange
tab has something new.

- Nobody stores messages, neither the server nor the client. Who comes later does not see
  what was written before, and the tabs are empty after a restart.
- They are encrypted on their way, also those to a single user, but like voice they pass
  through the server in readable form.
- Addresses with `http://`, `https://` or `voxden://` can be clicked. VoxDen never loads anything from them
  by itself; for pictures in [descriptions](#descriptions-of-channels) it asks first.

Right-click a user to **poke** them: they hear a sound, see your text in a small window inside
VoxDen, and the task bar blinks. It never gets in front of a game. **Away** is the clock in the
tool bar, or with a reason *Self > Away*. It does not mute you.

<img src="images/messages.png" alt="A poke from Alice in a small window, her away reason next to her name, and the tab with her messages; the channel tab is orange as it has something new" width="820">

Right-click a user and **Block** them if you do not want to hear or read them any more: their
voice, messages and pokes no longer reach you, and the list shows *blocked* next to their
name. It is only for you – nobody is told, not even the server. The block belongs to their
identity, so it stays when they change their name, and it applies on every server.
*Settings > General* lists everybody you blocked, to unblock them again.

<img src="images/block.png" alt="Bob marked as blocked in the list, his menu with Unblock, and in the channel only the messages of the others" width="820">

## Icons of groups

As in TeamSpeak 3, groups can have an icon: it shows at the right end of the row of each of
their members, and with the group name below the name of a selected user. Groups can also
put their name before or after the nickname, such as *[Admin] Alex*. Admins set both on the
group in *Permissions*, see [rights](rights.md).

<img src="images/group-icons.png" alt="Alex in the list with the red shield of the group Admin at the end of his row, and the shield with the group name below his name on the right" width="820">

## Descriptions of channels

Select a channel to read its description. It can have the BBCode of TeamSpeak 3, so descriptions
from there look as they did:

| BBCode | |
| --- | --- |
| `[b]` `[i]` `[u]` `[s]` | bold, italic, underlined, struck through |
| `[color=red]` `[color=#ff8800]` | color; one that is hard to read on the background is adjusted |
| `[size=14]` `[size=+2]` | size in points, or compared with normal text |
| `[url]https://example.org[/url]` `[url=https://example.org]text[/url]` | link |
| `[img]https://example.org/a.png[/img]` | picture: PNG, JPEG, GIF, WebP or BMP, also moving ones, up to 10 MB and 4096 pixels wide and high, 100 in one text |
| `[center]` `[left]` `[right]` | where the text is |
| `[list]` `[list=1]` with `[*]` | list with dots or numbers |
| `[hr]` | line from side to side |

Everything but `[*]` and `[hr]` ends with the same name and a slash, such as `[/b]`.

<img src="images/description.png" alt="The channel Game 1 with a centered orange title, a line, a list with colored names and a link, and above it the question whether to show the pictures" width="820">

Pictures are on web servers of others, and whoever runs those sees the IP address of everybody who
loads them. So VoxDen names the addresses and loads nothing until you click *Show pictures*, or
*Always on this server*, which you can take back in *Settings > General*. They are loaded only with
`https://` and never from your own network.

Files that were on the TeamSpeak server itself (`ts3image://`) cannot be shown, only their names.

## The picture of the server

As in TeamSpeak 3, a server can show a picture at the top right, whatever is selected. Admins
choose it with *Server > Server picture…*, and a page that opens when somebody clicks it, if they
like. The client makes the picture small enough, at most 960 × 320 pixels; wide ones fit best.

<img src="images/server-picture.png" alt="The picture of the server Night Owls at the top right, above the details of the server" width="820">

In TeamSpeak every client loads this picture from a web address, which tells the owner of that
address who is on the server. In VoxDen the server keeps it and sends it to everybody itself, so
it is the same for all until an admin changes it. Needs a server and a client of VoxDen 0.13.

## Profile pictures and connection details

*Self > Profile picture…* or a picture file dropped onto the window. The client cuts out the
middle, makes it small (256 x 256) and sends only that, without what a photo tells about the
place and the camera. Like in TeamSpeak 3 the picture belongs to one server, which keeps it,
also while you are away. Everybody on the server can see it: select a user, and it shows large
below what the client knows about them, as in TeamSpeak 3.

Select a user to see the version of their client and how long they have been connected.
Right-click and *Connection details…*, or a click with the middle mouse button, shows more:

<img src="images/details.png" alt="The details of a connection: version, time, ping, packet loss and traffic, and below graphs with a scale for the ping and for the packet loss in both directions over the last minutes" width="820">

The table counts since the connection began. The graphs below it show the last 5 minutes, so you
can tell a short problem from a lasting one:

- **Ping:** the dashed line is what it is most of the time.
- **Loss from the user** and **to the user:** each bar is the share of the packets lost within 5
  seconds. Green is fine, orange (from 1 %) can be heard, red (from 5 %) means gaps in the voice.
  The line above names the worst bar, also in packets. It needs a server of 0.10 or newer.

The client collects the numbers only while you look at the user (selected or in this window),
only in memory. Loss from the user is counted from their voice: it shows – until they talk (0 %
on servers before 0.9).

The IP address is only shown to those who have the right to see it, and your own to you. The
version is what the other client says about itself.

## Sounds

Sounds tell you what happens without looking at the window. *Settings > Sounds* turns them on and
off, sets their volume and chooses a **sound pack**: other sounds, or a voice that says what
happened. ▶ plays each one, *own tone* marks what a pack lacks – there VoxDen plays its own.

<img src="images/sounds.png" alt="Settings, Sounds: the list of sound packs with those of TeamSpeak 3, a button next to each to delete it, buttons to add a file, to choose a folder and to open the own packs, and below every event with a button to play it" width="456">

- **Who connects and disconnects:** you hear it for your own channel. *Also when somebody connects
  or disconnects in another channel* adds the rest of the server; it is off, as it is too much on a
  server with many users.
- **Packs for TeamSpeak 3:** if TeamSpeak 3 is installed on the same PC, its packs are in the
  list, and VoxDen starts with the one TeamSpeak uses. At its first start VoxDen copies them into
  its own folder on this PC, so they stay when you remove TeamSpeak. It does so only once and
  never replaces a pack you chose. With only TeamSpeak 6 on the PC, it takes the sounds of that
  one. Add others, for example from [myteamspeak.com](https://www.myteamspeak.com/addons), with
  *Add a file…*: it takes the `.ts3_soundpack` as it is.
- **Packs that read aloud:** some packs for TeamSpeak have texts instead of sounds, such as
  "Ann joined your channel". VoxDen reads them with the voice chosen in Windows; on Linux install
  `espeak-ng` for it. The voice should speak the language of the pack. Point at *read aloud* to
  see a text.
- **Your own packs:** *My packs* opens the folder for them (`%APPDATA%\VoxDen\sounds`, Linux
  `~/.config/VoxDen/sounds`). Each folder in it is a pack; *Look again* reads them anew.
  *Add a file…* unpacks a ZIP file into it, *Choose a folder…* uses a pack where it is.
- **Delete a pack:** ✖ next to it deletes its folder, after a question. If you were using it,
  VoxDen's own tones play. Only packs in VoxDen's own folder have the ✖: those that are still in
  the folder of TeamSpeak, or that you use from another place, are never deleted. A deleted copy of
  a TeamSpeak pack stays away, unless you choose its folder or take over the sounds of TeamSpeak
  again while TeamSpeak uses that pack.
- VoxDen brings all sounds to the same loudness, so a pack is never painfully loud. A file may have
  2 MB, and after 5 seconds it is cut off (a text after 8).
- While one sound is playing, less important ones are left out, such as several users coming at
  once. With a voice that happens more often than with short tones.

VoxDen comes without sounds of TeamSpeak. Share only packs you have the rights to.

### Make a pack

Put sound files (`.wav`, `.ogg` or `.mp3`) with these names into a folder, as many of them as you
like, for example `connected.wav` and `poked.ogg`:

| File | Plays when |
| --- | --- |
| `connected` | You are connected |
| `disconnected` | You disconnected |
| `connection-lost` | Connection lost |
| `error` | Connecting failed |
| `user-connected` | Somebody connected |
| `user-connected-here` | Somebody connected, into your channel; without it `user-connected` |
| `user-disconnected` | Somebody disconnected |
| `user-disconnected-here` | Somebody disconnected, from your channel; without it `user-disconnected` |
| `kicked` | You were kicked from the server |
| `kicked-from-channel` | You were kicked from the channel; without it `kicked` |
| `switched` | You switched the channel |
| `moved` | Somebody moved you; without it `switched` |
| `joined` | Somebody came into your channel |
| `left` | Somebody left your channel |
| `message` | New private message |
| `channel-message` | New message in your channel; without it `message` |
| `server-message` | New message to the whole server; without it `message` |
| `poked` | Somebody poked you |
| `microphone-muted` | Microphone muted, also if a program mutes you for everybody |
| `microphone-on` | Microphone on, also if you are no longer muted for everybody |
| `speakers-muted` | Speakers muted |
| `speakers-on` | Speakers on |
| `talking-while-muted` | You talk while muted, or where you may not talk |
| `talk-start` | Somebody starts talking |
| `talk-end` | Somebody stops talking |

A text file `pack.ini` next to them says what the list shows; without it, it is the name of the
folder:

```
name = Bells
author = Ann
```

## Language

VoxDen speaks English and German. It starts in the language of the system; *Settings > General*
switches at once. What you and others write stays as it is, and so do the texts of sound packs.

## Hotkeys

*Settings > Hotkeys*: push to talk, mute microphone, mute speakers, switch between push
to talk and voice activation, next and previous channel, switching to a certain
channel, and back to the last channel – the one you were in before, for example after
somebody moved you or after a short visit; pressed again, it takes you back once more.
A hotkey is one key, a mouse button or a combination such as Ctrl + M.

<img src="images/hotkeys.png" alt="The hotkey settings with a key or combination for each action" width="820">

VoxDen only looks at the keys, so the game gets them as well.

- Windows: hotkeys do not work while a program running **as administrator** has the focus,
  unless VoxDen runs as administrator too.
- Linux: hotkeys need X11. Under Wayland they only work while an X11 program (many games are)
  has the focus; otherwise use the button or voice activation.

## Stream Deck

Install `VoxDen-….streamDeckPlugin` from the
[releases](https://github.com/TacAM-DEV/voxden/releases/latest) with a double-click (Stream Deck
program for Windows, 6.4 or newer). The same file is meant for
[OpenDeck](https://github.com/nekename/OpenDeck) on Linux.

<img src="images/streamdeck.png" alt="Keys: talking, microphone on, microphone muted, speakers, current channel, next channel" width="432">

The keys do the same as the hotkeys and show whether you are talking or muted and which
channel you are in. A key is dim while it cannot work, for example when VoxDen is not
running or not connected. *Back to last channel* needs a client newer than 0.6.

The plugin does not have to be as new as VoxDen: older ones go on working after an update, only
new keys need a new plugin.

The plugin finds the running client by itself. The client only accepts connections from
the same PC, and only with a token that changes on every start and that it keeps in its
configuration folder (`remote.json`).

## The icon in the tray

Next to the clock VoxDen shows how things stand, like TeamSpeak does: <img src="../assets/tray/idle.png" alt="connected" width="24"> <img src="../assets/tray/talking.png" alt="talking" width="24"> <img src="../assets/tray/muted.png" alt="microphone muted" width="24"> <img src="../assets/tray/deafened.png" alt="sound off" width="24"> <img src="../assets/tray/away.png" alt="away" width="24"> <img src="../assets/tray/offline.png" alt="not connected" width="24">
connected, talking, microphone muted, sound off, away, not connected. A click shows the window;
a right-click opens a menu with the same switches.

<img src="images/tray.png" alt="The tray menu: Show VoxDen, Mute microphone, Turn the sound off, Away, Quit" width="236">

Under *Settings > General* closing or minimizing the window can hide it in the tray, so VoxDen
stays connected without a window in the taskbar; the other VoxDen windows close then. *Quit* in
the menu ends it. On Linux the desktop
needs StatusNotifierItem icons (KDE, Xfce, GNOME with the AppIndicator extension); without them
the window stays as it is.

## Your identity

There is no account: on the first start the client makes a key, your identity, and servers
know you by it, whatever your nickname is. Your groups and rights on every server belong to it.
Nobody can restore it for you, so VoxDen reminds you to back it up until you have done so.

<img src="images/identity.png" alt="Settings, Identity: the ID of the identity, and the buttons Back up, Restore and New identity" width="456">

- **Back up…** saves it as a file or copies it as one line of text (`VOXDEN-IDENTITY-…`) for
  your password manager. With a password the backup is encrypted, so whoever finds it cannot
  use it without the password.
- **Restore…** takes the text or the file, also on another PC. Dropping the file onto the window
  does the same. The identity used so far is kept in the folder as `identity.old1.key`.
- **New identity…** starts over: servers no longer know you.
- **Lost it?** An admin of the server makes a key for you under *Server > Members*. With it your
  new identity gets all your groups and rights back, and the old one counts no more.

The identity is the file `identity.key` in the folder below. Give it to nobody: whoever has it
is you.

## Updates

At the start the client looks for a new version in the releases on GitHub and offers it.
*Update and restart* loads it, replaces the program and starts it; that is only possible
while you are not connected. Updates are signed, and the client only accepts those signed
with the project's key. If the new version does not start, the old one comes back.

<img src="images/update.png" alt="A client of version 0.9.0 offers VoxDen 0.9.1 with Update and restart or Later" width="820">

*Settings > General* turns the question at the start off, *Help > Look for a new version*
asks by hand. The folder of the program has to be writable for you.

*Help > VoxDen on GitHub* opens the project's page in the browser, with the documentation, all
versions and the place to report problems. *Help > Licenses* shows the licenses of VoxDen and of
the libraries in it.

## Files and settings

`%APPDATA%\VoxDen\settings.json` (Linux: `~/.config/VoxDen/settings.json`) holds the settings
and the trusted fingerprints. The password is not stored. `voxden.log` next to it keeps what
the log in the window shows, such as connections and errors, and each start, but no messages of
people; at 1 MB it becomes `voxden.old.log`. If the client crashes, the reason is in `crash.log`.

Linux: the theme follows the desktop if it has a settings portal and `dbus-send` is installed,
otherwise it is dark.
