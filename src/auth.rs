//! Anmeldung über OAuth mit PKCE. Zwei Freigaben, ein Klick: Nach der ersten
//! leitet der lokale Callback den Browser direkt zur zweiten weiter.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::Rng;
use reqwest::Url;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// Client-ID, mit der librespot sich als Wiedergabegerät anmeldet.
pub const PLAYER_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";

const LIBRARY_REDIRECT: &str = "http://127.0.0.1:8989/login";
const PLAYER_REDIRECT: &str = "http://127.0.0.1:8898/login";
const LIBRARY_SCOPES: &str =
    "user-library-read user-library-modify playlist-read-private playlist-read-collaborative";
const PLAYER_SCOPES: &str = "streaming";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy)]
pub enum Slot {
    Library,
    Player,
}

impl Slot {
    fn entry(self) -> Result<keyring::Entry> {
        let name = match self {
            Slot::Library => "library",
            Slot::Player => "player",
        };
        Ok(keyring::Entry::new("groovify", name)?)
    }

    pub fn load(self) -> Option<String> {
        self.entry().ok()?.get_password().ok()
    }

    pub fn save(self, token: &str) -> Result<()> {
        self.entry()?
            .set_password(token)
            .context("Anmeldung konnte nicht gespeichert werden")
    }
}

/// Zugriffstoken, das sich bei Bedarf selbst erneuert.
pub struct Token {
    http: reqwest::Client,
    client_id: String,
    slot: Slot,
    refresh: String,
    access: Option<(String, Instant)>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

/// Der Refresh-Token gilt nicht mehr, nur eine neue Anmeldung hilft.
#[derive(Debug)]
pub struct Expired;

impl std::fmt::Display for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Die Anmeldung ist abgelaufen. Bitte verbinde dich neu.")
    }
}

impl std::error::Error for Expired {}

impl Token {
    pub fn stored(http: reqwest::Client, client_id: &str, slot: Slot) -> Option<Self> {
        Some(Self {
            http,
            client_id: client_id.into(),
            slot,
            refresh: slot.load()?,
            access: None,
        })
    }

    pub fn invalidate(&mut self) {
        self.access = None;
    }

    pub async fn get(&mut self) -> Result<String> {
        if let Some((token, expires)) = &self.access
            && *expires > Instant::now()
        {
            return Ok(token.clone());
        }
        let response = self
            .http
            .post("https://accounts.spotify.com/api/token")
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &self.refresh),
                ("client_id", &self.client_id),
            ])
            .send()
            .await?;
        if response.status() == 400 || response.status() == 401 {
            return Err(Expired.into());
        }
        let token: TokenResponse = response.error_for_status()?.json().await?;
        self.accept(token)
    }

    fn accept(&mut self, token: TokenResponse) -> Result<String> {
        if let Some(refresh) = token.refresh_token
            && !refresh.is_empty()
            && refresh != self.refresh
        {
            self.slot.save(&refresh)?;
            self.refresh = refresh;
        }
        let lifetime = Duration::from_secs(token.expires_in.saturating_sub(60));
        self.access = Some((token.access_token.clone(), Instant::now() + lifetime));
        Ok(token.access_token)
    }
}

struct Request {
    client_id: String,
    redirect: &'static str,
    slot: Slot,
    state: String,
    verifier: String,
    url: String,
}

impl Request {
    fn new(client_id: &str, redirect: &'static str, scopes: &str, slot: Slot) -> Self {
        let random = || {
            let bytes: [u8; 48] = rand::rng().random();
            URL_SAFE_NO_PAD.encode(bytes)
        };
        let (state, verifier) = (random(), random());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let url = Url::parse_with_params(
            "https://accounts.spotify.com/authorize",
            &[
                ("response_type", "code"),
                ("client_id", client_id),
                ("redirect_uri", redirect),
                ("scope", scopes),
                ("state", &state),
                ("code_challenge_method", "S256"),
                ("code_challenge", &challenge),
            ],
        )
        .expect("gültige Adresse")
        .to_string();
        Self { client_id: client_id.into(), redirect, slot, state, verifier, url }
    }

