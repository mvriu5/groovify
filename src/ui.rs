//! Die gesamte Oberfläche: Seitenleiste, Titelliste, Player.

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
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Rgba,
    Role, ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window, WindowControlArea,
    canvas, div, img, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, svg, uniform_list,
};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    input::{InputEvent, TextInput},
    model::{Album, Command, Event, Playlist, Repeat, Track, View},
    theme,
};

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

    view: View,
    ticket: u64,
    tracks: Vec<Track>,
    found_albums: Vec<Album>,
    loading: bool,
    load_error: Option<SharedString>,
    list_scroll: UniformListScrollHandle,

    player_ready: bool,
    now: Option<Track>,
    playing: bool,
    /// Eine andere App oder ein anderes Gerät hat die Wiedergabe übernommen.
    taken_over: bool,
    position: (u32, Instant),
    shuffle: bool,
    repeat: Repeat,
    liked: bool,
    volume: f32,
    before_mute: f32,
    accent: Rgba,

    drag: Option<(Slider, f32)>,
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
        let search = cx.new(|cx| TextInput::new("Suchen", cx));
        let client_id = cx.new(|cx| TextInput::new("Client-ID", cx));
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
            view: View::Liked,
            ticket: 0,
            tracks: Vec::new(),
            found_albums: Vec::new(),
            loading: false,
            load_error: None,
            list_scroll: UniformListScrollHandle::new(),
            player_ready: false,
            now: None,
            playing: false,
            taken_over: false,
            position: (0, Instant::now()),
            shuffle: false,
            repeat: Repeat::Off,
            liked: false,
            volume: 0.6,
            before_mute: 0.6,
            accent: rgb(theme::ACCENT),
            drag: None,
            seek_bounds: Default::default(),
            volume_bounds: Default::default(),
            notice: None,
            notice_run: 0,
            media: media_controls(window, cx),
        }
    }

    // ---- Zustand -------------------------------------------------------

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn receive(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::LoginRequired { client_id, error } => {
                if self.client_id.read(cx).text().is_empty() {
                    self.client_id.update(cx, |input, cx| input.set_text(client_id, cx));
                }
                self.playing = false;
                self.screen = Screen::Login { error: error.map(Into::into), waiting: false };
            }
            Event::LoggedIn => {
                self.screen = Screen::Main;
                self.open(View::Liked, cx);
            }
            Event::Playlists(playlists) => self.playlists = playlists,
            Event::Albums(albums) => self.albums = albums,
            Event::Tracks { ticket, tracks, done } if ticket == self.ticket => {
                self.tracks.extend(tracks);
                self.loading = !done;
            }
            Event::FoundAlbums { ticket, albums } if ticket == self.ticket => self.found_albums = albums,
            Event::LoadFailed { ticket, message } if ticket == self.ticket => {
                self.loading = false;
                self.load_error = Some(message.into());
            }
            // Antworten auf Ansichten, die schon wieder verlassen wurden.
            Event::Tracks { .. } | Event::FoundAlbums { .. } | Event::LoadFailed { .. } => return,
            Event::PlayerReady(ready) => {
                self.player_ready = ready;
                if !ready {
                    self.pause_at(self.position_ms());
                }
            }
            Event::NowPlaying(track) => {
                self.send(Command::CheckLiked(track.uri.to_string()));
                self.liked = false;
                self.taken_over = false;
                if let Some(media) = &mut self.media {
                    let _ = media.set_metadata(MediaMetadata {
                        title: Some(&track.name),
                        artist: Some(&track.artists),
                        album: Some(&track.album),
                        cover_url: Some(track.cover.as_ref()).filter(|url| !url.is_empty()),
                        duration: Some(Duration::from_millis(track.duration_ms as u64)),
                    });
                }
                self.now = Some(track);
            }
            Event::Playing { position_ms } => {
                self.position = (position_ms, Instant::now());
                self.playing = true;
                self.taken_over = false;
                self.report_playback();
            }
            Event::Paused { position_ms } => self.pause_at(position_ms),
            Event::Stopped => {
                self.taken_over = true;
                self.pause_at(self.position_ms());
            }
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
            Event::Accent { cover, rgb: color } => {
                if self.now.as_ref().is_none_or(|now| now.cover == cover) {
                    self.accent = rgb(color);
                }
            }
            Event::Notice(message) => self.show_notice(message.into(), cx),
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
            let error = "Die Client-ID besteht aus 32 Zeichen (Ziffern und a bis f).";
            Screen::Login { error: Some(error.into()), waiting: false }
        };
        cx.notify();
    }

    fn open(&mut self, view: View, cx: &mut Context<Self>) {
        self.ticket += 1;
        self.search_run += 1;
        self.tracks.clear();
        self.found_albums.clear();
        self.load_error = None;
        self.loading = true;
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.send(Command::Open { ticket: self.ticket, view: view.clone() });
        self.view = view;
        cx.notify();
    }

    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.search_run += 1;
        let run = self.search_run;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(350)).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_run == run {
                    this.search_now(cx);
                }
            });
        })
        .detach();
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        let query: SharedString = self.search.read(cx).text().trim().to_string().into();
        if !query.is_empty() && self.view != View::Search(query.clone()) {
            self.open(View::Search(query), cx);
        }
    }

    fn play(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(first) = self.tracks.first() else { return };
        let track = match index {
            Some(index) => self.tracks.get(index).map(|t| t.uri.to_string()),
            None if self.shuffle => None,
            None => Some(first.uri.to_string()),
        };
        let uris = match self.view {
            View::Search(_) => self.tracks.iter().map(|t| t.uri.to_string()).collect(),
            _ => Vec::new(),
        };
        self.send(Command::Play {
            view: self.view.clone(),
            uris,
            track,
            shuffle: self.shuffle,
            repeat: self.repeat,
        });
        cx.notify();
    }

    fn play_pause(&mut self, cx: &mut Context<Self>) {
        if self.now.is_none() {
            self.play(None, cx);
        } else {
            self.send(Command::PlayPause { resume_remote: self.taken_over });
        }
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
        if let Some(now) = &self.now {
            self.liked = !self.liked;
            self.send(Command::Like { uri: now.uri.to_string(), liked: self.liked });
            cx.notify();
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

    // ---- Eingaben ------------------------------------------------------

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen != Screen::Main {
            return;
        }
        let typing = self.search.focus_handle(cx).is_focused(window);
        let ctrl = event.keystroke.modifiers.control;
        match event.keystroke.key.as_str() {
            "k" | "f" if ctrl => {
                window.focus(&self.search.focus_handle(cx), cx);
                self.search.update(cx, |search, cx| search.select_everything(cx));
            }
            "escape" => window.focus(&self.focus, cx),
            "space" if !typing => self.play_pause(cx),
            "right" if ctrl && !typing => self.send(Command::Next),
            "left" if ctrl && !typing => self.send(Command::Previous),
            "up" if ctrl => self.set_volume(self.volume + 0.05, cx),
            "down" if ctrl => self.set_volume(self.volume - 0.05, cx),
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
        let Some((slider, _)) = self.drag else { return };
        let value = self.slider_value(slider, event.position.x);
        self.drag = Some((slider, value));
        if slider == Slider::Volume {
            self.set_volume(value, cx);
        }
        cx.notify();
    }

    fn drag_end(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((Slider::Seek, value)) = self.drag.take()
            && let Some(now) = &self.now
        {
            self.seek((value * now.duration_ms as f32) as u32, cx);
        }
        cx.notify();
    }

    // ---- Bausteine -----------------------------------------------------

    fn icon_button(
        &self,
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        color: Rgba,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Context<Self>),
    ) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .size_8()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(theme::ACTIVE))
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(glyph(icon, 18., color))
    }

    fn play_button(&self, id: &'static str, size: f32, playing: bool, color: Rgba) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(if playing { "Pause" } else { "Abspielen" })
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

    fn slider(&self, slider: Slider, value: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, label, bounds) = match slider {
            Slider::Seek => ("seek", "Position", self.seek_bounds.clone()),
            Slider::Volume => ("volume", "Lautstärke", self.volume_bounds.clone()),
        };
        let dragging = matches!(self.drag, Some((active, _)) if active == slider);
        let color = if slider == Slider::Seek || dragging { self.accent } else { theme::MUTED };
        div()
            .id(id)
            .role(Role::Slider)
            .aria_label(label)
            .group(id)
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

    // ---- Bereiche ------------------------------------------------------

    fn render_sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = match self.tab {
            Tab::Playlists => self.playlists.len(),
            Tab::Albums => self.albums.len(),
        };
        let tab = |tab: Tab, id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let active = self.tab == tab;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .text_color(if active { theme::TEXT } else { theme::FAINT })
                .hover(|s| s.text_color(theme::TEXT))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    cx.notify();
                }))
                .child(label)
        };
        div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::SIDEBAR)
            .child(div().h_4().w_full().flex_none().window_control_area(WindowControlArea::Drag))
            .child(
                div()
                    .mx_3()
                    .h_9()
                    .px_3()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_lg()
                    .bg(theme::HOVER)
                    .child(glyph("search", 16., theme::FAINT))
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.search.focus_handle(cx), cx);
                        }),
                    )
                    .child(self.search.clone()),
            )
            .child(
                div().mt_3().px_2().child(
                    sidebar_row("liked".into(), "Lieblingssongs".into(), self.view == View::Liked)
                        .on_click(cx.listener(|this, _, _, cx| this.open(View::Liked, cx)))
                        .child(liked_tile(36., 6.))
                        .child(sidebar_text("Lieblingssongs".into(), None)),
                ),
            )
            .child(
                div()
                    .px_5()
                    .pt_5()
                    .pb_2()
                    .flex()
                    .gap_4()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tab(Tab::Playlists, "tab-playlists", "Playlists", cx))
                    .child(tab(Tab::Albums, "tab-albums", "Alben", cx)),
            )
            .child(
                uniform_list(
                    if self.tab == Tab::Playlists { "playlists" } else { "albums" },
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.filter_map(|index| this.render_library_row(index, cx)).collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h_0()
                .px_2(),
            )
    }

    fn render_library_row(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (view, id, name, detail, cover_url) = match self.tab {
            Tab::Playlists => {
                let p = self.playlists.get(index)?;
                let detail = (!p.own).then(|| p.owner.clone());
                (View::Playlist(p.clone()), &p.id, &p.name, detail, &p.cover)
            }
            Tab::Albums => {
                let a = self.albums.get(index)?;
                (View::Album(a.clone()), &a.id, &a.name, Some(a.artists.clone()), &a.cover)
            }
        };
        let active = match (&self.view, &view) {
            (View::Playlist(a), View::Playlist(b)) => a.id == b.id,
            (View::Album(a), View::Album(b)) => a.id == b.id,
            _ => false,
        };
        let row = sidebar_row(ElementId::Name(id.clone()), name.clone(), active)
            .on_click(cx.listener(move |this, _, _, cx| this.open(view.clone(), cx)))
            .child(cover(cover_url, name, 36., 6.))
            .child(sidebar_text(name.clone(), detail));
        Some(row.into_any_element())
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (kind, title, detail, tile) = match &self.view {
            View::Liked => ("Sammlung", "Lieblingssongs".into(), None, liked_tile(112., 10.)),
            View::Playlist(p) => {
                let art = cover(&p.cover_large, &p.name, 112., 10.);
                ("Playlist", p.name.clone(), Some(p.owner.clone()), art)
            }
            View::Album(a) => {
                let art = cover(&a.cover_large, &a.name, 112., 10.);
                ("Album", a.name.clone(), Some(a.artists.clone()), art)
            }
            View::Search(query) => ("Suche", query.clone(), None, div()),
        };
        let is_search = matches!(self.view, View::Search(_));
        let mut meta: Vec<String> = detail.iter().filter(|d| !d.is_empty()).map(|d| d.to_string()).collect();
        if !self.tracks.is_empty() && !is_search {
            let total: u64 = self.tracks.iter().map(|t| t.duration_ms as u64).sum();
            let more = if self.loading { "+" } else { "" };
            meta.push(format!("{}{more} Titel", self.tracks.len()));
            meta.push(long_duration(total));
        }
        let here = self.playing && self.now.as_ref().is_some_and(|n| self.tracks.iter().any(|t| t.uri == n.uri));
        div()
            .px_6()
            .pb_5()
            .flex_none()
            .flex()
            .items_center()
            .gap_5()
            .when(!is_search, |s| s.child(tile))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_size(px(12.)).text_color(theme::MUTED).child(kind))
                    .child(
                        div()
                            .text_size(px(30.))
                            .line_height(px(38.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .h_5()
                            .text_size(px(13.))
                            .text_color(theme::MUTED)
                            .truncate()
                            .child(meta.join("  ·  ")),
                    ),
            )
            .when(!self.tracks.is_empty(), |s| {
                s.child(self.play_button("play-all", 48., here, self.accent).on_click(cx.listener(
                    move |this, _, _, cx| if here { this.play_pause(cx) } else { this.play(None, cx) },
                )))
            })
    }

    fn render_found_albums(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("found-albums")
            .px_6()
            .pb_4()
            .flex_none()
            .flex()
            .gap_4()
            .overflow_x_scroll()
            .children(self.found_albums.iter().map(|album| {
                let view = View::Album(album.clone());
                div()
                    .id(ElementId::Name(format!("found-{}", album.id).into()))
                    .role(Role::Button)
                    .aria_label(album.name.clone())
                    .w(px(104.))
                    .flex_none()
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.8))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(view.clone(), cx)))
                    .child(cover(&album.cover_large, &album.name, 104., 8.))
                    .child(div().mt_2().text_size(px(13.)).truncate().child(album.name.clone()))
                    .child(
                        div().text_size(px(12.)).text_color(theme::MUTED).truncate().child(album.artists.clone()),
                    )
            }))
    }

    fn render_track(&self, index: usize, wide: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let track = self.tracks.get(index)?;
        let current = self.now.as_ref().is_some_and(|now| now.uri == track.uri);
        let in_album = matches!(self.view, View::Album(_));
        let group = SharedString::from(format!("track-{index}"));
        let number = div()
            .id("start")
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{} abspielen", track.name)))
            .relative()
            .w_8()
            .h_8()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if current { this.play_pause(cx) } else { this.play(Some(index), cx) }
            }))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(if current { self.accent } else { theme::FAINT })
                    .group_hover(group.clone(), |s| s.invisible())
                    .map(|s| {
                        if current && self.playing {
                            s.child(glyph("volume", 16., self.accent))
                        } else {
                            s.child((index + 1).to_string())
                        }
                    }),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .child(glyph(if current && self.playing { "pause" } else { "play" }, 15., theme::TEXT)),
            );
        let album = Album {
            id: track.album_id.clone(),
            name: track.album.clone(),
            artists: track.artists.clone(),
            cover: track.cover.clone(),
            // Spotify kodiert die Bildgröße im Namen: 64 px gegen 300 px tauschen.
            cover_large: track.cover.replace("ab67616d00004851", "ab67616d00001e02").into(),
        };
        let row = div()
            .id(index)
            .group(group)
            .h(px(54.))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .hover(|s| s.bg(theme::HOVER))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.play(Some(index), cx);
                }
            }))
            .child(number)
            .when(!in_album, |s| s.child(cover(&track.cover, &track.album, 38., 5.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(if current { self.accent } else { theme::TEXT })
                            .truncate()
                            .child(track.name.clone()),
                    )
                    .child(
                        div().text_size(px(12.5)).text_color(theme::MUTED).truncate().child(track.artists.clone()),
                    ),
            )
            .when(wide && !in_album, |s| {
                s.child(
                    div().w(relative(0.32)).flex_none().flex().child(
                        div()
                            .id("album")
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(theme::MUTED)
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::TEXT))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open(View::Album(album.clone()), cx);
                            }))
                            .child(track.album.clone()),
                    ),
                )
            })
            .child(
                div()
                    .w_12()
                    .flex_none()
                    .text_right()
                    .text_size(px(13.))
                    .text_color(theme::FAINT)
                    .child(clock(track.duration_ms)),
            );
        // Die Liste misst Zeilen ohne feste Breite, der Rand gehört deshalb nach außen.
        Some(div().w_full().px_3().child(row).into_any_element())
    }

    fn render_content(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let message = match (&self.load_error, self.tracks.is_empty(), self.loading) {
            (Some(error), _, _) => Some(error.clone()),
            (None, true, true) => Some("Lädt …".into()),
            (None, true, false) => Some(match self.view {
                View::Search(_) => "Dazu gibt es nichts. Versuch es mit weniger Wörtern.".into(),
                View::Liked => "Titel, die du mit dem Herz markierst, landen hier.".into(),
                _ => "Hier sind noch keine Titel.".into(),
            }),
            _ => None,
        };
        let glow = Rgba { a: 0.13, ..self.accent };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::BACKGROUND.blend(glow), 0.),
                linear_color_stop(theme::BACKGROUND, 0.45),
            ))
            .child(title_bar())
            .child(self.render_header(cx))
            .when(!self.found_albums.is_empty(), |s| s.child(self.render_found_albums(cx)))
            .when_some(message, |s, message| {
                s.child(div().px_6().py_4().text_size(px(14.)).text_color(theme::MUTED).child(message))
            })
            .child(
                uniform_list(
                    "tracks",
                    self.tracks.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range.filter_map(|index| this.render_track(index, wide, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.list_scroll)
                .flex_1()
                .min_h_0()
                .pb_4(),
            )
    }

    fn render_player(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let duration = self.now.as_ref().map_or(0, |now| now.duration_ms);
        let progress = match self.drag {
            Some((Slider::Seek, value)) => value,
            _ => self.position_ms() as f32 / duration.max(1) as f32,
        };
        let toggle = |on: bool| if on { self.accent } else { theme::MUTED };
        let time = |ms: u32| {
            div().w_10().flex_none().text_size(px(12.)).text_color(theme::FAINT).child(clock(ms))
        };
        let repeat_icon = if self.repeat == Repeat::One { "repeat-one" } else { "repeat" };
        let track = div().w(relative(0.27)).flex_none().min_w_0().flex().items_center().gap_3().map(|s| {
            let Some(now) = &self.now else {
                let hint = if self.player_ready { "Nichts ausgewählt" } else { "Wiedergabe verbindet sich …" };
                return s.child(div().text_size(px(13.)).text_color(theme::FAINT).truncate().child(hint));
            };
            let heart = if self.liked { "heart-filled" } else { "heart" };
            let label = if self.liked { "Aus Lieblingssongs entfernen" } else { "Zu Lieblingssongs hinzufügen" };
            let artists = if self.taken_over { "Läuft auf einem anderen Gerät".into() } else { now.artists.clone() };
            s.child(cover(&now.cover, &now.album, 52., 7.))
                .child(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(now.name.clone()),
                        )
                        .child(div().text_size(px(12.5)).text_color(theme::MUTED).truncate().child(artists)),
                )
                .child(self.icon_button("like", label, heart, toggle(self.liked), cx, Self::toggle_liked))
        });
        div()
            .h(px(88.))
            .flex_none()
            .w_full()
            .px_5()
            .flex()
            .items_center()
            .gap_5()
            .bg(theme::SIDEBAR)
            .border_t_1()
            .border_color(theme::LINE)
            .child(track)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(self.icon_button(
                                "shuffle", "Zufallswiedergabe", "shuffle", toggle(self.shuffle), cx,
                                Self::toggle_shuffle,
                            ))
                            .child(self.icon_button("previous", "Zurück", "prev", theme::TEXT, cx, |this, _| {
                                this.send(Command::Previous)
                            }))
                            .child(
                                self.play_button("play", 38., self.playing, theme::TEXT)
                                    .on_click(cx.listener(|this, _, _, cx| this.play_pause(cx))),
                            )
                            .child(self.icon_button("next", "Weiter", "next", theme::TEXT, cx, |this, _| {
                                this.send(Command::Next)
                            }))
                            .child(self.icon_button(
                                "repeat", "Wiederholen", repeat_icon, toggle(self.repeat != Repeat::Off), cx,
                                Self::cycle_repeat,
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(560.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(time((progress * duration as f32) as u32).text_right())
                            .child(self.slider(Slider::Seek, progress.clamp(0., 1.), cx))
                            .child(time(duration)),
                    ),
            )
            .child(
                div().w(relative(0.2)).flex_none().flex().justify_end().child(
                    div()
                        .w_full()
                        .max_w(px(150.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.icon_button(
                            "mute",
                            "Stummschalten",
                            if self.volume > 0. { "volume" } else { "mute" },
                            theme::MUTED,
                            cx,
                            Self::toggle_mute,
                        ))
                        .child(self.slider(Slider::Volume, self.volume, cx)),
                ),
            )
    }

    fn render_login(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (error, waiting) = match &self.screen {
            Screen::Login { error, waiting } => (error.clone(), *waiting),
            _ => (None, true),
        };
        let connecting = self.screen == Screen::Connecting;
        let step = |text: &'static str| div().text_size(px(14.)).text_color(theme::MUTED).child(text);
        div().size_full().flex().flex_col().bg(theme::BACKGROUND).child(title_bar()).child(
            div().flex_1().flex().items_center().justify_center().child(if connecting {
                div().text_color(theme::MUTED).child("Verbindet sich mit Spotify …")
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
                            .child("Mit Spotify verbinden"),
                    )
                    .child(step(
                        "Du brauchst Premium und die Client-ID einer eigenen Spotify-App. \
                         Die aus Spotifast kannst du weiterverwenden.",
                    ))
                    .child(step(
                        "Falls du eine neue anlegst: Web API auswählen und als Redirect-URI \
                         http://127.0.0.1:8989/login eintragen.",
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
                        s.child(div().text_size(px(13.)).text_color(rgb(0xf0a39a)).child(error))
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
                                    .aria_label(if waiting { "Abbrechen" } else { "Verbinden" })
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
                                            s.bg(theme::ACTIVE).child("Abbrechen")
                                        } else {
                                            s.bg(theme::TEXT).text_color(theme::SIDEBAR).child("Verbinden")
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if waiting { this.send(Command::CancelLogin) } else { this.login(cx) }
                                    })),
                            )
                            .child(if waiting {
                                step("Bestätige beide Freigaben im Browser.").into_any_element()
                            } else {
                                div()
                                    .id("dashboard")
                                    .role(Role::Link)
                                    .aria_label("Spotify-Dashboard öffnen")
                                    .text_size(px(14.))
                                    .text_color(theme::MUTED)
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme::TEXT))
                                    .on_click(|_, _, cx: &mut App| cx.open_url(DASHBOARD))
                                    .child("Spotify-Dashboard öffnen")
                                    .into_any_element()
                            }),
                    )
            }),
        )
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = window.viewport_size().width;
        let wide = width >= px(960.);
        let sidebar = if wide { 256. } else { 212. };
        div()
            .id("root")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family("Segoe UI Variable Text")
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
                s.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(self.render_sidebar(sidebar, cx))
                        .child(self.render_content(wide, cx)),
                )
                .child(self.render_player(cx))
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

