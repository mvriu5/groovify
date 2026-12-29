//! Ersatz für das Backend mit erfundenen Daten. Aufruf: `cargo run -- --demo`

use std::{collections::HashMap, time::Duration};

use futures::channel::mpsc::UnboundedSender;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::model::{Album, Command, Device, DeviceKind, Event, Home, Playlist, Settings, Soloist, Track, View};

const TITLES: [(&str, &str, &str); 12] = [
    ("Nachtfahrt", "Lena Vogt", "Kilometer Null"),
    ("Glass Harbor", "Orin & Vale", "Tidelines"),
    ("Kupferdraht", "Süd Kollektiv", "Strom"),
    ("Slow Orbit", "Mira Fane", "Slow Orbit"),
    ("Ein sehr langer Titel, der in schmalen Fenstern sauber abgeschnitten werden muss", "Die Langschreiber", "Überlänge"),
    ("Paper Lanterns", "June Ardent, Kobi Rell", "Soft Machines"),
    ("Regen auf Blech", "Tomte Brand", "Hinterhof"),
    ("Velvet Static", "Noor Hale", "Channel 9"),
    ("Morgenrot 5:12", "Lena Vogt", "Kilometer Null"),
    ("Cinder", "Ashgrove", "Low Fires"),
    ("Halogen", "Süd Kollektiv", "Strom"),
    ("Undertow", "Orin & Vale", "Tidelines"),
];

const COLORS: [u32; 5] = [0xe8a87c, 0x9db8f2, 0xc3a6e8, 0x8fd0b5, 0xe79aa9];

fn tracks(count: usize, prefix: &str) -> Vec<Track> {
    (0..count)
        .map(|i| {
            let (name, artists, album) = TITLES[i % TITLES.len()];
            Track {
                uri: format!("demo:{prefix}:{i}").into(),
                name: name.into(),
                artists: artists.into(),
                album: album.into(),
                album_id: album.into(),
                cover: "".into(),
                duration_ms: 151_000 + (i as u32 * 37_000) % 190_000,
            }
        })
        .collect()
}

fn albums() -> Vec<Album> {
    let mut albums: Vec<Album> = Vec::new();
    for (_, artists, album) in TITLES {
        if albums.iter().all(|a| a.name != album) {
            albums.push(Album {
                id: album.into(),
                name: album.into(),
                artists: artists.into(),
                ..Default::default()
            });
        }
    }
    albums
}

/// Titel einer Ansicht. Eigene Listen merkt sich `Library`, der Rest entsteht aus dem Namen.
fn contents(view: &View, library: &Library) -> Vec<Track> {
    match view {
        View::Home | View::Settings => Vec::new(),
        View::Liked => library.liked.clone(),
        View::Playlist(p) => library.lists.get(p.id.as_ref()).cloned().unwrap_or_default(),
        View::Album(a) => tracks(9, &a.name),
        View::Search(q) if q.contains("nix") => Vec::new(),
        View::Search(q) => tracks(30, q),
    }
}

#[derive(Default)]
struct Library {
    liked: Vec<Track>,
    lists: HashMap<String, Vec<Track>>,
    playlists: Vec<Playlist>,
    /// Schon einmal geöffnete oder vorab geladene Ansichten antworten sofort.
    cached: Vec<View>,
    /// Alles, was je in einer Antwort stand, damit `Play` die Titel wiederfindet.
    known: HashMap<String, Track>,
    snapshot: u32,
}

impl Library {
    fn remember(&mut self, tracks: &[Track]) {
        self.known.extend(tracks.iter().map(|t| (t.uri.to_string(), t.clone())));
    }

    fn find(&self, uris: &[String]) -> Vec<Track> {
        uris.iter().filter_map(|uri| self.known.get(uri).cloned()).collect()
    }

    /// Neuer Stand einer Playlist nach einer Änderung.
    fn changed(&mut self, id: &str, name: Option<&str>) -> [Event; 2] {
        self.snapshot += 1;
        for playlist in self.playlists.iter_mut().filter(|p| p.id == id) {
            playlist.snapshot = format!("neu-{}", self.snapshot).into();
            playlist.total = self.lists.get(id).map_or(0, Vec::len) as u32;
            if let Some(name) = name {
                playlist.name = name.to_string().into();
            }
        }
        [Event::Playlists(self.playlists.clone()), Event::PlaylistChanged { id: id.to_string() }]
    }
}

