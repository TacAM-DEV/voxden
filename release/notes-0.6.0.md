**Harder to guess the server password.** After 10 wrong passwords in 10 minutes an address has to wait 10 minutes, even with the right password. Members, whom the server knows by their key, are not held by this, so nobody else at their address can lock them out.

**Users per address.** At most 8 users at a time can be connected from one address, for example several people behind one router. Change it with `max_users_per_address` in `voxden-server.toml` (0 = no limit). With IPv6 a whole /64 network counts as one address.

**How the protocol works.** A new page explains connecting, voice and messages with diagrams, and what protects a VoxDen server against misuse: [docs/protocol.md](https://github.com/TacAM-DEV/voxden/blob/main/docs/protocol.md).

**New home.** VoxDen now lives at [TacAM-DEV/voxden](https://github.com/TacAM-DEV/voxden). Older clients still find this update through GitHub's redirect.

**Works with servers and clients of 0.2 to 0.6**, so they can be updated one after the other. Older clients hear the new reasons as "the server is full" or as a ban for some minutes. Clients of 0.2 to 0.5 offer this update by themselves.

All changes are in the [changelog](https://github.com/TacAM-DEV/voxden/blob/main/CHANGELOG.md).
