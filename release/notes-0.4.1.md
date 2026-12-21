**Installer for Windows.** `VoxDen-0.4.1-setup.exe` installs VoxDen for you only, without administrator rights, with shortcuts and an entry under *Apps* to remove it. VoxDen still updates itself.

**Takes over your TeamSpeak 3 settings.** If TeamSpeak 3 is installed, the installer takes over your nickname, microphone, speakers, push to talk or voice activation, noise suppression and volumes. You can turn it off; it never changes TeamSpeak.

**Connect with the name of your website.** `tac.am` instead of `voice.tac.am`: the client looks for an SRV record `_voxden._udp`, as TeamSpeak does with `_ts3._udp`. [How to set it up](https://github.com/zGLados/voxden/blob/main/docs/server.md#a-name-for-your-server).

**Update your server.** A connection attempt with a forged sender made the server send 2.7 times as much to that address, the problem TeamSpeak 3 servers have. Now it answers with one small packet until the sender proves the address is its own, and forged attempts no longer keep others from logging in.

**Works with servers and clients of 0.2, 0.3 and 0.4**, so they can be updated one after the other. Clients of 0.2 to 0.4 offer this update by themselves.

All changes are in the [changelog](https://github.com/zGLados/voxden/blob/main/CHANGELOG.md).
