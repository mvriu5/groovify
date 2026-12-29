//! Wiedergabe über librespot. Die App erscheint als eigenes Spotify-Connect-Gerät.

use std::{
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use librespot_connect::{
    ConnectConfig, LoadContextOptions, LoadRequest, LoadRequestOptions, Options, PlayingTrack, Spirc,
};
use librespot_core::{
    Session, SessionConfig, SpotifyUri, authentication::Credentials, config::DeviceType,
};
use librespot_metadata::{
    Metadata, Playlist as RemotePlaylist, Track as RemoteTrack,
    audio::{AudioItem, UniqueFields},
};
use librespot_playback::{
    audio_backend,
    config::{AudioFormat, Bitrate, PlayerConfig},
    mixer::{self, MixerConfig},
    player::{Player, PlayerEvent},
};
use librespot_protocol::{
    extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery},
    extension_kind::ExtensionKind,
    metadata::Track as TrackMessage,
};
use protobuf::{EnumOrUnknown, Message};

use crate::{
    auth::Token,
    backend::Events,
    model::{Event, Repeat, Track},
};

#[derive(Default)]
pub struct Playback {
    spirc: RwLock<Option<Arc<Spirc>>>,
    session: RwLock<Option<Session>>,
    volume: Mutex<f32>,
}

pub struct Load {
    pub context: Option<String>,
    pub uris: Vec<String>,
    pub track: Option<String>,
    pub shuffle: bool,
    pub repeat: Repeat,
}

fn to_u16(volume: f32) -> u16 {
    (volume.clamp(0., 1.) * u16::MAX as f32).round() as u16
}

impl Playback {
    pub fn new(volume: f32) -> Self {
        Self { volume: Mutex::new(volume), ..Default::default() }
    }

