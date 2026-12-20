**Text messages, poking and being away.** Write to your channel, to single users or to the whole server, in tabs at the bottom of the window. Poke somebody who does not answer, and show the others that you are away. The rights of TeamSpeak 3 for messages and pokes work, also those of servers that were moved over earlier.

Messages are not stored anywhere. They are encrypted on their way to the server, which can read them, just like voice.

**Server and clients no longer have to be updated together.** This version also works with servers and clients of 0.2; only the new features need 0.3.0 on both sides. Clients with 0.2 offer this update by themselves.

**For the server:** at the first start it adds the new rights to your groups and keeps a copy of the old data as `voxden-before-0.3.0-….db`. A server of 0.2 cannot read the new data; to go back, use that copy.

All changes are in the [changelog](https://github.com/zGLados/voxden/blob/main/CHANGELOG.md).
