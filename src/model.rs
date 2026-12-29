//! Datentypen, die Oberfläche und Backend gemeinsam nutzen.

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
    /// Nur eigene Playlists lassen sich ändern.
    pub own: bool,
    /// Ändert sich mit jeder Änderung am Inhalt, dient als Schlüssel für den Cache.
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

/// Was der Hauptbereich gerade zeigt.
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
    /// Einheitlicher Name der Liste für den Vergleich mit dem, was gerade läuft.
    pub fn context(&self) -> Option<String> {
        match self {
            View::Liked => Some(COLLECTION.into()),
            View::Playlist(playlist) => Some(format!("spotify:playlist:{}", playlist.id)),
            View::Album(album) => Some(format!("spotify:album:{}", album.id)),
            View::Home | View::Search(_) | View::Settings => None,
        }
    }
}

/// Spotify nennt die Lieblingssongs mal mit, mal ohne Benutzer.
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
    /// Der von Groovify gestartete Soloist auf diesem PC.
    pub local: bool,
    /// Nimmt keine Befehle an.
    pub restricted: bool,
    /// `None`: Lautstärke lässt sich dort nicht fernsteuern.
    pub volume: Option<f32>,
}

/// Zustand der Wiedergabe auf diesem PC (Spotify Soloist).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Soloist {
    /// Noch kein Schlüssel hinterlegt.
    #[default]
    Off,
    /// Lädt herunter oder startet. Der Text beschreibt den Schritt.
    Working(SharedString),
    /// Läuft, muss aber einmal in der Spotify-App als Gerät `name` gewählt werden.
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
    /// `None`: Akzentfarbe folgt dem Cover.
    pub accent: Option<u32>,
    pub compact: bool,
    /// Bewegte Farben in der Vollbildansicht.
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

/// Bewusst ohne `Debug`: enthält beim Einrichten den Soloist-Schlüssel.
pub enum Command {
    Login { client_id: String },
    CancelLogin,
    Logout,
    SaveSettings(Settings),
    ClearCache,

    /// `ticket` kennzeichnet die Anfrage, damit veraltete Antworten verworfen werden.
    Open { ticket: u64, view: View },
    /// Maus ruht auf einem Eintrag: Inhalt schon in den Cache holen. Antwortet nicht.
    Prefetch(View),
    /// Legt eine Playlist an und füllt sie gleich mit `uris`.
    CreatePlaylist { name: String, uris: Vec<String> },
    RenamePlaylist { id: String, name: String },
    /// Entfernt die Playlist aus der Bibliothek.
    DeletePlaylist { id: String },
    AddToPlaylist { id: String, uris: Vec<String> },
    RemoveFromPlaylist { id: String, uri: String },
    Like { uri: String, liked: bool },
    CheckLiked(String),

    // Ab hier Wiedergabe, siehe `is_playback`.
    Play {
        view: View,
        /// Alle geladenen Titel der Ansicht in Reihenfolge.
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
    /// Geräteliste neu abfragen, Antwort ist `Event::Devices`.
    RefreshDevices,
    Transfer { device: String },
    /// Schlüssel hinterlegen, Soloist laden und starten.
    SetupSoloist { key: String },
    /// Soloist beenden und Schlüssel löschen.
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
    /// Ersetzt alles ab Position `start`. So kann erst der Cache und dann der frische Stand kommen.
    Tracks { ticket: u64, start: usize, tracks: Vec<Track>, total: Option<usize>, done: bool },
    Found { ticket: u64, albums: Vec<Album>, playlists: Vec<Playlist> },
    LoadFailed { ticket: u64, message: String },
    /// Frisch angelegt, die Oberfläche öffnet sie.
    PlaylistCreated(Playlist),
    /// Inhalt oder Name geändert, eine offene Ansicht davon neu laden.
    PlaylistChanged { id: String },

    /// `None`: Es läuft nirgends etwas.
    NowPlaying(Option<Track>),
    /// Woraus gespielt wird, vergleichbar mit [`View::context`]. `None`: aus keiner Liste.
    Context(Option<String>),
    Playing { position_ms: u32 },
    Paused { position_ms: u32 },
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
    Devices(Vec<Device>),
    Soloist(Soloist),
    /// Wiedergabe gewünscht, aber kein Gerät da: Oberfläche öffnet die Geräteauswahl.
    NeedsDevice,

    Liked { uri: String, liked: bool },
    /// `palette`: bis zu vier kräftige Farben des Covers für die Vollbildansicht.
    Accent { cover: SharedString, rgb: u32, palette: Vec<u32> },
    Notice(String),
}

/// Spotify kodiert die Bildgröße in der Adresse von Album-Covern.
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
