//! Playerleiste. Geräteauswahl, Einrichtung von Soloist und Vollbildansicht liegen in Untermodulen.

mod ambient;
mod devices;
mod fullscreen;
mod setup;

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App, Context, Entity, Focusable, FontWeight, KeyDownEvent, Role, SharedString, Window,
    div, prelude::*, px, relative, rgb,
};

use super::{Root, Slider, clock, cover, glyph};
use crate::{
    input::{InputEvent, TextInput},
    model::{Command, Device, Event, Repeat, Soloist},
    theme,
};

const BAR: f32 = 88.;
const HINT: f32 = 26.;

pub struct State {
    window: AnyWindowHandle,
    devices: Vec<Device>,
    menu: Option<devices::Menu>,
    /// Angeklicktes Gerät, bis Spotify den Wechsel bestätigt.
    pending: Option<String>,
    pending_run: u64,
    soloist: Soloist,
    key: Entity<TextInput>,
    confirm_remove: bool,
    /// Farben und das Cover, von dem sie stammen.
    palette: Vec<u32>,
    palette_cover: SharedString,
    full: Option<fullscreen::Fullscreen>,
}

impl State {
    pub fn new(window: &mut Window, cx: &mut Context<Root>) -> Self {
        let key = cx.new(|cx| TextInput::new("Schlüssel einfügen", cx).masked());
        cx.subscribe(&key, |this, _, event, cx| match event {
            InputEvent::Changed => cx.notify(),
            InputEvent::Submitted => this.setup_soloist(cx),
        })
        .detach();
        Self {
            window: window.window_handle(),
            devices: Vec::new(),
            menu: None,
            pending: None,
            pending_run: 0,
            soloist: Soloist::Off,
            key,
            confirm_remove: false,
            palette: Vec::new(),
            palette_cover: "".into(),
            full: None,
        }
    }

    fn active_device(&self) -> Option<&Device> {
        self.devices.iter().find(|device| device.active)
    }

    fn volume_locked(&self) -> bool {
        self.active_device().is_some_and(|device| device.volume.is_none())
    }
}

impl Root {
    pub(super) fn player_event(&mut self, event: &Event, cx: &mut Context<Self>) {
        match event {
            Event::Devices(devices) => {
                self.player.devices = devices.clone();
                if self.player.active_device().is_some_and(|d| self.player.pending.as_ref() == Some(&d.id)) {
                    self.player.pending = None;
                }
            }
            Event::Soloist(soloist) => {
                self.player.soloist = soloist.clone();
                self.player.confirm_remove = false;
            }
            Event::NeedsDevice => {
                self.close_fullscreen(cx);
                self.open_device_menu(true, cx);
            }
            // Meist die Begründung, warum ein Wechsel nicht geklappt hat.
            Event::Notice(_) => self.player.pending = None,
            Event::LoginRequired { .. } => {
                self.close_fullscreen(cx);
                self.player.menu = None;
                self.player.devices.clear();
            }
            Event::NowPlaying(Some(track)) => {
                self.fullscreen_track(track);
                // Ohne Cover kommen keine neuen Farben, die alten passen aber nicht mehr.
                if track.cover.is_empty() && !self.player.palette_cover.is_empty() {
                    self.player.palette.clear();
                    self.fullscreen_palette();
                }
            }
            Event::Accent { cover, palette, .. } => {
                self.player.palette = palette.clone();
                self.player.palette_cover = cover.clone();
                self.fullscreen_palette();
            }
            _ => {}
        }
    }

