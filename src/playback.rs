//! Wiedergabe: steuert Connect-Geräte über die Web-API und den lokalen Soloist.

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use gpui::SharedString;
use rand::seq::IteratorRandom;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc::UnboundedReceiver, watch},
    task::JoinHandle,
    time::{Instant, sleep, sleep_until, timeout_at},
};

use crate::{
    api::{Api, ApiError, parse_track},
    backend::{Account, Events},
    library::{History, Session},
    model::{COLLECTION, Command, Device, DeviceKind, Event, Repeat, Settings, Soloist, Track, View},
    soloist::{self, Folder, Message, Service, Update, percent},
};

/// So lange zählt der eigene Befehl mehr als das, was Spotify meldet.
const HOLD: Duration = Duration::from_millis(1500);
const VOLUME_GAP: Duration = Duration::from_millis(250);
/// Mehr Titel nimmt Spotify ohne Kontext nicht zuverlässig an.
const WINDOW: usize = 100;

pub async fn run(
    events: Events,
    mut commands: UnboundedReceiver<Command>,
    mut account: watch::Receiver<Option<Arc<Session>>>,
    mut settings: watch::Receiver<Settings>,
) {
    let accents = events.clone();
    let output = Output {
        send: Box::new(move |event| events.send(event)),
        accent: Box::new(move |cover| accents.accent(cover)),
    };
    let mut player = Player::new(output, settings.borrow().clone());
    if player.folder.as_ref().is_some_and(Folder::has_key) {
        player.start_soloist(None);
    }
    loop {
        let volume_due = player.volume_sent + VOLUME_GAP;
        let poll_due = player.next_poll;
        let may_poll = player.session.is_some() && player.poll.is_none();
        tokio::select! {
            command = commands.recv() => match command {
                Some(command) => player.command(command).await,
                None => return,
            },
            changed = account.changed() => {
                if changed.is_err() {
                    return;
                }
                let account = account.borrow_and_update().clone();
                player.set_account(account).await;
            }
            changed = settings.changed() => {
                if changed.is_err() {
                    return;
                }
                player.settings = settings.borrow_and_update().clone();
                player.restart_if_needed().await;
            }
            update = next_update(&mut player.service) => player.update(update).await,
            result = finished(&mut player.poll) => player.polled(result),
            _ = sleep_until(volume_due), if player.pending_volume.is_some() => player.send_volume().await,
            _ = sleep_until(poll_due), if may_poll => player.start_poll(),
        }
        player.save_last().await;
    }
}

