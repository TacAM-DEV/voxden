**Sound packs.** Choose other sounds or a voice under *Settings > Sounds* and listen to each one there. Packs made for TeamSpeak 3 work as well: add a `.ts3_soundpack` file as it is, and those of a TeamSpeak 3 on the same PC are in the list already. Packs with texts are read aloud, for example with the name of the user who joined (on Linux this needs eSpeak NG). [How to use and make them](https://github.com/TacAM-DEV/voxden/blob/main/docs/client.md#sounds)

**Links to a server and channel.** A click on a `voxden://` link on a website, in an e-mail or in a message opens VoxDen, connects and joins the channel. *Copy link* in the menu of the server or a channel makes one. VoxDen asks before it connects to a server you do not know, and a link contains no password. The Windows setup registers the links; with the other downloads you switch them on under *Settings > General*. [How it works](https://github.com/TacAM-DEV/voxden/blob/main/docs/client.md#links-to-a-server-or-channel)

**A better protected API.** Whoever keeps sending wrong tokens is slowed down, and you can name the only addresses that may use the API. New tokens can end by themselves: after 1, 7 or 30 days or on a day of your choice. A new server asks on its first start whether you want the API, and you can switch it on and off later without a restart. [How it works, with examples](https://github.com/TacAM-DEV/voxden/blob/main/docs/api.md)

**Menus follow the mouse everywhere.** With one menu open, *Server* and *Permissions* now open as well when the mouse moves over them.

**Works with servers and clients of 0.2 to 0.11.** Sound packs and links need the new client, the protection of the API the new server, and tokens with an end both. Clients of 0.2 to 0.10.0 offer this update by themselves. The server makes a copy of its database before it changes it.

All changes are in the [changelog](https://github.com/TacAM-DEV/voxden/blob/main/CHANGELOG.md).
