//! Vollbildansicht: das Cover groß in der Mitte, ringsum seine Farben in Bewegung.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, BoxShadow, Context, ElementId, FontWeight, ImageSource,
    ImgResourceLoader, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point, Resource, Role,
    SharedString, Task, Window, canvas, div, img, point, prelude::*, px, relative, size,
};

use super::{super::{Root, clock, cover, glyph}, ambient::Ambient};
use crate::{
    platform,
    model::{Command, Track, cover_at},
    theme,
};

const ENTER: f32 = 0.28;
const LEAVE: f32 = 0.2;
const CROSSFADE: f32 = 0.9;
/// So lange nach der letzten Mausbewegung bleiben die Regler stehen.
const IDLE: Duration = Duration::from_secs(3);

#[derive(Clone, PartialEq)]
struct Picture {
    url: SharedString,
    seed: SharedString,
    /// Nur diese Ansicht nutzt die große Fassung, danach kann sie aus dem Speicher.
    own: bool,
}

impl Picture {
    fn of(track: Option<&Track>) -> Self {
        track.map_or(Self { url: "".into(), seed: "".into(), own: false }, |track| {
            let url = cover_at(&track.cover, 640);
            Self { own: url != track.cover, url, seed: track.album.clone() }
        })
    }

    fn loaded(&self, window: &mut Window, cx: &mut Context<Root>) -> bool {
        if self.url.is_empty() {
            return true;
        }
        window.use_asset::<ImgResourceLoader>(&Resource::Uri(self.url.to_string().into()), cx).is_some()
    }
}

/// Gibt das große Cover frei. Dekodiert belegt jedes gut anderthalb Megabyte.
fn forget(picture: Picture, cx: &mut Context<Root>) {
    if picture.own {
        ImageSource::from(picture.url).remove_asset(cx);
    }
}

/// Wert, der ab `since` weich von `from` nach `to` läuft.
#[derive(Clone, Copy)]
struct Fade {
    from: f32,
    to: f32,
    since: Instant,
    seconds: f32,
}

impl Fade {
    fn new(from: f32, to: f32, seconds: f32) -> Self {
        Self { from, to, since: Instant::now(), seconds }
    }

    fn value(&self) -> f32 {
        let t = (self.since.elapsed().as_secs_f32() / self.seconds).min(1.);
        self.from + (self.to - self.from) * t * t * (3. - 2. * t)
    }

    fn done(&self) -> bool {
        self.since.elapsed().as_secs_f32() >= self.seconds
    }

    fn turn(&mut self, to: f32, seconds: f32) {
        if self.to != to {
            *self = Self::new(self.value(), to, seconds);
        }
    }
}

pub(super) struct Fullscreen {
    shown: Fade,
    chrome: Fade,
    moved: Instant,
    mouse: Point<Pixels>,
    cursor: Option<HiddenCursor>,
    picture: Picture,
    previous: Option<Picture>,
    /// Beginnt erst, wenn das neue Cover geladen ist.
    swap: Cell<Option<Fade>>,
    changed: Instant,
    ambient: Rc<RefCell<Ambient>>,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    seeking: Option<f32>,
    frame: Cell<Instant>,
    /// Es wartet schon ein Bild auf den Bildschirmtakt.
    waiting: Rc<Cell<bool>>,
    _idle: Task<()>,
}

impl Fullscreen {
    fn leaving(&self) -> bool {
        self.shown.to == 0.
    }
}

impl Root {
    pub(super) fn toggle_fullscreen(&mut self, cx: &mut Context<Self>) {
        if self.player.full.as_ref().is_some_and(|full| !full.leaving()) {
            self.close_fullscreen(cx);
        } else {
            self.open_fullscreen(cx);
        }
    }

