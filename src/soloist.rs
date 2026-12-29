//! Spotify Soloist: Spotifys eigener Abspieldienst, der auf diesem Rechner als Connect-Gerät läuft.

use std::{
    convert::Infallible,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::JoinHandle,
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::Message as Frame;
use crate::platform::{Announcement, Job, SOLOIST_DOWNLOAD, SOLOIST_EXE, contain, prepare, unpack};
use crate::model::{Normalization, Repeat, Soloist, Track, cover_at};

/// Unter diesem Namen erscheint das Gerät in Spotify.
pub const NAME: &str = "Groovify";

/// Jede Version läuft 90 Tage und beendet sich danach mit diesem Code.
const EXPIRED: i32 = 10;

/// Ordner mit Programm, Anmeldung und Zwischenspeicher.
#[derive(Clone)]
pub struct Folder(PathBuf);

impl Folder {
    pub fn default() -> Option<Self> {
        Some(Self(std::env::home_dir()?.join(".groovify").join("soloist")))
    }

    fn exe(&self) -> PathBuf {
        self.0.join("bin").join(SOLOIST_EXE)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    fn cache(&self) -> PathBuf {
        self.0.join("cache")
    }

    /// Merkt sich, dass die Kopplung schon einmal geklappt hat.
    fn paired(&self) -> PathBuf {
        self.0.join("paired")
    }

    pub fn has_key(&self) -> bool {
        self.data().join("credentials").join("api_key").exists()
    }

    pub fn device_id(&self) -> Option<String> {
        Some(std::fs::read_to_string(self.data().join(".device_id")).ok()?.trim().to_string())
    }

    fn port(&self) -> Option<u16> {
        std::fs::read_to_string(self.data().join("ws.port")).ok()?.trim().parse().ok()
    }

    /// Löscht alles samt Schlüssel und Anmeldung. Soloist muss dafür beendet sein.
    pub async fn remove(&self) -> Result<()> {
        // Windows gibt die Dateien eines beendeten Programms erst kurz danach frei.
        for _ in 0..20 {
            if !self.0.exists() || std::fs::remove_dir_all(&self.0).is_ok() {
                return Ok(());
            }
            sleep(Duration::from_millis(100)).await;
        }
        bail!("Der Schlüssel ließ sich nicht löschen.")
    }
}

pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 4096 && !key.contains(char::is_whitespace)
}

pub enum Update {
    State(Soloist),
    Message(Message),
    /// Die Verbindung ist weg, der letzte Stand gilt nicht mehr.
    Disconnected,
}

/// Läuft, bis der Wert verworfen wird.
pub struct Service {
    pub updates: UnboundedReceiver<Update>,
    pub normalization: Normalization,
    commands: UnboundedSender<Value>,
    task: JoinHandle<()>,
}

impl Service {
    /// `key` wird nur gebraucht, solange noch keiner hinterlegt ist oder er ersetzt werden soll.
    pub fn start(folder: Folder, key: Option<String>, volume: f32, normalization: Normalization) -> Self {
        let (sender, updates) = unbounded_channel();
        let (commands, command_receiver) = unbounded_channel();
        let options = Options { folder, volume, normalization, pairing: false.into() };
        let task = tokio::spawn(async move {
            if let Err(error) = options.supervise(key, &sender, command_receiver).await {
                let _ = sender.send(Update::State(Soloist::Failed(error.to_string().into())));
            }
        });
        Self { updates, normalization, commands, task }
    }

    pub fn send(&self, name: &str, fields: Value) {
        let mut command = json!({"type": "command", "command": name});
        if let (Value::Object(command), Value::Object(fields)) = (&mut command, fields) {
            command.extend(fields);
        }
        let _ = self.commands.send(command);
    }

    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Options {
    folder: Folder,
    volume: f32,
    normalization: Normalization,
    /// Wartet Soloist gerade auf die Kopplung?
    pairing: AtomicBool,
}

impl Options {
    async fn supervise(
        &self,
        key: Option<String>,
        updates: &UnboundedSender<Update>,
        mut commands: UnboundedReceiver<Value>,
    ) -> Result<()> {
        let folder = &self.folder;
        std::fs::create_dir_all(folder.data())?;
        std::fs::create_dir_all(folder.cache())?;
        if !folder.exe().exists() {
            download(folder, updates).await?;
        }
        if let Some(key) = key {
            save_key(folder, &key).await?;
        }
        let (mut fresh, mut failures) = (false, 0);
        loop {
            let _ = updates.send(Update::State(Soloist::Working("Startet Soloist …".into())));
            let started = Instant::now();
            let (code, error) = self.run(updates, &mut commands).await?;
            let _ = updates.send(Update::Disconnected);
            if started.elapsed() > Duration::from_secs(60) {
                (fresh, failures) = (false, 0);
            }
            if code == Some(EXPIRED) {
                ensure!(!fresh, "Spotify bietet gerade keine aktuelle Version von Soloist an.");
                download(folder, updates).await?;
                fresh = true;
                continue;
            }
            failures += 1;
            ensure!(failures < 3, explain(&error));
            sleep(Duration::from_secs(failures)).await;
        }
    }

    /// Ein Lauf des Programms. Gibt Exit-Code und letzte Fehlermeldung zurück.
    async fn run(
        &self,
        updates: &UnboundedSender<Update>,
        commands: &mut UnboundedReceiver<Value>,
    ) -> Result<(Option<i32>, String)> {
        for stale in ["ws.addr", "ws.port"] {
            let _ = std::fs::remove_file(self.folder.data().join(stale));
        }
        let mut command = program(&self.folder);
        command
            .args(["-n", NAME, "-w", "127.0.0.1:0", "-i", &percent(self.volume).to_string()])
            .args(["--volume-normalization", normalization_name(self.normalization)])
            .arg("-D")
            .arg(self.folder.data())
            .arg("-C")
            .arg(self.folder.cache())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().context("Soloist ließ sich nicht starten.")?;
        let job = contain(&child)?;
        let error = Arc::new(Mutex::new(String::new()));
        let mut logs = [
            tokio::spawn(watch_log(child.stdout.take(), error.clone(), updates.clone())),
            tokio::spawn(watch_log(child.stderr.take(), error.clone(), updates.clone())),
        ];
        let status = tokio::select! {
            status = child.wait() => status?,
            never = self.talk(updates, commands) => match never {},
            never = self.announce(&job) => match never {},
        };
        // Beendet auch den Hilfsprozess, der sonst die Ausgabe offen hält.
        drop(job);
        for log in &mut logs {
            let _ = timeout(Duration::from_millis(500), log).await;
        }
        let error = error.lock().unwrap().clone();
        Ok((status.code(), error))
    }

    /// Meldet Soloist im Netzwerk an, solange er auf die Kopplung wartet.
    async fn announce(&self, job: &Job) -> Infallible {
        self.pairing.store(false, Ordering::Relaxed);
        let mut announcement = None;
        loop {
            if !self.pairing.load(Ordering::Relaxed) {
                announcement = None;
            } else if announcement.is_none() {
                announcement = Announcement::start(job, &self.folder.device_id().unwrap_or_default());
            }
            sleep(Duration::from_millis(500)).await;
        }
    }

    /// Hält die WebSocket-Verbindung, solange das Programm läuft.
    async fn talk(&self, updates: &UnboundedSender<Update>, commands: &mut UnboundedReceiver<Value>) -> Infallible {
        let state = |state| {
            self.pairing.store(matches!(state, Soloist::NeedsPairing { .. }), Ordering::Relaxed);
            let _ = updates.send(Update::State(state));
        };
        let pairing = || Soloist::NeedsPairing { name: NAME.into() };
        let mut patience = Some(Instant::now() + Duration::from_secs(20));
        loop {
            let socket = match self.folder.port() {
                Some(port) => tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}")).await.ok(),
                None => None,
            };
            let Some((mut socket, _)) = socket else {
                if patience.is_some_and(|until| until < Instant::now()) {
                    patience = None;
                    state(Soloist::Failed("Soloist antwortet nicht.".into()));
                }
                sleep(Duration::from_millis(100)).await;
                continue;
            };
            patience = None;
            // Was für eine alte Verbindung gedacht war, ist überholt.
            while commands.try_recv().is_ok() {}
            // Nach dem Start meldet sich Soloist erst noch an. So lange nicht nach der Kopplung fragen.
            let mut login_until = None;
            loop {
                let login_over = async {
                    match login_until {
                        Some(until) => sleep_until(until).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    frame = socket.next() => match frame {
                        Some(Ok(Frame::Text(text))) => {
                            let Some(message) = parse(&text) else { continue };
                            if let Message::Auth { logged_in, .. } = message {
                                login_until = None;
                                if logged_in {
                                    let _ = std::fs::write(self.folder.paired(), "");
                                    state(Soloist::Ready);
                                    let get = json!({"type": "command", "command": "get_state"});
                                    if socket.send(Frame::text(get.to_string())).await.is_err() {
                                        break;
                                    }
                                } else if self.folder.paired().exists() {
                                    login_until = Some(Instant::now() + Duration::from_secs(15));
                                    state(Soloist::Working("Verbindet mit Spotify …".into()));
                                } else {
                                    state(pairing());
                                }
                            }
                            let _ = updates.send(Update::Message(message));
                        }
                        Some(Ok(_)) => {}
                        _ => break,
                    },
                    Some(command) = commands.recv() => {
                        if socket.send(Frame::text(command.to_string())).await.is_err() {
                            break;
                        }
                    }
                    _ = login_over => {
                        login_until = None;
                        state(pairing());
                    }
                }
            }
            let _ = updates.send(Update::Disconnected);
            sleep(Duration::from_millis(500)).await;
        }
    }
}

fn program(folder: &Folder) -> Command {
    let mut command = Command::new(folder.exe());
    prepare(&mut command);
    command.stdin(Stdio::null()).kill_on_drop(true);
    command
}

/// Lädt die aktuelle Version von Spotify und ersetzt die vorhandene.
async fn download(folder: &Folder, updates: &UnboundedSender<Update>) -> Result<()> {
    const FAILED: &str = "Soloist ließ sich nicht herunterladen.";
    let progress = |percent: u64| {
        let text = format!("Lädt Soloist herunter … {percent} %");
        let _ = updates.send(Update::State(Soloist::Working(text.into())));
    };
    progress(0);
    // Ohne Umleitungen kommt die Datei sicher von Spotify.
    let http = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()?;
    let mut response = http.get(SOLOIST_DOWNLOAD).send().await.context(FAILED)?;
    ensure!(response.status().is_success(), FAILED);
    let total = response.content_length().filter(|total| *total > 0);
    let (mut archive, mut shown) = (Vec::new(), 0);
    while let Some(chunk) = response.chunk().await.context(FAILED)? {
        archive.extend_from_slice(&chunk);
        let percent = total.map_or(0, |total| archive.len() as u64 * 100 / total);
        if percent > shown {
            shown = percent;
            progress(percent);
        }
    }
    let exe = folder.exe();
    tokio::task::spawn_blocking(move || unpack(&archive, &exe)).await?.context("Soloist ließ sich nicht entpacken.")
}

/// Übergibt den Schlüssel über die Standardeingabe, damit er in keiner Prozessliste steht.
async fn save_key(folder: &Folder, key: &str) -> Result<()> {
    const FAILED: &str = "Der Schlüssel ließ sich nicht speichern.";
    // Ein gerade beendeter Soloist hält den Ordner noch kurz gesperrt.
    for _ in 0..5 {
        let mut command = program(folder);
        command.args(["setup-api-key", "-D"]).arg(folder.data());
        let mut child =
            command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().context(FAILED)?;
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(format!("{key}\n").as_bytes()).await;
        }
        let status = timeout(Duration::from_secs(15), child.wait()).await.context(FAILED)??;
        if status.success() {
            return Ok(());
        }
        sleep(Duration::from_millis(300)).await;
    }
    bail!(FAILED)
}

/// Liest die Ausgabe mit, damit Soloist nicht blockiert, und merkt sich den letzten Fehler.
async fn watch_log(
    output: Option<impl AsyncRead + Unpin>,
    error: Arc<Mutex<String>>,
    updates: UnboundedSender<Update>,
) {
    let Some(output) = output else { return };
    let mut lines = BufReader::new(output).split(b'\n');
    while let Ok(Some(line)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&line);
        if line.starts_with("Error:") {
            *error.lock().unwrap() = line.trim().to_string();
        } else if line.contains("login failed") {
            let text = "Soloist konnte sich nicht anmelden. Prüfe, ob der Schlüssel stimmt.";
            let _ = updates.send(Update::State(Soloist::Failed(text.into())));
        }
    }
}

