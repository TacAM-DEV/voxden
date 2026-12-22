# Development

[← Back to the README](../README.md)

## Build and test

How to pick up and finish an issue together with others: [Contributing](../CONTRIBUTING.md).

Only Docker is needed; `dev.sh` runs a command in the toolchain container.

```
./check.sh                 # format, Clippy and all tests
./dev.sh cargo test -p voxden-server     # or only a part
./build-windows.sh         # dist/windows/voxden.exe and voxden-server.exe
./build-linux.sh           # dist/linux/voxden and voxden-server
./build-appimage.sh        # dist/linux/VoxDen-x86_64.AppImage (after build-linux.sh)
./build-installer.sh       # dist/windows/VoxDen-setup.exe (after build-windows.sh), with NSIS
./test-installer.sh        # installs it silently in Wine (for me, for everyone, update, self-update, removal) and checks it
./build-streamdeck.sh      # dist/streamdeck/VoxDen.streamDeckPlugin
./build-release.sh         # all downloads of a release into dist/release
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

GitHub Actions checks pull requests and builds releases; normal pushes start nothing. A release:

1. Version in `Cargo.toml`, `Cargo.lock` and `README.md`, the changelog and
   `release/notes-VERSION.md` in one commit; `./check.sh`, then push.
2. Push the tag `vVERSION` of that commit. GitHub tests, builds everything with
   `build-release.sh` and puts the files into a **draft** that only maintainers see. *Run
   workflow* on the *Release* workflow does the same as a trial, without a draft.
3. `release/sign.sh VERSION` loads the draft, signs `update.txt` and adds it.
4. Test the files, then publish the draft.

The update is signed with a key that is neither in the repository nor on GitHub, but only on the
maintainer's computer (`~/.config/voxden-release/update-key.pem`): with access to GitHub alone
nobody can send an update to the clients. `release/update-key.pub` is its public part. A
fork needs its own: delete the public part, run `release/new-update-key.sh` and change the
address in `crates/client/src/update.rs`. Running clients only see a release that is public,
not marked as a pre-release and has `update.txt` and both `voxden-*` programs.

## Texts of the client

The English text stands in the code, inside of `tr("…")`, or `tf("… {name}", &[&name])` with
placeholders; constants use `later("…")`. The German one belongs into `crates/client/src/german.rs`
with the same placeholders. A test names every text that is missing there or no longer used. The
server always sends English, and the client translates what it knows (`SERVER` in that file).
