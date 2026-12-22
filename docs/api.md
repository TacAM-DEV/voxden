# Control the server from outside (API)

[← Back to the README](../README.md)

- [Switch it on](#switch-it-on)
- [Only for certain addresses](#only-for-certain-addresses)
- [Make a token](#make-a-token)
- [Coaches in tournaments: heard only during a timeout](#coaches-in-tournaments-heard-only-during-a-timeout)
- [Keep teams in their channels](#keep-teams-in-their-channels)
- [Requests](#requests)
- [Events](#events)
- [Security](#security)

Bots, websites and tournament tools can control a VoxDen server over HTTP with JSON, without
being a client. The API is part of the server; nothing else has to be installed. It needs a
server and, for making tokens, a client of VoxDen 0.10 or newer.

## Switch it on

The API is off by default. On its first start in a terminal the server asks whether you want it;
as a service it does not ask, there `voxden-server --api` switches it on at the first start.

**Change it at any time** in `voxden-server.toml`. The server notices it within seconds, without a
restart and without anybody leaving their conversation; its log says what it did (before 0.11 a restart is needed):

```toml
api = "127.0.0.1:9991"
```

Without this line, or with a `#` in front of it, the API is off. With it, programs on the same
computer can use it at `http://127.0.0.1:9991/api/v1`.

**In Docker** `./start-server.sh` asks before the first start. To switch it on later, set
`api = "0.0.0.0:9991"` in the configuration (inside the container it has to listen on all
addresses) and pass the port on in a file `docker-compose.override.yml`, for this computer only:

```yaml
services:
  voxden:
    ports:
      - "127.0.0.1:9991:9991"
```

`docker compose up -d` then starts the container anew with this port.

**From another computer:** the API has no encryption of its own, so never open its port to the
internet. Put a reverse proxy with HTTPS in front of it (Caddy, nginx) or use a VPN or an SSH
tunnel. For Caddy this is enough:

```
voice-api.example.org {
    reverse_proxy 127.0.0.1:9991
}
```

## Only for certain addresses

If only your tournament tool uses the API, let nobody else in, not even with a valid token:

```toml
api_allow = ["203.0.113.7", "2001:db8::/64"]
```

This needs a server of 0.11 or newer; an older one does not start with a line it does not know.
Without this line everybody with a token may use it. A mistake in the list never opens the API:
the server does not start with it, and one that is running goes on as before and says so in its
log. As soon as there is a list, also programs on the same computer need to be on it
(`127.0.0.1`).

**Behind a reverse proxy** every request comes from the proxy, so it has to tell who is asking, in
the header `X-Forwarded-For`. Caddy does that by itself, nginx needs
`proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`. The server believes only proxies
on the same computer. For another one, or for a server in Docker, name it, for example Docker's
own networks:

```toml
api_proxy = ["172.16.0.0/12"]
```

## Make a token

In the client: *Server > API tokens…*, enter a name for the program, choose a group, *Create
token*. The token is shown **once**. *Revoke* ends the access at once.

A token has no end unless you choose one: 1, 7 or 30 days, or until the end of a day, written like
`2026-12-31`. After that it is like a revoked one: requests get a 401 and its event streams end.
The list still shows it as *ended* until you revoke it. An end cannot be moved; make a new token
instead. This needs a server and a client of 0.11 or newer. What a token has set, such as mutes
and locks, stays when it ends.

<img src="images/api-tokens.png" alt="The window API tokens: name, group and end for a new token, the token just made, shown only once, and the list of tokens with their end, one of them ended, and a button to revoke each" width="600">

A token may do exactly what a member of its group may do. Best make a group of its own for each
kind of program (*Permissions > Server Groups*), for example *Tournament* with *Move users*,
*Mute users for everybody* and *Create permanent channels*. A token of the default group *Guest*
can only read, which is enough for a website that shows who is online.

Making tokens needs the right `b_api_token_manage` and enough power to put users into that group;
new and updated servers give it to *Admin*.

## Coaches in tournaments: heard only during a timeout

Mute the coach at the start of the match and **release** them for each timeout:

```sh
API=http://127.0.0.1:9991/api/v1
AUTH="Authorization: Bearer $TOKEN"
COACH=5f0c…   # the uid of the coach, 64 characters

# Match begins: nobody hears the coach.
curl -X PUT "$API/mutes/$COACH" -H "$AUTH" -d '{"reason": "Match is live"}'

# Timeout: the coach may talk for 30 seconds.
curl -X PUT "$API/mutes/$COACH/release" -H "$AUTH" -d '{"seconds": 30}'

# The round goes on earlier: end it now.
curl -X DELETE "$API/mutes/$COACH/release" -H "$AUTH"

# Match over.
curl -X DELETE "$API/mutes/$COACH" -H "$AUTH"
```

- **The server ends the release by itself.** If your program crashes during a timeout, the coach
  is still muted again when the time is up. Do not lift the mute for a timeout.
- **The server drops the voice**, so a changed client does not help. The mute belongs to the
  identity: it stays after connecting again, with another name, in every channel and after a
  restart of the server, which also ends a release.
- It can be set before the coach is connected.
- **The coach sees the `reason`** in a window like that of a poke and at the greyed-out microphone.
  The window also tells when a timeout begins, when it is over and when the mute ends. The other
  users do not get the reason. This needs a server and a client of 0.12 or newer.
- **Another identity is another person.** Anybody can make a new one. So give the team channels a
  password or a needed talk power, and let your program check who is in there (see
  [Events](#events)).
- A mute stops voice only. A coach can still write messages, and VoxDen cannot see other programs.
- To find out which user is which player, let them write a code from your website into the channel
  and read it from the events: a `message` has the `uid` of its sender.

## Keep teams in their channels

Lock every player in the channel of their team when the match begins:

```sh
# Moves the player there, if they are somewhere else, and keeps them there.
curl -X PUT "$API/locks/$PLAYER" -H "$AUTH" -d '{"channel": 12}'

# Match over.
curl -X DELETE "$API/locks/$PLAYER" -H "$AUTH"
```

- A locked player cannot switch channels, and nobody can move or kick them into another one until
  the lock is lifted. To change their channel, send another `PUT`.
- The lock belongs to the identity: whoever connects again is back in the team channel at once.
  It can be set before the player is connected.
- With `seconds` the lock ends by itself, so that nobody stays locked if your program crashes.
  Without it, it lasts until it is lifted or the channel is deleted.
- **It keeps players in, not others out.** Give the team channels a password, so that nobody
  without a lock gets in; locked players do not need it.
- Locked players can still write messages to and poke users in other channels.
- It needs the same right as moving users. In the client: right-click a user, *Lock in this
  channel*.

## Requests

Every request needs the header `Authorization: Bearer <token>`. Bodies and answers are JSON.

| Request | Body | Does |
| --- | --- | --- |
| `GET /server` | | name, version, number of users |
| `GET /channels`, `GET /channels/{id}` | | all channels in the order of the client, or one |
| `POST /channels` | `name`, and if wanted `parent`, `after`, `topic`, `description`, `password`, `max_users`, `needed_talk_power`, `default` | creates a permanent channel and answers with it |
| `PATCH /channels/{id}` | the same, only what should change | changes a channel; `password: ""` removes the password |
| `DELETE /channels/{id}` | | deletes it with the channels inside |
| `GET /groups` | | server and channel groups |
| `GET /users`, `GET /users/{id}` | | who is connected, with channel, groups and status |
| `POST /users/{id}/move` | `channel` | moves a user, also into a channel with a password |
| `POST /users/{id}/kick` | `from`: `"channel"` or `"server"`, `reason` | kicks a user |
| `GET /mutes` | | who is muted for everybody |
| `PUT /mutes/{uid}` | `reason`, `seconds` (without: until it is lifted) | mutes; also ends a release |
| `DELETE /mutes/{uid}` | | lifts the mute |
| `PUT /mutes/{uid}/release` | `seconds`, 1 to 3600 | lets a muted user talk for this long from now |
| `DELETE /mutes/{uid}/release` | | ends it early |
| `GET /locks` | | who is locked in which channel |
| `PUT /locks/{uid}` | `channel`, `seconds` (without: until it is lifted) | moves a user into the channel and keeps them there |
| `DELETE /locks/{uid}` | | lifts the lock |
| `GET /events` | | what happens, see below |

`id` is the number of a connection and changes with every connection; `uid` is the identity and
stays. `after` is the id of the channel above it on the same level, 0 = first; without it a new
channel comes last.

A user looks like this:

```json
{
  "id": 7, "uid": "5f0c…", "nick": "Coach", "channel": 12,
  "microphone_muted": false, "speakers_muted": false,
  "can_talk": false, "server_muted": true, "locked": true, "away": null,
  "groups": [4], "channel_group": null, "connected_seconds": 312
}
```

`can_talk` says whether the user can be heard right now, `server_muted` whether there is a mute,
also while they are released. `groups` is empty for those who are only in the default group.

| Answer | Means |
| --- | --- |
| 200, 201, 204 | done; 204 has no body |
| 400 | the request makes no sense, for example a wrong field |
| 401 | no token, or a wrong, revoked or ended one |
| 403 | the group of the token may not do that, or `api_allow` does not name your address |
| 404 | there is no such channel, user or mute |
| 409 | not possible right now, for example a full channel or a locked user |
| 429 | too many requests: 20 per second, 100 at once; without a valid token 10, then one every 6 seconds |

Errors say why: `{"error": "…"}`.

## Events

`GET /events` stays open and sends what happens as
[server-sent events](https://developer.mozilla.org/docs/Web/API/Server-sent_events), so that a
program does not have to ask again and again:

```sh
curl -N "$API/events" -H "$AUTH"
```

| Event | Data |
| --- | --- |
| `snapshot` | `channels`, `groups`, `users`, `mutes`, `locks`: how things are now. Always first, and again if the program was too slow to follow |
| `user_joined`, `user_changed` | `user` |
| `user_moved` | `user`, `by`, `kicked` (the reason, if it was a kick) |
| `user_left` | `user`, `why` (`left`, `kicked`, `banned`), `by`, `reason` |
| `channels_changed`, `groups_changed`, `mutes_changed`, `locks_changed` | the whole new list |
| `message` | `channel`, `from` (`id`, `uid`, `nick`), `text`, `at` (seconds since 1970) |

**Messages** are those written in channels, and only with the right
`b_api_channel_textmessage_read` (*Tokens of this group read messages in channels*). The server
does not store messages, so only what is written while the stream is open can be read. Messages
between two users and to the whole server are never sent. While there is a token that can read
messages, every client shows a line about it in the tab of its channel.

If the connection breaks, connect again; the snapshot brings the program up to date.

## Security

- Whoever has a token can do on your server what its group can. Keep it out of websites, public
  code and chats. The server stores only a hash of it.
- Without a valid token the API answers nothing but an error. Who tries again and again is slowed
  down by address (IPv6: by /64 network); a valid token always gets through. One address can have
  32 connections at a time, all together 256; those of a reverse proxy are not counted by address.
- This does not stop a flood from very many addresses. If you can, name the allowed ones, best also
  in the firewall or the reverse proxy.
- The log of the server names the token for every change, and who made or revoked one.
- A token keeps working when the admin who made it loses their rights: revoke it if needed.
- Give a token for a test or a tournament an end, so that a forgotten one is of no use to anybody.
- When its group is deleted, a token has only the rights of the default group left.
- A TeamSpeak 3 import replaces all groups and so revokes all tokens.
