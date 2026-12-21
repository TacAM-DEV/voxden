# Development

[← Back to the README](../README.md)

## Build and test

How to pick up and finish an issue together with others: [Contributing](../CONTRIBUTING.md).

Only Docker is needed; `dev.sh` runs a command in the toolchain container.

```
./dev.sh cargo test --workspace
./dev.sh cargo clippy --workspace --all-targets -- -D warnings
./build-windows.sh         # dist/windows/voxden.exe and voxden-server.exe
./build-linux.sh           # dist/linux/voxden and voxden-server
./build-appimage.sh        # dist/linux/VoxDen-x86_64.AppImage (after build-linux.sh)
./build-installer.sh       # dist/windows/VoxDen-setup.exe (after build-windows.sh), with NSIS
./test-installer.sh        # installs it silently in Wine (for me, for everyone, update, self-update, removal) and checks it
./build-streamdeck.sh      # dist/streamdeck/VoxDen.streamDeckPlugin
./build-release.sh         # tests, then packs all downloads into dist/release
```

`crates/core/tests/end_to_end.rs` runs real clients against a real server over localhost.
`cargo run -p voxden-core --example tone -- ADDRESS FINGERPRINT [PASSWORD] [NICK]` joins a
server and plays a tone, to test alone what others would hear.

`assets/render.sh` renders the PNG, the Windows icon and the plugin's icon after a change of
`assets/logo.svg`.

## Crates

| Crate | Content |
| --- | --- |
| `crates/proto` | Wire protocol: control messages and voice packets |
| `crates/server` | Server: users, channels, relaying voice (never decodes it) |
| `crates/core` | Client without window and sound card: connection, Opus, jitter buffer, mixing |
| `crates/client` | Desktop client: window (egui), sound cards (cpal), hotkeys |
| `crates/remote` | How other programs on the same PC control the client |
| `crates/streamdeck` | Stream Deck plugin; its manifest and images are in `streamdeck` |

## Protocol

Voice is Opus over QUIC. The connection to the server is always encrypted (TLS 1.3); the
server itself can read voice and messages, so this is not end-to-end encryption.

A new message goes to the end of its enum in `crates/proto` and raises `PROTOCOL`; released
messages never change, or older versions could not connect any more. How it all works, with
diagrams: [How the protocol works](protocol.md).

## Releases and the update key

`build-release.sh` signs the update with a key that is not in the repository
(`~/.config/voxden-release/update-key.pem`); `release/update-key.pub` is its public part. A
fork needs its own: delete the public part, run `release/new-update-key.sh` and change the
address in `crates/client/src/update.rs`. Running clients only see a release that is public,
not marked as a pre-release and has `update.txt` and both `voxden-*` programs.
