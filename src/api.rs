//! Schmaler Zugriff auf die Spotify-Web-API.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use reqwest::{Method, StatusCode, header::CONTENT_LENGTH};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::{
    auth::Token,
    model::{Album, Playlist, Track},
};

/// Ablehnung durch Spotify.
#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    /// Maschinenlesbar, zum Beispiel `NO_ACTIVE_DEVICE`. Oft leer.
    pub reason: String,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            403 => f.write_str("Spotify erlaubt diesen Zugriff nicht (403)."),
            status => write!(f, "Spotify antwortet mit Fehler {status}."),
        }
    }
}

impl std::error::Error for ApiError {}

/// Einträge pro Seite bei Listen.
pub const PAGE: usize = 50;
/// Mehr Treffer pro Anfrage lehnt Spotify bei der Suche ab.
pub const SEARCH_PAGE: usize = 10;

/// Nur was `parse_track` braucht, das macht die Antworten um ein Vielfaches kleiner.
const ITEM_FIELDS: &str = "total,next,items(item(type,uri,name,is_local,duration_ms,artists(name),album(id,name,images)))";

/// Eine Seite einer Liste. `total` zählt auch Einträge, die sich nicht abspielen lassen.
#[derive(Clone, Debug, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub playlists: Vec<Playlist>,
    /// Hinter dieser Seite gibt es weitere Titel.
    pub more: bool,
}

enum Access {
    Token(Arc<Mutex<Token>>),
    #[cfg(test)]
    Fixed,
}

pub struct Api {
    http: reqwest::Client,
    base: String,
    access: Access,
    /// Spotify hat die verkürzte Antwort nicht verstanden, ab jetzt ganze Einträge laden.
    whole_items: AtomicBool,
}

