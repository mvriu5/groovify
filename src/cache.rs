//! Zwischenspeicher auf der Platte unter `~/.groovify/cache`: Listen des Kontos und Cover.

use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::task::spawn_blocking;

use crate::model::Track;

/// Steht am Anfang jeder Datei. Ältere Formate gelten als nicht vorhanden.
const HEADER: &[u8] = b"groovify 1\n";
const MAX_COVERS: u64 = 200 << 20;
const MAX_DATA: u64 = 50 << 20;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub fn root() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".groovify").join("cache"))
}

/// Kleiner Speicher, der den am längsten ungenutzten Eintrag verdrängt.
pub struct Lru<T> {
    max: usize,
    entries: VecDeque<(String, T)>,
}

impl<T: Clone> Lru<T> {
    pub fn new(max: usize) -> Self {
        Self { max, entries: VecDeque::new() }
    }

    pub fn get(&mut self, key: &str) -> Option<T> {
        let entry = self.remove(key)?;
        self.entries.push_front((key.into(), entry.clone()));
        Some(entry)
    }

    pub fn put(&mut self, key: &str, value: T) {
        self.remove(key);
        self.entries.push_front((key.into(), value));
        self.entries.truncate(self.max);
    }

    pub fn remove(&mut self, key: &str) -> Option<T> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        self.entries.remove(index).map(|(_, value)| value)
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.entries.iter().map(|(_, value)| value)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Vollständige Titelliste einer Ansicht.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackList {
    /// Snapshot der Playlist, zu dem die Titel gehören. Leer: Stand ist ungewiss.
    pub tag: String,
    /// Anzahl laut Spotify, einschließlich nicht abspielbarer Einträge.
    pub total: usize,
    /// Unix-Zeit des Ladens.
    pub saved: u64,
    pub tracks: Vec<Track>,
}

impl TrackList {
    pub fn new(tag: &str, total: usize, tracks: Vec<Track>) -> Self {
        Self { tag: tag.into(), total, saved: now(), tracks }
    }

    pub fn age(&self) -> Duration {
        Duration::from_secs(now().saturating_sub(self.saved))
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Daten eines Kontos. Schreibt der Reihe nach, damit nie ein älterer Stand gewinnt.
pub struct Store {
    /// `None`: ohne Platte, nur Arbeitsspeicher.
    root: Option<PathBuf>,
    disk: Arc<tokio::sync::Mutex<()>>,
    lists: Mutex<Lru<Arc<TrackList>>>,
    /// Nach dem Abmelden darf nichts mehr geschrieben werden.
    closed: Arc<AtomicBool>,
}

impl Store {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self { root, disk: Default::default(), lists: Mutex::new(Lru::new(16)), closed: Default::default() }
    }

    async fn on_disk<R: Send + 'static>(&self, work: impl FnOnce(&Path) -> R + Send + 'static) -> Option<R> {
        let root = self.root.clone()?;
        let guard = self.disk.clone().lock_owned().await;
        spawn_blocking(move || {
            let _guard = guard;
            work(&root)
        })
        .await
        .ok()
    }

    pub async fn read<T: DeserializeOwned + Send + 'static>(&self, key: &str) -> Option<T> {
        let name = file_name(key);
        self.on_disk(move |root| decode(&read_file(&root.join("data").join(name))?)).await?
    }

    pub async fn write<T: Serialize + Send + Sync + 'static>(&self, key: &str, value: Arc<T>) {
        let (name, closed) = (file_name(key), self.closed.clone());
        self.on_disk(move |root| {
            if !closed.load(Ordering::SeqCst)
                && let Ok(bytes) = encode(&*value)
            {
                let _ = write_file(&root.join("data").join(name), &bytes);
            }
        })
        .await;
    }

    pub async fn list(&self, key: &str) -> Option<Arc<TrackList>> {
        if let Some(list) = self.lists.lock().unwrap().get(key) {
            return Some(list);
        }
        let list: Arc<TrackList> = Arc::new(self.read(key).await?);
        let mut lists = self.lists.lock().unwrap();
        // Währenddessen kann ein neuerer Stand dazugekommen sein.
        if let Some(newer) = lists.get(key) {
            return Some(newer);
        }
        lists.put(key, list.clone());
        Some(list)
    }

    pub async fn put_list(&self, key: &str, list: TrackList) {
        let list = Arc::new(list);
        self.lists.lock().unwrap().put(key, list.clone());
        self.write(key, list).await;
    }

    pub async fn remove(&self, key: &str) {
        self.lists.lock().unwrap().remove(key);
        let name = file_name(key);
        self.on_disk(move |root| fs::remove_file(root.join("data").join(name))).await;
    }

    /// Sucht die Angaben zu einem Titel in den zuletzt benutzten Listen.
    pub fn find(&self, uri: &str) -> Option<Track> {
        let lists = self.lists.lock().unwrap();
        lists.values().flat_map(|list| &list.tracks).find(|track| track.uri == uri).cloned()
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Löscht den ganzen Ordner einschließlich der Cover.
    pub async fn clear(&self) -> io::Result<()> {
        self.lists.lock().unwrap().clear();
        self.on_disk(clear).await.unwrap_or(Ok(()))
    }
}