    /// Wartet auf den Rücksprung des Browsers und beantwortet ihn mit `reply`.
    async fn wait(&self, listener: &TcpListener, reply: &str) -> Result<String> {
        loop {
            let (mut stream, _) = listener.accept().await?;
            let mut buffer = vec![0; 8192];
            let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer));
            let Ok(Ok(length)) = read.await else { continue };
            let head = String::from_utf8_lossy(&buffer[..length]).into_owned();
            let path = head.split_whitespace().nth(1).unwrap_or_default();
            let url = Url::parse("http://127.0.0.1")?.join(path)?;
            let find = |key: &str| {
                url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
            };
            // Fremde Aufrufe (Favicon, andere Programme) gehören nicht zu dieser Anmeldung.
            if url.path() != "/login" || find("state").as_deref() != Some(&self.state) {
                let _ = stream
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
                continue;
            }
            if let Some(code) = find("code") {
                stream.write_all(reply.as_bytes()).await?;
                let _ = stream.shutdown().await;
                return Ok(code);
            }
            let _ = stream.write_all(page("Anmeldung abgebrochen").as_bytes()).await;
            let _ = stream.shutdown().await;
            bail!("Die Freigabe wurde bei Spotify abgelehnt.");
        }
    }

    async fn exchange(self, http: &reqwest::Client, code: String) -> Result<Token> {
        let response = http
            .post("https://accounts.spotify.com/api/token")
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", self.redirect),
                ("client_id", &self.client_id),
                ("code_verifier", &self.verifier),
            ])
            .send()
            .await?;
        if !response.status().is_success() {
            bail!("Spotify hat die Anmeldung abgelehnt ({}).", response.status());
        }
        let mut token = Token {
            http: http.clone(),
            client_id: self.client_id,
            slot: self.slot,
            refresh: String::new(),
            access: None,
        };
        token.accept(response.json().await?)?;
        Ok(token)
    }
}

fn page(message: &str) -> String {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>{message}</title>\
         <body style=\"font:18px system-ui;background:#111112;color:#eee;display:grid;place-items:center;height:95vh\">\
         <p>{message}. Du kannst dieses Fenster schließen.</p>"
    );
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

pub async fn login(http: &reqwest::Client, client_id: &str) -> Result<(Token, Token)> {
    let bind = async |address: &str| {
        TcpListener::bind(address)
            .await
            .map_err(|_| anyhow!("{address} ist belegt. Läuft noch eine andere Anmeldung?"))
    };
    let library_listener = bind("127.0.0.1:8989").await?;
    let player_listener = bind("127.0.0.1:8898").await?;

    let library = Request::new(client_id, LIBRARY_REDIRECT, LIBRARY_SCOPES, Slot::Library);
    let player = Request::new(PLAYER_CLIENT_ID, PLAYER_REDIRECT, PLAYER_SCOPES, Slot::Player);
    let forward = format!(
        "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        player.url
    );

    open_browser(&library.url)?;
    tokio::time::timeout(LOGIN_TIMEOUT, async {
        let code = library.wait(&library_listener, &forward).await?;
        let library = library.exchange(http, code).await?;
        let code = player.wait(&player_listener, &page("Verbunden")).await?;
        let player = player.exchange(http, code).await?;
        Ok((library, player))
    })
    .await
    .map_err(|_| anyhow!("Die Anmeldung hat zu lange gedauert."))?
}

fn open_browser(url: &str) -> Result<()> {
    // rundll32 statt `cmd /c start`, weil cmd die & in der Adresse auswerten würde.
    std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()
        .context("Der Browser ließ sich nicht öffnen")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    async fn call(port: u16, path: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).await.unwrap();
        reply
    }

    #[tokio::test]
    async fn accepts_only_callbacks_of_this_login() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let request = Request::new("abc", LIBRARY_REDIRECT, LIBRARY_SCOPES, Slot::Library);
        assert!(request.url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8989%2Flogin"));
        assert!(!request.url.contains(&request.verifier));

        let state = request.state.clone();
        let browser = async {
            let foreign = call(port, "/login?code=evil&state=falsch").await;
            assert!(foreign.starts_with("HTTP/1.1 404"));
            call(port, &format!("/login?code=gut&state={state}")).await
        };
        let answer = page("Verbunden");
        let (code, reply) = tokio::join!(request.wait(&listener, &answer), browser);
        assert_eq!(code.unwrap(), "gut");
        assert!(reply.contains("Verbunden"));
    }

    #[tokio::test]
    async fn reports_declined_login() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let request = Request::new("abc", LIBRARY_REDIRECT, LIBRARY_SCOPES, Slot::Library);
        let path = format!("/login?error=access_denied&state={}", request.state);
        let (code, _) = tokio::join!(request.wait(&listener, ""), call(port, &path));
        assert!(code.is_err());
    }
}
