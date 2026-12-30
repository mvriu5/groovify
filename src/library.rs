//! Inhalte eines angemeldeten Kontos: zuerst aus dem Cache zeigen, dann mit Spotify abgleichen.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use futures::{StreamExt as _, stream};
use tokio::{sync::watch, task::AbortHandle};

use crate::{
    api::{Found, PAGE, Page, SEARCH_PAGE},
    auth,
    backend::{Account, Events},
    cache::{Lru, Store, TrackList},
    model::{Album, Command, Event, Home, Playlist, Track, View},
};

/// Gleichzeitige Anfragen beim Laden einer Liste.
const PARALLEL: usize = 5;
/// So viele Titel nimmt Spotify beim Hinzufügen auf einmal an.
const BATCH: usize = 100;
/// Größere Playlists wären beim bloßen Darüberfahren zu viele Anfragen.
const PREFETCH_MAX: u32 = 250;
const PREFETCH_PARALLEL: usize = 2;
const MINUTE: Duration = Duration::from_secs(60);
/// Alben ändern sich praktisch nie.
const ALBUM_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Bis dahin hat Spotify meist ein neues Playlist-Bild erzeugt.
const REFRESH_DELAY: Duration = Duration::from_secs(8);

const LIKED: &str = "liked";
/// Kennzeichen der Lieblingssongs, wenn die Liste zuletzt genau stimmte.
const COMPLETE: &str = "complete";

#[derive(Default)]
struct Library {
    playlists: Option<Vec<Playlist>>,
    albums: Option<Vec<Album>>,
    home: Option<Home>,
    playlists_loaded: Option<Instant>,
    /// Zählt eigene Änderungen. Eine Antwort von davor ist überholt.
    changes: u64,
}

#[derive(Default)]
struct Prefetch {
    /// Der Empfänger meldet sich, sobald der Vorgang endet.
    running: HashMap<String, watch::Receiver<()>>,
    /// Nur der letzte Wunsch wartet, ältere sind schon überfahren.
    waiting: Option<(String, View)>,
    done: HashMap<String, Instant>,
}

#[derive(Clone, Default)]
pub struct History {
    pub tracks: Vec<Track>,
    pub played_at: Option<i64>,
}

pub struct Session {
    history: tokio::sync::Mutex<Option<(Instant, History)>>,
    pub account: Arc<Account>,
    pub store: Store,
    events: Events,
    library: Mutex<Library>,
    searches: Mutex<Lru<Arc<Found>>>,
    /// Wann etwas zuletzt mit Spotify abgeglichen wurde.
    checked: Mutex<HashMap<&'static str, Instant>>,
    prefetch: Mutex<Prefetch>,
    liked_changes: AtomicU64,
    opened: Mutex<Option<String>>,
    refresh: Mutex<Option<AbortHandle>>,
    closed: AtomicBool,
}

impl Session {
    pub fn new(account: Arc<Account>, events: Events, store: Store) -> Arc<Self> {
        Arc::new(Self {
            account,
            history: Default::default(),
            store,
            events,
            library: Default::default(),
            searches: Mutex::new(Lru::new(30)),
            checked: Default::default(),
            prefetch: Default::default(),
            liked_changes: AtomicU64::new(0),
            opened: Default::default(),
            refresh: Default::default(),
            closed: AtomicBool::new(false),
        })
    }

