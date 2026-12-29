//! Verbindet Oberfläche, Web-API und Wiedergabe. Läuft in einer eigenen Tokio-Laufzeit.

use std::{
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use anyhow::{Context as _, Result};
use futures::channel::mpsc::UnboundedSender;
use gpui::SharedString;
use serde::{Deserialize, Serialize};
use tokio::{sync::mpsc::UnboundedReceiver, task::JoinHandle};

use crate::{
    api::Api,
    auth::{self, PLAYER_CLIENT_ID, Slot, Token},
    color,
    model::{Command, Event, View},
    player::{Load, Playback},
};

/// So viele Titel fremder Playlists werden pro Anfrage beschrieben.
const DESCRIBE_BATCH: usize = 100;

#[derive(Clone)]
pub struct Events {
    sender: UnboundedSender<Event>,
    http: reqwest::Client,
}

impl Events {
    pub fn send(&self, event: Event) {
        let _ = self.sender.unbounded_send(event);
    }

    /// Ermittelt die Akzentfarbe zum Cover im Hintergrund.
    pub fn accent(&self, cover: SharedString) {
        let this = self.clone();
        tokio::spawn(async move {
            let load = async {
                let bytes = this.http.get(cover.as_ref()).send().await.ok()?.bytes().await.ok()?;
                color::from_cover(&bytes)
            };
            if let Some(rgb) = load.await {
                this.send(Event::Accent { cover, rgb });
            }
        });
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Config {
    client_id: String,
    device_id: String,
    volume: f32,
}

impl Default for Config {
    fn default() -> Self {
        let id: [u8; 20] = rand::random();
        Self {
            client_id: String::new(),
            device_id: id.iter().map(|b| format!("{b:02x}")).collect(),
            volume: 0.6,
        }
    }
}

impl Config {
    fn path() -> Option<PathBuf> {
        Some(std::env::home_dir()?.join(".groovify").join("config.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        let path = Self::path().context("Kein Benutzerordner")?;
        std::fs::create_dir_all(path.parent().context("Kein Ordner")?)?;
        Ok(std::fs::write(path, serde_json::to_vec_pretty(self)?)?)
    }
}

struct Account {
    api: Api,
    me: String,
}

struct Backend {
    events: Events,
    playback: Playback,
    account: RwLock<Option<Arc<Account>>>,
    /// Zuletzt geöffnete Ansicht. Ältere Ladevorgänge brechen damit von selbst ab.
    ticket: AtomicU64,
}

pub async fn run(
    http: reqwest::Client,
    mut commands: UnboundedReceiver<Command>,
    sender: UnboundedSender<Event>,
) {
    let mut config = Config::load();
    let events = Events { sender, http: http.clone() };
    events.send(Event::Volume(config.volume));
    let backend = Arc::new(Backend {
        events: events.clone(),
        playback: Playback::new(config.volume),
        account: RwLock::new(None),
        ticket: AtomicU64::new(0),
    });
    let mut connection: Option<JoinHandle<()>> = None;

    let library = Token::stored(http.clone(), &config.client_id, Slot::Library);
    let player = Token::stored(http.clone(), PLAYER_CLIENT_ID, Slot::Player);
    match (library, player) {
        (Some(library), Some(player)) if !config.client_id.is_empty() => {
            connection = Some(tokio::spawn(backend.clone().connect(library, player, config.clone())));
        }
        _ => events.send(Event::LoginRequired { client_id: config.client_id.clone(), error: None }),
    }

    while let Some(command) = commands.recv().await {
        match command {
            Command::Login { client_id } => {
                config.client_id = client_id;
                if let Some(connection) = connection.take() {
                    connection.abort();
                }
                let (backend, http, config) = (backend.clone(), http.clone(), config.clone());
                connection = Some(tokio::spawn(async move {
                    let login = async {
                        let tokens = auth::login(&http, &config.client_id).await?;
                        config.save()?;
                        anyhow::Ok(tokens)
                    };
                    match login.await {
                        Ok((library, player)) => backend.connect(library, player, config).await,
                        Err(error) => backend.events.send(Event::LoginRequired {
                            client_id: config.client_id,
                            error: Some(error.to_string()),
                        }),
                    }
                }));
            }
            Command::CancelLogin => {
                if let Some(connection) = connection.take() {
                    connection.abort();
                }
                let client_id = config.client_id.clone();
                events.send(Event::LoginRequired { client_id, error: None });
            }
            Command::Volume(volume) => {
                backend.playback.set_volume(volume);
                config.volume = volume;
                let _ = config.save();
            }
            command => backend.clone().handle(command),
        }
    }
}

impl Backend {
    async fn connect(self: Arc<Self>, library: Token, player: Token, config: Config) {
        let api = Api::new(self.events.http.clone(), library);
        // Beim Autostart ist das Netz oft noch nicht da, deshalb mehrere Versuche.
        let mut attempt = 0;
        let me = loop {
            match api.me().await {
                Ok(me) => break me,
                Err(error) if error.is::<auth::Expired>() || attempt == 4 => {
                    let error = Some(error.to_string());
                    let client_id = config.client_id;
                    return self.events.send(Event::LoginRequired { client_id, error });
                }
                Err(_) => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(attempt * 2)).await;
                }
            }
        };
        let account = Arc::new(Account { api, me });
        *self.account.write().unwrap() = Some(account.clone());
        self.events.send(Event::LoggedIn);

        let library = async {
            match account.api.playlists(&account.me).await {
                Ok(playlists) => self.events.send(Event::Playlists(playlists)),
                Err(error) => self.notice(error),
            }
            match account.api.albums().await {
                Ok(albums) => self.events.send(Event::Albums(albums)),
                Err(error) => self.notice(error),
            }
        };
        let playback = self.playback.run(player, config.device_id, self.events.clone());
        let (_, error) = tokio::join!(library, playback);
        self.events.send(Event::LoginRequired {
            client_id: config.client_id,
            error: Some(error.to_string()),
        });
    }

    fn notice(&self, error: anyhow::Error) {
        self.events.send(Event::Notice(error.to_string()));
    }

    fn account(&self) -> Result<Arc<Account>> {
        self.account.read().unwrap().clone().context("Nicht angemeldet.")
    }

    fn handle(self: Arc<Self>, command: Command) {
        let result = match command {
            Command::Open { ticket, view } => {
                self.ticket.store(ticket, Ordering::Relaxed);
                tokio::spawn(async move {
                    if let Err(error) = self.open(ticket, view).await {
                        self.events.send(Event::LoadFailed { ticket, message: error.to_string() });
                    }
                });
                return;
            }
            Command::Like { uri, liked } => {
                tokio::spawn(async move {
                    let result = async { self.account()?.api.set_liked(&uri, liked).await }.await;
                    if let Err(error) = result {
                        self.events.send(Event::Liked { uri, liked: !liked });
                        self.notice(error);
                    }
                });
                return;
            }
            Command::CheckLiked(uri) => {
                tokio::spawn(async move {
                    let result = async { self.account()?.api.is_liked(&uri).await }.await;
                    if let Ok(liked) = result {
                        self.events.send(Event::Liked { uri, liked });
                    }
                });
                return;
            }
            Command::Play { view, uris, track, shuffle, repeat } => self.account().and_then(|account| {
                let context = match view {
                    View::Liked => Some(format!("spotify:user:{}:collection", account.me)),
                    View::Playlist(playlist) => Some(format!("spotify:playlist:{}", playlist.id)),
                    View::Album(album) => Some(format!("spotify:album:{}", album.id)),
                    View::Search(_) => None,
                };
                self.playback.load(Load { context, uris, track, shuffle, repeat })
            }),
            Command::PlayPause { resume_remote } => self.playback.play_pause(resume_remote),
            Command::Next => self.playback.next(),
            Command::Previous => self.playback.previous(),
            Command::Seek(position) => self.playback.seek(position),
            Command::Shuffle(shuffle) => self.playback.shuffle(shuffle),
            Command::Repeat(repeat) => self.playback.repeat(repeat),
            Command::Login { .. } | Command::CancelLogin | Command::Volume(_) => Ok(()),
        };
        if let Err(error) = result {
            self.notice(error);
        }
    }

    fn is_current(&self, ticket: u64) -> bool {
        self.ticket.load(Ordering::Relaxed) == ticket
    }

    async fn open(&self, ticket: u64, view: View) -> Result<()> {
        let account = self.account()?;
        let api = &account.api;
        match view {
            View::Liked => self.pages(ticket, |offset| api.tracks("/me/tracks", offset)).await,
            View::Album(album) => {
                self.pages(ticket, |offset| api.album_tracks(&album, offset)).await
            }
            View::Playlist(playlist) => {
                if playlist.own {
                    let path = format!("/playlists/{}/items", playlist.id);
                    return self.pages(ticket, |offset| api.tracks(&path, offset)).await;
                }
                let uris = self.playback.playlist_uris(&playlist.id).await?;
                let batches = uris.len().div_ceil(DESCRIBE_BATCH).max(1);
                for index in 0..batches {
                    if !self.is_current(ticket) {
                        return Ok(());
                    }
                    let start = index * DESCRIBE_BATCH;
                    let batch = &uris[start..uris.len().min(start + DESCRIBE_BATCH)];
                    let tracks = if batch.is_empty() {
                        Vec::new()
                    } else {
                        self.playback.describe(batch).await?
                    };
                    self.events.send(Event::Tracks { ticket, tracks, done: index + 1 == batches });
                }
                Ok(())
            }
            View::Search(query) => {
                // Spotify liefert höchstens zehn Treffer pro Anfrage.
                for page in 0..3 {
                    if !self.is_current(ticket) {
                        return Ok(());
                    }
                    let (tracks, albums) = api.search(&query, page * 10).await?;
                    if page == 0 {
                        self.events.send(Event::FoundAlbums { ticket, albums });
                    }
                    let done = page == 2 || tracks.len() < 10;
                    self.events.send(Event::Tracks { ticket, tracks, done });
                    if done {
                        break;
                    }
                }
                Ok(())
            }
        }
    }

    async fn pages<F>(&self, ticket: u64, fetch: impl Fn(usize) -> F) -> Result<()>
    where
        F: Future<Output = Result<(Vec<crate::model::Track>, Option<usize>)>>,
    {
        let mut offset = 0;
        while self.is_current(ticket) {
            let (tracks, next) = fetch(offset).await?;
            self.events.send(Event::Tracks { ticket, tracks, done: next.is_none() });
            match next {
                Some(next) => offset = next,
                None => break,
            }
        }
        Ok(())
    }
}
