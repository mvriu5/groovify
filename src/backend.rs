//! Verbindet Oberfläche, Web-API und Wiedergabe. Läuft in einer eigenen Tokio-Laufzeit.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use anyhow::{Context as _, Result};
use futures::channel::mpsc::UnboundedSender;
use gpui::SharedString;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{mpsc::UnboundedReceiver, watch},
    task::{AbortHandle, JoinHandle, spawn_blocking},
};

use crate::{
    api::{Api, ApiError},
    auth::{self, Token},
    cache::{self, Covers, Store},
    color,
    library::Session,
    model::{Command, Event, Settings, View},
    playback,
};

#[derive(Clone)]
pub struct Events {
    sender: UnboundedSender<Event>,
    pub http: reqwest::Client,
    covers: Arc<Covers>,
}

impl Events {
    pub fn new(sender: UnboundedSender<Event>, http: reqwest::Client, covers: Arc<Covers>) -> Self {
        Self { sender, http, covers }
    }

    pub fn send(&self, event: Event) {
        let _ = self.sender.unbounded_send(event);
    }

    /// Ermittelt die Akzentfarbe zum Cover im Hintergrund.
    pub fn accent(&self, cover: SharedString) {
        let this = self.clone();
        tokio::spawn(async move {
            let load = async {
                let (_, bytes) = this.covers.get(&cover).await.ok()?;
                spawn_blocking(move || color::from_cover(&bytes)).await.ok()?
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

/// Wem der Cache gehört. Damit ist die App beim Start sofort benutzbar.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Identity {
    me: String,
    name: String,
}

struct Backend {
    events: Events,
    cache: Option<PathBuf>,
    session: RwLock<Option<Arc<Session>>>,
    account: watch::Sender<Option<Arc<Account>>>,
    /// Ladevorgang der geöffneten Ansicht. Die nächste Ansicht bricht ihn ab.
    open: Mutex<Option<AbortHandle>>,
}

pub async fn run(
    http: reqwest::Client,
    covers: Arc<Covers>,
    mut commands: UnboundedReceiver<Command>,
    sender: UnboundedSender<Event>,
) {
    let mut config = Config::load();
    let events = Events::new(sender, http.clone(), covers);
    events.send(Event::Settings(config.settings.clone()));
    events.send(Event::Volume(config.volume));
    let (settings, settings_seen) = watch::channel(config.settings.clone());
    // Die Wiedergabe läuft als eigene Aufgabe, damit ihre Befehle in Reihenfolge bleiben.
    let (playback, playback_commands) = tokio::sync::mpsc::unbounded_channel();
    let (backend, account_seen) = Backend::new(events.clone(), cache::root());
    tokio::spawn(playback::run(events.clone(), playback_commands, account_seen, settings_seen));
    // Änderungen an der Bibliothek ebenso, sonst könnte schnelles Hin und Her falsch enden.
    let (edits, mut edit_commands) = tokio::sync::mpsc::unbounded_channel();
    let editor = backend.clone();
    tokio::spawn(async move {
        while let Some(command) = edit_commands.recv().await {
            match editor.session() {
                Ok(session) => session.edit(command).await,
                Err(error) => editor.notice(error),
            }
        }
    });
    let mut connection: Option<JoinHandle<()>> = None;

    match Token::stored(http.clone(), &config.client_id) {
        Some(token) if !config.client_id.is_empty() => {
            let api = Api::new(http.clone(), token);
            connection = Some(tokio::spawn(backend.clone().connect(api, config.client_id.clone(), true)));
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
                let (backend, http, config) = (backend.clone(), http.clone(), config.clone());
                connection = Some(tokio::spawn(async move {
                    let login = async {
                        let token = auth::login(&http, &config.client_id).await?;
                        config.save()?;
                        anyhow::Ok(token)
                    };
                    match login.await {
                        Ok(token) => backend.connect(Api::new(http, token), config.client_id, false).await,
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
                    let session = backend.disconnect();
                    let backend = backend.clone();
                    tokio::spawn(async move { backend.clear_cache(session).await });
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
            Command::Open { ticket, view } => backend.open(ticket, view),
            Command::Prefetch(view) => {
                if let Ok(session) = backend.session() {
                    session.prefetch(view);
                }
            }
            Command::CheckLiked(uri) => {
                if let Ok(session) = backend.session() {
                    tokio::spawn(async move { session.check_liked(uri).await });
                }
            }
            Command::ClearCache => {
                let backend = backend.clone();
                tokio::spawn(async move {
                    let session = backend.session().ok();
                    match backend.clear_cache(session).await {
                        Ok(()) => backend.events.send(Event::Notice("Zwischenspeicher geleert.".into())),
                        Err(_) => backend.events.send(Event::Notice(
                            "Der Zwischenspeicher ließ sich nicht ganz leeren.".into(),
                        )),
                    }
                });
            }
            command => {
                let _ = edits.send(command);
            }
        }
    }
}

impl Backend {
    fn new(events: Events, cache: Option<PathBuf>) -> (Arc<Self>, watch::Receiver<Option<Arc<Account>>>) {
        let (account, account_seen) = watch::channel(None);
        let backend = Self { events, cache, session: RwLock::new(None), account, open: Mutex::new(None) };
        (Arc::new(backend), account_seen)
    }

    /// `stored`: Die Anmeldung stammt vom letzten Mal, der Cache gehört also sicher dazu.
    async fn connect(self: Arc<Self>, api: Api, client_id: String, stored: bool) {
        let store = Store::new(self.cache.clone());
        let known: Option<Identity> = store.read("identity").await;
        let early = known.clone().filter(|_| stored);
        let session = match &early {
            Some(identity) => self.start(api, store, identity).await,
            None => {
                let identity = match self.identify(&api, false).await {
                    Ok(identity) => identity,
                    Err(error) => {
                        return self.events.send(Event::LoginRequired { client_id, error: Some(error.to_string()) });
                    }
                };
                if known.is_some_and(|known| known.me != identity.me) {
                    let _ = store.clear().await;
                }
                store.write("identity", Arc::new(identity.clone())).await;
                self.start(api, store, &identity).await
            }
        };
        if early.is_some() {
            match self.identify(&session.account.api, true).await {
                Ok(identity) => session.store.write("identity", Arc::new(identity)).await,
                Err(error) => {
                    self.disconnect();
                    return self.events.send(Event::LoginRequired { client_id, error: Some(error.to_string()) });
                }
            }
        }
        session.refresh_library().await;
    }

    /// Prüft die Anmeldung. Beim Autostart ist das Netz oft noch nicht da, deshalb mehrere Versuche.
    /// Mit `patient` gibt nur eine Ablehnung auf, denn ohne Netz hilft auch neues Anmelden nicht.
    async fn identify(&self, api: &Api, patient: bool) -> Result<Identity> {
        let mut attempt = 0;
        loop {
            match api.me().await {
                Ok((me, name)) => return Ok(Identity { me, name }),
                Err(error) if error.is::<auth::Expired>() => return Err(error),
                Err(error) if patient && error.downcast_ref::<ApiError>().is_some_and(|e| matches!(e.status, 401 | 403)) => {
                    return Err(error);
                }
                Err(error) if attempt == 4 => {
                    if !patient {
                        return Err(error);
                    }
                    self.notice(error);
                }
                Err(_) => {}
            }
            attempt += 1;
            let wait = if patient { 2u64.pow(attempt.min(8)) } else { attempt as u64 * 2 };
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
    }

    /// Zeigt sofort, was der Cache kennt.
    async fn start(&self, api: Api, store: Store, identity: &Identity) -> Arc<Session> {
        let account = Arc::new(Account { api, me: identity.me.clone() });
        let session = Session::new(account.clone(), self.events.clone(), store);
        session.show_cached().await;
        if let Some(old) = self.session.write().unwrap().replace(session.clone()) {
            old.close();
        }
        self.account.send_replace(Some(account));
        self.events.send(Event::LoggedIn { name: identity.name.clone().into() });
        session
    }

    fn disconnect(&self) -> Option<Arc<Session>> {
        if let Some(open) = self.open.lock().unwrap().take() {
            open.abort();
        }
        self.account.send_replace(None);
        let session = self.session.write().unwrap().take();
        if let Some(session) = &session {
            session.close();
        }
        session
    }

    async fn clear_cache(&self, session: Option<Arc<Session>>) -> std::io::Result<()> {
        match session {
            Some(session) => session.clear_cache().await,
            None => Store::new(self.cache.clone()).clear().await,
        }
    }

    fn notice(&self, error: anyhow::Error) {
        self.events.send(Event::Notice(error.to_string()));
    }

    fn session(&self) -> Result<Arc<Session>> {
        self.session.read().unwrap().clone().context("Nicht angemeldet.")
    }

    fn open(&self, ticket: u64, view: View) {
        let mut open = self.open.lock().unwrap();
        if let Some(old) = open.take() {
            old.abort();
        }
        match self.session() {
            Ok(session) => {
                *open = Some(tokio::spawn(async move { session.open(ticket, view).await }).abort_handle());
            }
            Err(error) => self.events.send(Event::LoadFailed { ticket, message: error.to_string() }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cache::tests::Temp,
        library::tests::{drain, server},
    };
    use serde_json::json;

    #[tokio::test]
    async fn shows_cached_library_before_the_network_and_drops_it_on_rejection() {
        let temp = Temp::new("connect");
        let online = server(|_, path, _| match path {
            "/me" => (200, json!({"id": "me", "display_name": "Ich"})),
            "/me/playlists" => (200, json!({"total": 1, "items": [{"id": "p", "name": "Küche", "owner": {"id": "me"}}]})),
            _ => (200, json!({"total": 0, "items": []})),
        })
        .await;
        let (sender, mut events) = futures::channel::mpsc::unbounded();
        let http = reqwest::Client::new();
        let events_out = Events::new(sender, http.clone(), Arc::new(Covers::new(http, None)));
        let (backend, account) = Backend::new(events_out, Some(temp.0.clone()));
        backend.clone().connect(Api::mock(online.url.clone()), "c".into(), true).await;
        let seen = drain(&mut events);
        assert!(matches!(&seen[0], Event::LoggedIn { name } if name == "Ich"), "{seen:?}");
        assert!(seen.iter().any(|e| matches!(e, Event::Playlists(p) if p[0].own)));

        // Zweiter Start, das Token gilt nicht mehr: erst der Cache, dann die Anmeldung.
        let rejecting = server(|_, _, _| (403, json!({}))).await;
        backend.clone().connect(Api::mock(rejecting.url.clone()), "c".into(), true).await;
        let seen = drain(&mut events);
        let position = |test: fn(&Event) -> bool| seen.iter().position(test).unwrap();
        let shown = position(|e| matches!(e, Event::Playlists(_)));
        let logged_in = position(|e| matches!(e, Event::LoggedIn { .. }));
        let rejected = position(|e| matches!(e, Event::LoginRequired { error: Some(_), .. }));
        assert!(shown < logged_in && logged_in < rejected && rejected == seen.len() - 1, "{seen:?}");
        assert!(backend.session().is_err() && account.borrow().is_none());

        // Ein anderes Konto darf den alten Cache nicht sehen.
        let other = server(|_, path, _| match path {
            "/me" => (200, json!({"id": "du", "display_name": "Du"})),
            _ => (500, json!({})),
        })
        .await;
        backend.clone().connect(Api::mock(other.url.clone()), "c".into(), false).await;
        assert!(!drain(&mut events).iter().any(|e| matches!(e, Event::Playlists(_))));
    }
}