    pub(super) fn open_fullscreen(&mut self, cx: &mut Context<Self>) {
        if self.player.full.as_ref().is_some_and(|full| !full.leaving()) {
            return;
        }
        self.player.menu = None;
        let idle = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |this, cx| this.fullscreen_idle(cx)).is_err() {
                    break;
                }
            }
        });
        let now = Instant::now();
        self.player.full = Some(Fullscreen {
            shown: Fade::new(0., 1., ENTER),
            chrome: Fade::new(1., 1., 0.),
            moved: now,
            mouse: Point::default(),
            cursor: None,
            picture: Picture::of(self.now.as_ref()),
            previous: None,
            swap: Cell::new(None),
            changed: now,
            ambient: Rc::new(RefCell::new(Ambient::new(&self.player.palette))),
            seek_bounds: Default::default(),
            seeking: None,
            frame: Cell::new(now),
            waiting: Default::default(),
            _idle: idle,
        });
        self.toggle_window(cx);
        cx.notify();
    }

    pub(super) fn close_fullscreen(&mut self, cx: &mut Context<Self>) {
        let Some(full) = self.player.full.as_mut().filter(|full| !full.leaving()) else { return };
        full.shown.turn(0., LEAVE);
        full.cursor = None;
        self.toggle_window(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f32(LEAVE + 0.03)).await;
            let _ = this.update(cx, |this, cx| this.drop_fullscreen(cx));
        })
        .detach();
        cx.notify();
    }

    fn drop_fullscreen(&mut self, cx: &mut Context<Self>) {
        // Inzwischen wieder geöffnet?
        if self.player.full.as_ref().is_none_or(|full| !full.leaving()) {
            return;
        }
        let Some(full) = self.player.full.take() else { return };
        forget(full.picture.clone(), cx);
        let window = self.player.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| full.ambient.borrow_mut().release(window));
        });
        cx.notify();
    }

    /// Jeder Aufruf gehört zu genau einem Öffnen oder Schließen, das Fenster kehrt also immer zurück.
    fn toggle_window(&self, cx: &mut Context<Self>) {
        let window = self.player.window;
        let focus = self.focus.clone();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                // Sonst landen Tasten in einem Textfeld, das gerade niemand sieht.
                window.focus(&focus, cx);
                window.toggle_fullscreen();
            });
        });
    }

    fn fullscreen_idle(&mut self, cx: &mut Context<Self>) {
        let Some(full) = &mut self.player.full else { return };
        if !full.leaving() && full.chrome.to == 1. && full.seeking.is_none() && full.moved.elapsed() >= IDLE {
            full.chrome.turn(0., 0.7);
            full.cursor = Some(HiddenCursor::new());
            cx.notify();
        }
        if full.swap.get().is_some_and(|swap| swap.done())
            && let Some(old) = full.previous.take()
            && old != full.picture
        {
            forget(old, cx);
        }
    }

    pub(super) fn fullscreen_track(&mut self, track: &Track) {
        let Some(full) = &mut self.player.full else { return };
        let picture = Picture::of(Some(track));
        if picture != full.picture {
            // Mitten im Übergang zählt, was gerade überwiegt.
            let halfway = full.swap.get().is_some_and(|swap| swap.value() < 0.5);
            let old = std::mem::replace(&mut full.picture, picture);
            if !(halfway && full.previous.is_some()) {
                full.previous = Some(old);
            }
            full.swap.set(None);
            full.changed = Instant::now();
        }
    }

    pub(super) fn fullscreen_palette(&mut self) {
        if let Some(full) = &self.player.full {
            full.ambient.borrow_mut().set_palette(&self.player.palette);
        }
    }

    /// Deckt die Ansicht alles ab, muss darunter nichts gezeichnet werden.
    pub(in crate::ui) fn fullscreen_covers(&self) -> bool {
        self.player.full.as_ref().is_some_and(|full| !full.leaving() && full.shown.done())
    }

    fn fullscreen_mouse(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(full) = &mut self.player.full else { return };
        // Windows meldet auch Bewegungen, bei denen die Maus still liegt.
        let distance = event.position - full.mouse;
        if distance.x.abs().max(distance.y.abs()) < px(2.) {
            return;
        }
        full.mouse = event.position;
        if full.seeking.is_some() {
            full.seeking = Some(share(event.position.x, full.seek_bounds.get()));
            cx.notify();
        }
        self.show_chrome(cx);
    }

    fn show_chrome(&mut self, cx: &mut Context<Self>) {
        let Some(full) = self.player.full.as_mut().filter(|full| !full.leaving()) else { return };
        full.moved = Instant::now();
        if full.chrome.to == 0. {
            full.chrome.turn(1., 0.25);
            full.cursor = None;
            cx.notify();
        }
    }

    fn fullscreen_release(&mut self, cx: &mut Context<Self>) {
        let value = self.player.full.as_mut().and_then(|full| full.seeking.take());
        if let (Some(value), Some(now)) = (value, &self.now) {
            self.seek((value * now.duration_ms as f32) as u32, cx);
        }
    }

    pub(in crate::ui) fn render_fullscreen(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let full = self.player.full.as_ref()?;
        let since = full.frame.replace(Instant::now()).elapsed().as_secs_f32();
        full.ambient.borrow_mut().advance(since, self.playing, self.settings.motion);
        if full.previous.is_some()
            && full.swap.get().is_none()
            && (full.picture.loaded(window, cx) || full.changed.elapsed() > Duration::from_secs(3))
        {
            full.swap.set(Some(Fade::new(0., 1., CROSSFADE)));
        }
        let swapping = full.previous.is_some() && full.swap.get().is_none_or(|swap| !swap.done());
        let moving = !full.shown.done() || !full.chrome.done() || swapping || full.ambient.borrow().settling();
        if moving || self.settings.motion {
            // In der Pause bewegt sich alles so langsam, dass halb so viele Bilder reichen.
            next_frame(full, if moving || self.playing { 1. / 60. } else { 1. / 30. }, window, cx);
        }

        let area = window.viewport_size();
        let (width, height) = (area.width.as_f32(), area.height.as_f32());
        let chrome = full.chrome.value();
        let place = Placement::new(width, height, chrome);
        let ambient = full.ambient.clone();
        let artwork = div()
            .absolute()
            .left(px(place.left))
            .top(px(place.top))
            .size(px(place.size))
            .rounded(px(place.radius))
            .shadow(vec![
                BoxShadow::new(px(0.), px(place.size * 0.03), gpui::black().opacity(0.42))
                    .blur_radius(px(place.size * 0.06))
                    .spread_radius(px(place.size * -0.02)),
                BoxShadow::new(px(0.), px(2.), gpui::black().opacity(0.25)).blur_radius(px(8.)),
            ])
            .when_some(full.previous.clone().filter(|_| swapping), |s, picture| s.child(layer(&picture, &place)))
            .child(
                div()
                    .size_full()
                    .absolute()
                    .opacity(if swapping { full.swap.get().map_or(0., |swap| swap.value()) } else { 1. })
                    .child(layer(&full.picture, &place)),
            );

        Some(
            div()
                .id("full")
                .occlude()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .bg(theme::SIDEBAR)
                .opacity(full.shown.value())
                .on_mouse_move(cx.listener(Self::fullscreen_mouse))
                .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.show_chrome(cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.fullscreen_release(cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        if event.click_count == 2 {
                            this.close_fullscreen(cx);
                        }
                    }),
                )
                .child(
                    canvas(|_, _, _| {}, move |bounds, _, window, _| {
                        let origin = bounds.origin + point(px(place.left), px(place.top));
                        let picture = Bounds::new(origin, size(px(place.size), px(place.size)));
                        ambient.borrow_mut().paint(bounds, picture, window)
                    })
                        .absolute()
                        .size_full(),
                )
                .child(artwork)
                // Schneller weg als das Cover, das beim Wachsen nach unten rückt.
                .when(chrome > 0.6, |s| s.child(self.render_chrome(full, &place, (chrome - 0.6) / 0.4, cx)))
                .into_any_element(),
        )
    }

    /// Titel und Regler unter dem Cover, oben rechts der Weg zurück.
    fn render_chrome(
        &self,
        full: &Fullscreen,
        place: &Placement,
        chrome: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let duration = self.now.as_ref().map_or(0, |now| now.duration_ms);
        let progress =
            full.seeking.unwrap_or(self.position_ms() as f32 / duration.max(1) as f32).clamp(0., 1.);
        let soft = theme::TEXT.opacity(0.72);
        let time = |ms: u32| div().w_10().flex_none().text_size(px(12.5)).text_color(soft).child(clock(ms));
        let heart = if self.liked { "heart-filled" } else { "heart" };
        let label = if self.liked { "Aus Lieblingssongs entfernen" } else { "Zu Lieblingssongs hinzufügen" };
        let (title, artists, uri) = match &self.now {
            Some(now) => (now.name.clone(), now.artists.clone(), now.uri.clone()),
            None => ("Nichts ausgewählt".into(), "".into(), "".into()),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_size(px(26.))
                    .line_height(px(34.))
                    .font_family(platform::DISPLAY_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(title),
            )
            .child(div().text_size(px(16.)).line_height(px(24.)).text_color(soft).truncate().child(artists))
            .with_animation(
                ElementId::Name(format!("full-title-{uri}").into()),
                Animation::new(Duration::from_millis(500)).with_easing(gpui::ease_in_out).with_max_fps(60.),
                |s, t| s.opacity(t),
            );
        div()
            .absolute()
            .inset_0()
            .opacity(chrome)
            .child(
                div()
                    .id("full-panel")
                    .absolute()
                    .left(px(place.panel_left))
                    .top(px(place.panel_top))
                    .w(px(place.panel_width))
                    .flex()
                    .flex_col()
                    .gap_4()
                    // Schnelles Klicken auf „Weiter“ soll nicht als Doppelklick zählen.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(words)
                            .when(self.now.is_some(), |s| {
                                let color = if self.liked { self.accent } else { theme::TEXT };
                                s.child(round("full-like", label, heart, 24., 44., color).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_liked(cx)),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(time((progress * duration as f32) as u32))
                            .child(self.render_full_seek(full, progress, cx))
                            .child(time(duration).text_right()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_6()
                            .child(
                                round("full-previous", "Zurück", "prev", 26., 48., theme::TEXT)
                                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Previous))),
                            )
                            .child(
                                self.play_button("full-play", 60., self.playing, theme::TEXT)
                                    .on_click(cx.listener(|this, _, _, cx| this.play_pause(cx))),
                            )
                            .child(
                                round("full-next", "Weiter", "next", 26., 48., theme::TEXT)
                                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Next))),
                            ),
                    ),
            )
            .child(
                div().absolute().top_6().right_6().child(
                    round("full-close", "Vollbild beenden", "collapse", 22., 44., soft)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| this.close_fullscreen(cx))),
                ),
            )
    }

    fn render_full_seek(&self, full: &Fullscreen, value: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bounds = full.seek_bounds.clone();
        let dragging = full.seeking.is_some();
        div()
            .id("full-seek")
            .role(Role::Slider)
            .aria_label("Position")
            .group("full-seek")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(full) = &this.player.full else { return };
                let value = share(event.position.x, full.seek_bounds.get());
                if this.player.preview != Some(value) {
                    this.player.preview = Some(value);
                    cx.notify();
                }
            }))
            .children(self.seek_preview("full-seek", self.player.preview))
            .relative()
            .flex_1()
            .h_5()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if let Some(full) = &mut this.player.full {
                        full.seeking = Some(share(event.position.x, full.seek_bounds.get()));
                        cx.notify();
                    }
                }),
            )
            .child(canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {}).absolute().size_full())
            .child(
                div()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .bg(gpui::white().opacity(0.22))
                    .child(div().h_full().w(relative(value)).rounded_full().bg(theme::TEXT)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(value))
                    .ml(px(-7.))
                    .size(px(14.))
                    .rounded_full()
                    .bg(theme::TEXT)
                    .when(!dragging, |s| s.invisible().group_hover("full-seek", |s| s.visible())),
            )
    }
}