    /// Nach dem Abmelden kommt aus laufenden Aufgaben nichts mehr an.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.store.close();
        if let Some(refresh) = self.refresh.lock().unwrap().take() {
            refresh.abort();
        }
    }

    pub async fn clear_cache(&self) -> std::io::Result<()> {
        *self.history.lock().await = None;
        self.searches.lock().unwrap().clear();
        self.checked.lock().unwrap().clear();
        self.prefetch.lock().unwrap().done.clear();
        self.store.clear().await
    }

    fn send(&self, event: Event) {
        if !self.closed.load(Ordering::SeqCst) {
            self.events.send(event);
        }
    }

    fn notice(&self, error: anyhow::Error) {
        // Eine abgelaufene Anmeldung zeigt schon die Anmeldeseite.
        if !error.is::<auth::Expired>() {
            self.send(Event::Notice(error.to_string()));
        }
    }

    fn is_fresh(&self, key: &'static str, age: Duration) -> bool {
        self.checked.lock().unwrap().get(key).is_some_and(|time| time.elapsed() < age)
    }

    fn set_fresh(&self, key: &'static str, fresh: bool) {
        let mut checked = self.checked.lock().unwrap();
        if fresh {
            checked.insert(key, Instant::now());
        } else {
            checked.remove(key);
        }
    }

    pub async fn show_cached(&self) {
        let (playlists, albums, home) = tokio::join!(
            self.store.read::<Vec<Playlist>>("playlists"),
            self.store.read::<Vec<Album>>("albums"),
            self.store.read::<Home>("home"),
        );
        if let Some(playlists) = &playlists {
            self.send(Event::Playlists(playlists.clone()));
        }
        if let Some(albums) = &albums {
            self.send(Event::Albums(albums.clone()));
        }
        if let Some(home) = &home {
            self.send(Event::Home(home.clone()));
        }
        *self.library.lock().unwrap() = Library { playlists, albums, home, ..Default::default() };
    }

    pub async fn refresh_library(&self) {
        let (playlists, albums) = tokio::join!(self.refresh_playlists(), self.refresh_albums());
        // Auch nach einem Fehlschlag, damit ein späteres Öffnen es noch einmal versucht.
        self.library.lock().unwrap().playlists_loaded.get_or_insert_with(Instant::now);
        for error in [playlists, albums].into_iter().filter_map(Result::err) {
            self.notice(error);
        }
    }

    async fn refresh_playlists(&self) -> Result<()> {
        let Account { api, me } = &*self.account;
        // Kommt eine eigene Änderung dazwischen, ist die Antwort womöglich älter als sie.
        for _ in 0..3 {
            let (changes, expected) = {
                let library = self.library.lock().unwrap();
                (library.changes, library.playlists.as_ref().map(Vec::len))
            };
            let mut new = Vec::new();
            load_pages(expected, None, |offset| api.playlists(me, offset), |page, _| new.extend(page.items)).await?;
            let old = {
                let mut library = self.library.lock().unwrap();
                if library.changes != changes {
                    continue;
                }
                library.playlists_loaded = Some(Instant::now());
                library.playlists.replace(new.clone())
            };
            if old.as_ref() != Some(&new) {
                self.send(Event::Playlists(new.clone()));
            }
            let opened = self.opened.lock().unwrap().clone();
            let find = |list: &[Playlist]| list.iter().find(|p| Some(playlist_key(&p.id)) == opened).cloned();
            if let (Some(old), Some(new)) = (find(&old.unwrap_or_default()), find(&new))
                && old.snapshot != new.snapshot
            {
                self.send(Event::PlaylistChanged { id: new.id.to_string() });
            }
            self.store.write("playlists", Arc::new(new)).await;
            break;
        }
        Ok(())
    }

    async fn refresh_albums(&self) -> Result<()> {
        let expected = self.library.lock().unwrap().albums.as_ref().map(Vec::len);
        let mut new = Vec::new();
        load_pages(expected, None, |offset| self.account.api.albums(offset), |page, _| new.extend(page.items)).await?;
        let old = self.library.lock().unwrap().albums.replace(new.clone());
        if old.as_ref() != Some(&new) {
            self.send(Event::Albums(new.clone()));
        }
        self.store.write("albums", Arc::new(new)).await;
        Ok(())
    }

    /// Playlist mit dem neuesten bekannten Snapshot.
    fn current(&self, view: View) -> View {
        match view {
            View::Playlist(playlist) => View::Playlist(self.playlist(&playlist.id).unwrap_or(playlist)),
            view => view,
        }
    }

    fn playlist(&self, id: &str) -> Option<Playlist> {
        self.library.lock().unwrap().playlists.iter().flatten().find(|p| p.id == id).cloned()
    }

    pub async fn open(self: Arc<Self>, ticket: u64, view: View) {
        let view = self.current(view);
        let key = list_key(&view);
        *self.opened.lock().unwrap() = key.clone();
        let mut cached = None;
        let result = match (&view, &key) {
            (View::Home, _) => self.home().await,
            (View::Search(query), _) => self.search(ticket, query).await,
            (_, Some(key)) => {
                cached = self.store.list(key).await;
                if let Some(list) = &cached {
                    self.replace(ticket, 0, &list.tracks);
                }
                // Lädt der Eintrag schon im Hintergrund, ist Warten schneller als eine zweite Anfrage.
                let running = self.prefetch.lock().unwrap().running.get(key).cloned();
                if let Some(mut running) = running {
                    let _ = running.changed().await;
                    let newer = self.store.list(key).await;
                    match (&cached, &newer) {
                        (Some(old), Some(new)) => self.replace_changed(ticket, &old.tracks, &new.tracks),
                        (None, Some(new)) => self.replace(ticket, 0, &new.tracks),
                        _ => {}
                    }
                    cached = newer.or(cached);
                }
                self.load(&view, cached.as_deref(), Some(ticket)).await
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            if cached.is_some() {
                self.notice(error);
            } else {
                self.send(Event::LoadFailed { ticket, message: error.to_string() });
            }
        }
        // Änderungen von anderen Geräten zeigt erst die Liste der Playlists.
        let loaded = self.library.lock().unwrap().playlists_loaded;
        if matches!(view, View::Playlist(_)) && loaded.is_some_and(|time| time.elapsed() > 5 * MINUTE) {
            self.refresh_soon(Duration::ZERO);
        }
    }

    fn replace(&self, ticket: u64, start: usize, tracks: &[Track]) {
        let total = Some(tracks.len());
        self.send(Event::Tracks { ticket, start, tracks: tracks[start..].to_vec(), total, done: true });
    }

    fn replace_changed(&self, ticket: u64, old: &[Track], new: &[Track]) {
        if let Some(start) = first_difference(old, new) {
            self.replace(ticket, start, new);
        }
    }

    /// Bringt eine Titelliste auf den neuesten Stand. `cached` ist bereits zu sehen.
    async fn load(&self, view: &View, cached: Option<&TrackList>, ticket: Option<u64>) -> Result<()> {
        let api = &self.account.api;
        match view {
            View::Liked => self.load_liked(cached, ticket).await,
            View::Album(album) => {
                if cached.is_some_and(|list| list.age() < ALBUM_AGE) {
                    return Ok(());
                }
                let expected = cached.map(|list| list.total);
                let (tracks, total) =
                    self.fill(cached, ticket, expected, None, |offset| api.album_tracks(album, offset)).await?;
                self.store.put_list(&album_key(&album.id), TrackList::new(COMPLETE, total, tracks)).await;
                Ok(())
            }
            View::Playlist(playlist) => {
                if cached.is_some_and(|list| !list.tag.is_empty() && list.tag == playlist.snapshot) {
                    return Ok(());
                }
                let known = Some(playlist.total as usize).filter(|&total| total > 0);
                let expected = known.or(cached.map(|list| list.total));
                let fetch = |offset| api.playlist_tracks(&playlist.id, offset);
                let (tracks, total) = self.fill(cached, ticket, expected, None, fetch).await?;
                // Nach einer Änderung liefert Spotify manchmal kurz noch den alten Inhalt.
                let tag = if known.is_none_or(|known| known == total) { playlist.snapshot.as_ref() } else { "" };
                self.store.put_list(&playlist_key(&playlist.id), TrackList::new(tag, total, tracks)).await;
                Ok(())
            }
            View::Home | View::Search(_) | View::Settings => Ok(()),
        }
    }

    async fn load_liked(&self, cached: Option<&TrackList>, ticket: Option<u64>) -> Result<()> {
        if cached.is_some_and(|list| list.tag == COMPLETE) && self.is_fresh(LIKED, MINUTE / 2) {
            return Ok(());
        }
        let api = &self.account.api;
        let changes = self.liked_changes.load(Ordering::SeqCst);
        let mut first = None;
        let mut result = None;
        if let Some(list) = cached {
            let page = api.liked_tracks(0).await?;
            match merge_front(list, &page) {
                Some(tracks) => {
                    if let Some(ticket) = ticket {
                        self.replace_changed(ticket, &list.tracks, &tracks);
                    }
                    result = Some((tracks, page.total));
                }
                None => first = Some(page),
            }
        }
        let (tracks, total) = match result {
            Some(result) => result,
            None => self.fill(cached, ticket, None, first, |offset| api.liked_tracks(offset)).await?,
        };
        let certain = self.liked_changes.load(Ordering::SeqCst) == changes;
        // Eine inzwischen selbst geänderte Liste ist neuer als diese Antwort.
        if certain {
            self.set_fresh(LIKED, true);
            if cached.is_none_or(|list| list.tag != COMPLETE || list.tracks != tracks) {
                self.store.put_list(LIKED, TrackList::new(COMPLETE, total, tracks)).await;
            }
        }
        Ok(())
    }

    /// Lädt alle Seiten. Ohne Cache erscheinen sie einzeln, sonst am Ende nur die Unterschiede.
    async fn fill<F>(
        &self,
        cached: Option<&TrackList>,
        ticket: Option<u64>,
        expected: Option<usize>,
        first: Option<Page<Track>>,
        fetch: impl Fn(usize) -> F,
    ) -> Result<(Vec<Track>, usize)>
    where
        F: Future<Output = Result<Page<Track>>>,
    {
        let mut all = Vec::new();
        let total = load_pages(expected, first, fetch, |page, done| {
            let start = all.len();
            if let (Some(ticket), None) = (ticket, cached) {
                let total = Some(if done { start + page.items.len() } else { page.total });
                self.send(Event::Tracks { ticket, start, tracks: page.items.clone(), total, done });
            }
            all.extend(page.items);
        })
        .await?;
        if let (Some(ticket), Some(cached)) = (ticket, cached) {
            self.replace_changed(ticket, &cached.tracks, &all);
        }
        Ok((all, total))
    }

    pub fn cached_recent(&self) -> Option<Track> {
        self.library.lock().unwrap().home.as_ref()?.recent.first().cloned()
    }

    // Startseite und Player fragen beim Start oft gleichzeitig an.
    pub async fn history(&self) -> Result<History> {
        let mut cached = self.history.lock().await;
        if let Some((at, history)) = &*cached && at.elapsed() < MINUTE {
            return Ok(history.clone());
        }
        let (tracks, played_at) = self.account.api.recent().await?;
        let history = History { tracks, played_at };
        *cached = Some((Instant::now(), history.clone()));
        Ok(history)
    }

    async fn home(&self) -> Result<()> {
        let cached = self.library.lock().unwrap().home.clone();
        if let Some(home) = &cached {
            self.send(Event::Home(home.clone()));
            if self.is_fresh("home", MINUTE) {
                return Ok(());
            }
        }
        let (recent, top) = tokio::join!(self.history(), self.account.api.top());
        let complete = recent.is_ok() && top.is_ok();
        if let (Err(error), Err(_)) = (&recent, &top) {
            let error = anyhow::anyhow!("{error}");
            if cached.is_none() {
                return Err(error);
            }
            self.notice(error);
            return Ok(());
        }
        let old = cached.clone().unwrap_or_default();
        let home = Home { recent: recent.map(|history| history.tracks).unwrap_or(old.recent), top: top.unwrap_or(old.top) };
        if cached.as_ref() != Some(&home) {
            self.send(Event::Home(home.clone()));
        }
        self.library.lock().unwrap().home = Some(home.clone());
        self.set_fresh("home", complete);
        self.store.write("home", Arc::new(home)).await;
        Ok(())
    }

    async fn search(&self, ticket: u64, query: &str) -> Result<()> {
        let query = query.trim();
        let key = query.to_lowercase();
        let known = if query.is_empty() { Some(Default::default()) } else { self.searches.lock().unwrap().get(&key) };
        if let Some(found) = known {
            let (albums, playlists) = (found.albums.clone(), found.playlists.clone());
            self.send(Event::Found { ticket, albums, playlists });
            self.replace(ticket, 0, &found.tracks);
            return Ok(());
        }
        let Account { api, me } = &*self.account;
        let mut pages = stream::iter(0..3).map(|page| api.search(query, me, page * SEARCH_PAGE)).buffered(3);
        let mut all = Found::default();
        let mut index = 0;
        while let Some(page) = pages.next().await {
            let start = all.tracks.len();
            let page = match page {
                Ok(page) => page,
                Err(error) if index == 0 => return Err(error),
                // Was schon da ist, reicht. Beim nächsten Mal wird neu gesucht.
                Err(_) => {
                    self.send(Event::Tracks { ticket, start, tracks: Vec::new(), total: Some(start), done: true });
                    return Ok(());
                }
            };
            if index == 0 {
                (all.albums, all.playlists) = (page.albums, page.playlists);
                let (albums, playlists) = (all.albums.clone(), all.playlists.clone());
                self.send(Event::Found { ticket, albums, playlists });
            }
            index += 1;
            let done = index == 3 || !page.more;
            all.tracks.extend(page.tracks.iter().cloned());
            let total = done.then_some(all.tracks.len());
            self.send(Event::Tracks { ticket, start, tracks: page.tracks, total, done });
            if done {
                break;
            }
        }
        self.searches.lock().unwrap().put(&key, Arc::new(all));
        Ok(())
    }

    /// Holt eine Liste still in den Cache.
    pub fn prefetch(self: Arc<Self>, view: View) {
        let view = self.current(view);
        let Some(key) = list_key(&view) else { return };
        if matches!(&view, View::Playlist(playlist) if playlist.total > PREFETCH_MAX) {
            return;
        }
        let mut prefetch = self.prefetch.lock().unwrap();
        if prefetch.running.contains_key(&key) || prefetch.done.get(&key).is_some_and(|time| time.elapsed() < MINUTE) {
            return;
        }
        if prefetch.running.len() >= PREFETCH_PARALLEL {
            prefetch.waiting = Some((key, view));
            return;
        }
        let (mut finished, running) = watch::channel(());
        prefetch.done.insert(key.clone(), Instant::now());
        prefetch.running.insert(key.clone(), running);
        drop(prefetch);
        let this = self.clone();
        tokio::spawn(async move {
            let (mut key, mut view) = (key, view);
            loop {
                let cached = this.store.list(&key).await;
                // Beim ersten Mal zeigt das Öffnen die Lieblingssongs seitenweise, darauf zu warten wäre langsamer.
                if cached.is_some() || !matches!(view, View::Liked) {
                    let _ = this.load(&view, cached.as_deref(), None).await;
                }
                let mut prefetch = this.prefetch.lock().unwrap();
                prefetch.running.remove(&key);
                let Some(next) = prefetch.waiting.take() else { break };
                if prefetch.running.contains_key(&next.0) || this.closed.load(Ordering::SeqCst) {
                    break;
                }
                (key, view) = next;
                let running;
                // Der alte Sender fällt hier weg und weckt alle, die auf den Vorgang warten.
                (finished, running) = watch::channel(());
                prefetch.done.insert(key.clone(), Instant::now());
                prefetch.running.insert(key.clone(), running);
            }
            drop(finished);
        });
    }

    pub async fn check_liked(&self, uri: String) {
        let known = self.store.list(LIKED).await.filter(|list| list.tag == COMPLETE);
        let contains = known.map(|list| list.tracks.iter().any(|track| track.uri == uri.as_str()));
        if let Some(liked) = contains
            && self.is_fresh(LIKED, 10 * MINUTE)
        {
            return self.send(Event::Liked { uri, liked });
        }
        if let Ok(liked) = self.account.api.is_liked(&uri).await {
            if contains.is_some_and(|contains| contains != liked) {
                self.set_fresh(LIKED, false);
            }
            self.send(Event::Liked { uri, liked });
        }
    }

    /// Änderungen an der Bibliothek, nacheinander aufgerufen.
    pub async fn edit(self: &Arc<Self>, command: Command) {
        let result = match command {
            Command::Like { uri, liked } => {
                let result = self.like(&uri, liked).await;
                if result.is_err() {
                    self.send(Event::Liked { uri, liked: !liked });
                }
                result
            }
            Command::CreatePlaylist { name, uris } => self.create(&name, &uris).await,
            Command::RenamePlaylist { id, name } => self.rename(&id, &name).await,
            Command::DeletePlaylist { id } => self.delete(&id).await,
            Command::AddToPlaylist { id, uris } => self.add(&id, &uris).await,
            Command::RemoveFromPlaylist { id, uri } => {
                let result = self.remove(&id, &uri).await;
                if result.is_err() {
                    // Holt einen schon ausgeblendeten Titel zurück.
                    self.send(Event::PlaylistChanged { id });
                }
                result
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.notice(error);
        }
    }

    /// Angaben zu einem Titel, falls er kürzlich irgendwo auftauchte.
    fn find(&self, uri: &str) -> Option<Track> {
        self.store
            .find(uri)
            .or_else(|| {
                let searches = self.searches.lock().unwrap();
                searches.values().flat_map(|found| &found.tracks).find(|t| t.uri == uri).cloned()
            })
            .or_else(|| {
                let library = self.library.lock().unwrap();
                let home = library.home.as_ref()?;
                home.recent.iter().chain(&home.top).find(|t| t.uri == uri).cloned()
            })
    }

    async fn like(&self, uri: &str, liked: bool) -> Result<()> {
        self.account.api.set_liked(uri, liked).await?;
        self.liked_changes.fetch_add(1, Ordering::SeqCst);
        if let Some(list) = self.store.list(LIKED).await {
            let mut list = (*list).clone();
            apply_like(&mut list, uri, liked, self.find(uri));
            self.store.put_list(LIKED, list).await;
        }
        Ok(())
    }

    async fn create(self: &Arc<Self>, name: &str, uris: &[String]) -> Result<()> {
        let Account { api, me } = &*self.account;
        let mut playlist = api.create_playlist(name, me).await?;
        let (added, snapshot, result) = self.add_batches(&playlist.id, uris).await;
        if added > 0 {
            playlist.snapshot = snapshot.into();
            playlist.total = added as u32;
        }
        let tracks: Option<Vec<_>> = uris[..added].iter().map(|uri| self.find(uri)).collect();
        if let Some(tracks) = tracks {
            let list = TrackList::new(&playlist.snapshot, added, tracks);
            self.store.put_list(&playlist_key(&playlist.id), list).await;
        }
        self.change_playlists(|playlists| playlists.insert(0, playlist.clone())).await;
        self.send(Event::PlaylistCreated(playlist));
        self.refresh_soon(REFRESH_DELAY);
        result
    }

    async fn rename(self: &Arc<Self>, id: &str, name: &str) -> Result<()> {
        self.account.api.rename_playlist(id, name).await?;
        self.change_playlists(|playlists| {
            if let Some(playlist) = playlists.iter_mut().find(|p| p.id == id) {
                playlist.name = name.to_string().into();
            }
        })
        .await;
        self.send(Event::PlaylistChanged { id: id.into() });
        self.send(Event::Notice(format!("In „{name}“ umbenannt.")));
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let name = self.name(id);
        self.account.api.set_liked(&format!("spotify:playlist:{id}"), false).await?;
        self.change_playlists(|playlists| playlists.retain(|p| p.id != id)).await;
        self.store.remove(&playlist_key(id)).await;
        self.send(Event::Notice(format!("{name} gelöscht.")));
        Ok(())
    }

    async fn add(self: &Arc<Self>, id: &str, uris: &[String]) -> Result<()> {
        let (added, snapshot, result) = self.add_batches(id, uris).await;
        if added > 0 {
            let tracks: Option<Vec<_>> = uris[..added].iter().map(|uri| self.find(uri)).collect();
            self.content_changed(id, &snapshot, added as i64, |list| {
                list.tracks.extend(tracks?);
                list.total += added;
                Some(())
            })
            .await;
            let name = self.name(id);
            self.send(Event::Notice(match added {
                1 => format!("Zu {name} hinzugefügt."),
                _ => format!("{added} Titel zu {name} hinzugefügt."),
            }));
        }
        result
    }

    /// Anzahl der angekommenen Titel, letzter Snapshot und ein möglicher Fehler danach.
    async fn add_batches(&self, id: &str, uris: &[String]) -> (usize, String, Result<()>) {
        let (mut added, mut snapshot) = (0, String::new());
        for batch in uris.chunks(BATCH) {
            match self.account.api.add_items(id, batch).await {
                Ok(new) => (added, snapshot) = (added + batch.len(), new),
                Err(error) => return (added, snapshot, Err(error)),
            }
        }
        (added, snapshot, Ok(()))
    }

    async fn remove(self: &Arc<Self>, id: &str, uri: &str) -> Result<()> {
        let snapshot = self.account.api.remove_item(id, uri).await?;
        self.content_changed(id, &snapshot, -1, |list| {
            let before = list.tracks.len();
            list.tracks.retain(|track| track.uri != uri);
            list.total -= before - list.tracks.len();
            Some(())
        })
        .await;
        self.send(Event::Notice(format!("Aus {} entfernt.", self.name(id))));
        Ok(())
    }

    fn name(&self, id: &str) -> String {
        self.playlist(id).map_or("Playlist".into(), |playlist| format!("„{}“", playlist.name))
    }

    /// Zieht den Cache nach. Gelingt das nicht, passt der Snapshot nicht mehr und die Liste lädt neu.
    async fn content_changed(
        self: &Arc<Self>,
        id: &str,
        snapshot: &str,
        difference: i64,
        edit: impl FnOnce(&mut TrackList) -> Option<()>,
    ) {
        let key = playlist_key(id);
        let mut total = None;
        if let (Some(playlist), Some(list)) = (self.playlist(id), self.store.list(&key).await)
            && !snapshot.is_empty()
            && !list.tag.is_empty()
            && list.tag == playlist.snapshot
        {
            let mut list = (*list).clone();
            if edit(&mut list).is_some() {
                list.tag = snapshot.into();
                total = Some(list.total as u32);
                self.store.put_list(&key, list).await;
            }
        }
        self.change_playlists(|playlists| {
            if let Some(playlist) = playlists.iter_mut().find(|p| p.id == id) {
                playlist.snapshot = snapshot.to_string().into();
                playlist.total = total.unwrap_or((playlist.total as i64 + difference).max(0) as u32);
            }
        })
        .await;
        self.send(Event::PlaylistChanged { id: id.into() });
        self.refresh_soon(REFRESH_DELAY);
    }

    async fn change_playlists(&self, change: impl FnOnce(&mut Vec<Playlist>)) {
        let playlists = {
            let mut library = self.library.lock().unwrap();
            library.changes += 1;
            // Noch nichts geladen: Die laufende Abfrage bemerkt die Änderung und fragt neu.
            let Some(playlists) = &mut library.playlists else { return };
            change(playlists);
            playlists.clone()
        };
        self.send(Event::Playlists(playlists.clone()));
        self.store.write("playlists", Arc::new(playlists)).await;
    }

    fn refresh_soon(self: &Arc<Self>, delay: Duration) {
        let this = self.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = this.refresh_playlists().await;
        });
        if let Some(old) = self.refresh.lock().unwrap().replace(task.abort_handle()) {
            old.abort();
        }
    }
}

