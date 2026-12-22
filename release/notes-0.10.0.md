**Control your server from outside.** Tournament tools, bots and websites can use the server over HTTP: read channels, groups and users, create and change channels, move, kick, mute and lock users, and follow what happens and what is written in channels. Admins make the tokens in the client under *Server > API tokens…*; a token may do what its server group may, and can be revoked at any time. The API is off until you switch it on, and every client shows when a program can read messages in channels. [How it works, with examples](https://github.com/TacAM-DEV/voxden/blob/main/docs/api.md)

**Mute a user for everybody.** Right-click a user: the server passes their voice on to nobody until somebody lifts it, also after they connect again. Over the API a muted user can be released for a set time, for example a coach during a timeout, and the server ends that by itself.

**Lock a user in a channel.** Also in the menu of a user and over the API: they cannot leave the channel, and connecting again leads back into it. Made for keeping two teams apart during a match.

**Graphs you can read.** Ping and packet loss in the connection details have a scale now. Loss is shown for every 5 seconds and direction in green, orange or red, so you see when it was bad and how bad.

**Works with servers and clients of 0.2 to 0.10.** Everything new here needs the new server; the API tokens and the new entries in the menu also need the new client. Clients of 0.2 to 0.9.1 offer this update by themselves. The server makes a copy of its database before it changes it.

All changes are in the [changelog](https://github.com/TacAM-DEV/voxden/blob/main/CHANGELOG.md).