/// Meldet die Ansicht zum nächsten fälligen Bild neu an. Schnelle Bildschirme würden sonst
/// unnötig oft zeichnen.
fn next_frame(full: &Fullscreen, interval: f32, window: &mut Window, cx: &mut Context<Root>) {
    fn wait(due: Instant, waiting: Rc<Cell<bool>>, root: gpui::EntityId, window: &mut Window) {
        window.on_next_frame(move |window, cx| {
            if Instant::now() < due {
                wait(due, waiting, root, window);
            } else {
                waiting.set(false);
                cx.notify(root);
            }
        });
    }
    if !full.waiting.replace(true) {
        // Etwas Spielraum, damit ein knapp verpasster Takt nicht ein ganzes Bild kostet.
        let due = Instant::now() + Duration::from_secs_f32(interval * 0.8);
        wait(due, full.waiting.clone(), cx.entity_id(), window);
    }
}

fn layer(picture: &Picture, place: &Placement) -> impl IntoElement {
    cover(&"".into(), &picture.seed, place.size, place.radius).absolute().when(picture.seed.is_empty(), |s| s.bg(gpui::rgb(0x2a2a2c))).when(!picture.url.is_empty(), |s| {
        s.child(
            img(ImageSource::from(picture.url.clone()))
                .size_full()
                .rounded(px(place.radius))
                .object_fit(ObjectFit::Cover),
        )
    })
}

