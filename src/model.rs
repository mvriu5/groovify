//! Types shared by the UI and backend.

use gpui::SharedString;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub uri: SharedString,
    pub name: SharedString,
    pub artists: SharedString,
    pub album: SharedString,
    pub album_id: SharedString,
    pub cover: SharedString,
    pub duration_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: SharedString,
    pub name: SharedString,
    pub owner: SharedString,
    /// Only owned playlists are editable.
    pub own: bool,
    /// Cache key that changes with each content update.
    pub snapshot: SharedString,
    pub total: u32,
    pub cover: SharedString,
    pub cover_large: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Album {
    pub id: SharedString,
    pub name: SharedString,
    pub artists: SharedString,
    pub cover: SharedString,
    pub cover_large: SharedString,
}

/// Current main view.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Home,
    Liked,
    Playlist(Playlist),
    Album(Album),
    Search(SharedString),
    Settings,
}

impl View {
    /// Canonical list identifier for comparison with the playback context.
    pub fn context(&self) -> Option<String> {
        match self {
            View::Liked => Some(COLLECTION.into()),
            View::Playlist(playlist) => Some(format!("spotify:playlist:{}", playlist.id)),
            View::Album(album) => Some(format!("spotify:album:{}", album.id)),
            View::Home | View::Search(_) | View::Settings => None,
        }
    }
}

/// Spotify sometimes includes the user ID in Liked Songs URIs.
pub const COLLECTION: &str = "spotify:collection";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DeviceKind {
    #[default]
    Computer,
    Phone,
    Speaker,
    Tv,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: SharedString,
    pub kind: DeviceKind,
    pub active: bool,
    /// Local Soloist instance launched by Groovify.
    pub local: bool,
    /// Does not accept commands.
    pub restricted: bool,
    /// `None` means remote volume control is unavailable.
    pub volume: Option<f32>,
}

/// Local playback state (Spotify Soloist).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Soloist {
    /// No key stored yet.
    #[default]
    Off,
    /// Downloading or starting. The message describes the current step.
    Working(SharedString),
    /// Running, but the user must select device `name` once in Spotify.
    NeedsPairing { name: SharedString },
    Ready,
    Failed(SharedString),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Normalization {
    Off,
    Quiet,
    #[default]
    Normal,
    Loud,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum StartView {
    #[default]
    Home,
    Liked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub start: StartView,
    /// `None` follows the cover accent.
    pub accent: Option<u32>,
    pub compact: bool,
    /// Animated colors in full screen.
    pub motion: bool,
    pub normalization: Normalization,
}

impl Default for Settings {
    fn default() -> Self {
        Self { start: StartView::Home, accent: None, compact: false, motion: true, normalization: Normalization::Normal }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Home {
    pub recent: Vec<Track>,
    pub top: Vec<Track>,
}

/// Omit `Debug` because setup includes the Soloist key.
pub enum Command {
    Login { client_id: String },
    CancelLogin,
    Logout,
    SaveSettings(Settings),
    ClearCache,

    /// Use `ticket` to discard stale responses.
    Open { ticket: u64, view: View },
    /// Prefetch on hover without sending a response.
    Prefetch(View),
    /// Create a playlist populated with `uris`.
    CreatePlaylist { name: String, uris: Vec<String> },
    RenamePlaylist { id: String, name: String },
    /// Remove the playlist from the library.
    DeletePlaylist { id: String },
    AddToPlaylist { id: String, uris: Vec<String> },
    RemoveFromPlaylist { id: String, uri: String },
    Like { uri: String, liked: bool },
    CheckLiked(String),

    // Playback commands follow. See `is_playback`.
    Play {
        view: View,
        /// All loaded tracks in view order.
        uris: Vec<String>,
        track: Option<String>,
        shuffle: bool,
        repeat: Repeat,
    },
    Resume,
    Pause,
    Next,
    Previous,
    Seek(u32),
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
    AddToQueue(String),
    /// Refresh devices and reply with `Event::Devices`.
    RefreshDevices,
    Transfer { device: String },
    /// Store the key, download Soloist and start it.
    SetupSoloist { key: String },
    /// Stop Soloist and delete the key.
    RemoveSoloist,
}

impl Command {
    pub fn is_playback(&self) -> bool {
        use Command::*;
        matches!(
            self,
            Play { .. } | Resume | Pause | Next | Previous | Seek(_) | Volume(_) | Shuffle(_) | Repeat(_)
                | AddToQueue(_) | RefreshDevices | Transfer { .. } | SetupSoloist { .. } | RemoveSoloist
        )
    }
}

#[derive(Debug)]
pub enum Event {
    LoginRequired { client_id: String, error: Option<String> },
    LoggedIn { name: SharedString },
    Settings(Settings),
    Playlists(Vec<Playlist>),
    Albums(Vec<Album>),
    Home(Home),
    /// Replace everything from `start` onward so fresh data can follow cached results.
    Tracks { ticket: u64, start: usize, tracks: Vec<Track>, total: Option<usize>, done: bool },
    Found { ticket: u64, albums: Vec<Album>, playlists: Vec<Playlist> },
    LoadFailed { ticket: u64, message: String },
    /// Open the newly created playlist.
    PlaylistCreated(Playlist),
    /// Reload the open view after a content or name change.
    PlaylistChanged { id: String },

    /// `None` means no device is playing.
    NowPlaying(Option<Track>),
    /// Playback source comparable to [`View::context`]. `None` means no list.
    Context(Option<String>),
    Playing { position_ms: u32 },
    Paused { position_ms: u32 },
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
    Devices(Vec<Device>),
    Soloist(Soloist),
    /// Open the device picker when playback has no target.
    NeedsDevice,

    Liked { uri: String, liked: bool },
    /// `palette` holds up to four vivid cover colors for full screen.
    Accent { cover: SharedString, rgb: u32, palette: Vec<u32> },
    Notice(String),
}

/// Spotify encodes album art dimensions in the URL.
pub fn cover_at(url: &str, size: u32) -> SharedString {
    let code = match size {
        0..=64 => "ab67616d00004851",
        65..=300 => "ab67616d00001e02",
        _ => "ab67616d0000b273",
    };
    match url.split_once("/image/") {
        Some((base, id)) if id.len() == 40 && id.starts_with("ab67616d") => format!("{base}/image/{code}{}", &id[16..]).into(),
        _ => url.to_string().into(),
    }
}