fn clear(root: &Path) -> io::Result<()> {
    let mut result = Ok(());
    // Lädt nebenher noch ein Cover, ist der Ordner beim ersten Versuch eventuell nicht leer.
    for _ in 0..3 {
        result = match fs::remove_dir_all(root) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => return Ok(()),
        };
        std::thread::sleep(Duration::from_millis(50));
    }
    result
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut bytes = HEADER.to_vec();
    serde_json::to_writer(&mut bytes, value)?;
    Ok(bytes)
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    serde_json::from_slice(bytes.strip_prefix(HEADER)?).ok()
}

/// Gehasht, weil Windows bei Spotify-IDs nicht zwischen Groß und Klein unterscheiden würde.
fn file_name(key: &str) -> String {
    Sha256::digest(key).iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

/// Liest eine Datei und merkt sich die Benutzung für [`trim`].
fn read_file(path: &Path) -> Option<Vec<u8>> {
    let bytes = fs::read(path).ok().filter(|bytes| !bytes.is_empty())?;
    let age = fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|time| time.elapsed().ok());
    if age.is_some_and(|age| age > DAY)
        && let Ok(file) = fs::File::options().write(true).open(path)
    {
        let _ = file.set_modified(SystemTime::now());
    }
    Some(bytes)
}

/// Schreibt erst daneben und benennt dann um, so bleibt nie eine halbe Datei zurück.
fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("{}-{count}.tmp", std::process::id()));
    let result = fs::write(&temp, bytes).and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Kürzt den Ordner auf vier Fünftel von `max`, lange nicht benutzte Dateien zuerst.
fn trim(folder: &Path, max: u64) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "tmp") {
            // Rest eines Absturzes, frische Dateien können einer zweiten Instanz gehören.
            if modified.elapsed().is_ok_and(|age| age > DAY) {
                let _ = fs::remove_file(path);
            }
        } else if meta.is_file() {
            files.push((modified, meta.len(), path));
        }
    }
    let mut size: u64 = files.iter().map(|file| file.1).sum();
    if size <= max {
        return;
    }
    files.sort();
    for (_, length, path) in files {
        if size <= max / 5 * 4 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            size -= length;
        }
    }
}

/// Bringt den Speicher beim Start auf seine erlaubte Größe. Blockiert.
pub fn trim_all(root: &Path) {
    trim(&root.join("covers"), MAX_COVERS);
    trim(&root.join("data"), MAX_DATA);
}

/// Lädt Bilder und behält sie auf der Platte. Hinter einer Bildadresse ändert sich nie der Inhalt.
pub struct Covers {
    http: reqwest::Client,
    root: Option<PathBuf>,
}

impl Covers {
    pub fn new(http: reqwest::Client, root: Option<PathBuf>) -> Self {
        Self { http, root }
    }