fn explain(error: &str) -> &'static str {
    if error.contains("another session is running") {
        "Soloist läuft schon in einem anderen Groovify-Fenster."
    } else if error.contains("API key") {
        "Der Schlüssel für Soloist fehlt. Hinterlege ihn noch einmal."
    } else {
        "Soloist ist unerwartet beendet worden."
    }
}

fn normalization_name(normalization: Normalization) -> &'static str {
    match normalization {
        Normalization::Off => "off",
        Normalization::Quiet => "quiet",
        Normalization::Normal => "normal",
        Normalization::Loud => "loud",
    }
}

pub fn percent(volume: f32) -> u32 {
    (volume.clamp(0., 1.) * 100.).round() as u32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    position_ms: u32,
    timestamp_ms: u64,
    speed: f64,
}

impl Position {
    /// Rechnet die Meldung auf jetzt hoch.
    pub fn now(&self) -> u32 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        self.at(now)
    }

    fn at(&self, now_ms: u64) -> u32 {
        // Unglaubwürdige Zeitstempel nicht mitrechnen.
        let elapsed = now_ms.checked_sub(self.timestamp_ms).filter(|ms| *ms < 3_600_000).unwrap_or(0);
        self.position_ms + (elapsed as f64 * self.speed.clamp(0., 4.)) as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Modes {
    pub shuffle: bool,
    pub repeat: Repeat,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Auth { logged_in: bool, active: bool },
    State { active: bool, playing: bool, track: Option<Track>, context: Option<String>, position: Position, volume: f32, modes: Modes },
    Track(Option<Track>),
    Context(Option<String>),
    Playing(bool),
    Volume(f32),
    Active(bool),
    Modes(Modes),
    Position(Position),
    Error,
}

fn parse(text: &str) -> Option<Message> {
    let value: Value = serde_json::from_str(text).ok()?;
    let volume = || value["volume"].as_f64().map(|volume| (volume / 100.) as f32);
    Some(match value["type"].as_str()? {
        "auth_state" => Message::Auth { logged_in: value["logged_in"] == true, active: value["is_active"] == true },
        "playback_state" => Message::State {
            active: value["is_active"] == true,
            playing: is_playing(&value["status"]),
            track: parse_entity(&value["item"]),
            context: parse_context(&value["context"]),
            position: parse_position(&value["position"]),
            volume: volume()?,
            modes: parse_modes(&value["options"]),
        },
        "track_changed" => Message::Track(parse_entity(&value["item"])),
        "context_changed" => Message::Context(parse_context(&value["context"])),
        "playback_changed" => Message::Playing(is_playing(&value["status"])),
        "volume_changed" => Message::Volume(volume()?),
        "device_changed" => Message::Active(value["is_active"] == true),
        "options_changed" => Message::Modes(parse_modes(&value["options"])),
        "position_sync" => Message::Position(parse_position(&value["position"])),
        "error" => Message::Error,
        _ => return None,
    })
}

fn parse_context(context: &Value) -> Option<String> {
    context["uri"].as_str().filter(|uri| !uri.is_empty()).map(Into::into)
}

fn is_playing(status: &Value) -> bool {
    // Beim Puffern geht es gleich weiter, das ist keine Pause.
    status == "playing" || status == "buffering"
}

fn parse_position(position: &Value) -> Position {
    Position {
        position_ms: position["position_ms"].as_f64().unwrap_or(0.) as u32,
        timestamp_ms: position["timestamp_ms"].as_f64().unwrap_or(0.) as u64,
        speed: position["speed"].as_f64().unwrap_or(0.),
    }
}

fn parse_modes(options: &Value) -> Modes {
    let repeat = match options["repeat"].as_str() {
        Some("context") => Repeat::All,
        Some("track") => Repeat::One,
        _ => Repeat::Off,
    };
    Modes { shuffle: options["shuffle"] == true, repeat }
}

fn parse_entity(item: &Value) -> Option<Track> {
    let uri = item["uri"].as_str().filter(|uri| !uri.is_empty())?;
    let name = |entity: &Value| entity["decorations"]["identity"]["name"].as_str().unwrap_or_default().to_string();
    let decorations = &item["decorations"];
    let parent = &decorations["parent"]["entity"];
    let creators: Vec<_> =
        decorations["creators"].as_array().into_iter().flatten().map(|creator| name(&creator["entity"])).collect();
    let cover = [decorations, &parent["decorations"]].into_iter().find_map(|d| {
        let covers = d["visual_identity"]["cover"].as_array()?;
        covers.iter().find(|c| c["size"] == "small").or(covers.first())?["url"].as_str()
    });
    let cover = cover.unwrap_or_default().replace("spotify:image:", "https://i.scdn.co/image/");
    Some(Track {
        uri: uri.to_string().into(),
        name: name(item).into(),
        // Folgen haben keine Künstler, dort steht die Sendung.
        artists: if creators.is_empty() { name(parent) } else { creators.join(", ") }.into(),
        album: name(parent).into(),
        album_id: parent["uri"].as_str().and_then(|uri| uri.strip_prefix("spotify:album:")).unwrap_or_default().to_string().into(),
        cover: cover_at(&cover, 64),
        duration_ms: decorations["playback"]["duration_ms"].as_f64().unwrap_or(0.) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_playback_state() {
        let image = format!("spotify:image:ab67616d00001e02{}", "a".repeat(24));
        let state = json!({
            "type": "playback_state", "status": "playing", "is_active": true, "volume": 40,
            "position": {"position_ms": 1000, "timestamp_ms": 5000, "speed": 1.0},
            "options": {"shuffle": true, "repeat": "track", "playback_speed": 1.0},
            "item": {"uri": "spotify:track:1", "entity_type": "track", "decorations": {
                "identity": {"name": "Lied"},
                "visual_identity": {"cover": [{"url": "groß", "size": "large"}, {"url": image, "size": "small"}]},
                "parent": {"entity": {"uri": "spotify:album:2", "decorations": {"identity": {"name": "Album"}}}},
                "creators": [
                    {"entity": {"decorations": {"identity": {"name": "X"}}}},
                    {"entity": {"decorations": {"identity": {"name": "Y"}}}}
                ],
                "playback": {"duration_ms": 180000}
            }}
        });
        let Some(Message::State { active, playing, track: Some(track), position, volume, modes, .. }) = parse(&state.to_string())
        else {
            panic!("kein Zustand")
        };
        assert!(active && playing);
        assert_eq!((track.name.as_ref(), track.artists.as_ref(), track.album.as_ref()), ("Lied", "X, Y", "Album"));
        assert_eq!((track.album_id.as_ref(), track.duration_ms), ("2", 180_000));
        assert_eq!(track.cover.as_ref(), format!("https://i.scdn.co/image/ab67616d00004851{}", "a".repeat(24)));
        assert_eq!((volume, modes), (0.4, Modes { shuffle: true, repeat: Repeat::One }));
        assert_eq!(position.at(7000), 3000);
        // Uhr geht nach oder Zeitstempel fehlt.
        assert_eq!(position.at(4000), 1000);
        assert_eq!(Position { timestamp_ms: 0, ..position }.at(1_800_000_000_000), 1000);
    }

    #[test]
    fn parses_small_messages() {
        let auth = r#"{"type":"auth_state","logged_in":false,"is_active":false,"device_name":"Groovify"}"#;
        assert_eq!(parse(auth), Some(Message::Auth { logged_in: false, active: false }));
        assert_eq!(parse(r#"{"type":"playback_changed","status":"buffering"}"#), Some(Message::Playing(true)));
        assert_eq!(parse(r#"{"type":"playback_changed","status":"idle"}"#), Some(Message::Playing(false)));
        assert_eq!(parse(r#"{"type":"volume_changed","volume":100}"#), Some(Message::Volume(1.)));
        assert_eq!(parse(r#"{"type":"device_changed","is_active":true}"#), Some(Message::Active(true)));
        assert_eq!(parse(r#"{"type":"track_changed","item":{"uri":"","entity_type":""}}"#), Some(Message::Track(None)));
        assert_eq!(parse(r#"{"type":"error","message":"command requires authentication"}"#), Some(Message::Error));
        assert_eq!(parse(r#"{"type":"command_result","command":"play"}"#), None);
        assert_eq!(parse("kein json"), None);
    }

    #[test]
    fn checks_keys() {
        assert!(valid_key("abc_123"));
        assert!(!valid_key("") && !valid_key("a b") && !valid_key("a\nb") && !valid_key(&"a".repeat(4097)));
    }

    #[tokio::test]
    async fn talks_over_websocket() {
        let folder = Folder(std::env::temp_dir().join(format!("groovify-talk-{}", std::process::id())));
        std::fs::create_dir_all(folder.data()).unwrap();
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(folder.data().join("ws.port"), server.local_addr().unwrap().port().to_string()).unwrap();
        let (sender, mut updates) = unbounded_channel();
        let (commands, mut receiver) = unbounded_channel();
        let options = Options { folder: folder.clone(), volume: 0.5, normalization: Normalization::Off, pairing: false.into() };
        let client = tokio::spawn(async move { match options.talk(&sender, &mut receiver).await {} });

        let (stream, _) = server.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let auth = r#"{"type":"auth_state","logged_in":true,"is_active":false,"device_name":"Groovify"}"#;
        socket.send(Frame::text(auth)).await.unwrap();
        assert!(socket.next().await.unwrap().unwrap().to_text().unwrap().contains("get_state"));
        assert!(matches!(updates.recv().await, Some(Update::State(Soloist::Ready))));
        assert!(matches!(updates.recv().await, Some(Update::Message(Message::Auth { logged_in: true, .. }))));
        commands.send(json!({"command": "pause"})).unwrap();
        assert!(socket.next().await.unwrap().unwrap().to_text().unwrap().contains("pause"));

        // Nach einem Abbruch verbindet er sich neu. Die Anmeldung war schon da, also erst abwarten.
        drop(socket);
        assert!(matches!(updates.recv().await, Some(Update::Disconnected)));
        let (stream, _) = server.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        socket.send(Frame::text(auth.replace("true", "false"))).await.unwrap();
        assert!(matches!(updates.recv().await, Some(Update::State(Soloist::Working(_)))));
        client.abort();
        folder.remove().await.unwrap();
    }

    /// Sucht wie die Spotify-App und fragt das gefundene Gerät nach seinem Namen.
    #[cfg(windows)]
    async fn find_in_network(id: &str) {
        let daemon = mdns_sd::ServiceDaemon::new().unwrap();
        let found = daemon.browse("_spotify-connect._tcp.local.").unwrap();
        let id: String = id.chars().filter(char::is_ascii_alphanumeric).take(12).collect();
        let search = async {
            loop {
                if let mdns_sd::ServiceEvent::ServiceResolved(service) = found.recv_async().await.unwrap()
                    && service.get_fullname().contains(&id)
                {
                    return service.get_port();
                }
            }
        };
        let port = timeout(Duration::from_secs(10), search).await.expect("Soloist im Netzwerk");
        let url = format!("http://127.0.0.1:{port}/zc?action=getInfo");
        let info: Value = reqwest::get(url).await.unwrap().json().await.unwrap();
        assert_eq!(info["remoteName"], NAME);
        let _ = daemon.shutdown();
    }

    #[cfg(windows)]
    fn exists(pid: u32) -> bool {
        let list = std::process::Command::new("tasklist").args(["/NH", "/FI", &format!("PID eq {pid}")]).output();
        String::from_utf8_lossy(&list.unwrap().stdout).contains(SOLOIST_EXE)
    }

    #[cfg(windows)]
    fn helpers(pid: u32) -> Vec<u32> {
        let query = format!(
            "(Get-CimInstance Win32_Process | Where-Object {{ $_.ParentProcessId -eq {pid} -and $_.Name -eq '{SOLOIST_EXE}' }}).ProcessId"
        );
        let list = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &query]).output().unwrap();
        String::from_utf8_lossy(&list.stdout).split_whitespace().map(|pid| pid.parse().unwrap()).collect()
    }

    #[cfg(target_os = "macos")]
    fn exists(pid: u32) -> bool {
        std::process::Command::new("ps").args(["-p", &pid.to_string()]).output().unwrap().status.success()
    }

    #[cfg(target_os = "macos")]
    fn helpers(pid: u32) -> Vec<u32> {
        let list = std::process::Command::new("pgrep").args(["-P", &pid.to_string()]).output().unwrap();
        String::from_utf8_lossy(&list.stdout).split_whitespace().map(|pid| pid.parse().unwrap()).collect()
    }

    /// Lädt das echte Programm in einen Testordner: `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore = "lädt Soloist von Spotify herunter"]
    async fn real_soloist() {
        let folder = Folder(std::env::temp_dir().join(format!("groovify-soloist-{}", std::process::id())));
        let mut service = Service::start(folder.clone(), Some("kein-echter-schluessel".into()), 0.5, Normalization::Normal);
        let mut seen = Vec::new();
        while let Ok(Some(update)) = timeout(Duration::from_secs(90), service.updates.recv()).await {
            if let Update::State(state) = update {
                seen.push(state.clone());
                if matches!(state, Soloist::NeedsPairing { .. } | Soloist::Failed(_)) {
                    break;
                }
            }
        }
        println!("{:?}", &seen[seen.len().saturating_sub(4)..]);
        assert_eq!(seen.last(), Some(&Soloist::NeedsPairing { name: NAME.into() }));
        assert!(seen.contains(&Soloist::Working("Lädt Soloist herunter … 100 %".into())));
        assert!(folder.has_key() && folder.device_id().is_some());
        #[cfg(windows)]
        find_in_network(&folder.device_id().unwrap()).await;
        let version = program(&folder).arg("--version").output().await.unwrap();
        println!("{}", String::from_utf8_lossy(&version.stdout));
        assert!(version.status.success());

        service.send("get_state", json!({}));
        let error = async {
            while let Some(update) = service.updates.recv().await {
                if matches!(update, Update::Message(Message::Error)) {
                    return true;
                }
            }
            false
        };
        assert!(timeout(Duration::from_secs(5), error).await.unwrap());

        let pid: u32 = std::fs::read_to_string(folder.data().join("soloist.pid")).unwrap().trim().parse().unwrap();
        let helpers = helpers(pid);
        println!("{} Hilfsprozesse", helpers.len());
        assert!(exists(pid) && helpers.iter().all(|pid| exists(*pid)));
        service.stop().await;
        sleep(Duration::from_millis(500)).await;
        assert!(!exists(pid) && !helpers.iter().any(|pid| exists(*pid)));

        // Ohne Schlüssel gibt Soloist auf.
        std::fs::remove_file(folder.data().join("credentials").join("api_key")).unwrap();
        let mut service = Service::start(folder.clone(), None, 0.5, Normalization::Off);
        let failed = async {
            while let Some(update) = service.updates.recv().await {
                if let Update::State(Soloist::Failed(message)) = update {
                    return message;
                }
            }
            "".into()
        };
        assert_eq!(timeout(Duration::from_secs(20), failed).await.unwrap(), explain("API key"));
        service.stop().await;
        folder.remove().await.unwrap();
        assert!(!folder.0.exists());
    }
}
