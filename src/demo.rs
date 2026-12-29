//! Ersatz für das Backend mit erfundenen Daten. Aufruf: `cargo run -- --demo`

use futures::channel::mpsc::UnboundedSender;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::model::{Album, Command, Event, Playlist, Track, View};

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

pub async fn run(mut commands: UnboundedReceiver<Command>, events: UnboundedSender<Event>) {
    let send = |event| {
        let _ = events.unbounded_send(event);
    };
    let names = ["Autobahn bei Nacht", "Küche", "Deep Focus", "Sommer 2026", "Laufen", "Vinyl Digital",
        "Regentage", "Bass & Beton", "Sonntag", "Neu entdeckt", "Roadtrip", "Akustisch", "Party", "Einschlafen"];
    send(Event::LoggedIn);
    send(Event::PlayerReady(true));
    send(Event::Volume(0.6));
    send(Event::Playlists(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| Playlist {
                id: name.to_string().into(),
                name: name.to_string().into(),
                owner: if i % 3 == 0 { "Du" } else { "Mira" }.into(),
                own: i % 3 == 0,
                ..Default::default()
            })
            .collect(),
    ));
    send(Event::Albums(albums()));

    let (mut queue, mut current, mut playing, mut position) = (tracks(307, "liked"), 0usize, false, 0u32);
    let mut started = std::time::Instant::now();
    while let Some(command) = commands.recv().await {
        let elapsed = if playing { started.elapsed().as_millis() as u32 } else { 0 };
        let mut start = None;
        match command {
            Command::Open { ticket, view } => {
                let (count, prefix) = match &view {
                    View::Liked => (307, "liked".to_string()),
                    View::Playlist(p) => (24 + p.name.len(), p.name.to_string()),
                    View::Album(a) => (9, a.name.to_string()),
                    View::Search(q) => (30, q.to_string()),
                };
                if let View::Search(_) = view {
                    send(Event::FoundAlbums { ticket, albums: albums() });
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                send(Event::Tracks { ticket, tracks: tracks(count, &prefix), done: true });
            }
            Command::Play { uris, track, .. } => {
                let prefix = track.as_deref().or(uris.first().map(String::as_str)).unwrap_or("demo:liked:0");
                let mut parts = prefix.split(':').skip(1);
                let name = parts.next().unwrap_or("liked").to_string();
                queue = tracks(307, &name);
                start = Some(parts.next().and_then(|i| i.parse().ok()).unwrap_or(0));
            }
            Command::Next => start = Some((current + 1) % queue.len()),
            Command::Previous => start = Some(current.saturating_sub(1)),
            Command::PlayPause { .. } => {
                position += elapsed;
                started = std::time::Instant::now();
                playing = !playing;
                send(if playing { Event::Playing { position_ms: position } } else { Event::Paused { position_ms: position } });
            }
            Command::Seek(to) => {
                position = to;
                started = std::time::Instant::now();
                send(if playing { Event::Playing { position_ms: to } } else { Event::Paused { position_ms: to } });
            }
            Command::Shuffle(on) => send(Event::Shuffle(on)),
            Command::Repeat(repeat) => send(Event::Repeat(repeat)),
            Command::CheckLiked(uri) => send(Event::Liked { liked: uri.contains("liked"), uri }),
            _ => {}
        }
        if let Some(index) = start {
            (current, position, playing, started) = (index, 0, true, std::time::Instant::now());
            let track = queue[index].clone();
            send(Event::Accent { cover: track.cover.clone(), rgb: COLORS[index % COLORS.len()] });
            send(Event::NowPlaying(track));
            send(Event::Playing { position_ms: 0 });
        }
    }
}
