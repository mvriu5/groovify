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
use tokio::{
    sync::{mpsc::UnboundedReceiver, watch},
    task::JoinHandle,
};

use crate::{
    api::Api,
    auth::{self, Token},
    color,
    model::{Command, Event, Settings, View},
    playback,
};

#[derive(Clone)]
pub struct Events {
    sender: UnboundedSender<Event>,
    pub http: reqwest::Client,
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
            if let Some((rgb, palette)) = load.await {
                this.send(Event::Accent { cover, rgb, palette });
            }
        });
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Config {
    client_id: String,
    volume: f32,
    settings: Settings,
}

impl Default for Config {
    fn default() -> Self {
        Self { client_id: String::new(), volume: 0.6, settings: Settings::default() }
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

pub struct Account {
    pub api: Api,
    pub me: String,
}

struct Backend {
    events: Events,
    account: RwLock<Option<Arc<Account>>>,
    /// Zuletzt geöffnete Ansicht. Ältere Ladevorgänge brechen damit von selbst ab.
    ticket: AtomicU64,
}

pub async fn run(http: reqwest::Client, mut commands: UnboundedReceiver<Command>, sender: UnboundedSender<Event>) {
    let mut config = Config::load();
    let events = Events { sender, http: http.clone() };
    events.send(Event::Settings(config.settings.clone()));
    events.send(Event::Volume(config.volume));
    let (settings, settings_seen) = watch::channel(config.settings.clone());
    // Die Wiedergabe läuft als eigene Aufgabe, damit ihre Befehle in Reihenfolge bleiben.
    let (playback, playback_commands) = tokio::sync::mpsc::unbounded_channel();
    let (account, account_seen) = watch::channel(None);
    tokio::spawn(playback::run(events.clone(), playback_commands, account_seen, settings_seen));
    let backend = Arc::new(Backend { events: events.clone(), account: RwLock::new(None), ticket: AtomicU64::new(0) });
    let mut connection: Option<JoinHandle<()>> = None;

    match Token::stored(http.clone(), &config.client_id) {
        Some(token) if !config.client_id.is_empty() => {
            connection = Some(tokio::spawn(backend.clone().connect(token, config.client_id.clone(), account.clone())));
        }
        _ => events.send(Event::LoginRequired { client_id: config.client_id.clone(), error: None }),
    }

    while let Some(command) = commands.recv().await {
        if let Command::Volume(volume) = &command {
            config.volume = *volume;
            let _ = config.save();
        }
        match command {
            Command::Login { client_id } => {
                config.client_id = client_id;
                if let Some(connection) = connection.take() {
                    connection.abort();
                }
                let (backend, http, config, account) = (backend.clone(), http.clone(), config.clone(), account.clone());
                connection = Some(tokio::spawn(async move {
                    let login = async {
                        let token = auth::login(&http, &config.client_id).await?;
                        config.save()?;
                        anyhow::Ok(token)
                    };
                    match login.await {
                        Ok(token) => backend.connect(token, config.client_id, account).await,
                        Err(error) => backend.events.send(Event::LoginRequired {
                            client_id: config.client_id,
                            error: Some(error.to_string()),
                        }),
                    }
                }));
            }
            Command::CancelLogin | Command::Logout => {
                if let Some(connection) = connection.take() {
                    connection.abort();
                }
                if matches!(command, Command::Logout) {
                    auth::forget();
                    *backend.account.write().unwrap() = None;
                    account.send_replace(None);
                }
                let client_id = config.client_id.clone();
                events.send(Event::LoginRequired { client_id, error: None });
            }
            Command::SaveSettings(new) => {
                config.settings = new.clone();
                settings.send_replace(new);
                if let Err(error) = config.save() {
                    backend.notice(error);
                }
            }
            command if command.is_playback() => {
                let _ = playback.send(command);
            }
            command => backend.clone().handle(command),
        }
    }
}

impl Backend {
    async fn connect(self: Arc<Self>, token: Token, client_id: String, slot: watch::Sender<Option<Arc<Account>>>) {
        let api = Api::new(self.events.http.clone(), token);
        // Beim Autostart ist das Netz oft noch nicht da, deshalb mehrere Versuche.
        let mut attempt = 0;
        let (me, name) = loop {
            match api.me().await {
                Ok(me) => break me,
                Err(error) if error.is::<auth::Expired>() || attempt == 4 => {
                    return self.events.send(Event::LoginRequired { client_id, error: Some(error.to_string()) });
                }
                Err(_) => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(attempt * 2)).await;
                }
            }
        };
        let account = Arc::new(Account { api, me });
        *self.account.write().unwrap() = Some(account.clone());
        slot.send_replace(Some(account.clone()));
        self.events.send(Event::LoggedIn { name: name.into() });
        match account.api.playlists(&account.me).await {
            Ok(playlists) => self.events.send(Event::Playlists(playlists)),
            Err(error) => self.notice(error),
        }
        match account.api.albums().await {
            Ok(albums) => self.events.send(Event::Albums(albums)),
            Err(error) => self.notice(error),
        }
    }

    fn notice(&self, error: anyhow::Error) {
        self.events.send(Event::Notice(error.to_string()));
    }

    fn account(&self) -> Result<Arc<Account>> {
        self.account.read().unwrap().clone().context("Nicht angemeldet.")
    }

    fn handle(self: Arc<Self>, command: Command) {
        tokio::spawn(async move {
            match command {
                Command::Open { ticket, view } => {
                    self.ticket.store(ticket, Ordering::Relaxed);
                    if let Err(error) = self.open(ticket, view).await {
                        self.events.send(Event::LoadFailed { ticket, message: error.to_string() });
                    }
                }
                Command::Like { uri, liked } => {
                    let result = async { self.account()?.api.set_liked(&uri, liked).await }.await;
                    if let Err(error) = result {
                        self.events.send(Event::Liked { uri, liked: !liked });
                        self.notice(error);
                    }
                }
                Command::CheckLiked(uri) => {
                    let result = async { self.account()?.api.is_liked(&uri).await }.await;
                    if let Ok(liked) = result {
                        self.events.send(Event::Liked { uri, liked });
                    }
                }
                // TODO Daten: Prefetch, ClearCache, Playlists anlegen und ändern
                _ => {}
            }
        });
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
                let path = format!("/playlists/{}/items", playlist.id);
                self.pages(ticket, |offset| api.tracks(&path, offset)).await
            }
            // TODO Daten: Startseite
            View::Home | View::Settings => Ok(()),
            View::Search(query) => {
                // Spotify liefert höchstens zehn Treffer pro Anfrage.
                for page in 0..3 {
                    if !self.is_current(ticket) {
                        return Ok(());
                    }
                    let (tracks, albums) = api.search(&query, page * 10).await?;
                    if page == 0 {
                        self.events.send(Event::Found { ticket, albums, playlists: Vec::new() });
                    }
                    let done = page == 2 || tracks.len() < 10;
                    self.events.send(Event::Tracks { ticket, start: page * 10, tracks, total: None, done });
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
        let (mut offset, mut start) = (0, 0);
        while self.is_current(ticket) {
            let (tracks, next) = fetch(offset).await?;
            let count = tracks.len();
            self.events.send(Event::Tracks { ticket, start, tracks, total: None, done: next.is_none() });
            start += count;
            match next {
                Some(next) => offset = next,
                None => break,
            }
        }
        Ok(())
    }
}