fn round(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    icon_size: f32,
    size: f32,
    color: gpui::Rgba,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(gpui::white().opacity(0.12)))
        .child(glyph(icon, icon_size, color))
}

fn share(x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    ((x - bounds.left()) / bounds.size.width.max(px(1.))).clamp(0., 1.)
}

const PANEL: f32 = 176.;
const GAP: f32 = 32.;

/// Lage von Cover und Reglern. Ohne Regler rückt das Cover in die Mitte und wächst etwas.
#[derive(Clone, Copy)]
struct Placement {
    left: f32,
    top: f32,
    size: f32,
    radius: f32,
    panel_left: f32,
    panel_top: f32,
    panel_width: f32,
}

impl Placement {
    fn new(width: f32, height: f32, chrome: f32) -> Self {
        let small = (height * 0.58).min(height - PANEL - GAP - 64.).min(width * 0.7).max(120.);
        let large = (small * 1.1).min(height - 48.);
        let size = large + (small - large) * chrome;
        let resting = (height - small - GAP - PANEL) / 2.;
        let centered = (height - large) / 2.;
        let panel_width = small.max(360.).min(width - 48.);
        Self {
            left: (width - size) / 2.,
            top: centered + (resting - centered) * chrome,
            size,
            radius: (size * 0.028).clamp(8., 20.),
            panel_left: (width - panel_width) / 2.,
            panel_top: resting + small + GAP,
            panel_width,
        }
    }
}