/// Antwortet wie das echte Backend: aus dem Cache sofort, sonst langsam und seitenweise.
/// Suchen nach „nix“ und „fehler“ zeigen die leere Ansicht und die Fehlermeldung.
async fn open(events: UnboundedSender<Event>, ticket: u64, view: View, tracks: Vec<Track>, cached: bool, found: Vec<Playlist>) {
    let send = |event| {
        let _ = events.unbounded_send(event);
    };
    let pause = |ms| tokio::time::sleep(Duration::from_millis(ms));
    if let View::Search(query) = &view {
        pause(700).await;
        if query.contains("fehler") {
            return send(Event::LoadFailed { ticket, message: "Spotify ist gerade nicht erreichbar.".into() });
        }
        let empty = query.contains("nix");
        let albums = if empty { Vec::new() } else { albums() };
        send(Event::Found { ticket, albums, playlists: if empty { Vec::new() } else { found } });
    } else if !cached {
        pause(700).await;
    } else {
        pause(15).await;
    }
    let total = Some(tracks.len());
    let page = if cached || tracks.is_empty() { tracks.len().max(1) } else { 50 };
    let mut start = 0;
    loop {
        let part: Vec<Track> = tracks.iter().skip(start).take(page).cloned().collect();
        let next = start + part.len();
        let done = next >= tracks.len();
        send(Event::Tracks { ticket, start, tracks: part, total, done });
        if done {
            break;
        }
        start = next;
        pause(400).await;
    }
}

