//! Zustand rund um die Bibliothek: Startseite, Änderungen an Playlists und Einschlaftimer.

use super::*;

pub struct State {
    pub home: Home,
    pub home_loaded: bool,
    /// Aus `home.recent` abgeleitet, damit nicht jedes Bild neu gezählt wird.
    pub recent_albums: Vec<(Album, usize)>,
    pub all_recent: bool,
    pub home_scroll: ScrollHandle,
    pub settings_scroll: ScrollHandle,

    pub menu: Option<menu::Menu>,
    pub dialog: Option<menu::Dialog>,
    pub name: Entity<TextInput>,
    pub filter: Entity<TextInput>,

    pub hover_run: u64,
    pub prefetched: Option<View>,

    sleep: Option<Sleep>,
    sleep_run: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sleep {
    At { minutes: u64, end: Instant },
    TrackEnd,
}

/// So kurz vor Schluss hält der Timer „Titelende“ an, sonst beginnt schon der nächste Titel.
const TRACK_END: Duration = Duration::from_millis(400);

impl State {
    pub fn new(window: &mut Window, cx: &mut Context<Root>) -> Self {
        let name = cx.new(|cx| TextInput::new("Name der Playlist", cx));
        let filter = cx.new(|cx| TextInput::new("Playlist suchen", cx));
        cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::Changed => cx.notify(),
            InputEvent::Submitted => this.submit_dialog(window, cx),
        })
        .detach();
        cx.subscribe(&filter, |_, _, _, cx| cx.notify()).detach();
        Self {
            home: Home::default(),
            home_loaded: false,
            recent_albums: Vec::new(),
            all_recent: false,
            home_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            menu: None,
            dialog: None,
            name,
            filter,
            hover_run: 0,
            prefetched: None,
            sleep: None,
            sleep_run: 0,
        }
    }
}

impl Root {
    pub(super) fn library_event(&mut self, event: &Event, cx: &mut Context<Self>) {
        match event {
            Event::Home(home) => {
                self.library.recent_albums = home::recent_albums(&home.recent);
                self.library.home = home.clone();
                self.library.home_loaded = true;
                if self.view == View::Home {
                    self.loading = false;
                    self.load_error = None;
                }
            }
            Event::PlaylistCreated(playlist) => {
                if self.playlists.iter().all(|p| p.id != playlist.id) {
                    self.playlists.insert(0, playlist.clone());
                }
                self.tab = Tab::Playlists;
                self.open(View::Playlist(playlist.clone()), cx);
            }
            Event::PlaylistChanged { id } => {
                self.library.prefetched = None;
                if let View::Playlist(open) = &self.view
                    && open.id == *id
                {
                    let fresh = self.playlists.iter().find(|p| p.id == *id).unwrap_or(open).clone();
                    self.load(View::Playlist(fresh), cx);
                }
            }
            Event::Liked { uri, liked } => {
                if let Some(menu) = &mut self.library.menu {
                    menu.set_liked(uri, *liked);
                }
                // Das Entfernen hat nicht geklappt, der Titel muss zurück in die Liste.
                if *liked && self.view == View::Liked && !self.loading && self.tracks.iter().all(|t| t.uri != *uri) {
                    self.load(View::Liked, cx);
                }
            }
            Event::NowPlaying(Some(next)) if self.library.sleep == Some(Sleep::TrackEnd) => {
                // Der Titel war schneller vorbei als erwartet. Wer selbst weiterschaltet, behält den Timer.
                let over = self.now.as_ref().is_some_and(|now| {
                    now.uri != next.uri && now.duration_ms.saturating_sub(self.position_ms()) < 2500
                });
                if over {
                    self.fall_asleep(cx);
                }
            }
            Event::LoginRequired { .. } => {
                self.library.home = Home::default();
                self.library.home_loaded = false;
                self.library.recent_albums.clear();
                self.library.menu = None;
                self.library.dialog = None;
                self.library.prefetched = None;
                self.library.sleep = None;
                self.playlists.clear();
                self.albums.clear();
                self.tracks.clear();
                (self.playlists_loaded, self.albums_loaded) = (false, false);
            }
            _ => {}
        }
    }

    pub(super) fn set_playlists(&mut self, playlists: Vec<Playlist>, cx: &mut Context<Self>) {
        if let View::Playlist(open) = &self.view
            && let Some(fresh) = playlists.iter().find(|p| p.id == open.id)
        {
            self.view = View::Playlist(fresh.clone());
        }
        self.playlists = playlists;
        self.playlists_loaded = true;
        cx.notify();
    }