fn playlist_key(id: &str) -> String {
    format!("playlist-{id}")
}

fn album_key(id: &str) -> String {
    format!("album-{id}")
}

fn list_key(view: &View) -> Option<String> {
    match view {
        View::Liked => Some(LIKED.into()),
        View::Playlist(playlist) => Some(playlist_key(&playlist.id)),
        View::Album(album) => Some(album_key(&album.id)),
        View::Home | View::Search(_) | View::Settings => None,
    }
}

/// Lädt alle Seiten parallel und gibt sie in Reihenfolge weiter, die letzte mit `true`.
/// `expected` ist die vermutete Länge, `first` eine schon geladene erste Seite.
async fn load_pages<T, F>(
    expected: Option<usize>,
    first: Option<Page<T>>,
    fetch: impl Fn(usize) -> F,
    mut deliver: impl FnMut(Page<T>, bool),
) -> Result<usize>
where
    F: Future<Output = Result<Page<T>>>,
{
    let mut offset = 0;
    let mut total = expected.unwrap_or(0).max(1);
    if let Some(page) = first {
        (offset, total) = (PAGE, page.total);
        deliver(page, offset >= total);
        if offset >= total {
            return Ok(total);
        }
    }
    loop {
        let mut pages = stream::iter((offset..total).step_by(PAGE)).map(&fetch).buffered(PARALLEL);
        while let Some(page) = pages.next().await {
            let page = page?;
            offset += PAGE;
            total = page.total;
            deliver(page, offset >= total);
            if offset >= total {
                return Ok(total);
            }
        }
    }
}

