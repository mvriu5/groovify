//! Datentypen, die Oberfläche und Backend gemeinsam nutzen.

use gpui::SharedString;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub uri: SharedString,
    pub name: SharedString,
    pub artists: SharedString,
    pub album: SharedString,
    pub album_id: SharedString,
    pub cover: SharedString,
    pub duration_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    pub id: SharedString,
    pub name: SharedString,
    pub owner: SharedString,
    /// Inhalte fremder Playlists liefert die Web-API nicht, sie kommen über librespot.
    pub own: bool,
    pub cover: SharedString,
    pub cover_large: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Album {
    pub id: SharedString,
    pub name: SharedString,
    pub artists: SharedString,
    pub cover: SharedString,
    pub cover_large: SharedString,
}

/// Was der Hauptbereich gerade zeigt.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Liked,
    Playlist(Playlist),
    Album(Album),
    Search(SharedString),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug)]
pub enum Command {
    Login { client_id: String },
    CancelLogin,
    /// `ticket` kennzeichnet die Anfrage, damit veraltete Antworten verworfen werden.
    Open { ticket: u64, view: View },
    Play {
        view: View,
        /// Nur für die Suche nötig, sie hat keinen Spotify-Kontext.
        uris: Vec<String>,
        track: Option<String>,
        shuffle: bool,
        repeat: Repeat,
    },
    /// `resume_remote`: Wiedergabe lief zuletzt auf einem anderen Gerät und wird hergeholt.
    PlayPause { resume_remote: bool },
    Next,
    Previous,
    Seek(u32),
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
    Like { uri: String, liked: bool },
    CheckLiked(String),
}

#[derive(Debug)]
pub enum Event {
    LoginRequired { client_id: String, error: Option<String> },
    LoggedIn,
    Playlists(Vec<Playlist>),
    Albums(Vec<Album>),
    Tracks { ticket: u64, tracks: Vec<Track>, done: bool },
    FoundAlbums { ticket: u64, albums: Vec<Album> },
    LoadFailed { ticket: u64, message: String },
    PlayerReady(bool),
    NowPlaying(Track),
    Playing { position_ms: u32 },
    Paused { position_ms: u32 },
    Stopped,
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
    Liked { uri: String, liked: bool },
    Accent { cover: SharedString, rgb: u32 },
    Notice(String),
}