    // ---- Titel und Playlists ändern ------------------------------------

    pub(super) fn set_liked(&mut self, track: Track, liked: bool, cx: &mut Context<Self>) {
        self.send(Command::Like { uri: track.uri.to_string(), liked });
        if self.now.as_ref().is_some_and(|now| now.uri == track.uri) {
            self.liked = liked;
        }
        if self.view == View::Liked {
            let known = self.tracks.iter().any(|t| t.uri == track.uri);
            if !liked {
                self.remove_rows(&track.uri);
            } else if !known && !self.loading {
                self.duration += track.duration_ms as u64;
                self.tracks.insert(0, track);
            }
        }
        cx.notify();
    }

    pub(super) fn remove_from_playlist(&mut self, id: SharedString, track: &Track, cx: &mut Context<Self>) {
        self.send(Command::RemoveFromPlaylist { id: id.to_string(), uri: track.uri.to_string() });
        let removed = self.remove_rows(&track.uri) as u32;
        let open = if let View::Playlist(open) = &mut self.view { Some(open) } else { None };
        for playlist in self.playlists.iter_mut().chain(open).filter(|p| p.id == id) {
            playlist.total = playlist.total.saturating_sub(removed);
        }
        cx.notify();
    }

    fn remove_rows(&mut self, uri: &SharedString) -> usize {
        let before = self.tracks.len();
        self.tracks.retain(|t| t.uri != *uri);
        let removed = before - self.tracks.len();
        self.duration = self.tracks.iter().map(|t| t.duration_ms as u64).sum();
        self.total = self.total.map(|total| total.saturating_sub(removed));
        removed
    }

    // ---- Einstellungen und Einschlaftimer ------------------------------

    pub(super) fn change_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.apply_accent();
        self.send(Command::SaveSettings(self.settings.clone()));
        cx.notify();
    }

    pub(super) fn sleep(&self) -> Option<Sleep> {
        self.library.sleep
    }

    pub(super) fn set_sleep(&mut self, sleep: Option<Sleep>, cx: &mut Context<Self>) {
        self.library.sleep = sleep;
        self.library.sleep_run += 1;
        let run = self.library.sleep_run;
        cx.notify();
        if sleep.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut shown = None;
            loop {
                let next = this.update(cx, |this, cx| {
                    if this.library.sleep_run != run {
                        return None;
                    }
                    let left = match this.library.sleep? {
                        Sleep::At { end, .. } => end.saturating_duration_since(Instant::now()),
                        Sleep::TrackEnd => match &this.now {
                            Some(now) if this.playing => {
                                let left = now.duration_ms.saturating_sub(this.position_ms());
                                Duration::from_millis(left as u64).saturating_sub(TRACK_END)
                            }
                            _ => Duration::from_secs(1),
                        },
                    };
                    if left.is_zero() {
                        this.fall_asleep(cx);
                        return None;
                    }
                    // Nur neu zeichnen, wenn sich die Anzeige wirklich ändert.
                    let label = this.sleep_short();
                    if label != shown {
                        shown = label;
                        cx.notify();
                    }
                    Some(left.min(Duration::from_secs(1)))
                });
                match next {
                    Ok(Some(wait)) => cx.background_executor().timer(wait).await,
                    _ => break,
                }
            }
        })
        .detach();
    }

    fn fall_asleep(&mut self, cx: &mut Context<Self>) {
        self.library.sleep = None;
        self.library.sleep_run += 1;
        self.send(Command::Pause);
        self.show_notice("Einschlaftimer abgelaufen, die Musik ist pausiert.".into(), cx);
    }

    /// Kurzform für die Seitenleiste.
    pub(super) fn sleep_short(&self) -> Option<SharedString> {
        Some(match self.library.sleep? {
            Sleep::At { end, .. } => time_left(end.saturating_duration_since(Instant::now())).into(),
            Sleep::TrackEnd => "Titelende".into(),
        })
    }
}

fn time_left(left: Duration) -> String {
    let seconds = left.as_secs_f32().ceil() as u64;
    if seconds > 60 { format!("{} Min.", seconds.div_ceil(60)) } else { format!("{seconds} Sek.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_time_rounds_up() {
        assert_eq!(time_left(Duration::from_secs(1800)), "30 Min.");
        assert_eq!(time_left(Duration::from_millis(1_799_500)), "30 Min.");
        assert_eq!(time_left(Duration::from_secs(61)), "2 Min.");
        assert_eq!(time_left(Duration::from_secs(60)), "60 Sek.");
        assert_eq!(time_left(Duration::from_millis(200)), "1 Sek.");
    }
}
