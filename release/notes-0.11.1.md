**The sounds of TeamSpeak from the start.** If TeamSpeak 3 is installed on the same PC, VoxDen uses the sound pack chosen there, unless you have chosen one yourself. It copies the packs into its own folder at the first start, so they stay when TeamSpeak is removed. With only TeamSpeak 6 on the PC, it takes the sounds of that one. [More about sounds](https://github.com/TacAM-DEV/voxden/blob/main/docs/client.md#sounds)

**Quieter on full servers.** Users who connect or disconnect in other channels make no sound any more. You can switch it on again under *Settings > Sounds*; your own channel is heard as before.

**You notice when you are muted for everybody.** For example as a coach during a match: you hear when you are muted, when you may talk for a while and when that time is over. Meanwhile the microphone button and *Hold to talk* are greyed out, and you get a warning if you talk anyway.

**Just talk.** A new VoxDen starts with voice activation instead of push to talk. If you use VoxDen already, your mode stays; *Settings > Voice* changes it.

**Only programs mute others for everybody now,** over the [API](https://github.com/TacAM-DEV/voxden/blob/main/docs/api.md). It is gone from the menu of a user, and the server refuses it from older clients. Admins can still lift such a mute in the client.

**Works with servers and clients of 0.2 to 0.11.** The sounds and hints need the new client; that only programs can mute for everybody needs the new server. Clients of 0.2 to 0.11.0 offer this update by themselves.

All changes are in the [changelog](https://github.com/TacAM-DEV/voxden/blob/main/CHANGELOG.md).
