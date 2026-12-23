# Changelog

## 0.13.3 – 2026-12-23

Client and plugin are new. Works with servers of 0.2 to 0.13.

- **The Stream Deck goes on working after an update of the client on Windows.** Until now its keys
  stayed dead until the plugin was installed again: the new client kept the plugin's connection to
  the old one open. Plugins from 0.1 on work with this client, there is no need to update them.
  Who has 0.13.2 or older gets this with the update to this version.
- The new plugin also notices by itself when the client was started again.
- **Light theme:** bold text in descriptions of channels, names in *Connection details* and other
  headings were white on a light window. Now they are black.
- Pictures in descriptions of channels: nobody can fill the memory of others any more with hundreds
  of large ones. At most 100 load in one text, each up to 4096 pixels wide and high.

## 0.13.2 – 2026-12-23

Only the client is new. Works with servers of 0.2 to 0.13.

- Descriptions of channels: a line longer than the window no longer grows and pushes the rest out
  of sight. This happened in 0.13.1.
- Lines are closer together, as in TeamSpeak 3, and black text on the dark window has the normal
  color of text.

## 0.13.1 – 2026-12-23

Only the client is new. Works with servers of 0.2 to 0.13.

- **Descriptions of channels show the BBCode of TeamSpeak 3:** bold, italic, colors, sizes, links,
  lists, lines, centered text and pictures, also moving ones. Pictures from the web load only after
  a click, once or always for a server, as their web servers see your IP address.

## 0.13.0 – 2026-12-23

Protocol 12. Works with servers and clients of 0.2 to 0.12. The picture of the server needs both
new, the import only the new server, everything else only the new client.

- **A picture for the server** at the top right, as in TeamSpeak 3, with a page behind it if you
  like: *Server > Server picture…*. The server keeps it, so no web address learns who is there.
- **Channel names with lines, stars and brackets** such as `╠●Talk` or `《★》` no longer show empty
  boxes: VoxDen takes missing characters from other fonts of the system.
- `[*cspacer]` and other combinations with `*` fill the line like `[*spacer]`. The title of the chat
  leaves out the tag of a spacer.
- Names that are too long for the list end with "…". The icons of somebody with many groups no longer
  cover the name: half of the row stays free for it.
- **Import of TeamSpeak 3 servers that use MariaDB:** `voxden-server import-ts3` also reads a dump
  of `mariadb-dump` or `mysqldump`.
- **Icons of groups that the TeamSpeak server has lost** can come from the cache of a TeamSpeak
  client. The report names the groups without an icon and the folder to look in; `--icons` can be
  given several times. GIF, JPEG and BMP icons are taken over too, and icons whose number does not
  fit their file.
- The report of the import counts bans of the same address only once, as they are stored.
- **Delete sound packs:** ✖ next to a pack in *Settings > Sounds* deletes it after a question. Only
  packs in VoxDen's own folder have it; the folder of TeamSpeak is never touched.

## 0.12.1 – 2026-12-22

Protocol 11, as 0.12.0. Only the client has changed; servers can stay at 0.12.0.

- **Sounds taken over from TeamSpeak are as loud as there:** VoxDen set their volume far too low,
  for example to 14 % instead of 63 %. If you took it over already, take over the sounds again or
  set the volume in *Settings > Sounds*.

## 0.12.0 – 2026-12-22

Protocol 11. Works with servers and clients of 0.2 to 0.11. Only the reason of a mute needs the
new server too; everything else needs just the new client.

- **You see why you are muted:** if a program mutes you for everybody and gives a reason, such as
  "Match is live", a window like that of a poke shows it, and again when a timeout begins, when it
  is over and when the mute ends. The reason is also in the chat and at the greyed-out microphone.
  Only you get it.
- **VoxDen in German:** it starts in the language of the system; *Settings > General* switches
  between English and German at once.
- **A clearer setup for Windows:** if it finds TeamSpeak, it asks what to take over – name, devices
  and voice, hotkeys, sounds – and says at the end what it took. Two pages fewer, with VoxDen's logo.