/// Blendet den Mauszeiger aus, solange es lebt. GPUI bietet dafür nichts an.
struct HiddenCursor;

impl HiddenCursor {
    fn new() -> Self {
        // Das System zählt mit, jedes Ausblenden braucht genau ein Einblenden (siehe Drop).
        platform::show_cursor(false);
        Self
    }
}

impl Drop for HiddenCursor {
    fn drop(&mut self) {
        platform::show_cursor(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_and_controls_fit_every_window() {
        for (width, height) in [(680., 480.), (1120., 760.), (1920., 1080.), (2560., 1440.), (1080., 1920.)] {
            let place = Placement::new(width, height, 1.);
            assert!(place.top >= 24. && place.left >= 0., "{width}x{height}");
            assert!(place.panel_top + PANEL <= height - 24., "{width}x{height}");
            let bare = Placement::new(width, height, 0.);
            assert!(bare.size > place.size && bare.top >= 24.);
            assert!((bare.top + bare.size / 2. - height / 2.).abs() < 0.5);
        }
    }

    #[test]
    fn fade_turns_around_without_a_jump() {
        let mut fade = Fade::new(0., 1., 0.);
        assert_eq!(fade.value(), 1.);
        fade.turn(0., 60.);
        assert!(fade.value() > 0.99);
        let since = fade.since;
        fade.turn(0., 60.);
        assert_eq!(fade.since, since);
    }
}