/// Ab wo sich die Listen unterscheiden.
fn first_difference(old: &[Track], new: &[Track]) -> Option<usize> {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    (same < old.len() || same < new.len()).then_some(same)
}

/// Gleicht den Cache mit der ersten Seite ab. Neue Lieblingssongs stehen immer vorn, deshalb genügt
/// sie, solange auch die Gesamtzahl aufgeht. `None`: Die Liste muss ganz neu geladen werden.
fn merge_front(cached: &TrackList, page: &Page<Track>) -> Option<Vec<Track>> {
    let same = |new: usize| {
        let rest = &page.items[new..];
        page.total == cached.total + new
            && rest.len() <= cached.tracks.len()
            && (!rest.is_empty() || cached.tracks.is_empty())
            && rest.iter().zip(&cached.tracks).all(|(a, b)| a.uri == b.uri)
    };
    let new = (0..=page.items.len()).find(|&new| same(new))?;
    Some(page.items[..new].iter().chain(&cached.tracks).cloned().collect())
}

fn apply_like(list: &mut TrackList, uri: &str, liked: bool, track: Option<Track>) {
    let position = list.tracks.iter().position(|track| track.uri == uri);
    match (liked, position, track) {
        (true, Some(_), _) => {}
        (true, None, Some(track)) => {
            list.tracks.insert(0, track);
            list.total += 1;
        }
        (false, Some(position), _) => {
            list.tracks.remove(position);
            list.total = list.total.saturating_sub(1);
        }
        // Ohne Angaben zum Titel klärt es das nächste Laden.
        (true, None, None) | (false, None, _) => list.tag.clear(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        api::Api,
        cache::{Covers, tests::Temp},
    };
    use futures::channel::mpsc::UnboundedReceiver;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    pub struct Server {
        pub url: String,
        /// `METHODE /pfad?query` in der Reihenfolge des Eintreffens.
        pub log: Arc<Mutex<Vec<String>>>,
    }

    impl Server {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.log.lock().unwrap())
        }
    }

    fn offset(query: &str) -> usize {
        query.split('&').find_map(|part| part.strip_prefix("offset=")).map_or(0, |v| v.parse().unwrap())
    }

    /// Antwortet wie Spotify, frühe Seiten absichtlich später als hintere.
    pub async fn server(answer: impl Fn(&str, &str, &str) -> (u16, Value) + Send + Sync + 'static) -> Server {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let (seen, answer) = (log.clone(), Arc::new(answer));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (seen, answer) = (seen.clone(), answer.clone());
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let head = loop {
                        let mut part = [0; 4096];
                        let count = socket.read(&mut part).await.unwrap_or(0);
                        if count == 0 {
                            return;
                        }
                        request.extend(&part[..count]);
                        if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                            break String::from_utf8_lossy(&request[..end]).to_lowercase().find("content-length: ").map_or(
                                (end + 4, 0),
                                |at| {
                                    let text = String::from_utf8_lossy(&request[at + 16..end]).to_string();
                                    (end + 4, text.lines().next().unwrap().trim().parse::<usize>().unwrap())
                                },
                            );
                        }
                    };
                    while request.len() < head.0 + head.1 {
                        let mut part = [0; 4096];
                        let count = socket.read(&mut part).await.unwrap_or(0);
                        if count == 0 {
                            return;
                        }
                        request.extend(&part[..count]);
                    }
                    let text = String::from_utf8_lossy(&request).to_string();
                    let mut line = text.split(' ');
                    let (method, target) = (line.next().unwrap(), line.next().unwrap());
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));
                    seen.lock().unwrap().push(format!("{method} {target}"));
                    let (status, body) = answer(method, path, query);
                    tokio::time::sleep(Duration::from_millis(60 - offset(query).min(200) as u64 / 5)).await;
                    let body = body.to_string();
                    let head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all((head + &body).as_bytes()).await;
                });
            }
        });
        Server { url, log }
    }

    pub fn drain(events: &mut UnboundedReceiver<Event>) -> Vec<Event> {
        std::iter::from_fn(|| events.try_recv().ok()).collect()
    }

    pub fn session(server: &Server, temp: &Temp) -> (Arc<Session>, UnboundedReceiver<Event>) {
        let (sender, events) = futures::channel::mpsc::unbounded();
        let http = reqwest::Client::new();
        let out = Events::new(sender, Arc::new(Covers::new(http, None)));
        let account = Arc::new(Account { api: Api::mock(server.url.clone()), me: "me".into() });
        (Session::new(account, out, Store::new(Some(temp.0.clone()))), events)
    }

    fn uri(number: usize) -> String {
        format!("spotify:track:{number}")
    }

    fn json_track(number: usize) -> Value {
        json!({"type": "track", "uri": uri(number), "name": format!("T{number}")})
    }

    /// Seite aus den Titeln `0..total`, jeder zehnte lässt sich nicht abspielen.
    fn page(query: &str, total: usize, key: &str) -> Value {
        let numbers = offset(query)..(offset(query) + PAGE).min(total);
        let items: Vec<_> = numbers.map(|n| if n % 10 == 9 { json!({key: null}) } else { json!({key: json_track(n)}) }).collect();
        json!({"items": items, "total": total})
    }

    fn track(number: usize) -> Track {
        Track { uri: uri(number).into(), ..Default::default() }
    }

    fn list(total: usize, numbers: impl IntoIterator<Item = usize>) -> TrackList {
        TrackList::new(COMPLETE, total, numbers.into_iter().map(track).collect())
    }

    /// Spielt Ereignisse nach wie die Oberfläche.
    fn shown(events: &[Event]) -> (Vec<String>, bool) {
        let (mut all, mut finished) = (Vec::new(), false);
        for event in events {
            if let Event::Tracks { start, tracks, done, .. } = event {
                assert!(*start <= all.len(), "Lücke bei {start}");
                all.truncate(*start);
                all.extend(tracks.iter().map(|t| t.uri.to_string()));
                finished = *done;
            }
        }
        (all, finished)
    }

    fn count(events: &[Event]) -> usize {
        events.iter().filter(|e| matches!(e, Event::Tracks { .. })).count()
    }

    fn playlist(snapshot: &str, total: u32) -> Playlist {
        Playlist { id: "p".into(), name: "Küche".into(), own: true, snapshot: snapshot.to_string().into(), total, ..Default::default() }
    }

    fn know(session: &Session, playlist: Playlist) {
        session.library.lock().unwrap().playlists = Some(vec![playlist]);
    }

    #[tokio::test]
    async fn pages_arrive_in_order_whatever_was_expected() {
        for (real, expected) in [(0, None), (1, None), (230, None), (230, Some(230)), (230, Some(40)), (60, Some(400)), (100, Some(100))] {
            let mut seen = Vec::new();
            let mut done = Vec::new();
            let fetch = |offset: usize| async move {
                tokio::time::sleep(Duration::from_millis(30 - offset.min(290) as u64 / 10)).await;
                anyhow::Ok(Page { items: (offset..(offset + PAGE).min(real).max(offset)).collect(), total: real })
            };
            let total = load_pages(expected, None, fetch, |page, last| {
                seen.extend(page.items);
                done.push(last);
            })
            .await
            .unwrap();
            assert_eq!((total, &seen), (real, &(0..real).collect::<Vec<_>>()));
            assert_eq!(done.iter().position(|last| *last), Some(done.len() - 1));
        }
        let failing = |offset| async move {
            if offset == 50 { Err(anyhow::anyhow!("weg")) } else { Ok(Page { items: vec![offset], total: 200 }) }
        };
        let mut seen = Vec::new();
        assert!(load_pages(Some(200), None, failing, |page, _| seen.extend(page.items)).await.is_err());
        assert_eq!(seen, [0]);
    }

    #[test]
    fn merges_new_liked_songs_from_the_first_page() {
        let page = |total, numbers: &[usize]| Page { items: numbers.iter().map(|&n| track(n)).collect(), total };
        let uris = |tracks: Option<Vec<Track>>| tracks.map(|t| t.iter().map(|t| t.uri.to_string()).collect::<Vec<_>>());
        let cached = list(5, 1..=4);
        let expect = |numbers: &[usize]| Some(numbers.iter().map(|&n| uri(n)).collect::<Vec<_>>());
        assert_eq!(uris(merge_front(&cached, &page(5, &[1, 2]))), expect(&[1, 2, 3, 4]));
        assert_eq!(uris(merge_front(&cached, &page(7, &[8, 9, 1, 2]))), expect(&[8, 9, 1, 2, 3, 4]));
        // Weiter hinten entfernt, vorn getauscht, oder mehr Neues als auf die Seite passt.
        assert_eq!(merge_front(&cached, &page(4, &[1, 2])), None);
        assert_eq!(merge_front(&cached, &page(5, &[8, 1])), None);
        assert_eq!(merge_front(&cached, &page(7, &[8, 9])), None);
        assert_eq!(uris(merge_front(&list(0, []), &page(1, &[3]))), expect(&[3]));
        assert_eq!(uris(merge_front(&list(0, []), &page(0, &[]))), expect(&[]));
    }

    #[test]
    fn finds_first_difference() {
        let tracks = |numbers: &[usize]| numbers.iter().map(|&n| track(n)).collect::<Vec<_>>();
        assert_eq!(first_difference(&tracks(&[1, 2]), &tracks(&[1, 2])), None);
        assert_eq!(first_difference(&tracks(&[1, 2]), &tracks(&[1, 3])), Some(1));
        assert_eq!(first_difference(&tracks(&[1, 2]), &tracks(&[1])), Some(1));
        assert_eq!(first_difference(&[], &tracks(&[1])), Some(0));
    }

    #[test]
    fn likes_keep_the_list_right() {
        let mut liked = list(3, [1, 2]);
        apply_like(&mut liked, &uri(5), true, Some(track(5)));
        apply_like(&mut liked, &uri(1), false, None);
        assert_eq!((liked.tracks.clone(), liked.total, liked.tag.as_str()), (vec![track(5), track(2)], 3, COMPLETE));
        apply_like(&mut liked, &uri(9), true, None);
        assert_eq!((liked.tracks.len(), liked.tag.as_str()), (2, ""));
    }

    #[tokio::test]
    async fn playlist_loads_in_order_and_then_comes_from_the_cache() {
        let temp = Temp::new("playlist");
        let server = server(|_, _, query| (200, page(query, 230, "item"))).await;
        let (first, mut events) = session(&server, &temp);
        first.open(1, View::Playlist(playlist("a", 230))).await;
        let seen = drain(&mut events);
        let expected: Vec<_> = (0..230).filter(|n| n % 10 != 9).map(uri).collect();
        assert_eq!(shown(&seen), (expected.clone(), true));
        assert_eq!((count(&seen), server.take().len()), (5, 5));

        // Neustart mit gleichem Snapshot: keine Anfrage.
        let (second, mut events) = session(&server, &temp);
        second.clone().open(2, View::Playlist(playlist("a", 230))).await;
        let seen = drain(&mut events);
        assert_eq!((shown(&seen), count(&seen), server.take().len()), ((expected.clone(), true), 1, 0));

        // Neuer Snapshot, gleicher Inhalt: geprüft, aber nichts ersetzt.
        second.open(3, View::Playlist(playlist("b", 230))).await;
        assert_eq!((count(&drain(&mut events)), server.take().len()), (1, 5));
    }

    #[tokio::test]
    async fn falls_back_when_short_answers_are_empty() {
        let temp = Temp::new("fields");
        let server = server(|_, _, query| match query.contains("fields") {
            true => (200, json!({"items": [{}, {}], "total": 60})),
            false => (200, page(query, 60, "track")),
        })
        .await;
        let (session, mut events) = session(&server, &temp);
        session.open(1, View::Playlist(playlist("a", 0))).await;
        assert_eq!(shown(&drain(&mut events)).0.len(), 54);
        assert_eq!(server.take().iter().filter(|line| line.contains("fields")).count(), 1);
    }

    #[tokio::test]
    async fn liked_songs_need_one_request_when_unchanged() {
        let temp = Temp::new("liked");
        let total = Arc::new(AtomicU64::new(120));
        let current = total.clone();
        let server = server(move |_, path, query| match path {
            "/me/tracks" => (200, page(query, current.load(Ordering::SeqCst) as usize, "track")),
            _ => (200, json!([true])),
        })
        .await;
        let (first, mut events) = session(&server, &temp);
        first.clone().open(1, View::Liked).await;
        assert_eq!((shown(&drain(&mut events)).0.len(), server.take().len()), (108, 3));
        // Frisch geladen beantwortet der Cache auch, ob ein Titel dabei ist.
        first.check_liked(uri(3)).await;
        first.check_liked(uri(900)).await;
        assert!(matches!(&drain(&mut events)[..], [Event::Liked { liked: true, .. }, Event::Liked { liked: false, .. }]));
        assert!(server.take().is_empty());

        let (second, mut events) = session(&server, &temp);
        // Ungeprüfter Cache darf das nicht.
        second.check_liked(uri(900)).await;
        assert!(matches!(&drain(&mut events)[..], [Event::Liked { liked: true, .. }]));
        server.take();
        second.clone().open(2, View::Liked).await;
        assert_eq!((count(&drain(&mut events)), server.take().len()), (1, 1));
        // Weiter hinten fehlt etwas: neu laden, aber nur den Rest ersetzen.
        total.store(80, Ordering::SeqCst);
        second.set_fresh(LIKED, false);
        second.open(3, View::Liked).await;
        let seen = drain(&mut events);
        assert!(matches!(&seen[1], Event::Tracks { start: 72, tracks, done: true, .. } if tracks.is_empty()), "{seen:?}");
        assert_eq!((shown(&seen).0.len(), server.take().len()), (72, 2));
    }

    #[tokio::test]
    async fn search_keeps_page_order_and_remembers() {
        let temp = Temp::new("search");
        let server = server(|_, _, query| {
            let start = offset(query);
            let items: Vec<_> = (start..start + 10).map(json_track).collect();
            let playlists = json!({"items": [null, {"id": "p", "name": "P"}]});
            (200, json!({"tracks": {"items": items}, "playlists": playlists}))
        })
        .await;
        let (session, mut events) = session(&server, &temp);
        session.clone().open(1, View::Search("Abba".into())).await;
        let seen = drain(&mut events);
        assert!(matches!(&seen[0], Event::Found { playlists, .. } if playlists.len() == 1));
        assert_eq!(shown(&seen), ((0..30).map(uri).collect(), true));
        assert_eq!(server.take().len(), 3);
        session.open(2, View::Search(" abba".into())).await;
        assert_eq!(shown(&drain(&mut events)).0.len(), 30);
        assert!(server.take().is_empty());
    }

    #[tokio::test]
    async fn home_survives_one_failure_but_not_two() {
        let temp = Temp::new("home");
        let server = server(|_, path, _| match path {
            "/me/player/recently-played" => {
                let item = |n| json!({"track": json_track(n)});
                (200, json!({"items": [item(1), item(2), item(1)]}))
            }
            _ => (500, json!({})),
        })
        .await;
        let (ok, mut events) = session(&server, &temp);
        ok.open(1, View::Home).await;
        assert!(matches!(&drain(&mut events)[..], [Event::Home(home)] if home.recent.len() == 2 && home.top.is_empty()));

        let broken = super::tests::server(|_, _, _| (500, json!({}))).await;
        let (empty, mut events) = session(&broken, &Temp::new("home-empty"));
        empty.open(1, View::Home).await;
        assert!(matches!(&drain(&mut events)[..], [Event::LoadFailed { ticket: 1, .. }]));
        let (cached, mut events) = session(&broken, &temp);
        cached.show_cached().await;
        cached.open(1, View::Home).await;
        assert!(matches!(&drain(&mut events)[..], [Event::Home(_), Event::Home(_), Event::Notice(_)]));
    }

    #[tokio::test]
    async fn edits_update_cache_and_library() {
        let temp = Temp::new("edits");
        let server = server(|method, path, query| match (method, path) {
            ("GET", _) => (200, page(query, 3, "item")),
            ("POST", "/me/playlists") => (201, json!({"id": "n", "name": "Neu", "owner": {"id": "me"}, "snapshot_id": "n0"})),
            ("POST", _) => (201, json!({"snapshot_id": "b"})),
            ("DELETE", "/playlists/p/items") => (200, json!({"snapshot_id": "c"})),
            _ => (200, Value::Null),
        })
        .await;
        let (session, mut events) = session(&server, &temp);
        know(&session, playlist("a", 3));
        session.clone().open(1, View::Playlist(playlist("a", 3))).await;
        drain(&mut events);
        server.take();

        session.edit(Command::AddToPlaylist { id: "p".into(), uris: vec![uri(1)] }).await;
        let seen = drain(&mut events);
        assert!(matches!(&seen[0], Event::Playlists(p) if p[0].snapshot == "b" && p[0].total == 4), "{seen:?}");
        assert!(matches!(&seen[1], Event::PlaylistChanged { id } if id == "p"));
        assert!(matches!(&seen[2], Event::Notice(text) if text == "Zu „Küche“ hinzugefügt."));
        session.edit(Command::RemoveFromPlaylist { id: "p".into(), uri: uri(1) }).await;
        drain(&mut events);
        // Die Ansicht kennt nur den alten Snapshot und bekommt trotzdem ohne Anfrage den neuen Stand.
        server.take();
        session.clone().open(2, View::Playlist(playlist("a", 3))).await;
        assert_eq!(shown(&drain(&mut events)).0, [uri(0), uri(2)]);
        assert!(server.take().is_empty());

        // Zweihundertfünfzig Titel gehen in drei Paketen raus.
        let uris = (0..250).map(uri).collect();
        session.edit(Command::CreatePlaylist { name: "Neu".into(), uris }).await;
        let seen = drain(&mut events);
        assert!(matches!(&seen[0], Event::Playlists(p) if p.len() == 2 && p[0].id == "n"));
        assert!(matches!(&seen[1], Event::PlaylistCreated(p) if p.total == 250 && p.snapshot == "b" && p.own));
        assert_eq!(server.take().len(), 4);

        session.edit(Command::RenamePlaylist { id: "p".into(), name: "Bad".into() }).await;
        assert!(matches!(&drain(&mut events)[0], Event::Playlists(p) if p[1].name == "Bad"));
        session.edit(Command::DeletePlaylist { id: "p".into() }).await;
        assert!(matches!(&drain(&mut events)[0], Event::Playlists(p) if p.len() == 1));
        assert_eq!(server.take(), ["PUT /playlists/p", "DELETE /me/library?uris=spotify%3Aplaylist%3Ap"]);
        assert!(session.store.list("playlist-p").await.is_none());
        session.close();
    }

    #[tokio::test]
    async fn prefetch_is_limited_and_open_joins_it() {
        let temp = Temp::new("prefetch");
        let server = server(|_, _, query| (200, page(query, 5, "item"))).await;
        let (session, mut events) = session(&server, &temp);
        let view = |id: &'static str| View::Playlist(Playlist { id: id.into(), ..playlist("a", 5) });
        for id in ["1", "1", "2", "3", "4"] {
            session.clone().prefetch(view(id));
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(session.prefetch.lock().unwrap().running.len(), 2);
        session.clone().open(1, view("1")).await;
        assert_eq!(shown(&drain(&mut events)), ((0..5).map(uri).collect(), true));
        tokio::time::sleep(Duration::from_millis(400)).await;
        // „3“ wurde von „4“ verdrängt, „1“ kam nur einmal dran.
        let paths: Vec<_> = server.take().iter().map(|line| line.split('?').next().unwrap().to_string()).collect();
        assert_eq!(paths.len(), 3, "{paths:?}");
        assert!(paths.contains(&"GET /playlists/4/items".to_string()));
        session.clone().prefetch(view("1"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(server.take().is_empty() && drain(&mut events).is_empty());
    }
}