    /// Status und Inhalt.
    pub async fn get(&self, url: &str) -> Result<(u16, Vec<u8>)> {
        let path = self.root.as_ref().map(|root| root.join("covers").join(file_name(url)));
        if let Some(path) = path.clone()
            && let Some(bytes) = spawn_blocking(move || read_file(&path)).await?
        {
            return Ok((200, bytes));
        }
        let response = self.http.get(url).send().await?;
        let status = response.status().as_u16();
        let kind = response.headers().get("content-type").and_then(|kind| kind.to_str().ok());
        let is_image = kind.is_some_and(|kind| kind.starts_with("image/"));
        let bytes: Vec<u8> = response.bytes().await?.into();
        if let Some(path) = path
            && status == 200
            && is_image
        {
            let copy = bytes.clone();
            spawn_blocking(move || write_file(&path, &copy));
        }
        Ok((status, bytes))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Eigener Ordner je Test, verschwindet am Ende.
    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("groovify-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn list() -> TrackList {
        let track = Track { uri: "spotify:track:1".into(), name: "Müßiggang".into(), duration_ms: 5, ..Default::default() };
        TrackList { tag: "snap".into(), total: 3, saved: 7, tracks: vec![track] }
    }

    #[tokio::test]
    async fn survives_restart_and_ignores_corrupt_files() {
        let temp = Temp::new("roundtrip");
        let open = || Store::new(Some(temp.0.clone()));
        open().put_list("liked", list()).await;
        assert_eq!(*open().list("liked").await.unwrap(), list());
        assert!(open().list("Liked").await.is_none());

        let path = temp.0.join("data").join(file_name("liked"));
        let good = fs::read(&path).unwrap();
        let old = [b"groovify 0\n", &good[HEADER.len()..]].concat();
        for bad in [&good[..good.len() / 2], b"", b"\0\xff\0", HEADER, &old] {
            fs::write(&path, bad).unwrap();
            assert!(open().list("liked").await.is_none());
        }
        // Eine kaputte Datei lässt sich einfach ersetzen, ohne Reste.
        open().put_list("liked", list()).await;
        assert!(open().list("liked").await.is_some());
        assert_eq!(fs::read_dir(temp.0.join("data")).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn clear_removes_only_the_cache_and_close_stops_writes() {
        let temp = Temp::new("clear");
        fs::create_dir_all(&temp.0).unwrap();
        fs::write(temp.0.join("config.json"), "{}").unwrap();
        let store = Store::new(Some(temp.0.join("cache")));
        store.put_list("a", list()).await;
        store.close();
        store.clear().await.unwrap();
        store.write("a", Arc::new(list())).await;
        assert!(!temp.0.join("cache").exists() && temp.0.join("config.json").exists());
        assert!(store.list("a").await.is_none());
        store.clear().await.unwrap();
    }

    #[tokio::test]
    async fn covers_load_once_and_error_pages_are_not_kept() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicU64::new(0));
        let count = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                let mut request = [0; 2048];
                let read = socket.read(&mut request).await.unwrap();
                let kind = if request[..read].starts_with(b"GET /cover") { "image/jpeg" } else { "text/html" };
                let answer = format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: 4\r\nconnection: close\r\n\r\nBild");
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        let temp = Temp::new("covers");
        let covers = Covers::new(reqwest::Client::new(), Some(temp.0.clone()));
        for (path, expected) in [("cover", 1), ("portal", 3)] {
            for _ in 0..2 {
                assert_eq!(covers.get(&format!("{url}/{path}")).await.unwrap(), (200, b"Bild".to_vec()));
                // Das Schreiben läuft im Hintergrund.
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(requests.load(Ordering::SeqCst), expected);
        }
    }

    #[test]
    fn trims_oldest_files_first() {
        let temp = Temp::new("trim");
        for (name, days) in [("old", 3), ("mid", 2), ("new", 1), ("x.tmp", 5)] {
            write_file(&temp.0.join(name), &[1; 100]).unwrap();
            let file = fs::File::options().write(true).open(temp.0.join(name)).unwrap();
            file.set_modified(SystemTime::now() - DAY * days).unwrap();
        }
        trim(&temp.0, 300);
        assert!(temp.0.join("old").exists() && !temp.0.join("x.tmp").exists());
        trim(&temp.0, 250);
        assert!(!temp.0.join("old").exists() && temp.0.join("mid").exists() && temp.0.join("new").exists());
    }

    #[test]
    fn lru_drops_least_recently_used() {
        let mut lru = Lru::new(2);
        lru.put("a", 1);
        lru.put("b", 2);
        assert_eq!(lru.get("a"), Some(1));
        lru.put("c", 3);
        assert_eq!((lru.get("a"), lru.get("b"), lru.get("c")), (Some(1), None, Some(3)));
    }
}
