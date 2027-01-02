//! Main UI with sidebar, tracks and player.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use futures::{
    StreamExt,
    channel::mpsc::{self, UnboundedReceiver},
};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Rgba, Role,
    ScrollHandle, ScrollStrategy, SharedString, Stateful, Toggled, UniformListScrollHandle, Window, WindowControlArea,
    anchored, canvas, div, img, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, svg, uniform_list,
};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    platform,
    input::{InputEvent, TextInput},
    model::{Album, Command, Event, Home, Playlist, Repeat, Settings, StartView, Track, View, cover_at},
    theme,
};

mod home;
mod library;
mod menu;
mod player;
mod scrollbar;
mod settings;
mod sidebar;
mod skeleton;
mod tracks;

const DASHBOARD: &str = "https://developer.spotify.com/dashboard";

#[derive(Clone, PartialEq)]
enum Screen {
    Connecting,
    Login { error: Option<SharedString>, waiting: bool },
    Main,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Playlists,
    Albums,
}

#[derive(Clone, Copy, PartialEq)]
enum Slider {
    Seek,
    Volume,
}

pub struct Root {
    commands: UnboundedSender<Command>,
    focus: FocusHandle,
    screen: Screen,
    client_id: Entity<TextInput>,
    search: Entity<TextInput>,
    search_run: u64,

    tab: Tab,
    playlists: Vec<Playlist>,
    albums: Vec<Album>,
    /// Only then can an empty sidebar be treated as genuinely empty.
    playlists_loaded: bool,
    albums_loaded: bool,

    view: View,
    ticket: u64,
    tracks: Vec<Track>,
    /// Total row count for placeholders, once known.
    total: Option<usize>,
    /// Combined duration of loaded tracks.
    duration: u64,
    found_albums: Vec<Album>,
    found_playlists: Vec<Playlist>,
    found_tab: Tab,
    /// Dim previous results until the first search response arrives.
    stale: bool,
    stale_found: bool,
    /// Return here when the search field clears.
    before_search: Option<View>,
    loading: bool,
    /// Loading has taken long enough to show placeholders.
    skeletons: bool,
    load_error: Option<SharedString>,
    list_scroll: UniformListScrollHandle,

    settings: Settings,
    user: SharedString,
    library: library::State,
    player: player::State,

    now: Option<Track>,
    playing: bool,
    position: (u32, Instant),
    shuffle: bool,
    repeat: Repeat,
    liked: bool,
    volume: f32,
    before_mute: f32,
    /// Playback source, see [`View::context`].
    source: Option<String>,
    /// Keep the pre-click state until Spotify confirms the track.
    before_play: Option<Option<Track>>,
    /// Use the configured accent or fall back to `cover_accent`.
    accent: Rgba,
    cover_accent: Rgba,

    drag: Option<(Slider, f32)>,
    /// Distance from the top of the scrollbar thumb to the pointer while dragging.
    scroll_grab: Option<Pixels>,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,

    notice: Option<SharedString>,
    notice_run: u64,
    media: Option<MediaControls>,
}

