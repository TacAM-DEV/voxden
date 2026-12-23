# Groups and rights

[← Back to the README](../README.md)

The rights work like those of TeamSpeak 3 and have the same names, so a server taken over
from there keeps them as they were: [Move from TeamSpeak 3](teamspeak-import.md).

<img src="images/rights.png" alt="The window Permissions on Server Groups: the group Admin with its icon, order and name in the list, and the switches of what it may do" width="820">

## Groups

- **Server groups** count on the whole server, and a user can be in several. New servers
  have *Guest* (everybody without another group), *Member* and *Admin*.
- **Channel groups** count in one channel and the channels inside of it. Who creates a
  channel is *Channel Admin* there.
- Single users and channels can have rights of their own.

## How a right is worked out

- A right is a switch (`b_...`) or a number (`i_...`). To kick somebody, for example, your
  kick power has to be at least as high as the power that user's groups ask for.
- Later layers override earlier ones: server groups, user, channel, channel group, user in
  this channel. *Skip* protects a value from the channel and its groups; *negate* makes the
  lowest value of several server groups count instead of the highest.

## Where to change them

Everything is done in the client: right-click a channel or a user (*Rights…*), or use the
menu *Permissions*. As in TeamSpeak 3 it has five areas, which are also tabs at the top of
the window: *Server Groups*, *Client Permissions*, *Channel Permissions*, *Channel Groups* and
*Channel Client Permissions* (a user in one channel). You only see what you may do.

For a group the window shows its icon, its order among the other groups and whether its name
shows before or after the nickname of its members (see below). *Simple* shows switches such
as *Kick from the server*. *TeamSpeak 3* shows every right with its number, skip, negate and
grant, in the categories of TeamSpeak 3; *Granted only* leaves out what is not set. The
client remembers which of the two you used. Single users and channels always show the
TeamSpeak 3 view.

<img src="images/permissions.png" alt="The group Admin in the TeamSpeak 3 view with Granted only: the categories Global and Virtual Server with their rights, each with value, skip, negate and grant" width="820">

*Server > Members* lists everybody with a group or rights of their own, also while they are
away, and makes a one-time key for one of them: for somebody who lost their identity, the key
gives a new identity all their groups and rights. It needs the right to make keys
(`b_virtualserver_token_add`), and a key never gives more than its maker could give by hand.
There you also change their server groups (*Groups*) and ban them (*Ban…*), also while they
are away, with the same rights as for somebody connected. A ban there holds their identity
only, as the server knows the address only while they are connected; members whose groups
ignore bans cannot be banned, as the ban would do nothing. Both need a server of VoxDen 0.7 or
newer.

![Server > Members with the groups of a member who is away](images/members.png)

## Rights for single features

- **Profile pictures and connection details:** everybody may have a picture and see the
  details; admins also remove pictures of others and see IP addresses.
- **Picture of the server:** `b_virtualserver_modify_hostbanner`, as in TeamSpeak 3. New and
  updated servers give it to *Admin*.
- **Icons and names of groups:** as in TeamSpeak 3 these are rights of the group:
  `i_icon_id` (the icon next to the names of its members), `i_group_sort_id` (lower comes
  first) and `i_group_show_name_in_tree` (1: the group name before the nickname, 2: after it).
  Set them at the top of the group in *Permissions*. The icons 100, 200, 300, 500 and 600 are
  pictures of the client; *Add an icon…* there takes PNG files of up to 64 × 64 pixels and
  8 KB, which the server keeps, at most 100. Adding and removing them needs `b_icon_manage`. New servers show a red shield by *Admin*. Needs a server of VoxDen 0.9 or
  newer.
- **Messages and pokes:** switches for writing to the channel (everybody) and to the whole
  server (*Admin*), and a power for writing to single users and for poking them. Equal power
  is enough there, so without any numbers everybody reaches everybody; -1 takes it away.
- **Mute for everybody:** only programs can do it, over the [API](api.md), for example for coaches
  in tournaments. The server passes the voice of that user on to nobody until the mute is lifted,
  also after they connect again. The token needs `i_client_mute_power`, at least as high as the
  `i_client_needed_mute_power` of the user; new and updated servers give it to *Admin*. If a program
  left somebody muted, whoever has this right can lift it: right-click the user.
- **Lock in a channel:** right-click a user. They cannot leave the channel, and connecting again
  leads back into it, until somebody lifts the lock. It needs the power to move that user.
- **Programs:** `b_api_token_manage` is for making and revoking API tokens. With
  `b_api_channel_textmessage_read` the tokens of a group can read messages in channels. These
  rights and the two for muting are VoxDen's own, TeamSpeak 3 does not have them.
- **Bans** hold the identity and, if wanted, the IP address. Anybody can make a new identity,
  so against strangers set a server password as well.