async fn next_update(service: &mut Option<Service>) -> Option<Update> {
    match service {
        Some(service) => service.updates.recv().await,
        None => std::future::pending().await,
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LastTrack {
    track: Track,
    at: i64,
}

type PollResult = (u64, Result<Value>, Option<History>);
type Poll = JoinHandle<PollResult>;

async fn finished(poll: &mut Option<Poll>) -> Option<PollResult> {
    let Some(running) = poll else { return std::future::pending().await };
    let result = running.await.ok();
    *poll = None;
    result
}

/// Was die Oberfläche gerade anzeigt.
#[derive(Default)]
struct Shown {
    track: Option<Track>,
    context: Option<String>,
    /// `None`: Nach einem Titelwechsel noch nicht gemeldet.
    playing: Option<bool>,
    position_ms: u32,
    since: Option<Instant>,
    volume: Option<f32>,
    shuffle: Option<bool>,
    repeat: Option<Repeat>,
}

impl Shown {
    fn position(&self) -> u32 {
        let elapsed = match self.since {
            Some(since) if self.playing == Some(true) => since.elapsed().as_millis() as u32,
            _ => 0,
        };
        let end = self.track.as_ref().map(|t| t.duration_ms).filter(|ms| *ms > 0).unwrap_or(u32::MAX);
        (self.position_ms + elapsed).min(end)
    }
}

/// Bis wann gemeldete Werte nach einem eigenen Befehl ignoriert werden.
#[derive(Default)]
struct Holds {
    playing: Option<Instant>,
    volume: Option<Instant>,
    modes: Option<Instant>,
    /// Erwarteter Titel nach `Play`.
    track: Option<(String, Instant)>,
}

fn held(until: Option<Instant>) -> bool {
    until.is_some_and(|until| Instant::now() < until)
}

struct Start {
    view: View,
    uris: Vec<String>,
    track: Option<String>,
    shuffle: bool,
    repeat: Repeat,
}

/// Weg zur Oberfläche, in Tests ersetzbar.
struct Output {
    send: Box<dyn Fn(Event) + Send + Sync>,
    accent: Box<dyn Fn(SharedString) + Send + Sync>,
}

impl Output {
    fn send(&self, event: Event) {
        (self.send)(event);
    }
}

struct Player {
    session: Option<Arc<Session>>,
    pending_last: Option<LastTrack>,
    last_at: i64,
    next_history: Instant,
    restored: bool,
    events: Output,
    settings: Settings,
    folder: Option<Folder>,
    service: Option<Service>,
    soloist: Soloist,
    /// Der eigene Soloist spielt gerade. Dann kommt der Zustand von ihm statt von der Web-API.
    local_active: bool,
    devices: Vec<Device>,
    shown: Shown,
    holds: Holds,
    pending_volume: Option<f32>,
    volume_sent: Instant,

    poll: Option<Poll>,
    next_poll: Instant,
    /// Zählt Befehle, damit eine vorher begonnene Abfrage nicht mehr zählt.
    epoch: u64,
    /// So viele schnelle Abfragen folgen noch.
    burst: u32,
    errors: u32,
    empty_polls: u32,
    idle_since: Instant,
    /// Spotify hat die Lieblingssongs als Kontext abgelehnt.
    no_collection: bool,
}

impl Player {
    fn new(events: Output, settings: Settings) -> Self {
        let now = Instant::now();
        Self {
            events,
            session: None,
            pending_last: None,
            last_at: 0,
            next_history: now,
            restored: false,
            settings,
            folder: Folder::default(),
            service: None,
            soloist: Soloist::Off,
            local_active: false,
            devices: Vec::new(),
            shown: Shown::default(),
            holds: Holds::default(),
            pending_volume: None,
            volume_sent: now,
            poll: None,
            next_poll: now,
            epoch: 0,
            burst: 0,
            errors: 0,
            empty_polls: 0,
            idle_since: now,
            no_collection: false,
        }
    }

    async fn set_account(&mut self, session: Option<Arc<Session>>) {
        self.epoch += 1;
        self.show_track(None);
        self.show_context(None);
        self.last_at = 0;
        self.empty_polls = 0;
        self.next_history = Instant::now();
        self.next_poll = Instant::now();
        self.errors = 0;
        self.no_collection = false;
        self.pending_volume = None;
        if let Some(session) = &session {
            if let Some(last) = session.store.read::<LastTrack>("last-track").await {
                self.restore(last);
            } else if let Some(track) = session.cached_recent() {
                self.restore(LastTrack { track, at: 0 });
            }
            self.local("get_state", json!({}));
        } else {
            if self.local_active {
                self.local("pause", json!({}));
            }
            self.devices.clear();
            self.events.send(Event::Devices(Vec::new()));
        }
        self.session = session;
    }

    fn account(&self) -> Option<Arc<Account>> {
        self.session.as_ref().map(|session| session.account.clone())
    }

    async fn save_last(&mut self) {
        if let (Some(session), Some(last)) = (&self.session, self.pending_last.take()) {
            session.store.write("last-track", Arc::new(last)).await;
        }
    }

    // Anzeige: Ereignisse nur bei Änderungen

    fn show_track(&mut self, track: Option<Track>) {
        let restored = std::mem::take(&mut self.restored);
        if let Some(song) = &track
            && song.uri.starts_with("spotify:track:") && !song.name.is_empty()
            && (restored || self.shown.track.as_ref().is_none_or(|old| old.uri != song.uri || old.name.is_empty()))
        {
            self.last_at = time::OffsetDateTime::now_utc().unix_timestamp();
            self.pending_last = Some(LastTrack { track: song.clone(), at: self.last_at });
        }
        self.display_track(track);
    }

    fn restore(&mut self, last: LastTrack) {
        self.last_at = last.at;
        self.restored = true;
        self.display_track(Some(last.track));
        self.show_context(None);
        self.show_playing(false, 0);
    }

    fn display_track(&mut self, track: Option<Track>) {
        let same = match (&self.shown.track, &track) {
            (Some(old), Some(new)) => old.uri == new.uri && !old.name.is_empty()
                && !(old.cover.is_empty() && !new.cover.is_empty()),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.shown.track = track.clone();
        self.shown.playing = None;
        self.events.send(Event::NowPlaying(track.clone()));
        if let Some(track) = track.filter(|track| !track.cover.is_empty()) {
            (self.events.accent)(track.cover);
        }
    }

    /// Meldungen ohne Kontext zählen nicht: Den verschweigt Spotify auch mal mitten in einer Liste.
    fn show_reported_context(&mut self, context: Option<String>) {
        if let Some(context) = context {
            let liked = context.ends_with(":collection");
            self.show_context(Some(if liked { COLLECTION.into() } else { context }));
        }
    }

    fn show_context(&mut self, context: Option<String>) {
        if self.shown.context != context {
            self.shown.context = context.clone();
            self.events.send(Event::Context(context));
        }
    }

    fn show_playing(&mut self, playing: bool, position_ms: u32) {
        if self.shown.track.is_none() {
            return;
        }
        let jumped = self.shown.position().abs_diff(position_ms) > 1500;
        if self.shown.playing == Some(playing) && !jumped {
            return;
        }
        if !playing && self.shown.playing != Some(false) {
            self.idle_since = Instant::now();
        }
        self.shown.playing = Some(playing);
        self.shown.position_ms = position_ms;
        self.shown.since = Some(Instant::now());
        self.events.send(if playing { Event::Playing { position_ms } } else { Event::Paused { position_ms } });
    }

    fn show_volume(&mut self, volume: f32) {
        if self.shown.volume.is_none_or(|old| percent(old) != percent(volume)) {
            self.shown.volume = Some(volume);
            self.events.send(Event::Volume(volume));
        }
    }

    fn show_shuffle(&mut self, shuffle: bool) {
        if self.shown.shuffle.replace(shuffle) != Some(shuffle) {
            self.events.send(Event::Shuffle(shuffle));
        }
    }

    fn show_repeat(&mut self, repeat: Repeat) {
        if self.shown.repeat.replace(repeat) != Some(repeat) {
            self.events.send(Event::Repeat(repeat));
        }
    }

    fn show_devices(&mut self, devices: Vec<Device>) {
        if self.devices != devices {
            self.devices = devices;
            self.events.send(Event::Devices(self.devices.clone()));
        }
    }

    /// Holt die Oberfläche nach einem Fehlschlag auf den wirklichen Stand zurück.
    fn show_again(&mut self) {
        self.holds = Holds::default();
        if let Some(playing) = self.shown.playing {
            let position_ms = self.shown.position();
            self.events.send(if playing { Event::Playing { position_ms } } else { Event::Paused { position_ms } });
        }
        if let Some(shuffle) = self.shown.shuffle {
            self.events.send(Event::Shuffle(shuffle));
        }
        if let Some(repeat) = self.shown.repeat {
            self.events.send(Event::Repeat(repeat));
        }
    }

    // Geräte

    fn active(&self) -> Option<&Device> {
        self.devices.iter().find(|d| d.active && !d.restricted)
    }

    fn mark_local(&self, device: &mut Device) {
        let id = self.folder.as_ref().and_then(Folder::device_id);
        device.local = self.soloist == Soloist::Ready
            && (id.is_some_and(|id| id == device.id) || device.name.as_ref() == soloist::NAME);
    }

    /// Nimmt ein einzelnes gemeldetes Gerät in die Liste auf.
    fn note_device(&mut self, device: Device) {
        let mut devices = self.devices.clone();
        for other in &mut devices {
            other.active = false;
        }
        match devices.iter_mut().find(|d| d.id == device.id) {
            Some(known) => *known = device,
            None => devices.push(device),
        }
        self.show_devices(devices);
    }

    fn activate_in_list(&mut self, id: &str) {
        let mut devices = self.devices.clone();
        for device in &mut devices {
            device.active = !id.is_empty() && device.id == id;
        }
        self.show_devices(devices);
    }

    async fn fetch_devices(&mut self, api: &Account) -> Result<()> {
        let found = api.api.call(Method::GET, "/me/player/devices", &[], None).await?;
        let mut devices = parse_devices(&found);
        for device in &mut devices {
            self.mark_local(device);
            if self.local_active {
                device.active = device.local;
            }
        }
        self.show_devices(devices);
        Ok(())
    }

    /// Sucht das Gerät für den Start, wenn gerade keines aktiv ist.
    async fn pick(&mut self, api: &Account) -> Result<Option<Device>> {
        // Gleich nach dem Öffnen startet Soloist oft noch.
        let until = Instant::now() + Duration::from_secs(4);
        let mut waited = false;
        for attempt in 0..4 {
            self.fetch_devices(api).await?;
            if self.active().is_none() && !waited {
                waited = true;
                let mut changed = false;
                while matches!(self.soloist, Soloist::Working(_)) {
                    let Ok(update) = timeout_at(until, next_update(&mut self.service)).await else { break };
                    // Boxen, weil `update` selbst wieder Geräte abfragt.
                    Box::pin(self.update(update)).await;
                    changed = true;
                }
                if changed {
                    self.fetch_devices(api).await?;
                }
            }
            let missing = self.soloist == Soloist::Ready && !self.devices.iter().any(|d| d.local);
            if self.active().is_some() || !missing || attempt == 3 {
                break;
            }
            // Soloist läuft, ist bei Spotify aber noch nicht angekommen.
            if attempt == 0 {
                self.local("activate", json!({}));
            }
            sleep(Duration::from_millis(500)).await;
        }
        Ok(choose(&self.devices).cloned())
    }

    // Soloist

    fn local(&self, name: &str, fields: Value) {
        if let Some(service) = &self.service {
            service.send(name, fields);
        }
    }

    fn show_soloist(&mut self, state: Soloist) {
        self.soloist = state.clone();
        self.events.send(Event::Soloist(state));
    }

    fn start_soloist(&mut self, key: Option<String>) {
        let Some(folder) = self.folder.clone() else { return };
        let volume = self.shown.volume.or_else(saved_volume).unwrap_or(0.6);
        self.show_soloist(Soloist::Working("Startet Soloist …".into()));
        self.service = Some(Service::start(folder, key, volume, self.settings.normalization));
    }

    async fn stop_soloist(&mut self) {
        if let Some(service) = self.service.take() {
            service.stop().await;
        }
        self.disconnected();
    }

    fn disconnected(&mut self) {
        if self.local_active {
            self.local_active = false;
            let position = self.shown.position();
            self.show_playing(false, position);
            self.poll_soon();
        }
    }

    /// Die Lautheit gilt erst nach einem Neustart. Laufende Musik unterbricht das nicht.
    async fn restart_if_needed(&mut self) {
        let outdated = self.service.as_ref().is_some_and(|s| s.normalization != self.settings.normalization);
        let playing = self.local_active && self.shown.playing == Some(true);
        let settled = matches!(self.soloist, Soloist::Ready | Soloist::NeedsPairing { .. });
        if outdated && settled && !playing {
            self.stop_soloist().await;
            self.start_soloist(None);
        }
    }

    async fn update(&mut self, update: Option<Update>) {
        match update {
            // Der Dienst hat aufgegeben, der letzte Zustand bleibt stehen.
            None => {
                self.service = None;
                self.disconnected();
            }
            Some(Update::Disconnected) => self.disconnected(),
            Some(Update::State(state)) => {
                let ready = state == Soloist::Ready;
                self.show_soloist(state);
                if ready && let Some(account) = self.account() {
                    let _ = self.fetch_devices(&account).await;
                }
            }
            Some(Update::Message(message)) => self.message(message).await,
        }
    }

    async fn message(&mut self, message: Message) {
        match message {
            Message::Auth { active, .. } | Message::Active(active) => {
                self.set_local_active(active).await;
                if active {
                    self.local("get_state", json!({}));
                }
            }
            Message::State { active, playing, track, context, position, volume, modes } => {
                self.set_local_active(active).await;
                if self.follows_local() {
                    self.show_track(track);
                    self.show_reported_context(context);
                    self.show_playing(playing, position.now());
                    self.show_shuffle(modes.shuffle);
                    self.show_repeat(modes.repeat);
                    if !held(self.holds.volume) {
                        self.show_volume(volume);
                    }
                }
            }
            _ if !self.follows_local() => {}
            Message::Track(track) => {
                let playing = self.shown.playing.unwrap_or(true);
                self.show_track(track);
                if self.shown.playing.is_none() {
                    self.show_playing(playing, 0);
                }
            }
            Message::Context(context) => self.show_reported_context(context),
            Message::Playing(playing) => {
                let position = self.shown.position();
                self.show_playing(playing, position);
            }
            Message::Position(position) => {
                let playing = self.shown.playing.unwrap_or(true);
                self.show_playing(playing, position.now());
            }
            Message::Volume(volume) if !held(self.holds.volume) => self.show_volume(volume),
            Message::Volume(_) => {}
            Message::Modes(modes) => {
                self.show_shuffle(modes.shuffle);
                self.show_repeat(modes.repeat);
            }
            Message::Error => {
                self.events.send(Event::Notice("Soloist konnte das nicht ausführen.".into()));
                self.show_again();
                self.local("get_state", json!({}));
            }
        }
    }

    fn follows_local(&self) -> bool {
        self.local_active && self.session.is_some()
    }

    async fn set_local_active(&mut self, active: bool) {
        if self.local_active == active {
            return;
        }
        self.local_active = active;
        self.epoch += 1;
        if !active {
            return self.poll_soon();
        }
        self.empty_polls = 0;
        match self.devices.iter().find(|d| d.local).map(|d| d.id.clone()) {
            Some(id) => self.activate_in_list(&id),
            None => {
                if let Some(account) = self.account() {
                    let _ = self.fetch_devices(&account).await;
                }
            }
        }
    }

    // Abfragen

    fn poll_soon(&mut self) {
        self.burst = 4;
        self.next_poll = Instant::now() + Duration::from_millis(300);
    }

    fn start_poll(&mut self) {
        let Some(session) = self.session.clone() else { return };
        if self.local_active {
            // Kostet nichts und fängt verpasste Meldungen ab.
            self.local("get_state", json!({}));
            self.next_poll = Instant::now() + Duration::from_secs(60);
            return;
        }
        let epoch = self.epoch;
        let check_history = Instant::now() >= self.next_history && self.burst == 0
            && (self.restored || self.shown.track.is_none() || self.empty_polls > 0);
        self.poll = Some(tokio::spawn(async move {
            let query = [("additional_types", "track,episode")];
            let result = session.account.api.call(Method::GET, "/me/player", &query, None).await;
            let history = if check_history && result.as_ref().is_ok_and(player_idle) {
                Some(session.history().await.unwrap_or_default())
            } else {
                None
            };
            (epoch, result, history)
        }));
    }

    fn polled(&mut self, result: Option<PollResult>) {
        let Some((epoch, result, history)) = result else {
            self.next_poll = Instant::now() + Duration::from_secs(10);
            return;
        };
        // Überholt, die nächste Abfrage ist schon geplant.
        if epoch != self.epoch {
            return;
        }
        match result {
            Ok(value) => {
                self.errors = 0;
                self.apply(parse_player(&value));
                if let Some(history) = history {
                    self.next_history = Instant::now() + Duration::from_secs(300);
                    let at = history.played_at.unwrap_or_default();
                    if (self.shown.track.is_none() || self.restored)
                        && (self.last_at == 0 || at > self.last_at)
                        && let Some(track) = history.tracks.into_iter().next()
                    {
                        self.pending_last = Some(LastTrack { track: track.clone(), at });
                        self.restore(LastTrack { track, at });
                    }
                }
            }
            // Ohne Hinweis: Das Netz kann kurz weg sein, und bei jedem Versuch zu melden nervt.
            Err(_) => self.errors += 1,
        }
        let delay = self.next_delay();
        self.burst = self.burst.saturating_sub(1);
        self.next_poll = Instant::now() + delay;
    }

    fn next_delay(&self) -> Duration {
        let left = match (&self.shown.track, self.shown.playing) {
            (Some(track), Some(true)) => Some(track.duration_ms.saturating_sub(self.shown.position())),
            _ => None,
        };
        poll_delay(self.errors, self.burst > 0, left, self.idle_since.elapsed())
    }

    fn apply(&mut self, remote: Option<Remote>) {
        let Some(mut remote) = remote else {
            self.empty_polls += 1;
            // Beim Gerätewechsel meldet Spotify kurz nichts.
            if self.empty_polls >= 2 && self.burst <= 1 {
                if self.shown.track.as_ref().is_some_and(|track| track.uri.starts_with("spotify:track:")) {
                    self.restored = true;
                    self.show_context(None);
                    self.show_playing(false, 0);
                } else {
                    self.show_track(None);
                }
                self.activate_in_list("");
            }
            return;
        };
        self.empty_polls = 0;
        if let Some((wanted, until)) = &self.holds.track {
            let arrived = remote.track.as_ref().is_some_and(|t| t.uri.as_ref() == wanted);
            if !arrived && held(Some(*until)) {
                return;
            }
            self.holds.track = None;
        }
        self.mark_local(&mut remote.device);
        if held(self.holds.volume) {
            remote.device.volume = self.active().map_or(remote.device.volume, |d| d.volume);
        } else if let Some(volume) = remote.device.volume {
            self.show_volume(volume);
        }
        self.note_device(remote.device);
        self.show_track(remote.track);
        self.show_reported_context(remote.context);
        if self.shown.playing.is_none() || !held(self.holds.playing) {
            self.show_playing(remote.playing, remote.position_ms);
        }
        if !held(self.holds.modes) {
            self.show_shuffle(remote.shuffle);
            self.show_repeat(remote.repeat);
        }
    }

    // Befehle

    async fn command(&mut self, command: Command) {
        match command {
            Command::SetupSoloist { key } => return self.setup(key).await,
            Command::RemoveSoloist => return self.remove().await,
            Command::Volume(volume) => {
                self.pending_volume = Some(volume);
                self.shown.volume = Some(volume);
                self.holds.volume = Some(Instant::now() + HOLD);
                return;
            }
            _ => {}
        }
        let Some(account) = self.account() else {
            return self.events.send(Event::Notice("Nicht angemeldet.".into()));
        };
        let refresh = matches!(command, Command::RefreshDevices);
        if !refresh {
            self.epoch += 1;
        }
        if let Err(error) = self.control(&account, command).await {
            self.show_again();
            self.events.send(if device_gone(&error) { Event::NeedsDevice } else { Event::Notice(explain(&error)) });
        }
        // Erst ab jetzt kann Spotify den neuen Stand kennen.
        if !refresh {
            self.poll_soon();
        }
    }

    async fn control(&mut self, account: &Account, command: Command) -> Result<()> {
        let api = &account.api;
        let local = self.local_active;
        let hold = Some(Instant::now() + HOLD);
        match command {
            Command::Play { view, uris, track, shuffle, repeat } => {
                self.play(account, Start { view, uris, track, shuffle, repeat }).await?;
            }
            Command::Resume => {
                if self.restored && let Some(song) = &self.shown.track {
                    let uri = song.uri.to_string();
                    return self.play(account, Start {
                        view: View::Home, uris: vec![uri.clone()], track: Some(uri),
                        shuffle: self.shown.shuffle.unwrap_or(false), repeat: self.shown.repeat.unwrap_or(Repeat::Off),
                    }).await;
                }
                if local {
                    self.local("play", json!({}));
                } else if self.active().is_none() {
                    return self.wake(account).await;
                } else {
                    match api.call(Method::PUT, "/me/player/play", &[], None).await {
                        Err(error) if device_gone(&error) => return self.wake(account).await,
                        result => ignore_refusal(result)?,
                    }
                }
                let position = self.shown.position();
                self.show_playing(true, position);
                self.holds.playing = Some(Instant::now() + HOLD);
            }
            Command::Pause => {
                if local {
                    self.local("pause", json!({}));
                } else {
                    match api.call(Method::PUT, "/me/player/pause", &[], None).await {
                        // Nirgends aktiv heißt auch: Es läuft nichts.
                        Err(error) if device_gone(&error) => {}
                        result => ignore_refusal(result)?,
                    }
                }
                let position = self.shown.position();
                self.show_playing(false, position);
                self.holds.playing = Some(Instant::now() + HOLD);
            }
            Command::Next | Command::Previous => {
                self.holds.track = None;
                let next = matches!(command, Command::Next);
                if local {
                    self.local(if next { "skip_next" } else { "skip_prev" }, json!({}));
                } else {
                    let path = if next { "/me/player/next" } else { "/me/player/previous" };
                    api.call(Method::POST, path, &[], None).await?;
                }
            }
            Command::Seek(to) => {
                if local {
                    self.local("seek", json!({"position_ms": to}));
                } else {
                    api.call(Method::PUT, "/me/player/seek", &[("position_ms", &to.to_string())], None).await?;
                }
                let playing = self.shown.playing.unwrap_or(false);
                self.show_playing(playing, to);
                self.holds.playing = Some(Instant::now() + HOLD);
            }
            Command::Shuffle(shuffle) => {
                self.holds.modes = hold;
                if local {
                    self.local("set_shuffle", json!({"enabled": shuffle}));
                } else if self.active().is_some() {
                    api.call(Method::PUT, "/me/player/shuffle", &[("state", bool_name(shuffle))], None).await?;
                }
                self.show_shuffle(shuffle);
            }
            Command::Repeat(repeat) => {
                self.holds.modes = hold;
                if local {
                    // Die Reihenfolge gibt Spotify vor.
                    let (track, context) = ("set_repeat_track", "set_repeat_context");
                    let steps = match repeat {
                        Repeat::Off => [(track, false), (context, false)],
                        Repeat::All => [(track, false), (context, true)],
                        Repeat::One => [(context, false), (track, true)],
                    };
                    for (name, enabled) in steps {
                        self.local(name, json!({"enabled": enabled}));
                    }
                } else if self.active().is_some() {
                    api.call(Method::PUT, "/me/player/repeat", &[("state", repeat_name(repeat))], None).await?;
                }
                self.show_repeat(repeat);
            }
            Command::AddToQueue(uri) => {
                if local {
                    self.local("add_to_queue", json!({"uri": uri}));
                } else {
                    api.call(Method::POST, "/me/player/queue", &[("uri", &uri)], None).await?;
                }
                self.events.send(Event::Notice("Kommt als Nächstes.".into()));
            }
            Command::RefreshDevices => {
                let result = self.fetch_devices(account).await;
                // Auch ohne Änderung melden, die Oberfläche wartet darauf.
                self.events.send(Event::Devices(self.devices.clone()));
                result?;
            }
            Command::Transfer { device } => {
                let play = self.shown.playing == Some(true);
                self.transfer(account, &device, play).await?;
                self.fetch_after_transfer(account, &device).await;
            }
            // Den Rest erledigt das Backend.
            _ => {}
        }
        Ok(())
    }

    async fn transfer(&mut self, account: &Account, device: &str, play: bool) -> Result<()> {
        let body = json!({"device_ids": [device], "play": play});
        account.api.call(Method::PUT, "/me/player", &[], Some(&body)).await?;
        if self.devices.iter().any(|d| d.id == device && !d.local) {
            self.local_active = false;
        }
        self.holds.volume = None;
        self.activate_in_list(device);
        Ok(())
    }

    /// Spotify braucht einen Moment, bis die Liste das neue Gerät als aktiv führt.
    async fn fetch_after_transfer(&mut self, account: &Account, device: &str) {
        sleep(Duration::from_millis(300)).await;
        if self.fetch_devices(account).await.is_ok() && self.devices.iter().any(|d| d.id == device && !d.active) {
            self.activate_in_list(device);
        }
    }

    /// Setzt auf einem passenden Gerät fort, obwohl gerade keines aktiv ist.
    async fn wake(&mut self, account: &Account) -> Result<()> {
        let Some(device) = self.pick(account).await? else {
            self.events.send(Event::NeedsDevice);
            return Ok(());
        };
        self.transfer(account, &device.id, true).await?;
        if self.shown.track.is_some() {
            let position = self.shown.position();
            self.show_playing(true, position);
            self.holds.playing = Some(Instant::now() + HOLD);
        }
        Ok(())
    }

    async fn play(&mut self, account: &Account, start: Start) -> Result<()> {
        let track = start.first();
        if track.is_none() && context(&start.view, &account.me).is_none() {
            self.events.send(Event::Notice("Hier gibt es nichts abzuspielen.".into()));
            return Ok(());
        }
        let mut device = match self.active().cloned() {
            Some(device) => Some(device),
            None => self.pick(account).await?,
        };
        for attempt in 0..2 {
            let Some(target) = &device else { break };
            match self.start_on(account, &target.id, &start, track.as_deref()).await {
                Err(error) if device_gone(&error) => {
                    if attempt == 0 {
                        let gone = target.id.clone();
                        self.local_active &= !target.local;
                        self.pick(account).await?;
                        // Steht es noch in der Liste, war es nur kurz nicht erreichbar.
                        device = self.devices.iter().find(|d| d.id == gone).or(choose(&self.devices)).cloned();
                    }
                }
                Err(error) => return Err(error),
                Ok(()) => {
                    let id = target.id.clone();
                    self.activate_in_list(&id);
                    self.started(track);
                    self.show_context(start.view.context());
                    self.set_modes(account, &id, start.shuffle, start.repeat).await;
                    return Ok(());
                }
            }
        }
        self.show_again();
        self.events.send(Event::NeedsDevice);
        Ok(())
    }

    fn started(&mut self, track: Option<String>) {
        self.restored = false;
        let now = Instant::now();
        if self.shown.track.as_ref().is_some_and(|shown| Some(shown.uri.as_ref()) == track.as_deref()) {
            self.show_playing(true, 0);
            self.holds.playing = Some(now + HOLD);
        }
        self.holds.track = track.map(|track| (track, now + HOLD));
    }

    async fn start_on(&mut self, account: &Account, device: &str, start: &Start, track: Option<&str>) -> Result<()> {
        let query = [("device_id", device)];
        let send = async |body: Value| account.api.call(Method::PUT, "/me/player/play", &query, Some(&body)).await;
        let context = context(&start.view, &account.me).filter(|_| start.view != View::Liked || !self.no_collection);
        if let Some(context) = context {
            let mut body = json!({"context_uri": context});
            if let Some(track) = track {
                body["offset"] = json!({"uri": track});
            } else if let View::Playlist(playlist) = &start.view
                && start.shuffle
                && playlist.total > 0
            {
                body["offset"] = json!({"position": rand::random_range(0..playlist.total)});
            }
            match send(body).await {
                Err(error) if context_refused(&error) && (start.view == View::Liked || !start.uris.is_empty()) => {}
                result => return result.map(drop),
            }
        }
        // Aus der Seitenleiste gestartet, sind die Titel noch nicht geladen.
        let loaded = if start.uris.is_empty() { liked_uris(&account.api).await? } else { Vec::new() };
        let uris = if start.uris.is_empty() { &loaded } else { &start.uris };
        let (uris, position) = window(uris, track, start.shuffle);
        send(json!({"uris": uris, "offset": {"position": position}})).await?;
        self.no_collection |= start.view == View::Liked;
        Ok(())
    }

    /// Ein frisch geweckter Lautsprecher kennt die gewünschten Modi noch nicht.
    async fn set_modes(&mut self, account: &Account, device: &str, shuffle: bool, repeat: Repeat) {
        self.holds.modes = Some(Instant::now() + HOLD);
        let calls = [
            ("/me/player/shuffle", bool_name(shuffle), self.shown.shuffle == Some(shuffle)),
            ("/me/player/repeat", repeat_name(repeat), self.shown.repeat == Some(repeat)),
        ];
        for (path, state, known) in calls {
            if !known {
                // Schlägt das fehl, zeigt die nächste Abfrage den wirklichen Stand.
                let _ = account.api.call(Method::PUT, path, &[("state", state), ("device_id", device)], None).await;
            }
        }
        self.show_shuffle(shuffle);
        self.show_repeat(repeat);
        self.holds.modes = Some(Instant::now() + HOLD);
    }

    async fn send_volume(&mut self) {
        let Some(volume) = self.pending_volume.take() else { return };
        self.volume_sent = Instant::now();
        let level = percent(volume);
        if self.local_active {
            self.local("set_volume", json!({"volume": level}));
        } else if let Some(account) = self.account()
            && let Some(device) = self.active().filter(|d| d.volume.is_some()).map(|d| d.id.clone())
        {
            self.epoch += 1;
            // Die laufende Abfrage zählt nicht mehr, also neu planen.
            self.next_poll = self.next_poll.max(Instant::now() + HOLD);
            let query = [("volume_percent", &*level.to_string())];
            let result = account.api.call(Method::PUT, "/me/player/volume", &query, None).await;
            if let Err(error) = result
                && error.downcast_ref::<ApiError>().is_some_and(|e| e.status == 403)
            {
                // Merken, damit beim Ziehen nicht jeder Schritt einen Hinweis auslöst.
                let mut devices = self.devices.clone();
                devices.iter_mut().filter(|d| d.id == device).for_each(|d| d.volume = None);
                self.show_devices(devices);
                let text = "Die Lautstärke lässt sich auf diesem Gerät nicht ändern.";
                self.events.send(Event::Notice(text.into()));
            }
        }
        self.holds.volume = Some(Instant::now() + HOLD);
    }

    async fn setup(&mut self, key: String) {
        let key = key.trim().to_string();
        if !soloist::valid_key(&key) {
            self.events.send(Event::Notice("Das sieht nicht nach einem Schlüssel aus.".into()));
            return self.show_soloist(self.soloist.clone());
        }
        self.stop_soloist().await;
        self.start_soloist(Some(key));
    }

    async fn remove(&mut self) {
        self.stop_soloist().await;
        let result = match &self.folder {
            Some(folder) => folder.remove().await,
            None => Ok(()),
        };
        self.show_devices(self.devices.iter().filter(|d| !d.local).cloned().collect());
        self.show_soloist(match result {
            Ok(()) => Soloist::Off,
            Err(error) => Soloist::Failed(error.to_string().into()),
        });
    }
}

impl Start {
    /// Mit welchem Titel es losgeht. Zufällig, wenn gemischt und nichts ausgewählt ist.
    fn first(&self) -> Option<String> {
        match &self.track {
            Some(track) => Some(track.clone()),
            None if self.shuffle => self.uris.iter().choose(&mut rand::rng()).cloned(),
            None => self.uris.first().cloned(),
        }
    }
}

/// Die Lautstärke, die das Backend zuletzt gespeichert hat.
fn saved_volume() -> Option<f32> {
    let path = std::env::home_dir()?.join(".groovify").join("config.json");
    let config: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some(config["volume"].as_f64()? as f32)
}

fn poll_delay(errors: u32, burst: bool, left_ms: Option<u32>, idle: Duration) -> Duration {
    match left_ms {
        _ if errors > 0 => Duration::from_secs((5 << errors.min(5)).min(120)),
        _ if burst => Duration::from_secs(1),
        // Kurz nach dem Titelende nachsehen, was als Nächstes läuft.
        Some(left) if left > 0 => Duration::from_millis((left as u64 + 400).clamp(1000, 3000)),
        Some(_) => Duration::from_secs(3),
        None if idle > Duration::from_secs(300) => Duration::from_secs(30),
        None => Duration::from_secs(10),
    }
}

fn bool_name(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn repeat_name(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "off",
        Repeat::All => "context",
        Repeat::One => "track",
    }
}

fn context(view: &View, me: &str) -> Option<String> {
    match view {
        View::Liked => Some(format!("spotify:user:{me}:collection")),
        View::Playlist(playlist) => Some(format!("spotify:playlist:{}", playlist.id)),
        View::Album(album) => Some(format!("spotify:album:{}", album.id)),
        View::Home | View::Search(_) | View::Settings => None,
    }
}

/// Höchstens 100 Titel ab dem gewünschten und dessen Stelle darin. Gemischt sind es zufällige.
fn window<'a>(uris: &'a [String], track: Option<&'a str>, shuffle: bool) -> (Vec<&'a str>, usize) {
    let all = || uris.iter().map(String::as_str);
    if uris.len() > WINDOW && shuffle {
        let others = all().filter(|uri| Some(*uri) != track).choose_multiple(&mut rand::rng(), WINDOW - 1);
        return (track.into_iter().chain(others).collect(), 0);
    }
    match track.map(|track| (track, all().position(|uri| uri == track))) {
        // Noch nicht geladen, dann eben nur dieser Titel.
        Some((track, None)) => (vec![track], 0),
        found => {
            let index = found.and_then(|(_, index)| index).unwrap_or(0);
            let start = index.min(uris.len().saturating_sub(WINDOW));
            (all().skip(start).take(WINDOW).collect(), index - start)
        }
    }
}

/// Aktives Gerät, sonst dieser PC, sonst das erste, das Befehle annimmt.
fn choose(devices: &[Device]) -> Option<&Device> {
    let usable = || devices.iter().filter(|d| !d.restricted);
    usable().find(|d| d.active).or(usable().find(|d| d.local)).or(usable().next())
}

fn device_gone(error: &anyhow::Error) -> bool {
    error.downcast_ref::<ApiError>().is_some_and(|e| {
        e.status == 404 && (e.reason.contains("DEVICE") || e.message.to_lowercase().contains("device"))
    })
}

async fn liked_uris(api: &Api) -> Result<Vec<String>> {
    let page = api.call(Method::GET, "/me/tracks", &[("limit", "50")], None).await?;
    let items = page["items"].as_array().into_iter().flatten();
    Ok(items.filter_map(|item| parse_track(&item["track"], None)).map(|track| track.uri.to_string()).collect())
}

fn context_refused(error: &anyhow::Error) -> bool {
    error.downcast_ref::<ApiError>().is_some_and(|e| {
        matches!(e.status, 400 | 403 | 404) && e.reason != "PREMIUM_REQUIRED" && !device_gone(error)
    })
}

/// Pausieren, was schon pausiert ist, lehnt Spotify mit 403 ab. Das Ziel ist trotzdem erreicht.
fn ignore_refusal(result: Result<Value>) -> Result<()> {
    match result {
        Err(error)
            if error.downcast_ref::<ApiError>().is_some_and(|e| {
                e.status == 403 && e.reason != "PREMIUM_REQUIRED" && e.message.contains("Restriction")
            }) =>
        {
            Ok(())
        }
        result => result.map(drop),
    }
}

fn explain(error: &anyhow::Error) -> String {
    match error.downcast_ref::<ApiError>() {
        Some(e) if e.reason == "PREMIUM_REQUIRED" => "Dafür brauchst du Spotify Premium.".into(),
        Some(e) if e.status == 403 && e.message.contains("scope") => "Melde dich bitte einmal neu an.".into(),
        Some(e) if e.status == 403 => "Das geht gerade nicht.".into(),
        Some(e) if e.status >= 500 => "Spotify hat gerade ein Problem. Versuch es gleich noch einmal.".into(),
        None if error.is::<reqwest::Error>() => "Keine Verbindung zu Spotify.".into(),
        _ => error.to_string(),
    }
}

struct Remote {
    device: Device,
    track: Option<Track>,
    context: Option<String>,
    playing: bool,
    position_ms: u32,
    shuffle: bool,
    repeat: Repeat,
}

/// `None`: Es läuft nirgends etwas.
fn player_idle(player: &Value) -> bool {
    !player["device"].is_object() || (player["item"].is_null() && player["is_playing"] == false)
}

fn parse_player(player: &Value) -> Option<Remote> {
    if player_idle(player) {
        return None;
    }
    let repeat = match player["repeat_state"].as_str() {
        Some("context") => Repeat::All,
        Some("track") => Repeat::One,
        _ => Repeat::Off,
    };
    // Während des Abspielens gilt das Gerät immer als aktiv.
    let device = Device { active: true, ..parse_device(&player["device"]) };
    Some(Remote {
        device,
        track: parse_track(&player["item"], None).or_else(|| parse_episode(&player["item"])),
        context: player["context"]["uri"].as_str().map(Into::into),
        playing: player["is_playing"] == true,
        position_ms: player["progress_ms"].as_u64().unwrap_or(0) as u32,
        shuffle: player["shuffle_state"] == true,
        repeat,
    })
}

fn parse_episode(item: &Value) -> Option<Track> {
    if item["type"] != "episode" {
        return None;
    }
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let images = item["images"].as_array().into_iter().flatten();
    let cover = images.min_by_key(|i| i["width"].as_u64().unwrap_or(u64::MAX));
    Some(Track {
        uri: text(&item["uri"]).into(),
        name: text(&item["name"]).into(),
        artists: text(&item["show"]["name"]).into(),
        cover: cover.map(|i| text(&i["url"])).unwrap_or_default().into(),
        duration_ms: item["duration_ms"].as_u64().unwrap_or(0) as u32,
        ..Track::default()
    })
}

fn parse_devices(found: &Value) -> Vec<Device> {
    found["devices"].as_array().into_iter().flatten().map(parse_device).collect()
}

fn parse_device(device: &Value) -> Device {
    let kind = match device["type"].as_str().unwrap_or_default().to_lowercase().as_str() {
        "computer" => DeviceKind::Computer,
        "smartphone" | "tablet" => DeviceKind::Phone,
        "tv" | "castvideo" | "stb" | "gameconsole" => DeviceKind::Tv,
        _ => DeviceKind::Speaker,
    };
    let id = device["id"].as_str().unwrap_or_default().to_string();
    Device {
        // Ohne ID lässt sich ein Gerät nicht ansprechen.
        restricted: device["is_restricted"] == true || id.is_empty(),
        id,
        name: device["name"].as_str().unwrap_or("Unbekanntes Gerät").to_string().into(),
        kind,
        active: device["is_active"] == true,
        local: false,
        volume: device["volume_percent"]
            .as_u64()
            .filter(|_| device["supports_volume"] != false)
            .map(|volume| volume as f32 / 100.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Album, Playlist};

    fn player() -> Value {
        json!({
            "device": {"id": "d1", "is_active": true, "is_restricted": false, "name": "Handy", "type": "Smartphone",
                "volume_percent": 35, "supports_volume": true},
            "progress_ms": 1234, "is_playing": true, "repeat_state": "context", "shuffle_state": true,
            "item": {"type": "track", "uri": "spotify:track:1", "name": "A", "duration_ms": 200000,
                "artists": [{"name": "X"}], "album": {"id": "2", "name": "B", "images": []}}
        })
    }

    fn device(id: &str) -> Device {
        Device { id: id.into(), ..Device::default() }
    }

    fn api_error(status: u16, reason: &str, message: &str) -> anyhow::Error {
        ApiError { status, reason: reason.into(), message: message.into() }.into()
    }

    fn engine() -> (Player, futures::channel::mpsc::UnboundedReceiver<Event>) {
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        let events = Output {
            send: Box::new(move |event| sender.unbounded_send(event).unwrap()),
            accent: Box::new(|_| {}),
        };
        (Player::new(events, Settings::default()), receiver)
    }

    #[test]
    fn parses_player() {
        let remote = parse_player(&player()).unwrap();
        assert_eq!((remote.device.id.as_str(), remote.device.kind), ("d1", DeviceKind::Phone));
        assert_eq!((remote.device.volume, remote.device.restricted), (Some(0.35), false));
        assert_eq!(remote.track.unwrap().name.as_ref(), "A");
        assert_eq!((remote.playing, remote.position_ms), (true, 1234));
        assert_eq!((remote.shuffle, remote.repeat), (true, Repeat::All));
        assert!(parse_player(&Value::Null).is_none());
    }

    #[test]
    fn parses_episodes_and_ads() {
        let mut value = player();
        value["item"] = json!({"type": "episode", "uri": "spotify:episode:1", "name": "Folge", "duration_ms": 5,
            "show": {"name": "Sendung"}, "images": [{"url": "l", "width": 640}, {"url": "s", "width": 64}]});
        let track = parse_player(&value).unwrap().track.unwrap();
        assert_eq!((track.name.as_ref(), track.artists.as_ref(), track.cover.as_ref()), ("Folge", "Sendung", "s"));
        value["item"] = Value::Null;
        assert!(parse_player(&value).unwrap().track.is_none());
        value["is_playing"] = json!(false);
        assert!(parse_player(&value).is_none());
    }

    #[test]
    fn parses_devices() {
        let devices = parse_devices(&json!({"devices": [
            {"id": "a", "name": "TV", "type": "TV", "is_active": false, "is_restricted": false,
                "volume_percent": 50, "supports_volume": false},
            {"id": null, "name": "Box", "type": "Speaker", "is_active": true, "is_restricted": false}
        ]}));
        assert_eq!((devices[0].kind, devices[0].volume), (DeviceKind::Tv, None));
        assert!(devices[1].restricted && devices[1].active);
        assert!(parse_devices(&Value::Null).is_empty());
    }

    #[test]
    fn chooses_device() {
        let phone = device("phone");
        let local = Device { local: true, ..device("local") };
        let active = Device { active: true, ..device("active") };
        let blocked = Device { active: true, restricted: true, ..device("blocked") };
        let pick = |devices: &[Device]| choose(devices).map(|d| d.id.clone());
        assert_eq!(pick(&[phone.clone(), local.clone(), active]).as_deref(), Some("active"));
        assert_eq!(pick(&[phone.clone(), local]).as_deref(), Some("local"));
        assert_eq!(pick(&[blocked.clone(), phone]).as_deref(), Some("phone"));
        assert_eq!(pick(&[blocked]), None);
    }

    #[test]
    fn cuts_window() {
        let uris: Vec<_> = (0..250).map(|i| format!("t{i}")).collect();
        let (part, at) = window(&uris, Some("t120"), false);
        assert_eq!((part.len(), part[0], at), (100, "t120", 0));
        // Am Ende rutscht der Ausschnitt zurück, damit „Zurück“ noch geht.
        let (part, at) = window(&uris, Some("t240"), false);
        assert_eq!((part.len(), part[at]), (100, "t240"));
        // Kurze Listen bleiben ganz.
        let (part, at) = window(&uris[..30], Some("t7"), false);
        assert_eq!((part.len(), part[at]), (30, "t7"));
        assert_eq!(window(&uris, Some("neu"), false), (vec!["neu"], 0));
        assert_eq!(window(&[], None, false), (vec![], 0));

        let (part, at) = window(&uris, Some("t120"), true);
        let distinct: std::collections::HashSet<_> = part.iter().collect();
        assert_eq!((part[at], distinct.len()), ("t120", 100));
    }

    #[test]
    fn starts_somewhere() {
        let start = |track: Option<&str>, shuffle| Start {
            view: View::Home,
            uris: vec!["a".into(), "b".into()],
            track: track.map(Into::into),
            shuffle,
            repeat: Repeat::Off,
        };
        assert_eq!(start(Some("b"), true).first().as_deref(), Some("b"));
        assert_eq!(start(None, false).first().as_deref(), Some("a"));
        assert!(start(None, true).first().is_some());
    }

    #[test]
    fn names_contexts() {
        let playlist = Playlist { id: "p".into(), ..Playlist::default() };
        let album = Album { id: "a".into(), ..Album::default() };
        assert_eq!(context(&View::Playlist(playlist), "me").as_deref(), Some("spotify:playlist:p"));
        assert_eq!(context(&View::Album(album), "me").as_deref(), Some("spotify:album:a"));
        assert_eq!(context(&View::Liked, "me").as_deref(), Some("spotify:user:me:collection"));
        assert_eq!(context(&View::Search("x".into()), "me"), None);
    }

    #[test]
    fn sorts_errors() {
        let gone = [api_error(404, "NO_ACTIVE_DEVICE", ""), api_error(404, "", "Device not found")];
        assert!(gone.iter().all(|e| device_gone(e) && !context_refused(e)));
        assert!(context_refused(&api_error(400, "", "Can't have offset for context type")));
        assert!(!context_refused(&api_error(403, "PREMIUM_REQUIRED", "")));
        assert!(!context_refused(&api_error(500, "", "")));
        assert!(ignore_refusal(Err(api_error(403, "UNKNOWN", "Player command failed: Restriction violated"))).is_ok());
        assert!(ignore_refusal(Err(api_error(403, "PREMIUM_REQUIRED", "Restriction"))).is_err());
    }

    #[test]
    fn paces_polls() {
        let (short, long) = (Duration::ZERO, Duration::from_secs(600));
        assert_eq!(poll_delay(0, true, None, short), Duration::from_secs(1));
        assert_eq!(poll_delay(0, false, Some(60_000), short), Duration::from_secs(3));
        assert_eq!(poll_delay(0, false, Some(1200), short), Duration::from_millis(1600));
        assert_eq!(poll_delay(0, false, None, short), Duration::from_secs(10));
        assert_eq!(poll_delay(0, false, None, long), Duration::from_secs(30));
        assert_eq!(poll_delay(1, true, Some(1), short), Duration::from_secs(10));
        assert_eq!(poll_delay(40, false, None, short), Duration::from_secs(120));
    }

    #[tokio::test]
    async fn restores_cover_then_prefers_newer_history_and_live_playback() {
        use crate::{cache::tests::Temp, library::tests::{server, session}};
        let temp = Temp::new("last-track");
        let spotify = server(|_, path, _| match path {
            "/me/player" => (204, Value::Null),
            "/me/player/recently-played" => {
                let mut song = player()["item"].clone();
                song["uri"] = json!("spotify:track:2");
                song["album"]["images"] = json!([{"url":"phone.jpg","height":64}]);
                (200, json!({"items":[{"track":song,"played_at":"2025-01-01T00:00:00.000Z"}]}))
            }
            _ => (404, Value::Null),
        }).await;
        let (first, _events) = session(&spotify, &temp);
        let (mut original, _out) = engine();
        original.set_account(Some(first)).await;
        let mut live = player();
        live["item"]["album"]["images"] = json!([{"url":"cached.jpg","height":64}]);
        original.apply(parse_player(&live));
        original.pending_last.as_mut().unwrap().at = 1;
        original.save_last().await;

        let (second, _events) = session(&spotify, &temp);
        let (mut reopened, _out) = engine();
        reopened.set_account(Some(second)).await;
        assert_eq!(reopened.shown.track.as_ref().unwrap().cover.as_ref(), "cached.jpg");
        assert_eq!(reopened.shown.playing, Some(false));
        reopened.start_poll();
        let result = finished(&mut reopened.poll).await;
        reopened.polled(result);
        assert_eq!(reopened.shown.track.as_ref().unwrap().cover.as_ref(), "phone.jpg");
        assert_eq!(reopened.last_at, 1735689600);
        assert_eq!(reopened.shown.playing, Some(false));
        let older = History { tracks: vec![parse_track(&live["item"], None).unwrap()], played_at: Some(2) };
        reopened.polled(Some((reopened.epoch, Ok(Value::Null), Some(older))));
        assert_eq!(reopened.shown.track.as_ref().unwrap().cover.as_ref(), "phone.jpg");
        reopened.apply(parse_player(&live));
        assert!(!reopened.restored);
        assert_eq!(reopened.shown.playing, Some(true));
        reopened.set_account(None).await;
        assert!(reopened.shown.track.is_none());
    }

    #[tokio::test]
    async fn reports_only_changes_and_respects_own_commands() {
        let (mut player, mut events) = engine();
        let mut drain = move || {
            let mut names = Vec::new();
            while let Ok(event) = events.try_recv() {
                let name = format!("{event:?}");
                names.push(name.split([' ', '(', '{']).next().unwrap().to_string());
            }
            names
        };
        player.apply(parse_player(&self::player()));
        assert_eq!(drain(), ["Volume", "Devices", "NowPlaying", "Playing", "Shuffle", "Repeat"]);
        player.apply(parse_player(&self::player()));
        assert_eq!(drain(), [""; 0]);

        // Veraltete Meldung kurz nach dem eigenen Pausieren.
        player.show_playing(false, 1300);
        player.holds.playing = Some(Instant::now() + HOLD);
        assert_eq!(drain(), ["Paused"]);
        player.apply(parse_player(&self::player()));
        assert_eq!(drain(), [""; 0]);
        player.holds.playing = None;
        player.apply(parse_player(&self::player()));
        assert_eq!(drain(), ["Playing"]);

        // Nach `Play` zählt der alte Titel nicht mehr.
        player.started(Some("spotify:track:9".into()));
        let mut next = self::player();
        next["progress_ms"] = json!(90_000);
        player.apply(parse_player(&next));
        assert_eq!(drain(), [""; 0]);
        next["item"]["uri"] = json!("spotify:track:9");
        player.apply(parse_player(&next));
        assert_eq!(drain(), ["NowPlaying", "Playing"]);

        // Eine einzelne leere Antwort räumt noch nichts weg.
        player.apply(None);
        assert_eq!(drain(), [""; 0]);
        player.apply(None);
        assert_eq!(drain(), ["Paused", "Devices"]);
        assert!(player.restored);
        assert_eq!(player.shown.track.as_ref().unwrap().uri.as_ref(), "spotify:track:9");
    }

    #[tokio::test]
    async fn local_soloist_takes_over() {
        let (mut player, mut events) = engine();
        player.soloist = Soloist::Ready;
        player.devices = vec![Device { active: true, ..device("phone") }, Device { local: true, ..device("pc") }];
        player.set_local_active(true).await;
        assert!(player.local_active && player.active().is_some_and(|d| d.id == "pc"));
        assert!(matches!(events.try_recv(), Ok(Event::Devices(_))));

        // Ohne Anmeldung bei der Web-API zeigt die Oberfläche nichts an.
        let track = Track { uri: "spotify:track:1".into(), name: "A".into(), ..Track::default() };
        player.message(Message::Track(Some(track.clone()))).await;
        assert!(events.try_recv().is_err());

        player.shown.track = Some(track);
        player.shown.playing = Some(true);
        player.disconnected();
        assert!(!player.local_active);
        assert!(matches!(events.try_recv(), Ok(Event::Paused { .. })));
    }
}