impl Root {
    pub fn new(
        commands: UnboundedSender<Command>,
        mut events: UnboundedReceiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search", cx));
        let client_id = cx.new(|cx| TextInput::new("Client ID", cx));
        cx.subscribe(&search, |this, _, event, cx| match event {
            InputEvent::Changed => this.search_soon(cx),
            InputEvent::Submitted => this.search_now(cx),
        })
        .detach();
        cx.subscribe(&client_id, |this, _, event, cx| match event {
            InputEvent::Changed => cx.notify(),
            InputEvent::Submitted => this.login(cx),
        })
        .detach();

        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.receive(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let tick = this.update(cx, |this, cx| {
                    if this.playing {
                        cx.notify();
                    }
                });
                if tick.is_err() {
                    break;
                }
            }
        })
        .detach();

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            commands,
            focus,
            screen: Screen::Connecting,
            client_id,
            search,
            search_run: 0,
            tab: Tab::Playlists,
            playlists: Vec::new(),
            albums: Vec::new(),
            playlists_loaded: false,
            albums_loaded: false,
            view: View::Home,
            ticket: 0,
            tracks: Vec::new(),
            total: None,
            duration: 0,
            found_albums: Vec::new(),
            found_playlists: Vec::new(),
            found_tab: Tab::Albums,
            stale: false,
            stale_found: false,
            before_search: None,
            skeletons: false,
            loading: false,
            load_error: None,
            list_scroll: UniformListScrollHandle::new(),
            settings: Settings::default(),
            user: SharedString::default(),
            library: library::State::new(window, cx),
            player: player::State::new(window, cx),
            now: None,
            playing: false,
            position: (0, Instant::now()),
            shuffle: false,
            repeat: Repeat::Off,
            liked: false,
            volume: 0.6,
            before_mute: 0.6,
            accent: rgb(theme::ACCENT),
            cover_accent: rgb(theme::ACCENT),
            source: None,
            before_play: None,
            drag: None,
            scroll_grab: None,
            seek_bounds: Default::default(),
            volume_bounds: Default::default(),
            notice: None,
            notice_run: 0,
            media: media_controls(window, cx),
        }
    }

    // State

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn receive(&mut self, event: Event, cx: &mut Context<Self>) {
        match &event {
            Event::NowPlaying(_) | Event::Playing { .. } => self.before_play = None,
            Event::NeedsDevice | Event::Notice(_) => {
                if let Some(before) = self.before_play.take() {
                    self.now = before;
                }
            }
            _ => {}
        }
        self.library_event(&event, cx);
        self.player_event(&event, cx);
        match event {
            Event::LoginRequired { client_id, error } => {
                if self.client_id.read(cx).text().is_empty() {
                    self.client_id.update(cx, |input, cx| input.set_text(client_id, cx));
                }
                self.playing = false;
                self.screen = Screen::Login { error: error.map(Into::into), waiting: false };
            }
            Event::LoggedIn { name } => {
                self.user = name;
                self.screen = Screen::Main;
                self.give_up_waiting(cx);
                self.open(if self.settings.start == StartView::Liked { View::Liked } else { View::Home }, cx);
            }
            Event::Settings(settings) => {
                self.settings = settings;
                self.apply_accent();
            }
            Event::Playlists(playlists) => self.set_playlists(playlists, cx),
            Event::Albums(albums) => {
                self.albums = albums;
                self.albums_loaded = true;
            }
            Event::Tracks { ticket, start, tracks, total, done } if ticket == self.ticket => {
                if std::mem::take(&mut self.stale) {
                    self.tracks.clear();
                    self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                merge(&mut self.tracks, start, tracks, done);
                self.duration = self.tracks.iter().map(|t| t.duration_ms as u64).sum();
                self.total = total.or(self.total);
                self.loading = !done;
                self.load_error = None;
                if done && self.stale_found {
                    self.clear_found();
                }
            }
            Event::Found { ticket, albums, playlists } if ticket == self.ticket => {
                self.stale_found = false;
                self.found_albums = albums;
                self.found_playlists = playlists;
            }
            Event::LoadFailed { ticket, message } if ticket == self.ticket => {
                self.loading = false;
                if std::mem::take(&mut self.stale) {
                    self.tracks.clear();
                    self.clear_found();
                }
                self.load_error = Some(message.into());
            }
            // Discard responses for views that are no longer open.
            Event::Tracks { .. } | Event::Found { .. } | Event::LoadFailed { .. } => return,
            Event::Context(context) => self.source = context,
            Event::NowPlaying(None) => {
                self.now = None;
                self.source = None;
                self.pause_at(0);
            }
            Event::NowPlaying(Some(track)) => {
                self.send(Command::CheckLiked(track.uri.to_string()));
                self.liked = false;
                let large = cover_at(&track.cover, 640);
                if let Some(media) = &mut self.media {
                    let _ = media.set_metadata(MediaMetadata {
                        title: Some(&track.name),
                        artist: Some(&track.artists),
                        album: Some(&track.album),
                        cover_url: Some(large.as_ref()).filter(|url| !url.is_empty()),
                        duration: Some(Duration::from_millis(track.duration_ms as u64)),
                    });
                }
                self.now = Some(track);
            }
            Event::Playing { position_ms } => {
                self.position = (position_ms, Instant::now());
                self.playing = true;
                self.report_playback();
            }
            Event::Paused { position_ms } => self.pause_at(position_ms),
            Event::Volume(volume) => {
                if !matches!(self.drag, Some((Slider::Volume, _))) {
                    self.volume = volume;
                }
            }
            Event::Shuffle(shuffle) => self.shuffle = shuffle,
            Event::Repeat(repeat) => self.repeat = repeat,
            Event::Liked { uri, liked } => {
                if self.now.as_ref().is_some_and(|now| now.uri == uri) {
                    self.liked = liked;
                }
            }
            Event::Accent { cover, rgb: color, .. } => {
                if self.now.as_ref().is_none_or(|now| now.cover == cover) {
                    self.cover_accent = rgb(color);
                    self.apply_accent();
                }
            }
            Event::Notice(message) => self.show_notice(message.into(), cx),
            // Handled by `library_event` and `player_event`.
            Event::Home(_)
            | Event::PlaylistCreated(_)
            | Event::PlaylistChanged { .. }
            | Event::Devices(_)
            | Event::Soloist(_)
            | Event::NeedsDevice => {}
        }
        cx.notify();
    }

    fn show_notice(&mut self, message: SharedString, cx: &mut Context<Self>) {
        self.notice = Some(message);
        self.notice_run += 1;
        let run = self.notice_run;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_run == run {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn position_ms(&self) -> u32 {
        let (base, since) = self.position;
        let passed = if self.playing { since.elapsed().as_millis() as u32 } else { 0 };
        let end = self.now.as_ref().map_or(0, |now| now.duration_ms);
        base.saturating_add(passed).min(end)
    }

    fn pause_at(&mut self, position_ms: u32) {
        self.playing = false;
        self.position = (position_ms, Instant::now());
        self.report_playback();
    }

    fn report_playback(&mut self) {
        let progress = Some(MediaPosition(Duration::from_millis(self.position.0 as u64)));
        let playing = self.playing;
        if let Some(media) = &mut self.media {
            let _ = media.set_playback(if playing {
                MediaPlayback::Playing { progress }
            } else {
                MediaPlayback::Paused { progress }
            });
        }
    }

    fn login(&mut self, cx: &mut Context<Self>) {
        let client_id = self.client_id.read(cx).text().trim().to_string();
        let valid = client_id.len() == 32 && client_id.chars().all(|c| c.is_ascii_hexdigit());
        self.screen = if valid {
            self.send(Command::Login { client_id });
            Screen::Login { error: None, waiting: true }
        } else {
            let error = "Your Client ID must contain 32 characters (0–9 and a–f).";
            Screen::Login { error: Some(error.into()), waiting: false }
        };
        cx.notify();
    }

    fn open(&mut self, view: View, cx: &mut Context<Self>) {
        let again = same_view(&self.view, &view);
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        if again && self.load_error.is_none() {
            return self.load(view, cx);
        }
        self.search_run += 1;
        if matches!((&self.view, &view), (View::Search(_), View::Search(_))) {
            self.stale = !self.tracks.is_empty();
            self.stale_found = !(self.found_albums.is_empty() && self.found_playlists.is_empty());
        } else {
            if matches!(view, View::Search(_)) {
                self.before_search = Some(self.view.clone());
            }
            self.stale = false;
            self.tracks.clear();
            self.duration = 0;
            self.clear_found();
        }
        self.load(view, cx);
    }

    /// Request a view while keeping existing data visible until the response arrives.
    fn load(&mut self, view: View, cx: &mut Context<Self>) {
        self.ticket += 1;
        self.total = None;
        self.load_error = None;
        self.loading = view != View::Settings;
        self.skeletons = false;
        self.send(Command::Open { ticket: self.ticket, view: view.clone() });
        self.view = view;
        let ticket = self.ticket;
        // Delay placeholders to avoid flashing on fast cache hits.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let _ = this.update(cx, |this, cx| {
                if this.ticket == ticket && this.loading {
                    this.skeletons = true;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn clear_found(&mut self) {
        self.stale_found = false;
        self.found_albums.clear();
        self.found_playlists.clear();
    }

    /// Stop pulsing if the library never arrives.
    fn give_up_waiting(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(20)).await;
            let _ = this.update(cx, |this, cx| {
                (this.playlists_loaded, this.albums_loaded) = (true, true);
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_accent(&mut self) {
        self.fade_accent();
    }

    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.search_run += 1;
        let run = self.search_run;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_run == run {
                    this.search_now(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        let query: SharedString = self.search.read(cx).text().trim().to_string().into();
        if !query.is_empty() && self.view != View::Search(query.clone()) {
            self.open(View::Search(query), cx);
        }
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search_run += 1;
        self.search.update(cx, |search, cx| search.set_text("", cx));
        if matches!(self.view, View::Search(_)) {
            let back = self.before_search.take().unwrap_or(View::Home);
            self.open(back, cx);
        }
        cx.notify();
    }

    /// Current tracks, or recently played tracks on Home.
    fn play(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        match self.view {
            View::Home => self.play_home(None, cx),
            _ => {
                self.play_list(&self.tracks, index);
                self.expect(index.and_then(|index| self.tracks.get(index).cloned()));
            }
        }
        cx.notify();
    }

    /// Show the selected track immediately while awaiting Spotify’s response.
    fn expect(&mut self, track: Option<Track>) {
        let Some(track) = track.filter(|track| self.now.as_ref().is_none_or(|now| now.uri != track.uri)) else { return };
        let before = self.now.replace(track);
        self.before_play.get_or_insert(before);
        self.liked = false;
        self.pause_at(0);
    }

    fn play_list(&self, tracks: &[Track], index: Option<usize>) {
        let Some(first) = tracks.first() else { return };
        let track = match index {
            Some(index) => tracks.get(index).map(|t| t.uri.to_string()),
            None if self.shuffle => None,
            None => Some(first.uri.to_string()),
        };
        self.send(Command::Play {
            view: self.view.clone(),
            uris: tracks.iter().map(|t| t.uri.to_string()).collect(),
            track,
            shuffle: self.shuffle,
            repeat: self.repeat,
        });
    }

    fn play_pause(&mut self, cx: &mut Context<Self>) {
        if self.now.is_none() {
            self.play(None, cx);
        } else {
            self.send(if self.playing { Command::Pause } else { Command::Resume });
        }
    }

    /// Does the playing or paused track come from this list?
    fn is_source(&self, view: &View) -> bool {
        self.now.is_some() && self.source.is_some() && self.source == view.context()
    }

    /// Play a list without opening it or pause if already playing.
    fn play_view(&mut self, view: &View, cx: &mut Context<Self>) {
        if self.is_source(view) {
            self.play_pause(cx);
        } else if same_view(&self.view, view) && !self.tracks.is_empty() {
            self.play(None, cx);
        } else {
            self.send(Command::Play {
                view: view.clone(),
                uris: Vec::new(),
                track: None,
                shuffle: self.shuffle,
                repeat: self.repeat,
            });
        }
    }

    /// Thumbnail button visible while hovering over `group`.
    fn cover_play(&self, view: View, group: SharedString, size: f32, radius: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let playing = self.playing && self.is_source(&view);
        div()
            .id("cover-play")
            .role(Role::Button)
            .aria_label(if playing { "Pause" } else { "Play" })
            .absolute()
            .top_0()
            .left_0()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .bg(gpui::black().opacity(0.55))
            .invisible()
            .group_hover(group, |s| s.visible())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.play_view(&view, cx);
            }))
            .child(glyph(if playing { "pause" } else { "play" }, size * 0.46, theme::TEXT))
    }

    fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        if self.now.is_some() {
            self.send(Command::Shuffle(self.shuffle));
        }
        cx.notify();
    }

    fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
        if self.now.is_some() {
            self.send(Command::Repeat(self.repeat));
        }
        cx.notify();
    }

    fn toggle_liked(&mut self, cx: &mut Context<Self>) {
        if let Some(now) = self.now.clone() {
            self.set_liked(now, !self.liked, cx);
        }
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0., 1.);
        self.send(Command::Volume(self.volume));
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.volume > 0. {
            self.before_mute = self.volume;
            self.set_volume(0., cx);
        } else {
            self.set_volume(self.before_mute.max(0.05), cx);
        }
    }

    fn seek(&mut self, position_ms: u32, cx: &mut Context<Self>) {
        self.position = (position_ms, Instant::now());
        self.send(Command::Seek(position_ms));
        cx.notify();
    }

    fn media_event(&mut self, event: MediaControlEvent, cx: &mut Context<Self>) {
        match event {
            MediaControlEvent::Play if !self.playing => self.play_pause(cx),
            MediaControlEvent::Pause | MediaControlEvent::Stop if self.playing => self.play_pause(cx),
            MediaControlEvent::Toggle => self.play_pause(cx),
            MediaControlEvent::Next => self.send(Command::Next),
            MediaControlEvent::Previous => self.send(Command::Previous),
            MediaControlEvent::SetPosition(MediaPosition(to)) => self.seek(to.as_millis() as u32, cx),
            _ => {}
        }
    }

    // Input

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen != Screen::Main {
            return;
        }
        // Applies to all text fields, including dialogs and settings.
        let typing = window.context_stack().iter().any(|context| context.contains("TextInput"));
        let ctrl = platform::main_key(&event.keystroke.modifiers);
        match self.overlay_key(event.keystroke.key.as_str(), window, cx) {
            Some(true) => return cx.stop_propagation(),
            Some(false) => return,
            None => {}
        }
        if self.player_key(event, window, cx) {
            return;
        }
        match event.keystroke.key.as_str() {
            "k" | "f" if ctrl => {
                window.focus(&self.search.focus_handle(cx), cx);
                self.search.update(cx, |search, cx| search.select_everything(cx));
            }
            "escape" => {
                let searching = self.search.focus_handle(cx).is_focused(window);
                if searching && !self.search.read(cx).text().is_empty() {
                    self.clear_search(cx);
                } else {
                    window.focus(&self.focus, cx);
                }
            }
            "space" if !typing => self.play_pause(cx),
            "right" if ctrl && !typing => self.send(Command::Next),
            "left" if ctrl && !typing => self.send(Command::Previous),
            "up" if ctrl && !typing => self.set_volume(self.volume + 0.05, cx),
            "down" if ctrl && !typing => self.set_volume(self.volume - 0.05, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn slider_value(&self, slider: Slider, x: Pixels) -> f32 {
        let bounds = match slider {
            Slider::Seek => self.seek_bounds.get(),
            Slider::Volume => self.volume_bounds.get(),
        };
        ((x - bounds.left()) / bounds.size.width.max(px(1.))).clamp(0., 1.)
    }

    fn drag_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(grab) = self.scroll_grab {
            self.drag_scrollbar(event.position.y - grab);
            return cx.notify();
        }
        let Some((slider, _)) = self.drag else { return };
        let value = self.slider_value(slider, event.position.x);
        self.drag = Some((slider, value));
        if slider == Slider::Volume {
            self.set_volume(value, cx);
        }
        cx.notify();
    }

    fn drag_end(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_grab = None;
        if let Some((Slider::Seek, value)) = self.drag.take()
            && let Some(now) = &self.now
        {
            self.seek((value * now.duration_ms as f32) as u32, cx);
        }
        cx.notify();
    }

    // Components

    fn icon_button(
        &self,
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        color: Rgba,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Context<Self>),
    ) -> Stateful<Div> {
        round_button(id, label, icon, 18., color)
            .tooltip(player::tip(label))
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
    }

    fn play_button(&self, id: &'static str, size: f32, playing: bool, color: Rgba) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(if playing { "Pause" } else { "Play" })
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(color)
            .cursor_pointer()
            .hover(|s| s.opacity(0.88))
            .child(glyph(if playing { "pause" } else { "play" }, size * 0.44, theme::SIDEBAR))
    }

    fn seek_preview(&self, id: &'static str, position: Option<f32>) -> Option<Div> {
        let duration = self.now.as_ref()?.duration_ms;
        let fraction = position?;
        if duration == 0 { return None }
        // The narrow player places the slider on its top edge, so keep the label inside the window.
        let edge = id == "seek" && self.player.narrow;
        let bubble = div().absolute().w(px(54.)).map(|s| {
            if edge {
                let width = f32::from(self.seek_bounds.get().size.width);
                s.bottom(px(18.)).left(px((width * fraction - 27.).min(width - 58.).max(4.)))
            } else {
                s.bottom(px(if id == "seek" { 64. } else { 22. })).left(relative(fraction)).ml(px(-27.))
            }
        });
        Some(bubble
            .py_1().text_center().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD)
            .rounded_md().bg(rgb(0x303033)).text_color(theme::TEXT).shadow_md()
            .invisible().group_hover(id, |s| s.visible())
            .child(clock((duration as f32 * fraction) as u32)))
    }

    fn slider(&self, slider: Slider, value: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, label, bounds) = match slider {
            Slider::Seek => ("seek", "Position", self.seek_bounds.clone()),
            Slider::Volume => ("volume", "Volume", self.volume_bounds.clone()),
        };
        let dragging = matches!(self.drag, Some((active, _)) if active == slider);
        let color = if slider == Slider::Seek || dragging { self.accent } else { theme::MUTED };
        div()
            .id(id)
            .role(Role::Slider)
            .aria_label(label)
            .group(id)
            .when(slider == Slider::Seek, |s| {
                s.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    let value = this.slider_value(Slider::Seek, event.position.x);
                    if this.player.preview != Some(value) {
                        this.player.preview = Some(value);
                        cx.notify();
                    }
                })).children(self.seek_preview("seek", self.player.preview))
            })
            .relative()
            .flex_1()
            .h_4()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let value = this.slider_value(slider, event.position.x);
                    this.drag = Some((slider, value));
                    if slider == Slider::Volume {
                        this.set_volume(value, cx);
                    }
                    cx.notify();
                }),
            )
            .child(canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {}).absolute().size_full())
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme::TRACK)
                    .child(div().h_full().w(relative(value)).rounded_full().bg(color)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(value))
                    .ml(px(-6.))
                    .size_3()
                    .rounded_full()
                    .bg(theme::TEXT)
                    .when(!dragging, |s| s.invisible().group_hover(id, |s| s.visible())),
            )
    }

    // Sections

    fn render_login(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (error, waiting) = match &self.screen {
            Screen::Login { error, waiting } => (error.clone(), *waiting),
            _ => (None, true),
        };
        let connecting = self.screen == Screen::Connecting;
        let step = |text: &'static str| div().text_size(px(14.)).text_color(theme::MUTED).child(text);
        div().size_full().flex().flex_col().bg(theme::BACKGROUND).child(title_bar()).child(
            div().flex_1().flex().items_center().justify_center().child(if connecting {
                div().text_color(theme::MUTED).child("Connecting to Spotify…")
            } else {
                div()
                    .w(px(400.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_size(px(28.))
                            .line_height(px(36.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Connect to Spotify"),
                    )
                    .child(step(
                        "You need Spotify Premium and your own Spotify app’s Client ID. \
                         You can reuse your Client ID from Spotifast.",
                    ))
                    .child(step(
                        "For a new app, enable Web API and set the redirect URI to \
                         http://127.0.0.1:8989/login.",
                    ))
                    .child(
                        div()
                            .h_11()
                            .px_3()
                            .flex()
                            .items_center()
                            .rounded_lg()
                            .bg(theme::HOVER)
                            .border_1()
                            .border_color(theme::LINE)
                            .cursor(CursorStyle::IBeam)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.client_id.focus_handle(cx), cx);
                        }),
                    )
                    .child(self.client_id.clone()),
                    )
                    .when_some(error, |s, error| {
                        s.child(div().text_size(px(13.)).text_color(rgb(theme::WARNING)).child(error))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .id("login")
                                    .role(Role::Button)
                                    .aria_label(if waiting { "Cancel" } else { "Connect" })
                                    .h_10()
                                    .px_5()
                                    .flex()
                                    .items_center()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .font_weight(FontWeight::MEDIUM)
                                    .hover(|s| s.opacity(0.88))
                                    .map(|s| {
                                        if waiting {
                                            s.bg(theme::ACTIVE).child("Cancel")
                                        } else {
                                            s.bg(theme::TEXT).text_color(theme::SIDEBAR).child("Connect")
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if waiting { this.send(Command::CancelLogin) } else { this.login(cx) }
                                    })),
                            )
                            .child(if waiting {
                                step("Approve both requests in your browser.").into_any_element()
                            } else {
                                div()
                                    .id("dashboard")
                                    .role(Role::Link)
                                    .aria_label("Open Spotify dashboard")
                                    .text_size(px(14.))
                                    .text_color(theme::MUTED)
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme::TEXT))
                                    .on_click(|_, _, cx: &mut App| cx.open_url(DASHBOARD))
                                    .child("Open Spotify dashboard")
                                    .into_any_element()
                            }),
                    )
            }),
        )
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_player_art(window);
        let width = f32::from(window.viewport_size().width);
        let wide = width >= 960.;
        let sidebar = if wide { 256. } else { 212. };
        let content = width - sidebar;
        div()
            .id("root")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family(platform::UI_FONT)
            .text_size(px(14.))
            .text_color(theme::TEXT)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::drag_end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::drag_end))
            .map(|s| {
                if self.screen != Screen::Main {
                    return s.child(self.render_login(cx));
                }
                if self.fullscreen_covers() {
                    return s.children(self.render_fullscreen(window, cx));
                }
                s.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(self.render_sidebar(sidebar, cx))
                        .child(match self.view {
                            View::Home => self.render_home(content, cx),
                            View::Settings => self.render_settings(cx),
                            _ => self.render_content(wide, cx).into_any_element(),
                        }),
                )
                .child(self.render_player(window, cx))
                .children(self.render_dialog(window, cx))
                .children(self.render_device_menu(window, cx))
                .children(self.render_fullscreen(window, cx))
            })
            .when_some(self.notice.clone(), |s, notice| {
                s.child(
                    div().absolute().bottom(px(104.)).left_0().right_0().flex().justify_center().child(
                        div()
                            .max_w(px(480.))
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(0x2a2a2c))
                            .text_size(px(13.))
                            .shadow_lg()
                            .child(notice),
                    ),
                )
            })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ButtonStyle {
    Primary,
    Quiet,
    Danger,
}