pub async fn run(mut commands: UnboundedReceiver<Command>, events: UnboundedSender<Event>) {
    let send = |event| {
        let _ = events.unbounded_send(event);
    };
    let names = ["Autobahn bei Nacht", "Küche", "Deep Focus", "Sommer 2026", "Laufen", "Vinyl Digital",
        "Regentage", "Bass & Beton", "Sonntag", "Eine Playlist mit einem wirklich sehr langen Namen", "Roadtrip", "Akustisch", "Party", "Einschlafen"];
    send(Event::Settings(Settings::default()));
    send(Event::LoggedIn { name: "Mira".into() });
    send(Event::Soloist(Soloist::Ready));
    let mut devices = vec![
        Device { id: "pc".into(), name: "Groovify".into(), active: true, local: true, volume: Some(0.6), ..Default::default() },
        Device { id: "handy".into(), name: "Miras iPhone".into(), kind: DeviceKind::Phone, volume: None, ..Default::default() },
        Device { id: "kueche".into(), name: "Küche".into(), kind: DeviceKind::Speaker, volume: Some(0.35), ..Default::default() },
    ];
    send(Event::Devices(devices.clone()));
    send(Event::Volume(0.6));
    let mut library = Library { liked: tracks(307, "liked"), ..Default::default() };
    for (i, name) in names.iter().enumerate() {
        let own = i % 3 == 0;
        let list = tracks(24 + name.len(), name);
        library.playlists.push(Playlist {
            id: name.to_string().into(),
            name: name.to_string().into(),
            owner: if own { "Mira" } else { "Jonas Kepler" }.into(),
            own,
            snapshot: "1".into(),
            total: list.len() as u32,
            ..Default::default()
        });
        library.remember(&list);
        library.lists.insert(name.to_string(), list);
    }
    library.remember(&library.liked.clone());
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(Event::Playlists(library.playlists.clone()));
    send(Event::Albums(albums()));

    let (mut queue, mut current, mut playing, mut position) = (library.liked.clone(), 0usize, false, 0u32);
    let mut started = std::time::Instant::now();
    while let Some(command) = commands.recv().await {
        let elapsed = if playing { started.elapsed().as_millis() as u32 } else { 0 };
        let mut start = None;
        match command {
            Command::Open { view: View::Home, .. } => {
                let home = Home { recent: tracks(12, "recent"), top: tracks(10, "top") };
                library.remember(&home.recent);
                library.remember(&home.top);
                let events = events.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(900)).await;
                    let _ = events.unbounded_send(Event::Home(home));
                });
            }
            Command::Open { view: View::Settings, .. } => {}
            Command::Open { ticket, view } => {
                let list = contents(&view, &library);
                library.remember(&list);
                let cached = library.cached.contains(&view);
                let found = library.playlists[..4.min(library.playlists.len())].to_vec();
                tokio::spawn(open(events.clone(), ticket, view.clone(), list, cached, found));
                library.cached.push(view);
            }
            Command::Prefetch(view) => library.cached.push(view),
            Command::ClearCache => {
                library.cached.clear();
                send(Event::Notice("Zwischenspeicher geleert.".into()));
            }
            Command::Play { view, uris, track, .. } => {
                queue = if uris.is_empty() { contents(&view, &library) } else { library.find(&uris) };
                send(Event::Context(view.context()));
                let index = track.and_then(|uri| queue.iter().position(|t| t.uri == uri)).unwrap_or(0);
                start = (!queue.is_empty()).then_some(index);
            }
            Command::Next => start = Some((current + 1) % queue.len()),
            Command::Previous => start = Some(current.saturating_sub(1)),
            Command::Resume | Command::Pause => {
                position += elapsed;
                started = std::time::Instant::now();
                playing = matches!(command, Command::Resume);
                send(if playing { Event::Playing { position_ms: position } } else { Event::Paused { position_ms: position } });
            }
            Command::Seek(to) => {
                position = to;
                started = std::time::Instant::now();
                send(if playing { Event::Playing { position_ms: to } } else { Event::Paused { position_ms: to } });
            }
            Command::Shuffle(on) => send(Event::Shuffle(on)),
            Command::Repeat(repeat) => send(Event::Repeat(repeat)),
            Command::CheckLiked(uri) => {
                send(Event::Liked { liked: library.liked.iter().any(|t| t.uri == uri), uri });
            }
            Command::Like { uri, liked } => {
                library.liked.retain(|t| t.uri != uri);
                if liked {
                    let track = library.find(&[uri]);
                    library.liked.splice(0..0, track);
                }
            }
            Command::CreatePlaylist { name, uris } => {
                tokio::time::sleep(Duration::from_millis(250)).await;
                library.snapshot += 1;
                let playlist = Playlist {
                    id: format!("neu-{}", library.snapshot).into(),
                    name: name.into(),
                    owner: "Mira".into(),
                    own: true,
                    total: uris.len() as u32,
                    ..Default::default()
                };
                let list = library.find(&uris);
                library.lists.insert(playlist.id.to_string(), list);
                library.playlists.insert(0, playlist.clone());
                send(Event::Playlists(library.playlists.clone()));
                send(Event::PlaylistCreated(playlist));
            }
            Command::RenamePlaylist { id, name } => library.changed(&id, Some(&name)).into_iter().for_each(send),
            Command::DeletePlaylist { id } => {
                library.playlists.retain(|p| p.id != id);
                send(Event::Playlists(library.playlists.clone()));
            }
            Command::AddToPlaylist { id, uris } => {
                let added = library.find(&uris);
                library.lists.entry(id.clone()).or_default().extend(added);
                library.changed(&id, None).into_iter().for_each(send);
                send(Event::Notice("Zur Playlist hinzugefügt.".into()));
            }
            Command::RemoveFromPlaylist { id, uri } => {
                library.lists.entry(id.clone()).or_default().retain(|t| t.uri != uri);
                library.changed(&id, None).into_iter().for_each(send);
            }
            Command::AddToQueue(_) => send(Event::Notice("Zur Warteschlange hinzugefügt.".into())),
            Command::RefreshDevices => send(Event::Devices(devices.clone())),
            Command::Transfer { device } => {
                for entry in &mut devices {
                    entry.active = entry.id == device;
                }
                send(Event::Devices(devices.clone()));
            }
            _ => {}
        }
        if let Some(index) = start {
            (current, position, playing, started) = (index, 0, true, std::time::Instant::now());
            let track = queue[index].clone();
            let color = |i: usize| COLORS[(index + i) % COLORS.len()];
            send(Event::Accent { cover: track.cover.clone(), rgb: color(0), palette: vec![color(0), color(1), color(2)] });
            send(Event::NowPlaying(Some(track)));
            send(Event::Playing { position_ms: 0 });
        }
    }
}
