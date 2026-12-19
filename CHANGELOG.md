# Changelog

## 0.1.0 – unreleased

First prototype: server and desktop client with channels, push to talk, voice
activation, mute, deafen, noise suppression and an echo test channel.

`start-server.sh` builds and starts the server as a Linux container.

The client has a classic layout: menu, tool bar, server tree, details, event log and
status bar, with a light and a dark theme. VoxDen has a logo.

Hotkeys can be chosen for push to talk, muting, the talk mode and changing the channel,
also as key combinations. They work on Linux (X11) too, and `build-linux.sh` builds the
Linux client.

The theme follows the operating system unless light or dark is chosen.

When the connection breaks or the server restarts, the client reconnects until it works
or the user cancels, and returns to the same channel. It never trusts a changed server
identity on its own.

Each user's volume can be set from 0 to 200 %.

A Stream Deck plugin offers all hotkey actions as keys that show the state.

Short sounds tell when you or others connect, when you switch the channel and when
somebody joins or leaves yours (*Settings > General* turns them off).