fn text_button(id: &'static str, label: &'static str, style: ButtonStyle) -> Stateful<Div> {
    let (background, color) = match style {
        ButtonStyle::Primary => (theme::TEXT, theme::SIDEBAR),
        ButtonStyle::Quiet => (theme::ACTIVE, theme::TEXT),
        ButtonStyle::Danger => (theme::DANGER, theme::TEXT),
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h(px(34.))
        .px_4()
        .flex_none()
        .flex()
        .items_center()
        .rounded_lg()
        .bg(background)
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(label)
}

fn round_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: &'static str,
    size: f32,
    color: Rgba,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .size(px(size + 14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(theme::ACTIVE))
        .child(glyph(icon, size, color))
}

/// Mark an active toggle with a dot, since the accent can be close to gray.
fn active_dot(button: Stateful<Div>, on: bool, color: Rgba) -> Stateful<Div> {
    button.relative().when(on, |s| {
        s.child(
            div()
                .absolute()
                .bottom(px(1.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(div().size(px(4.)).rounded_full().bg(color)),
        )
    })
}

fn glyph(name: &'static str, size: f32, color: Rgba) -> impl IntoElement {
    svg().path(name).size(px(size)).flex_none().text_color(color)
}

/// Use a muted color while artwork is loading or unavailable.
fn cover(url: &SharedString, seed: &str, size: f32, radius: f32) -> Div {
    let hash = seed.bytes().fold(7u32, |hash, byte| hash.wrapping_mul(31).wrapping_add(byte as u32));
    let hue = (hash % 360) as f32 / 360.;
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(linear_gradient(
            160.,
            linear_color_stop(gpui::hsla(hue, 0.28, 0.42, 1.), 0.),
            linear_color_stop(gpui::hsla((hue + 0.08) % 1., 0.32, 0.22, 1.), 1.),
        ))
        .when(!url.is_empty(), |s| {
            s.child(img(url.clone()).size_full().rounded(px(radius)).object_fit(ObjectFit::Cover))
        })
}

/// Use the cached sidebar thumbnail until the large cover loads.
fn large_cover(small: &SharedString, large: &SharedString, seed: &str, size: f32, radius: f32) -> Div {
    cover(small, seed, size, radius).relative().when(!large.is_empty() && large != small, |s| {
        s.child(
            div()
                .absolute()
                .inset_0()
                .child(img(large.clone()).size_full().rounded(px(radius)).object_fit(ObjectFit::Cover)),
        )
    })
}

fn liked_tile(size: f32, radius: f32) -> Div {
    let picture = if size > 60. { "liked" } else { "liked-small" };
    div().size(px(size)).flex_none().child(img(picture).size_full().rounded(px(radius)))
}

/// Insert tracks at `start`. Keep trailing rows until loading finishes to avoid jumps during refresh.
fn merge(list: &mut Vec<Track>, start: usize, tracks: Vec<Track>, done: bool) {
    let start = start.min(list.len());
    let end = start + tracks.len();
    list.splice(start..end.min(list.len()), tracks);
    if done {
        list.truncate(end);
    }
}

fn same_view(a: &View, b: &View) -> bool {
    match (a, b) {
        (View::Playlist(a), View::Playlist(b)) => a.id == b.id,
        (View::Album(a), View::Album(b)) => a.id == b.id,
        _ => a == b,
    }
}

fn title_bar() -> impl IntoElement {
    let button = |id: &'static str, icon: &'static str, area: WindowControlArea| {
        let hover = if area == WindowControlArea::Close { theme::DANGER } else { theme::ACTIVE };
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(hover))
            .window_control_area(area)
            .child(glyph(icon, 16., theme::MUTED))
    };
    div()
        .h(px(36.))
        .w_full()
        .flex_none()
        .flex()
        .child(platform::drag_area(div().flex_1().h_full()))
        // macOS provides native window controls.
        .when(cfg!(windows), |s| {
            s.child(button("minimize", "minimize", WindowControlArea::Min))
                .child(button("maximize", "maximize", WindowControlArea::Max))
                .child(button("close", "close", WindowControlArea::Close))
        })
}

/// Media keys and system media controls.
fn media_controls(window: &Window, cx: &mut Context<Root>) -> Option<MediaControls> {
    #[cfg(windows)]
    let hwnd = {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
            return None;
        };
        Some(handle.hwnd.get() as *mut std::ffi::c_void)
    };
    #[cfg(not(windows))]
    let (_, hwnd) = (window, None);
    let mut controls = MediaControls::new(PlatformConfig {
        dbus_name: "groovify",
        display_name: "Groovify",
        hwnd,
    })
    .ok()?;
    let (sender, mut receiver) = mpsc::unbounded();
    controls
        .attach(move |event| {
            let _ = sender.unbounded_send(event);
        })
        .ok()?;
    cx.spawn(async move |this, cx| {
        while let Some(event) = receiver.next().await {
            if this.update(cx, |this, cx| this.media_event(event, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    Some(controls)
}

fn clock(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn long_duration(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes / 60 {
        0 => format!("{minutes} min"),
        hours => format!("{hours} hr {} min", minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_keeps_the_tail_until_done() {
        let list = |names: &[&str]| -> Vec<Track> {
            names.iter().map(|n| Track { uri: n.to_string().into(), ..Default::default() }).collect()
        };
        let mut tracks = list(&["a", "b", "c", "d"]);
        merge(&mut tracks, 0, list(&["x", "y"]), false);
        assert_eq!(tracks, list(&["x", "y", "c", "d"]));
        merge(&mut tracks, 2, list(&["z"]), true);
        assert_eq!(tracks, list(&["x", "y", "z"]));
        merge(&mut tracks, 9, list(&["w"]), true);
        assert_eq!(tracks, list(&["x", "y", "z", "w"]));
    }

    #[test]
    fn formats_durations() {
        assert_eq!(clock(136_900), "2:16");
        assert_eq!(clock(5_000), "0:05");
        assert_eq!(long_duration(59 * 60_000), "59 min");
        assert_eq!(long_duration(125 * 60_000), "2 hr 5 min");
    }
}