    /// `true`, wenn die Taste hier erledigt ist oder in ein Textfeld gehört.
    pub(super) fn player_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let modifiers = event.keystroke.modifiers;
        let plain = !modifiers.control && !modifiers.alt && !modifiers.platform;
        let typing = !self.focus.is_focused(window);
        let full = self.player.full.is_some();
        match event.keystroke.key.as_str() {
            "f11" => self.toggle_fullscreen(cx),
            "f" if plain && !typing => self.toggle_fullscreen(cx),
            "escape" if full => self.close_fullscreen(cx),
            "escape" if self.player.menu.is_some() => self.player.menu = None,
            // Die Suche liegt gerade unsichtbar darunter.
            "k" | "f" if modifiers.control && full => {}
            "up" | "down" if modifiers.control && self.player.volume_locked() => {}
            "escape" => return false,
            _ => return plain && self.player.key.focus_handle(cx).is_focused(window),
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn render_player(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
                return s.child(div().text_size(px(13.)).text_color(theme::FAINT).truncate().child("Nichts ausgewählt"));
            };
            let heart = if self.liked { "heart-filled" } else { "heart" };
            let label = if self.liked { "Aus Lieblingssongs entfernen" } else { "Zu Lieblingssongs hinzufügen" };
            s.child(
                div()
                    .id("cover")
                    .role(Role::Button)
                    .aria_label("Vollbild")
                    .group("cover")
                    .relative()
                    .flex_none()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.open_fullscreen(cx)))
                    .child(cover(&now.cover, &now.album, 52., 7.))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.))
                            .bg(gpui::black().opacity(0.5))
                            .invisible()
                            .group_hover("cover", |s| s.visible())
                            .child(glyph("expand", 18., theme::TEXT)),
                    ),
            )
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
                        .child(div().text_size(px(12.5)).text_color(theme::MUTED).truncate().child(now.artists.clone())),
                )
                .child(self.icon_button("like", label, heart, toggle(self.liked), cx, Self::toggle_liked))
        });
        let bar = div()
            .h(px(BAR))
            .flex_none()
            .w_full()
            .px_5()
            .flex()
            .items_center()
            .gap_5()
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
            .child(self.render_controls(cx));
        div()
            .flex_none()
            .w_full()
            .bg(theme::SIDEBAR)
            .border_t_1()
            .border_color(theme::LINE)
            .child(bar)
            .children(self.render_remote_hint(cx))
    }

    /// Rechte Seite: Geräte, Lautstärke, Vollbild.
    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let locked = self.player.volume_locked();
        let open = self.player.menu.is_some();
        let remote = self.player.active_device().is_some_and(|device| !device.local);
        let volume = div().flex_1().min_w_0().max_w(px(140.)).flex().items_center().gap_1().map(|s| {
            if locked {
                return s
                    .id("volume-locked")
                    .opacity(0.42)
                    .cursor_not_allowed()
                    .tooltip(tip("Lautstärke bitte direkt am Gerät regeln"))
                    .child(div().size_8().flex_none().flex().items_center().justify_center().child(glyph(
                        "volume",
                        18.,
                        theme::MUTED,
                    )))
                    .child(div().flex_1().h(px(4.)).rounded_full().bg(theme::TRACK))
                    .into_any_element();
            }
            let icon = if self.volume > 0. { "volume" } else { "mute" };
            s.child(self.icon_button("mute", "Stummschalten", icon, theme::MUTED, cx, Self::toggle_mute))
                .child(self.slider(Slider::Volume, self.volume, cx))
                .into_any_element()
        });
        div()
            .w(relative(0.27))
            .min_w(px(168.))
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap_1()
            .child(
                self.icon_button(
                    "devices",
                    "Gerät auswählen",
                    "devices",
                    if open || remote { self.accent } else { theme::MUTED },
                    cx,
                    |this, cx| this.open_device_menu(false, cx),
                )
                .when(open, |s| s.bg(theme::ACTIVE)),
            )
            .child(volume)
            .child(self.icon_button("fullscreen", "Vollbild", "expand", theme::MUTED, cx, Self::open_fullscreen))
    }

    /// Schmaler Streifen, solange die Musik woanders läuft.
    fn render_remote_hint(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let device = self.remote_device()?;
        let text = format!("{} {}", if self.playing { "Läuft auf" } else { "Verbunden mit" }, device.name);
        Some(
            div()
                .id("remote")
                .role(Role::Button)
                .aria_label(SharedString::from(text.clone()))
                .h(px(HINT))
                .w_full()
                .px_6()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .bg(self.accent.alpha(0.13))
                .hover(|s| s.bg(self.accent.alpha(0.2)))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(self.accent)
                .on_click(cx.listener(|this, _, _, cx| this.open_device_menu(false, cx)))
                .child(glyph(devices::icon(device.kind), 14., self.accent))
                .child(div().min_w_0().truncate().child(text))
                .into_any_element(),
        )
    }

    fn remote_device(&self) -> Option<&Device> {
        self.player.active_device().filter(|device| !device.local && self.now.is_some())
    }

    /// Höhe des ganzen Players samt Hinweisstreifen.
    fn player_height(&self) -> f32 {
        BAR + 1. + if self.remote_device().is_some() { HINT } else { 0. }
    }
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(rgb(0x2a2a2c))
            .border_1()
            .border_color(theme::LINE)
            .font_family("Segoe UI Variable Text")
            .text_size(px(12.))
            .text_color(theme::TEXT)
            .child(self.0.clone())
    }
}

fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}