- **Take over from TeamSpeak at any time:** a button in *Settings > General* takes over the same
  parts into a VoxDen you use already, and shows first what would change.
- **Your TeamSpeak hotkeys** (#3): VoxDen for Windows takes over those for push to talk, muting
  the microphone or the speakers and the next channel, from TeamSpeak 3 or, if there is only that
  one, from TeamSpeak 6.
  [What it takes](docs/client.md#install)

## 0.11.1 – 2026-12-22

Protocol 10. Works with servers and clients of 0.2 to 0.11. The sounds and hints need the new
client; that only programs can mute for everybody needs the new server.

- **The sounds of TeamSpeak from the start:** if TeamSpeak 3 is installed on the same PC, VoxDen
  uses the sound pack chosen there, unless you have chosen a pack yourself. At the first start it
  copies the packs into its own folder, so they stay when TeamSpeak is removed. With only
  TeamSpeak 6 on the PC, it takes the sounds of that one.
- **Quieter on full servers:** users who connect or disconnect in other channels make no sound any
  more. *Settings > Sounds* switches it on again; your own channel is heard as before.
- **You notice when a program mutes you for everybody:** with the sounds for muting and unmuting
  your own microphone, also when it lets you talk for a while and when that time is over. Talking
  while muted gives the same warning as with your own microphone off, the microphone button and
  *Hold to talk* are greyed out, and the tray icon no longer shows that you are talking.
- **Just talk:** a new VoxDen starts with voice activation instead of push to talk. Whoever uses
  VoxDen already keeps their mode, and the one of TeamSpeak 3 is still taken over. *Settings >
  Voice* changes it.
- **Muting others for everybody is only for programs now,** over the [API](docs/api.md). It is gone
  from the menu of a user, and the server refuses it from older clients. Admins can still lift a
  mute that a program left behind.

## 0.11.0 – 2026-12-22

Protocol 10. Works with servers and clients of 0.2 to 0.11. The links and the sound packs need the
new client, the changes of the API the new server, tokens with an end both.

- **Sound packs** (#2): choose other sounds or a voice under *Settings > Sounds*, and listen to each
  one there. A pack is a folder with one WAV, OGG or MP3 file per event; packs made for
  TeamSpeak 3 work as well, and those of a TeamSpeak 3 on the same PC are in the list already.
  VoxDen brings all sounds to the same loudness and plays its own tone for what a pack lacks.
  [How to use and make them](docs/client.md#sounds)
- **Sound pack files and packs that read aloud** (#2): *Add a file…* takes a `.ts3_soundpack` or a
  ZIP file as it is. Packs with texts instead of sounds are read aloud with the voice of Windows,
  or with eSpeak on Linux, with the names of the user, the channel and the server.
- **Moved, kicked from the channel, and private, channel and server messages** can sound different, if
  the sound pack tells them apart. VoxDen's own tones stay the same.
- **The menus follow the mouse everywhere:** with one menu open, *Server* and *Permissions* now open
  as well when the mouse moves over them, and the others from there.
- **The API is better protected:** whoever keeps sending wrong tokens is slowed down by address,
  while a valid token always gets through. With `api_allow` in `voxden-server.toml` only the
  addresses you name may use it. [How it works](docs/api.md#only-for-certain-addresses)
- **The API on and off:** a new server asks on its first start whether you want it (without a
  terminal: `voxden-server --api`). Later changes in `voxden-server.toml` count within seconds,
  without a restart.
- **Tokens for the API can end by themselves** (#18): after 1, 7 or 30 days or on a day of your
  choice. The list shows until when each one is valid. Tokens you have already stay without an end.
  [How it works](docs/api.md#make-a-token)
- **Links that open a server and channel** (#17): a click on `voxden://voice.example.org/12/Squad%201`
  on a website, in an e-mail or in a message opens VoxDen, or uses the one that is running,
  connects and joins the channel. *Copy link* in the menus of the server and of a channel makes
  them. VoxDen asks before it connects to a server you do not know and before it leaves
  another one; a link contains no password and gives no rights. The Windows setup registers the
  links; for the AppImage and the programs without setup there is a switch in *Settings >
  General*. [How it works](docs/client.md#links-to-a-server-or-channel)

## 0.10.0 – 2026-12-22

Protocol 9. Works with servers and clients of 0.2 to 0.10. The API, muting for everybody and
locks need the new server; making tokens and muting or locking by hand also need the new client.

- **API to control the server from outside** (#16): tournament tools, bots and websites read
  channels, groups and users, create, change and delete channels, move, kick and mute users over
  HTTP, and follow events and messages in channels as they happen. Admins make and revoke the
  tokens in the client (*Server > API tokens…*); a token may do what its server group may. Off
  until `api` is set in `voxden-server.toml`. [How it works](docs/api.md)
- **Mute a user for everybody:** in the menu of a user and over the API. The server drops their
  voice, also after they connect again, until it is lifted. Over the API a muted user can be
  released for a set time, for example a coach during a timeout; the server ends it by itself.
- **Lock a user in a channel:** in the menu of a user and over the API, for example to keep two
  teams in their channels during a match. Connecting again leads back into the channel.
- **Graphs you can read** in the connection details: ping and packet loss have a scale and clear
  colors. Loss is shown for every 5 seconds instead of since connecting, for each direction, in
  green, orange or red, with the number of lost packets.
- **Help > VoxDen on GitHub** opens the project's page in the browser, *Help > Licenses* shows
  the licenses of VoxDen and of the libraries in it.
- **Fewer files per release:** the client as `.zip` and `.tar.gz` is gone, the single programs
  `voxden-…-windows.exe` and `voxden-…-linux` run without installing as well. GitHub shows the
  checksums. The text of a release says at its top which file is for whom.

## 0.9.1 – 2026-12-21

Protocol 8. Works with servers and clients of 0.2 to 0.9; only the client changed.

- **Ctrl and Shift in the server tree on Windows**: picking more users with Ctrl or Shift
  did not work on Windows, because the keys were read from the frame instead of the click.
  Found in a test on Windows.

## 0.9.0 – 2026-12-21

Protocol 8. Works with servers and clients of 0.2 to 0.9. Icons and names of groups, and the
dash for loss, need a server of 0.9; older clients simply do not show them.

- **Permissions as in TeamSpeak 3** (#14): the menu *Permissions* (instead of *Server > Groups
  and rights*) has TeamSpeak's five areas – server groups, client, channel, channel groups and
  a client in a channel – also as tabs in its window. The *TeamSpeak 3* view (instead of
  *Advanced*) shows the rights in TeamSpeak's categories, with *Granted only*; the client
  remembers which view you used. Groups show their icon, order and name position at the top,
  with a choice of icons and *Add an icon…*.
- **Icons of groups, as in TeamSpeak 3** (#13, protocol 8, needs the new server): a group can
  have an icon, shown at the right end of its members' rows and below a selected user's name,
  and can show its name before or after the nickname. Five icons are built into the client
  (new servers show a red shield by *Admin*); admins add their own PNG files of up to 8 KB.
  The TeamSpeak 3 import takes the icons over with `--icons`.
- **Loss from a silent user shows –** instead of 0 % (servers of 0.9 and newer).
- **Drag and drop in the server tree:** drag users onto a channel to move them, and channels
  inside, above or below other channels. Ctrl-click and Shift-click pick several users to move
  them at once. A green or red mark shows where it lands and whether that is allowed; Escape
  cancels (#15).
- **Connection details say what loss from a user means:** it is counted from their voice.
- **A tighter look at users, like in TeamSpeak 3:** the lines about a user sit closer together
  (also for channels, the server and the connection details), and the profile picture shows
  large below them instead of small beside the name.

## 0.8.3 – 2026-12-21

Protocol 7. Works with servers and clients of 0.2 to 0.8; only the client and the setup changed.

- **Desktop shortcuts get the new icon:** an update for everyone always writes the VoxDen
  desktop shortcut anew, on the desktop of the user who has one, otherwise for everyone, so
  Windows shows the icon of the new version. The setup also replaces an old one, and removing
  VoxDen removes it from both desktops.
- **The icon cache is renewed once per version,** not at every start after an update for
  everyone.
- **Switch channels quickly one after the other:** a double click on the next channel within a
  second of the last one was taken as a triple click and did nothing. The server tree now counts
  double clicks per entry.

## 0.8.2 – 2026-12-21

Protocol 7. Works with servers and clients of 0.2 to 0.8; only the client and the setup changed.

- **The new icon shows at once on Windows:** after an update by the setup or by VoxDen itself,
  Windows renews its icon cache, so the desktop and the start menu no longer show the old logo
  until a restart.

## 0.8.1 – 2026-12-21

Protocol 7. Works with servers and clients of 0.2 to 0.8; only the client changed.

- **TacAM look throughout:** as in TacAM's control panel, the chosen entry in the tree has a red bar,
  chosen tabs and main buttons (*Connect*, *Use it*, *Poke* …) are TacAM red, muted tools a dark
  red; talking is green. Logo, tray icons and Stream Deck keys take the TacAM colors too: red
  speech bubble, green while talking, amber channel key.

## 0.8.0 – 2026-12-21

Protocol 7, as in 0.7. Works with servers and clients of 0.2 to 0.8; only the client changed.

- **Stream Deck keys no longer flicker on Windows:** the client dropped the plugin every 2 s
  while no key was pressed, so the keys turned grey and back again.
- **AppImage for Linux:** `VoxDen-…-x86_64.AppImage` runs on most Linux desktops as one file
  and updates itself as a whole; the `.tar.gz` stays.
- **TacAM colors:** the dark look takes the grays, blue, red, amber and green of TacAM, as in
  its HUD; the light look the same hues, darker.
- **Double click as the system has it:** a double click may take as long as the system allows
  (0.5 s on Windows by default) instead of 0.3 s, so switching channels with a calm double click
  no longer does nothing.
- **Middle click for details:** a click with the middle mouse button on a user opens their
  *Connection details*.
- **Windows of their own:** Settings, Connection details, Groups and rights, Members and Bans
  open as separate windows that can be moved, also to another screen. Hiding VoxDen in the tray
  closes them.

## 0.7.0 – 2026-12-21

Protocol 7. Works with servers and clients of 0.2 to 0.7; changing and banning members who are
away needs a server of 0.7.

- **TeamSpeak 3 channel passwords are taken over:** after the import the old password still
  opens its channel, until an admin sets a new one. Before, these channels stayed closed.
- **Back to the last channel:** a new hotkey and Stream Deck key take you back to the channel
  you were in before, for example after somebody moved you. Pressed again, it goes back once
  more. A reconnect does not count as a channel change.
- **Block a user for yourself:** right-click a user and *Block*. You no longer hear them or see
  their messages and pokes; nobody else notices, not even the server. *Settings > General*
  lists the blocked users to unblock them.
- **Windows shows the right version under *Apps*** after VoxDen, installed only for you, has
  updated itself; before, it kept the version first installed.
- **Change and ban members who are away:** *Server > Members* now changes the server groups
  of every member and bans them, also while they are not connected, with the same rights as
  for somebody connected (protocol 7; older servers only make keys there).
- **Bookmarks:** *Connection > Bookmarks* connects to a server with one click and adds the
  current one; the connect window lists them too. Server passwords are not stored.
- **Connection quality over time:** *Connection details…* shows small graphs of ping and packet
  loss over the last 5 minutes, collected while you look at the user.

### Fixed

- **The ping in *Connection details* follows the real delay** (server): it stayed at the value
  from the start of a connection for users who only talk or listen. The server now sends an
  empty datagram twice a second that the client acknowledges; all clients ignore it.

## 0.6.0 – 2026-12-21

Protocol 6. Works with servers and clients of 0.2 to 0.6; older clients get the new reasons as
"server full" or as a ban for some minutes.

- **Wrong passwords lock an address for a while:** after 10 wrong server passwords in 10 minutes
  an address waits 10 minutes, even with the right password.
- **Users per address:** at most 8 users at a time from one address, set by
  `max_users_per_address` in `voxden-server.toml` (0 = no limit). With IPv6 a /64 network counts
  as one address. Members, whom the server knows by their key, are not held by either.
- **How the protocol works:** a new page with diagrams of connecting and of the way voice takes,
  and what protects the server against misuse.
- **New home:** the project is now at [TacAM-DEV/voxden](https://github.com/TacAM-DEV/voxden).
  Older clients still find their updates through GitHub's redirect.

## 0.5.0 – 2026-12-21

Works with servers and clients of 0.2 to 0.5; *Server > Members* needs a server of 0.5.

- **Back up and restore your identity** under *Settings > Identity*: as a file or as one line of
  text for a password manager, encrypted with a password if you like. VoxDen reminds you until
  you have a backup. *New identity…* starts over.
- **Server > Members** lists everybody with a group, also while they are away, and makes a
  one-time key for one of them: for somebody who lost their identity, it brings all their groups
  and rights to a new one.
- **An icon in the tray** shows whether you are talking, muted, have the sound off or are away,
  and its menu mutes, turns the sound off, sets you away and quits. Closing or minimizing the
  window can hide it there (*Settings > General*).
- **Install for everyone on the PC:** the setup asks whether VoxDen is for you only, as before,
  or for everyone, in Program Files; Windows asks for administrator rights at *Install*. Such a
  VoxDen updates with the signed setup, so Windows asks at each update too, and each user gets
  their own TeamSpeak 3 settings at their first start. A VoxDen installed for you only is removed
  then.
- **A log file:** `voxden.log` next to the settings keeps connections, errors and starts, to look
  at later. Messages of people are not in it.
- The setup closes a running VoxDen instead of failing to replace it.
- Dialogs for files open in front of the VoxDen window, no longer behind it.
- Whoever loses their profile picture to an admin is told so.
- *Reset* next to the volume of a user fits into the smallest window.
- The report of the TeamSpeak import says "1 ban", not "1 bans".

## 0.4.1 – 2026-12-21

Works with servers and clients of 0.2, 0.3 and 0.4.

- **Installer for Windows**, `VoxDen-…-setup.exe`: for the current user, without administrator
  rights, with a shortcut in the start menu and on the desktop and an entry under *Apps* to
  remove it. The client can still update itself.
- The installer can take over the settings of TeamSpeak 3: nickname, microphone, speakers, push
  to talk or voice activation, noise suppression and volumes. On by default; only when VoxDen
  has no settings yet, and TeamSpeak stays as it is. Also by hand: `voxden --take-over-ts3`.

- The server can no longer be used to flood others. A connection attempt with a forged
  sender got about 2.7 times its size back, sent to that sender, as in the attacks on
  TeamSpeak 3 servers. Now it only gets one small packet, smaller than what it sent, until the
  sender proves the address is its own. Connecting takes one more round trip for that.
- Forged connection attempts no longer take the places of real ones, and one address can only
  have 4 connections at a time that have not logged in yet.
- The Stream Deck plugin's token is compared in constant time.
- A server can be reached by the name of a website that runs elsewhere: the client looks for
  an SRV record `_voxden._udp.NAME` when the address has no port ([how](docs/server.md#a-name-for-your-server)).

## 0.4.0 – 2026-12-20

Works with servers and clients of 0.2 and 0.3.

- Profile pictures. The client makes them small and removes hidden data such as the place of
  a photo; the server keeps them.
- The version and system of every user, and how long they have been connected.
- Connection details: idle time, ping, packet loss, traffic and, with the right for it, the
  IP address.
- The rights of TeamSpeak 3 for these work.

For the server: at the first start it adds the new rights to the groups and keeps a copy of
the old file as `voxden-before-0.4.0-….db`. Rights that came from TeamSpeak 3 stay as they
were and start to work. An older server cannot read the new file; to go back, use the copy.

## 0.3.0 – 2026-12-20

**Server and clients can be updated one after the other** from now on: this version also works
with servers and clients of 0.2.

- Text messages to the channel, to single users and to the whole server, in tabs. Nothing is
  stored.
- Poke a user: a sound, a note inside the window and a blinking task bar.
- Away, with a reason if you like, seen by all in the list.
- On a server of 0.2 these three are greyed out. Users with a client of 0.2 are marked, as
  they cannot get messages.
- The rights of TeamSpeak 3 for messages and pokes work.
- The list of channels for a hotkey no longer shows dividing lines.

For the server: at the first start it adds the rights for messages and pokes to the groups and
keeps a copy of the old file as `voxden-before-0.3.0-….db`. Rights that came from TeamSpeak 3
stay as they were and start to work. A server of 0.2 cannot read the new file; to go back,
use the copy.

## 0.2.1 – 2026-12-20

Ticking *Password* in the window for a channel puts the cursor into the password field. In
0.2.0 it went to the name, where a password typed at once could be read.

Only the client changes, it works with servers running 0.2.0.

## 0.2.0 – 2026-12-20

**Server and clients have to be updated together:** 0.1.0 and 0.2.0 cannot connect to
each other.

**A TeamSpeak 3 server can move to VoxDen.** `voxden-server import-ts3 ts3server.sqlitedb`
shows what can be taken over: channels, groups, members, rights and bans. With `--apply`
it does so and writes a one-time key for everybody with a group. See
`docs/teamspeak-import.md`.

Everybody has an identity: a key pair that the client makes on the first start, without
an account. Servers know people by it, also after a change of the nickname. *Settings >
Identity* shows it and explains how to keep a copy and use it on another PC. The volume
of a user now belongs to the identity instead of the nickname.

The client updates itself: it looks for a new version at the start, asks, and replaces
itself while not connected. Updates are signed. The step from 0.1.0 to this version still
has to be done by hand.

The server has rights, built like those of TeamSpeak 3: server groups, channel groups,
rights of single users and channels, power against needed power, skip and negate. They
decide who may join, talk, kick, ban, move others, manage channels and change groups and
rights. The first start prints a one-time key for the first admin.

In the client a right-click on a user or channel offers what you may do: kick, ban, move,
choose groups, create, edit and delete channels. *Server > Groups and rights* shows what
each group may do, as switches or, under *Advanced*, with all numbers. The list of bans and
keys for new members are there as well. Being kicked has its own sound.

Channels can be inside of others and have a topic, a description, a password, a user limit
and a needed talk power. Temporary ones vanish when the last user leaves, and names
such as `[cspacer]Games` are shown as dividers like in TeamSpeak 3. Channels, groups,
rights and bans are stored in `voxden.db`. The channels from an existing
`voxden-server.toml` are taken over once; after that they are changed in the client.

VoxDen is free software now, under the GNU General Public License, version 3.

## 0.1.0 – 2026-12-20

First prototype: server and desktop client with channels, push to talk, voice
activation, mute, deafen, noise suppression and an echo test channel.

`start-server.sh` builds and starts the server as a Linux container.

The client has a classic layout: menu, tool bar, server tree, details, event log and
status bar, with a light and a dark theme. VoxDen has a logo.

Hotkeys can be chosen for push to talk, muting, the talk mode and changing the channel,
also as key combinations. They work on Linux (X11) too, and `build-linux.sh` builds the
Linux client.

The theme follows the operating system unless light or dark is chosen.

When the connection breaks or the server restarts, the client reconnects until it works
or the user cancels, and returns to the same channel. It never trusts a changed server
identity on its own.

Each user's volume can be set from 0 to 200 %.

A Stream Deck plugin offers all hotkey actions as keys that show the state.

Short sounds tell when you or others connect or disconnect, when the connection is lost or
fails, when you switch the channel or somebody joins or leaves yours, when you mute or
unmute, and when you talk while muted. Clicks for the start and end of talking are off at
first. *Settings > General* has a switch for each and a volume.