    /// Hält die Verbindung und baut sie nach Abbrüchen neu auf.
    /// Kehrt nur zurück, wenn eine neue Anmeldung nötig ist.
    pub async fn run(&self, mut token: Token, device_id: String, events: Events) -> anyhow::Error {
        let mut delay = 2;
        loop {
            let started = std::time::Instant::now();
            let result = self.connect(&mut token, &device_id, &events).await;
            *self.spirc.write().unwrap() = None;
            *self.session.write().unwrap() = None;
            events.send(Event::PlayerReady(false));
            if let Err(error) = result {
                if error.is::<crate::auth::Expired>() {
                    return error;
                }
                eprintln!("Wiedergabe getrennt: {error:#}");
                token.invalidate();
            }
            if started.elapsed() > Duration::from_secs(60) {
                delay = 2;
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(60);
        }
    }

    async fn connect(&self, token: &mut Token, device_id: &str, events: &Events) -> Result<()> {
        let credentials = Credentials::with_access_token(token.get().await?);
        let config = SessionConfig { device_id: device_id.into(), ..Default::default() };
        let session = Session::new(config, None);

        let mixer = mixer::find(None).context("Kein Mixer")?(MixerConfig::default())?;
        let sink = audio_backend::find(None).context("Keine Audioausgabe")?;
        let player = Player::new(
            PlayerConfig { bitrate: Bitrate::Bitrate320, ..Default::default() },
            session.clone(),
            mixer.get_soft_volume(),
            move || sink(None, AudioFormat::default()),
        );
        let mut player_events = player.get_player_event_channel();

        let connect = ConnectConfig {
            name: "Groovify".into(),
            device_type: DeviceType::Computer,
            initial_volume: to_u16(*self.volume.lock().unwrap()),
            ..Default::default()
        };
        let (spirc, task) = Spirc::new(connect, session.clone(), credentials, player, mixer)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        *self.spirc.write().unwrap() = Some(Arc::new(spirc));
        *self.session.write().unwrap() = Some(session);
        events.send(Event::PlayerReady(true));

        tokio::pin!(task);
        loop {
            tokio::select! {
                () = &mut task => return Ok(()),
                Some(event) = player_events.recv() => self.forward(event, events),
            }
        }
    }

    fn forward(&self, event: PlayerEvent, events: &Events) {
        let event = match event {
            PlayerEvent::TrackChanged { audio_item } => {
                let track = now_playing(&audio_item);
                events.accent(track.cover.clone());
                events.send(Event::NowPlaying(track));
                return;
            }
            PlayerEvent::Playing { position_ms, .. } => Event::Playing { position_ms },
            PlayerEvent::Paused { position_ms, .. } => Event::Paused { position_ms },
            PlayerEvent::Stopped { .. } => Event::Stopped,
            PlayerEvent::Unavailable { .. } => {
                Event::Notice("Dieser Titel ist nicht verfügbar.".into())
            }
            PlayerEvent::VolumeChanged { volume } => {
                let volume = volume as f32 / u16::MAX as f32;
                *self.volume.lock().unwrap() = volume;
                Event::Volume(volume)
            }
            PlayerEvent::ShuffleChanged { shuffle } => Event::Shuffle(shuffle),
            PlayerEvent::RepeatChanged { context, track } => Event::Repeat(match (context, track) {
                (_, true) => Repeat::One,
                (true, false) => Repeat::All,
                (false, false) => Repeat::Off,
            }),
            _ => return,
        };
        events.send(event);
    }

    fn spirc(&self) -> Result<Arc<Spirc>> {
        self.spirc
            .read()
            .unwrap()
            .clone()
            .context("Die Wiedergabe verbindet sich noch. Einen Moment.")
    }

    pub fn load(&self, load: Load) -> Result<()> {
        let spirc = self.spirc()?;
        let options = LoadRequestOptions {
            start_playing: true,
            seek_to: 0,
            context_options: Some(LoadContextOptions::Options(Options {
                shuffle: load.shuffle,
                repeat: load.repeat != Repeat::Off,
                repeat_track: load.repeat == Repeat::One,
            })),
            playing_track: load.track.map(PlayingTrack::Uri),
        };
        let request = match load.context {
            Some(uri) => LoadRequest::from_context_uri(uri, options),
            None => LoadRequest::from_tracks(load.uris, options),
        };
        // Inaktive Geräte ignorieren alle Befehle außer der Aktivierung.
        spirc.activate()?;
        spirc.set_volume(to_u16(*self.volume.lock().unwrap()))?;
        spirc.load(request)?;
        Ok(())
    }

    pub fn play_pause(&self, resume_remote: bool) -> Result<()> {
        let spirc = self.spirc()?;
        if resume_remote { spirc.transfer(None)? } else { spirc.play_pause()? }
        Ok(())
    }

    pub fn next(&self) -> Result<()> {
        Ok(self.spirc()?.next()?)
    }

    pub fn previous(&self) -> Result<()> {
        Ok(self.spirc()?.prev()?)
    }

    pub fn seek(&self, position_ms: u32) -> Result<()> {
        Ok(self.spirc()?.set_position_ms(position_ms)?)
    }

    pub fn shuffle(&self, shuffle: bool) -> Result<()> {
        Ok(self.spirc()?.shuffle(shuffle)?)
    }

    pub fn repeat(&self, repeat: Repeat) -> Result<()> {
        let spirc = self.spirc()?;
        spirc.repeat(repeat != Repeat::Off)?;
        Ok(spirc.repeat_track(repeat == Repeat::One)?)
    }

    pub fn set_volume(&self, volume: f32) {
        *self.volume.lock().unwrap() = volume;
        if let Ok(spirc) = self.spirc() {
            let _ = spirc.set_volume(to_u16(volume));
        }
    }

    /// Wartet kurz, falls die Verbindung beim Start noch aufgebaut wird.
    async fn session(&self) -> Result<Session> {
        for _ in 0..60 {
            if let Some(session) = self.session.read().unwrap().clone() {
                return Ok(session);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        bail!("Keine Verbindung zur Wiedergabe. Diese Playlist lässt sich nur darüber laden.")
    }

    /// Titel-Adressen einer beliebigen Playlist, auch fremder.
    pub async fn playlist_uris(&self, id: &str) -> Result<Vec<String>> {
        let session = self.session().await?;
        let uri = SpotifyUri::from_uri(&format!("spotify:playlist:{id}"))?;
        let playlist = RemotePlaylist::get(&session, &uri).await?;
        Ok(playlist
            .contents
            .items
            .iter()
            .filter(|item| matches!(item.id, SpotifyUri::Track { .. }))
            .filter_map(|item| item.id.to_uri().ok())
            .collect())
    }

    /// Titeldaten für bis zu ein paar hundert Adressen in einer Anfrage.
    pub async fn describe(&self, uris: &[String]) -> Result<Vec<Track>> {
        let session = self.session().await?;
        let request = BatchedEntityRequest {
            entity_request: uris
                .iter()
                .map(|uri| EntityRequest {
                    entity_uri: uri.clone(),
                    query: vec![ExtensionQuery {
                        extension_kind: EnumOrUnknown::new(ExtensionKind::TRACK_V4),
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let response = session.spclient().get_extended_metadata(request).await?;
        // Die Antwort hält die Reihenfolge nicht ein, also über die Adresse zuordnen.
        let mut found = std::collections::HashMap::new();
        for entry in response.extended_metadata.into_iter().flat_map(|e| e.extension_data) {
            let Some(data) = entry.extension_data.as_ref() else { continue };
            let Ok(message) = TrackMessage::parse_from_bytes(&data.value) else { continue };
            if let Ok(track) = RemoteTrack::try_from(&message) {
                found.insert(entry.entity_uri.clone(), convert(&entry.entity_uri, track));
            }
        }
        Ok(uris.iter().filter_map(|uri| found.get(uri).cloned()).collect())
    }
}

fn convert(uri: &str, track: RemoteTrack) -> Track {
    let covers = &track.album.covers;
    let cover = covers
        .iter()
        .filter(|c| c.width >= 60)
        .min_by_key(|c| c.width)
        .or(covers.first())
        .map(|c| format!("https://i.scdn.co/image/{}", c.id))
        .unwrap_or_default();
    let artists: Vec<_> = track.artists.iter().map(|a| a.name.as_str()).collect();
    Track {
        uri: uri.to_string().into(),
        name: track.name.into(),
        artists: artists.join(", ").into(),
        album_id: track.album.id.to_id().unwrap_or_default().into(),
        album: track.album.name.into(),
        cover: cover.into(),
        duration_ms: track.duration.max(0) as u32,
    }
}

fn now_playing(item: &AudioItem) -> Track {
    let (artists, album) = match &item.unique_fields {
        UniqueFields::Track { artists, album, .. } => {
            let names: Vec<_> = artists.iter().map(|a| a.name.as_str()).collect();
            (names.join(", "), album.clone())
        }
        UniqueFields::Local { artists, album, .. } => {
            (artists.clone().unwrap_or_default(), album.clone().unwrap_or_default())
        }
        UniqueFields::Episode { show_name, .. } => (show_name.clone(), String::new()),
    };
    let cover = item
        .covers
        .iter()
        .filter(|c| c.width >= 60)
        .min_by_key(|c| c.width)
        .or(item.covers.first())
        .map(|c| c.url.clone())
        .unwrap_or_default();
    Track {
        uri: item.uri.clone().into(),
        name: item.name.clone().into(),
        artists: artists.into(),
        album: album.into(),
        album_id: Default::default(),
        cover: cover.into(),
        duration_ms: item.duration_ms,
    }
}
