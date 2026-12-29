![Groovify — A lightweight native Spotify player for Windows](docs/images/groovify.svg)

# Groovify

Groovify is a native Spotify player for Windows, written in Rust with [GPUI](https://gpui.rs). It has a home page, your liked songs, playlists, albums, search and a player that also controls your phone and speakers. There are no podcasts and no browser engine.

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

You need **Spotify Premium** and the Client ID of your own Spotify app:

1. Open the [Spotify dashboard](https://developer.spotify.com/dashboard) and create an app with **Web API** enabled.
2. Add `http://127.0.0.1:8989/login` as a redirect URI.
3. Paste the Client ID into Groovify, select **Verbinden** and approve the access in your browser.

You can now browse your library and control Spotify on any other device.

### Play music on this PC

Groovify plays through [Soloist](https://developer.spotify.com/documentation/soloist), Spotify's own playback service. Set it up once:

1. Create a key at [developer.spotify.com/dashboard/soloist](https://developer.spotify.com/dashboard/soloist).
2. In Groovify, open the settings, paste the key under **Dieser PC** and select **Einrichten**. Groovify downloads Soloist from Spotify.
3. Open the Spotify app on your phone or PC and choose **Groovify** as the device.

### Where your data is stored

The Spotify sign-in is kept in Windows Credential Manager. Everything else is in `~/.groovify`: settings, a cache of your lists and covers, and Soloist with its key.

## Shortcuts

| Key | Action |
| --- | --- |
| Space | Play or pause |
| Ctrl + K or Ctrl + F | Search |
| Ctrl + ← / → | Previous or next song |
| Ctrl + ↑ / ↓ | Volume up or down |
| F11 or F | Show the cover in full screen |
| Esc | Clear the search, close a menu or leave full screen |

Media keys and the Windows media overlay are supported. Double-click a song to play it, right-click it for more.

## How it works

| File | Purpose |
| --- | --- |
| [ui.rs](src/ui.rs), [ui/](src/ui) | Interface |
| [backend.rs](src/backend.rs) | Connects the interface, the library and playback |
| [library.rs](src/library.rs), [cache.rs](src/cache.rs) | Loads lists and searches, keeps them on disk |
| [api.rs](src/api.rs), [auth.rs](src/auth.rs) | Spotify Web API and OAuth with PKCE |
| [playback.rs](src/playback.rs), [soloist.rs](src/soloist.rs) | Controls Spotify devices and Soloist |
| [demo.rs](src/demo.rs) | Made-up data for `--demo` |

Lists open from the cache first and are then compared with Spotify. An unchanged playlist needs no request at all.

Run the tests with `cargo test`.

## Limitations

- The interface is in German.
- There is no queue view and no lyrics.
- Each Soloist version runs for 90 days. Groovify downloads a new one when it expires.

Groovify is an independent project and is not affiliated with Spotify. Soloist is not part of this repository and is subject to the Spotify terms.