fn glyph(name: &'static str, size: f32, color: Rgba) -> impl IntoElement {
    svg().path(name).size(px(size)).flex_none().text_color(color)
}

/// Cover mit ruhiger Farbfläche als Ersatz, solange oder falls kein Bild da ist.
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

fn liked_tile(size: f32, radius: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .bg(theme::ACTIVE)
        .child(glyph("heart-filled", size * 0.42, theme::TEXT))
}

fn sidebar_row(id: ElementId, label: SharedString, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h(px(50.))
        .w_full()
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .rounded_lg()
        .cursor_pointer()
        .when(active, |s| s.bg(theme::ACTIVE))
        .when(!active, |s| s.hover(|s| s.bg(theme::HOVER)))
}

fn sidebar_text(name: SharedString, detail: Option<SharedString>) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .child(div().text_size(px(14.)).truncate().child(name))
        .when_some(detail.filter(|d| !d.is_empty()), |s, detail| {
            s.child(div().text_size(px(12.)).text_color(theme::FAINT).truncate().child(detail))
        })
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
        .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
        .child(button("minimize", "minimize", WindowControlArea::Min))
        .child(button("maximize", "maximize", WindowControlArea::Max))
        .child(button("close", "close", WindowControlArea::Close))
}

/// Medientasten und die Medienanzeige von Windows.
fn media_controls(window: &Window, cx: &mut Context<Root>) -> Option<MediaControls> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    let mut controls = MediaControls::new(PlatformConfig {
        dbus_name: "groovify",
        display_name: "Groovify",
        hwnd: Some(handle.hwnd.get() as *mut std::ffi::c_void),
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
        0 => format!("{minutes} Min."),
        hours => format!("{hours} Std. {} Min.", minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(clock(136_900), "2:16");
        assert_eq!(clock(5_000), "0:05");
        assert_eq!(long_duration(59 * 60_000), "59 Min.");
        assert_eq!(long_duration(125 * 60_000), "2 Std. 5 Min.");
    }
}
