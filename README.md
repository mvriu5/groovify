![Groovify — A lightweight native Spotify player for Windows](docs/images/groovify.svg)

# Groovify

Groovify is a native Spotify player for Windows, written in Rust with [GPUI](https://gpui.rs). It has your liked songs, playlists, albums, search and a player. There is no home feed, no podcasts and no browser engine.

[Quick start](#quick-start) · [Sign in](#sign-in) · [Shortcuts](#shortcuts) · [How it works](#how-it-works) · [Limitations](#limitations)

[![Groovify playing a song from Liked Songs, with playlists on the left and the player at the bottom](docs/images/app.png)](docs/images/app.png)

The accent color follows the cover of the current song. The screenshot shows the demo mode with made-up music.

## Quick start

Use Windows 11, stable Rust with the MSVC toolchain, and Visual Studio Build Tools with Desktop development with C++.

```powershell
git clone https://github.com/mvriu5/groovify.git
cd groovify
cargo run --release
```

To look around without a Spotify account, start the demo:

```powershell
cargo run --release -- --demo
```

## Sign in

Playback needs **Spotify Premium**. You also need the Client ID of your own Spotify app:

1. Open the [Spotify dashboard](https://developer.spotify.com/dashboard) and create an app with **Web API** enabled.
2. Add `http://127.0.0.1:8989/login` as a redirect URI.
3. Paste the Client ID into Groovify and select **Verbinden**.

Your browser asks for two approvals in a row. The first gives your app access to your library. The second lets [librespot](https://github.com/librespot-org/librespot) play music on this computer.

Sign-in tokens are kept in Windows Credential Manager. The Client ID, a device ID and the volume are stored in `~/.groovify/config.json`.

## Shortcuts

| Key | Action |
| --- | --- |
| Space | Play or pause |
| Ctrl + K or Ctrl + F | Search |
| Ctrl + ← / → | Previous or next song |
| Ctrl + ↑ / ↓ | Volume up or down |
| Esc | Leave the search field |

Media keys and the Windows media overlay are supported. Double-click a song to play it.

## How it works

| File | Purpose |
| --- | --- |
| [ui.rs](src/ui.rs), [input.rs](src/input.rs), [theme.rs](src/theme.rs) | Interface |
| [backend.rs](src/backend.rs) | Connects the interface, the Web API and playback |
| [api.rs](src/api.rs), [auth.rs](src/auth.rs) | Spotify Web API and OAuth with PKCE |
| [player.rs](src/player.rs) | Playback and Spotify Connect through librespot |
| [color.rs](src/color.rs) | Accent color from the album cover |
| [demo.rs](src/demo.rs) | Made-up data for `--demo` |

Spotify's Web API no longer returns the songs of playlists you don't own, so Groovify loads those through librespot.

Run the tests with `cargo test`. `Cargo.lock` pins `vergen` to 9.0.6 because librespot 0.8 does not build with newer versions. If `cargo update` breaks the build, run `cargo update -p vergen --precise 9.0.6`.

## Limitations

- The interface is in German.
- Playlists are read-only. You can add the current song to your liked songs or remove it.
- There is no queue view, no lyrics and no device picker. Groovify appears as a Spotify Connect device, so you can control it from your phone.

Groovify is an independent project and is not affiliated with Spotify. It relies on librespot, an unofficial client, so use it at your own risk.
