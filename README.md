![Groovify — A lightweight native Spotify player for Windows and macOS](docs/images/groovify.svg)

# Groovify

Groovify is a native Spotify player for Windows and macOS, written in Rust with [GPUI](https://gpui.rs). It has a home page, your liked songs, playlists, albums, search and a player that also controls your phone and speakers. There are no podcasts and no browser engine.

[Download](#download) · [Sign in](#sign-in) · [Shortcuts](#shortcuts) · [How it works](#how-it-works) · [Build from source](#build-from-source) · [Limitations](#limitations)

[![Groovify playing a song from Liked Songs, with playlists on the left and the player at the bottom](docs/images/app.png)](docs/images/app.png)

The accent color follows the cover of the current song. The screenshot shows the demo mode with made-up music.

## Download

Get the [latest release](https://github.com/mvriu5/groovify/releases/latest):

| | Installer | Portable |
| --- | --- | --- |
| Windows x64 | `Groovify-Windows-X64-Setup.exe` | `Groovify-Windows-X64.zip` |
| macOS, Apple silicon | `Groovify-macOS-ARM64.pkg` | `Groovify-macOS-ARM64.zip` |

The builds are not signed by a verified publisher, so your system warns you the first time:

- **Windows:** select **More info**, then **Run anyway**.
- **macOS:** try to open the file once, then go to **System Settings → Privacy & Security** and select **Open Anyway**.

## Sign in

You need **Spotify Premium** and the Client ID of your own Spotify app:

1. Open the [Spotify dashboard](https://developer.spotify.com/dashboard) and create an app with **Web API** enabled.
2. Add `http://127.0.0.1:8989/login` as a redirect URI.
3. Paste the Client ID into Groovify, select **Connect** and approve the access in your browser.

## Play music

Groovify controls Spotify, the sound comes from a Spotify device. Choose one with the devices button at the bottom right:

- **The Spotify app** on your phone, computer or speaker. It has to be open, and there is nothing to set up.
- **Groovify itself**, with no Spotify app running. For this it uses [Soloist](https://developer.spotify.com/documentation/soloist), Spotify's own playback service, and starts and stops it for you.

To play through Groovify itself, set it up once:

1. Create a key at [developer.spotify.com/dashboard/soloist](https://developer.spotify.com/dashboard/soloist).
2. In Groovify, open the settings, paste the key under **This PC** (**This Mac** on macOS) and select **Set up**. Groovify downloads Soloist from Spotify.
3. Open the Spotify app on the same computer and choose **Groovify** as the device.

When no Spotify session is active, Groovify shows the last song and its cover from the local cache or your Spotify listening history. Press Play to start that song from the beginning.

### Where your data is stored

The Spotify sign-in is kept in Windows Credential Manager or the macOS keychain. Everything else is in `~/.groovify`, including settings, a cache of your lists, covers and last song, and Soloist with its key.

## Shortcuts

On macOS, use ⌘ instead of Ctrl and F for full screen.

| Key | Action |
| --- | --- |
| Space | Play or pause |
| Ctrl + K or Ctrl + F | Search |
| Ctrl + ← / → | Previous or next song |
| Ctrl + ↑ / ↓ | Volume up or down |
| F11 or F | Show the cover in full screen |
| Esc | Clear the search, close a menu or leave full screen |

Media keys and the media controls of your system are supported. Double-click a song to play it, right-click it for more.

## How it works

| File | Purpose |
| --- | --- |
| [ui.rs](src/ui.rs), [ui/](src/ui) | Interface |
| [backend.rs](src/backend.rs) | Connects the interface, the library and playback |
| [library.rs](src/library.rs), [cache.rs](src/cache.rs) | Loads lists and searches, keeps them on disk |
| [api.rs](src/api.rs), [auth.rs](src/auth.rs) | Spotify Web API and OAuth with PKCE |
| [playback.rs](src/playback.rs), [soloist.rs](src/soloist.rs) | Controls Spotify devices and Soloist |
| [platform.rs](src/platform.rs) | Differences between Windows and macOS |
| [place.rs](src/place.rs) | Remembers where the window was |
| [demo.rs](src/demo.rs) | Made-up data for `--demo` |

Lists open from the cache first and are then compared with Spotify. An unchanged playlist needs no request at all.

## Build from source

You need stable Rust. On Windows, also install Visual Studio Build Tools with Desktop development with C++. On macOS, install the Xcode command line tools.

```sh
git clone https://github.com/mvriu5/groovify.git
cd groovify
cargo run --release
```

To look around without a Spotify account, start the demo with `cargo run --release -- --demo`. Run the tests with `cargo test`.

A pushed tag such as `v0.1.0` builds, tests and publishes a release.

## Limitations

- The interface is available in English only.
- There is no queue view and no lyrics.
- Each Soloist version runs for 90 days. Groovify downloads a new one when it expires.

Groovify is an independent project and is not affiliated with Spotify. Soloist is not part of this repository and is subject to the Spotify terms.