impl Api {
    pub fn new(http: reqwest::Client, token: Token) -> Self {
        Self {
            http,
            base: "https://api.spotify.com/v1".into(),
            access: Access::Token(Arc::new(Mutex::new(token))),
            whole_items: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub fn mock(base: String) -> Self {
        Self { http: reqwest::Client::new(), base, access: Access::Fixed, whole_items: AtomicBool::new(false) }
    }

    /// Eigene Aufgabe, damit ein abgebrochener Aufruf nie ein frisch erneuertes Token verliert.
    /// `rejected` ist ein Token, das Spotify gerade abgelehnt hat.
    async fn token(&self, rejected: Option<String>) -> Result<String> {
        match &self.access {
            Access::Token(token) => {
                let token = token.clone();
                tokio::spawn(async move {
                    let mut token = token.lock().await;
                    let current = token.get().await?;
                    if rejected.as_ref() != Some(&current) {
                        return Ok(current);
                    }
                    token.invalidate();
                    token.get().await
                })
                .await?
            }
            #[cfg(test)]
            Access::Fixed => Ok(rejected.unwrap_or_else(|| "test".into())),
        }
    }

    /// Ein Aufruf mit Wiederholung bei abgelaufenem Token und kurzer Bremse.
    /// Fehler von Spotify kommen als [`ApiError`], prüfbar mit `error.downcast_ref()`.
    pub async fn call(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Value> {
        let mut rejected = None;
        for attempt in 0..3 {
            let token = self.token(rejected.take()).await?;
            let request =
                self.http.request(method.clone(), format!("{}{path}", self.base)).query(query).bearer_auth(&token);
            let request = match body {
                Some(body) => request.json(body),
                // Ohne die Angabe lehnt Spotify PUT und POST mit 411 ab.
                None => request.header(CONTENT_LENGTH, 0),
            };
            let response = request.send().await?;
            match response.status() {
                StatusCode::UNAUTHORIZED if attempt == 0 => rejected = Some(token),
                StatusCode::TOO_MANY_REQUESTS => {
                    let wait = response
                        .headers()
                        .get("Retry-After")
                        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                        .unwrap_or(1);
                    let body = response.text().await.unwrap_or_default();
                    // Ist das Kontingent aufgebraucht, würden Wiederholungen es nur weiter belasten.
                    if body.contains("QUOTA_EXCEEDED") {
                        bail!("Das Kontingent bei Spotify ist gerade aufgebraucht. Versuch es später noch einmal.");
                    }
                    if wait > 15 || attempt == 2 {
                        bail!("Spotify bremst gerade. Versuch es in {} Min. noch einmal.", wait / 60 + 1);
                    }
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                status if status.is_success() => {
                    let body = response.bytes().await?;
                    return Ok(serde_json::from_slice(&body).unwrap_or(Value::Null));
                }
                status => {
                    let body: Value = response.json().await.unwrap_or_default();
                    return Err(ApiError {
                        status: status.as_u16(),
                        reason: text(&body["error"]["reason"]).into(),
                        message: text(&body["error"]["message"]).into(),
                    }
                    .into());
                }
            }
        }
        bail!("Spotify antwortet nicht.")
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.call(Method::GET, path, query, None).await
    }

    /// Benutzer-ID und Anzeigename.
    pub async fn me(&self) -> Result<(String, String)> {
        let me = self.get("/me", &[]).await?;
        Ok((text(&me["id"]).to_string(), text(&me["display_name"]).to_string()))
    }

    async fn page(&self, path: &str, offset: usize, extra: &[(&str, &str)]) -> Result<Page<Value>> {
        let (limit, offset) = (PAGE.to_string(), offset.to_string());
        let mut query = vec![("limit", limit.as_str()), ("offset", offset.as_str())];
        query.extend(extra);
        Ok(parse_page(self.get(path, &query).await?, offset.parse()?))
    }

    pub async fn playlists(&self, me: &str, offset: usize) -> Result<Page<Playlist>> {
        let page = self.page("/me/playlists", offset, &[]).await?;
        Ok(page.filter_map(|p| parse_playlist(p, me)))
    }

    pub async fn albums(&self, offset: usize) -> Result<Page<Album>> {
        Ok(self.page("/me/albums", offset, &[]).await?.filter_map(|a| parse_album(&a["album"])))
    }

    pub async fn liked_tracks(&self, offset: usize) -> Result<Page<Track>> {
        Ok(self.page("/me/tracks", offset, &[]).await?.filter_map(parse_item))
    }

    pub async fn album_tracks(&self, album: &Album, offset: usize) -> Result<Page<Track>> {
        let page = self.page(&format!("/albums/{}/tracks", album.id), offset, &[]).await?;
        Ok(page.filter_map(|t| parse_track(t, Some(album))))
    }

    pub async fn playlist_tracks(&self, id: &str, offset: usize) -> Result<Page<Track>> {
        let path = format!("/playlists/{id}/items");
        if !self.whole_items.load(Ordering::Relaxed) {
            match self.page(&path, offset, &[("fields", ITEM_FIELDS)]).await {
                Ok(page) if page.items.is_empty() || page.items.iter().any(|i| i["item"].is_object()) => {
                    return Ok(page.filter_map(parse_item));
                }
                Ok(_) => {}
                Err(error) if error.downcast_ref::<ApiError>().is_some_and(|e| e.status == 400) => {}
                Err(error) => return Err(error),
            }
        }
        let page = self.page(&path, offset, &[]).await?;
        // Eine Seite nur aus entfernten Titeln sagt nichts über die Kurzform aus.
        if page.items.iter().any(|i| i["item"].is_object() || i["track"].is_object()) {
            self.whole_items.store(true, Ordering::Relaxed);
        }
        Ok(page.filter_map(parse_item))
    }

    pub async fn recent(&self) -> Result<(Vec<Track>, Option<i64>)> {
        let page = self.get("/me/player/recently-played", &[("limit", "50")]).await?;
        let mut entries = list(&page).iter().filter_map(|entry| Some((parse_item(entry)?, entry))).peekable();
        let played_at = entries.peek().and_then(|(_, entry)| {
            time::OffsetDateTime::parse(entry["played_at"].as_str()?, &time::format_description::well_known::Rfc3339)
                .ok().map(|date| date.unix_timestamp())
        });
        Ok((unique(entries.map(|(track, _)| track)), played_at))
    }

    pub async fn top(&self) -> Result<Vec<Track>> {
        let page = self.get("/me/top/tracks", &[("time_range", "short_term"), ("limit", "20")]).await?;
        Ok(unique(list(&page).iter().filter_map(|t| parse_track(t, None))))
    }

    /// Alben und Playlists kommen nur mit der ersten Seite.
    pub async fn search(&self, query: &str, me: &str, offset: usize) -> Result<Found> {
        let kind = if offset == 0 { "track,album,playlist" } else { "track" };
        let (limit, offset) = (SEARCH_PAGE.to_string(), offset.to_string());
        let query = [("q", query), ("type", kind), ("limit", limit.as_str()), ("offset", offset.as_str())];
        Ok(parse_found(&self.get("/search", &query).await?, me))
    }

    pub async fn create_playlist(&self, name: &str, me: &str) -> Result<Playlist> {
        let body = json!({"name": name, "public": false, "description": ""});
        let created = self.call(Method::POST, "/me/playlists", &[], Some(&body)).await?;
        parse_playlist(&created, me).context("Spotify hat die Playlist nicht angelegt.")
    }

    pub async fn rename_playlist(&self, id: &str, name: &str) -> Result<()> {
        self.call(Method::PUT, &format!("/playlists/{id}"), &[], Some(&json!({"name": name}))).await?;
        Ok(())
    }

    /// Hängt höchstens hundert Titel an und gibt den neuen Snapshot zurück.
    pub async fn add_items(&self, id: &str, uris: &[String]) -> Result<String> {
        let path = format!("/playlists/{id}/items");
        let answer = self.call(Method::POST, &path, &[], Some(&json!({"uris": uris}))).await?;
        Ok(text(&answer["snapshot_id"]).into())
    }

    /// Entfernt alle Vorkommen von `uri` und gibt den neuen Snapshot zurück.
    pub async fn remove_item(&self, id: &str, uri: &str) -> Result<String> {
        let path = format!("/playlists/{id}/items");
        let answer = self.call(Method::DELETE, &path, &[], Some(&json!({"items": [{"uri": uri}]}))).await?;
        Ok(text(&answer["snapshot_id"]).into())
    }

    pub async fn is_liked(&self, uri: &str) -> Result<bool> {
        Ok(self.get("/me/library/contains", &[("uris", uri)]).await?[0] == true)
    }

    pub async fn set_liked(&self, uri: &str, liked: bool) -> Result<()> {
        let method = if liked { Method::PUT } else { Method::DELETE };
        self.call(method, "/me/library", &[("uris", uri)], None).await?;
        Ok(())
    }
}

impl<T> Page<T> {
    fn filter_map<U>(self, parse: impl Fn(&T) -> Option<U>) -> Page<U> {
        Page { items: self.items.iter().filter_map(parse).collect(), total: self.total }
    }
}

fn parse_page(mut page: Value, offset: usize) -> Page<Value> {
    let items = match page["items"].take() {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    let more = page["next"].is_string() as usize;
    let total = page["total"].as_u64().map_or(offset + items.len() + more, |total| total as usize);
    Page { items, total }
}

fn list(page: &Value) -> &[Value] {
    page["items"].as_array().map_or(&[], Vec::as_slice)
}

fn unique(tracks: impl Iterator<Item = Track>) -> Vec<Track> {
    let mut seen = std::collections::HashSet::new();
    tracks.filter(|track| seen.insert(track.uri.clone())).collect()
}

/// Eintrag einer Playlist, der Lieblingssongs oder des Verlaufs.
fn parse_item(entry: &Value) -> Option<Track> {
    // Playlists nennen das Feld seit 2026 `item`, alle anderen weiter `track`.
    parse_track(if entry["item"].is_object() { &entry["item"] } else { &entry["track"] }, None)
}

fn parse_found(found: &Value, me: &str) -> Found {
    let tracks = list(&found["tracks"]);
    Found {
        tracks: tracks.iter().filter_map(|t| parse_track(t, None)).collect(),
        albums: list(&found["albums"]).iter().filter_map(parse_album).collect(),
        // Spotify füllt Lücken bei Playlists mit `null` auf.
        playlists: list(&found["playlists"]).iter().filter_map(|p| parse_playlist(p, me)).collect(),
        more: tracks.len() >= SEARCH_PAGE,
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn artists(value: &Value) -> String {
    let names: Vec<_> = value["artists"].as_array().into_iter().flatten().map(|a| text(&a["name"])).collect();
    names.join(", ")
}

/// Kleinstes Bild, das mindestens `size` Pixel breit ist.
fn cover(value: &Value, size: u64) -> String {
    let images: Vec<_> = value["images"].as_array().into_iter().flatten().collect();
    let fitting = images
        .iter()
        .filter(|i| i["width"].as_u64().is_some_and(|w| w >= size))
        .min_by_key(|i| i["width"].as_u64());
    fitting.or(images.first()).map(|i| text(&i["url"]).to_string()).unwrap_or_default()
}

pub fn parse_track(track: &Value, album: Option<&Album>) -> Option<Track> {
    if text(&track["type"]) != "track" || track["is_local"] == true {
        return None;
    }
    let (album_name, album_id, cover) = match album {
        Some(a) => (a.name.clone(), a.id.clone(), a.cover.clone()),
        None => {
            let a = &track["album"];
            (text(&a["name"]).to_string().into(), text(&a["id"]).to_string().into(), cover(a, 60).into())
        }
    };
    Some(Track {
        uri: text(&track["uri"]).to_string().into(),
        name: text(&track["name"]).to_string().into(),
        artists: artists(track).into(),
        album: album_name,
        album_id,
        cover,
        duration_ms: track["duration_ms"].as_u64().unwrap_or(0) as u32,
    })
}

fn parse_album(album: &Value) -> Option<Album> {
    let album = Album {
        id: text(&album["id"]).to_string().into(),
        name: text(&album["name"]).to_string().into(),
        artists: artists(album).into(),
        cover: cover(album, 60).into(),
        cover_large: cover(album, 200).into(),
    };
    (!album.id.is_empty()).then_some(album)
}

fn parse_playlist(playlist: &Value, me: &str) -> Option<Playlist> {
    let owner = &playlist["owner"];
    let playlist = Playlist {
        id: text(&playlist["id"]).to_string().into(),
        name: text(&playlist["name"]).to_string().into(),
        owner: text(&owner["display_name"]).to_string().into(),
        own: text(&owner["id"]) == me,
        snapshot: text(&playlist["snapshot_id"]).to_string().into(),
        total: playlist["items"]["total"].as_u64().or(playlist["tracks"]["total"].as_u64()).unwrap_or(0) as u32,
        cover: cover(playlist, 60).into(),
        cover_large: cover(playlist, 200).into(),
    };
    (!playlist.id.is_empty()).then_some(playlist)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_smallest_sufficient_cover() {
        let album = json!({"images": [
            {"url": "l", "width": 640}, {"url": "m", "width": 300}, {"url": "s", "width": 64}
        ]});
        assert_eq!(cover(&album, 60), "s");
        assert_eq!(cover(&album, 200), "m");
        // Selbst hochgeladene Playlist-Bilder haben keine Breite.
        assert_eq!(cover(&json!({"images": [{"url": "x", "width": null}]}), 60), "x");
        assert_eq!(cover(&json!({"images": null}), 60), "");
    }

    #[test]
    fn skips_episodes_local_files_and_removed_tracks() {
        assert!(parse_track(&Value::Null, None).is_none());
        assert!(parse_track(&json!({"type": "episode"}), None).is_none());
        assert!(parse_track(&json!({"type": "track", "is_local": true}), None).is_none());
        let track = json!({"type": "track", "uri": "spotify:track:1", "name": "A", "duration_ms": 1000,
            "artists": [{"name": "X"}, {"name": "Y"}], "album": {"id": "2", "name": "B", "images": []}});
        let track = parse_track(&track, None).unwrap();
        assert_eq!((track.artists.as_ref(), track.album.as_ref()), ("X, Y", "B"));
    }

    #[test]
    fn marks_own_playlists() {
        let playlist = json!({"id": "1", "name": "P", "owner": {"id": "me", "display_name": "Ich"}});
        assert!(parse_playlist(&playlist, "me").unwrap().own);
        assert!(!parse_playlist(&playlist, "du").unwrap().own);
        let playlist = json!({"id": "1", "owner": null, "images": null, "items": {"total": 7}, "tracks": {"total": 9}});
        assert_eq!(parse_playlist(&playlist, "me").unwrap().total, 7);
    }

    #[test]
    fn search_survives_null_items() {
        let found = json!({"playlists": {"items": [null, {"id": "1", "name": "P"}, null]}, "albums": {"items": [null]}});
        let found = parse_found(&found, "me");
        assert_eq!((found.playlists.len(), found.albums.len(), found.more), (1, 0, false));
        assert_eq!(parse_found(&Value::Null, "me"), Found::default());
    }

    #[test]
    fn reads_both_item_keys_and_page_totals() {
        let track = |uri: &str| json!({"type": "track", "uri": uri});
        let page = parse_page(json!({"items": [{"item": track("a")}, {"track": track("b")}, {"item": null}], "total": 9}), 0);
        let page = page.filter_map(parse_item);
        assert_eq!((page.items.len(), page.total), (2, 9));
        assert_eq!(parse_page(json!({"items": [1, 2], "next": "x"}), 50).total, 53);
        assert_eq!(parse_page(Value::Null, 0), Page { items: vec![], total: 0 });
    }

    #[tokio::test]
    async fn empty_commands_announce_their_length() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = Api::mock(format!("http://{}", listener.local_addr().unwrap()));
        let server = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut head = vec![0; 4096];
            let length = stream.read(&mut head).await.unwrap();
            stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await.unwrap();
            String::from_utf8_lossy(&head[..length]).to_lowercase()
        };
        let query = [("state", "true")];
        let (result, head) = tokio::join!(api.call(Method::PUT, "/me/player/shuffle", &query, None), server);
        result.unwrap();
        assert!(head.contains("content-length: 0"), "{head}");
    }

    #[test]
    fn views_match_reported_contexts() {
        use crate::model::View;
        let playlist = Playlist { id: "p".into(), ..Default::default() };
        assert_eq!(View::Playlist(playlist).context().as_deref(), Some("spotify:playlist:p"));
        assert_eq!(View::Search("x".into()).context(), None);
    }
}
