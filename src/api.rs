//! Schmaler Zugriff auf die Spotify-Web-API.

use std::time::Duration;

use anyhow::{Result, bail};
use reqwest::{Method, StatusCode};
use serde_json::Value;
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

pub struct Api {
    http: reqwest::Client,
    token: Mutex<Token>,
}

impl Api {
    pub fn new(http: reqwest::Client, token: Token) -> Self {
        Self { http, token: Mutex::new(token) }
    }

    /// Ein Aufruf mit Wiederholung bei abgelaufenem Token und kurzer Bremse.
    /// Fehler von Spotify kommen als [`ApiError`], prüfbar mit `error.downcast_ref()`.
    pub async fn call(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Value> {
        for attempt in 0..3 {
            let token = self.token.lock().await.get().await?;
            let request =
                self.http.request(method.clone(), format!("https://api.spotify.com/v1{path}")).query(query).bearer_auth(token);
            let request = match body {
                Some(body) => request.json(body),
                None => request.body(""),
            };
            let response = request.send().await?;
            match response.status() {
                StatusCode::UNAUTHORIZED if attempt == 0 => self.token.lock().await.invalidate(),
                StatusCode::TOO_MANY_REQUESTS => {
                    let wait = response
                        .headers()
                        .get("Retry-After")
                        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                        .unwrap_or(1);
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

    /// Eine Seite einer Liste. Gibt zusätzlich zurück, ob weitere folgen.
    async fn page(&self, path: &str, offset: usize) -> Result<(Vec<Value>, bool)> {
        let mut page = self
            .get(path, &[("limit", "50"), ("offset", &offset.to_string())])
            .await?;
        let more = page["next"].is_string();
        let items = match page["items"].take() {
            Value::Array(items) => items,
            _ => Vec::new(),
        };
        Ok((items, more))
    }

    pub async fn playlists(&self, me: &str) -> Result<Vec<Playlist>> {
        let mut all = Vec::new();
        loop {
            let (items, more) = self.page("/me/playlists", all.len()).await?;
            let empty = items.is_empty();
            all.extend(items.iter().map(|p| parse_playlist(p, me)));
            if !more || empty {
                all.retain(|p| !p.id.is_empty());
                return Ok(all);
            }
        }
    }

    pub async fn albums(&self) -> Result<Vec<Album>> {
        let mut all = Vec::new();
        loop {
            let (items, more) = self.page("/me/albums", all.len()).await?;
            let empty = items.is_empty();
            all.extend(items.iter().map(|a| parse_album(&a["album"])));
            if !more || empty {
                return Ok(all);
            }
        }
    }

    /// Titel ab `offset`, dazu der nächste Offset, falls es weitergeht.
    pub async fn tracks(&self, path: &str, offset: usize) -> Result<(Vec<Track>, Option<usize>)> {
        let (items, more) = self.page(path, offset).await?;
        let next = (more && !items.is_empty()).then_some(offset + items.len());
        let tracks = items
            .iter()
            .filter_map(|entry| {
                // Playlists nennen das Feld seit 2026 `item`, Lieblingssongs weiter `track`.
                let track = if entry["item"].is_object() { &entry["item"] } else { &entry["track"] };
                parse_track(track, None)
            })
            .collect();
        Ok((tracks, next))
    }

    pub async fn album_tracks(&self, album: &Album, offset: usize) -> Result<(Vec<Track>, Option<usize>)> {
        let (items, more) = self.page(&format!("/albums/{}/tracks", album.id), offset).await?;
        let next = (more && !items.is_empty()).then_some(offset + items.len());
        Ok((items.iter().filter_map(|t| parse_track(t, Some(album))).collect(), next))
    }

    pub async fn search(&self, query: &str, offset: usize) -> Result<(Vec<Track>, Vec<Album>)> {
        let kind = if offset == 0 { "track,album" } else { "track" };
        let found = self
            .get(
                "/search",
                &[("q", query), ("type", kind), ("limit", "10"), ("offset", &offset.to_string())],
            )
            .await?;
        let list = |key: &str| found[key]["items"].as_array().cloned().unwrap_or_default();
        Ok((
            list("tracks").iter().filter_map(|t| parse_track(t, None)).collect(),
            list("albums").iter().filter(|a| a.is_object()).map(parse_album).collect(),
        ))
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

fn parse_album(album: &Value) -> Album {
    Album {
        id: text(&album["id"]).to_string().into(),
        name: text(&album["name"]).to_string().into(),
        artists: artists(album).into(),
        cover: cover(album, 60).into(),
        cover_large: cover(album, 200).into(),
    }
}

fn parse_playlist(playlist: &Value, me: &str) -> Playlist {
    let owner = &playlist["owner"];
    Playlist {
        id: text(&playlist["id"]).to_string().into(),
        name: text(&playlist["name"]).to_string().into(),
        owner: text(&owner["display_name"]).to_string().into(),
        own: text(&owner["id"]) == me,
        snapshot: text(&playlist["snapshot_id"]).to_string().into(),
        total: playlist["items"]["total"].as_u64().or(playlist["tracks"]["total"].as_u64()).unwrap_or(0) as u32,
        cover: cover(playlist, 60).into(),
        cover_large: cover(playlist, 200).into(),
    }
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
        assert!(parse_playlist(&playlist, "me").own);
        assert!(!parse_playlist(&playlist, "du").own);
    }
}
