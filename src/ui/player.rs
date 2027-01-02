//! Player bar with submodules for devices, Soloist setup and full screen.

mod ambient;
mod devices;
mod fullscreen;
mod mini;
mod setup;

use std::time::Instant;
use gpui::{
    Rgba, Div, linear_color_stop, linear_gradient,
    AnyView, AnyWindowHandle, App, Context, Entity, Focusable, FontWeight, KeyDownEvent, Role, SharedString, Window,
    div, prelude::*, px, relative, rgb,
};

use super::{Root, Slider, active_dot, clock, cover, glyph};
use crate::{
    platform,
    input::{InputEvent, TextInput},
    model::{Command, Device, Event, Repeat, Soloist},
    theme,
};

const BAR: f32 = 88.;
/// Below this width, the seek bar moves to the top edge of the player.
const NARROW: f32 = 820.;

pub struct State {
    mini: Option<AnyWindowHandle>,
    art: Option<(SharedString, SharedString)>,
    previous_art: Option<((SharedString, SharedString), Instant)>,
    tint: Option<(Rgba, Instant)>,
    pub(super) preview: Option<f32>,
    pub(super) narrow: bool,
    window: AnyWindowHandle,
    devices: Vec<Device>,
    menu: Option<devices::Menu>,
    /// Selected device pending confirmation from Spotify.
    pending: Option<String>,
    pending_run: u64,
    soloist: Soloist,
    key: Entity<TextInput>,
    confirm_remove: bool,
    /// Colors and their source cover.
    palette: Vec<u32>,
    palette_cover: SharedString,
    full: Option<fullscreen::Fullscreen>,
}

impl State {
    pub fn new(window: &mut Window, cx: &mut Context<Root>) -> Self {
        let key = cx.new(|cx| TextInput::new("Paste key", cx).masked());
        cx.subscribe(&key, |this, _, event, cx| match event {
            InputEvent::Changed => cx.notify(),
            InputEvent::Submitted => this.setup_soloist(cx),
        })
        .detach();
        Self {
            mini: None,
            art: None,
            previous_art: None,
            tint: None,
            preview: None,
            narrow: false,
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
    pub(super) fn fade_accent(&mut self) {
        self.player.tint = Some((self.accent, Instant::now()));
    }

    fn tint(&self, window: &Window) -> Rgba {
        let target = self.settings.accent.map_or(self.cover_accent, rgb);
        let Some((from, start)) = self.player.tint else { return target };
        from.blend(target.opacity(fade(start, window)))
    }

    pub(super) fn update_player_art(&mut self, window: &Window) {
        self.accent = self.tint(window);
        self.player.narrow = f32::from(window.viewport_size().width) < NARROW;
        let art = self.now.as_ref().map(|song| (song.cover.clone(), song.album.clone()));
        if self.player.art != art {
            self.player.previous_art = self.player.art.take().map(|old| (old, Instant::now()));
            self.player.art = art;
        }
        if self.player.previous_art.as_ref().is_some_and(|(_, start)| start.elapsed().as_secs_f32() >= 0.42) {
            self.player.previous_art = None;
        }
    }

    fn player_cover(&self, window: &Window, size: f32) -> Div {
        let Some(now) = &self.now else { return div().size(px(size)) };
        cover(&now.cover, &now.album, size, 7.).relative()
            .when_some(self.player.previous_art.as_ref(), |s, ((url, album), start)| {
                s.child(cover(url, album, size, 7.).absolute().inset_0().opacity(1. - fade(*start, window)))
            })
    }

    fn ambient_bar(&self, window: &Window) -> Div {
        div().when(self.now.is_some(), |s| {
            let tint = self.tint(window);
            s.bg(linear_gradient(100., linear_color_stop(tint.opacity(0.20), 0.),
                linear_color_stop(tint.opacity(0.012), 0.80)))
        })
    }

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
            // Usually explains a failed transfer.
            Event::Notice(_) => self.player.pending = None,
            Event::LoginRequired { .. } => {
                self.close_mini(cx);
                self.close_fullscreen(cx);
                self.player.menu = None;
                self.player.devices.clear();
            }
            Event::NowPlaying(Some(track)) => {
                self.fullscreen_track(track);
                // Clear stale colors when no cover is available to replace them.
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

    /// `true` if handled here or reserved for text input.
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
            // Search is hidden underneath.
            "k" | "f" if platform::main_key(&modifiers) && full => {}
            "up" | "down" if platform::main_key(&modifiers) && self.player.volume_locked() => {}
            "escape" => return false,
            _ => return plain && self.player.key.focus_handle(cx).is_focused(window),
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn render_player(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let duration = self.now.as_ref().map_or(0, |now| now.duration_ms);
        let progress = match self.drag {
            Some((Slider::Seek, value)) => value,
            _ => self.position_ms() as f32 / duration.max(1) as f32,
        }
        .clamp(0., 1.);
        let elapsed = (progress * duration as f32) as u32;
        let toggle = |on: bool| if on { self.accent } else { theme::MUTED };
        let time = |ms: u32| {
            div().w_10().flex_none().text_size(px(12.)).text_color(theme::FAINT).child(clock(ms))
        };
        let narrow = self.player.narrow;
        // Equal sides keep the playback buttons centered.
        let side = |s: Div| if narrow { s.flex_1() } else { s.w(relative(0.27)).flex_none() };
        let (repeat_label, repeat_on) = match self.repeat {
            Repeat::Off => ("Repeat", false),
            Repeat::All => ("Repeat: all", true),
            Repeat::One => ("Repeat: one", true),
        };
        let repeat_icon = if self.repeat == Repeat::One { "repeat-one" } else { "repeat" };
        let track = side(div()).min_w_0().flex().items_center().gap_3().map(|s| {
            let Some(now) = &self.now else {
                return s.child(div().text_size(px(13.)).text_color(theme::FAINT).truncate().child("Nothing selected"));
            };
            let heart = if self.liked { "heart-filled" } else { "heart" };
            let label = if self.liked { "Remove from Liked Songs" } else { "Add to Liked Songs" };
            s.child(
                div()
                    .id("cover")
                    .role(Role::Button)
                    .aria_label("Full screen")
                    .group("cover")
                    .relative()
                    .flex_none()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.open_fullscreen(cx)))
                    .child(self.player_cover(window, 52.))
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
        let bar = self.ambient_bar(window)
            .h(px(BAR))
            .flex_none()
            .w_full()
            .px_5()
            .flex()
            .items_center()
            .map(|s| if narrow { s.gap_3() } else { s.gap_5() })
            .child(track)
            .child(
                div()
                    .map(|s| if narrow { s.flex_none() } else { s.flex_1().min_w_0() })
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .map(|s| if narrow { s.gap_1() } else { s.gap_3() })
                            .child(active_dot(
                                self.icon_button(
                                    "shuffle", "Shuffle", "shuffle", toggle(self.shuffle), cx,
                                    Self::toggle_shuffle,
                                ),
                                self.shuffle,
                                self.accent,
                            ))
                            .child(self.icon_button("previous", "Previous", "prev", theme::TEXT, cx, |this, _| {
                                this.send(Command::Previous)
                            }))
                            .child(
                                self.play_button("play", 38., self.playing, theme::TEXT)
                                    .on_click(cx.listener(|this, _, _, cx| this.play_pause(cx))),
                            )
                            .child(self.icon_button("next", "Next", "next", theme::TEXT, cx, |this, _| {
                                this.send(Command::Next)
                            }))
                            .child(active_dot(
                                self.icon_button(
                                    "repeat", repeat_label, repeat_icon, toggle(repeat_on), cx,
                                    Self::cycle_repeat,
                                ),
                                repeat_on,
                                self.accent,
                            )),
                    )
                    .child(if narrow {
                        div()
                            .text_size(px(12.))
                            .text_color(theme::FAINT)
                            .child(format!("{} / {}", clock(elapsed), clock(duration)))
                    } else {
                        div()
                            .w_full()
                            .max_w(px(560.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(time(elapsed).text_right())
                            .child(self.slider(Slider::Seek, progress, cx))
                            .child(time(duration))
                    }),
            )
            .child(self.render_controls(side(div()), cx));
        div()
            .relative()
            .flex_none()
            .w_full()
            .bg(theme::SIDEBAR)
            .border_t_1()
            .border_color(theme::LINE)
            .child(bar)
            .when(narrow, |s| {
                s.child(
                    div().absolute().top(px(-8.)).left_0().right_0().flex().child(self.slider(Slider::Seek, progress, cx)),
                )
            })
    }

    /// Devices, volume and full screen on the right.
    fn render_controls(&self, side: Div, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let locked = self.player.volume_locked();
        let open = self.player.menu.is_some();
        let remote = self.player.active_device().is_some_and(|device| !device.local);
        let volume = div().flex_1().min_w_0().max_w(px(140.)).flex().items_center().gap_1().map(|s| {
            if locked {
                return s
                    .id("volume-locked")
                    .opacity(0.42)
                    .cursor_not_allowed()
                    .tooltip(tip("Adjust the volume on your device"))
                    .child(div().size_8().flex_none().flex().items_center().justify_center().child(glyph(
                        "volume",
                        18.,
                        theme::MUTED,
                    )))
                    .child(div().flex_1().h(px(4.)).rounded_full().bg(theme::TRACK))
                    .into_any_element();
            }
            let (icon, label) = if self.volume > 0. { ("volume", "Mute") } else { ("mute", "Unmute") };
            s.child(self.icon_button("mute", label, icon, theme::MUTED, cx, Self::toggle_mute))
                .child(self.slider(Slider::Volume, self.volume, cx))
                .into_any_element()
        });
        side
            .when(!self.player.narrow, |s| s.min_w(px(188.)))
            .flex()
            .items_center()
            .justify_end()
            .gap_1()
            .child(
                self.icon_button(
                    "devices",
                    "Select a device",
                    "devices",
                    if open || remote { self.accent } else { theme::MUTED },
                    cx,
                    |this, cx| this.open_device_menu(false, cx),
                )
                .when(open, |s| s.bg(theme::ACTIVE)),
            )
            .child(volume)
            .child(self.icon_button("mini", "Mini player", "mini",
                if self.player.mini.is_some() { self.accent } else { theme::MUTED }, cx, Self::toggle_mini))
            // The cover opens full screen too, so narrow windows give this space to the title.
            .when(!self.player.narrow, |s| {
                s.child(self.icon_button("fullscreen", "Full screen", "expand", theme::MUTED, cx, Self::open_fullscreen))
            })
    }
}

fn fade(start: Instant, window: &Window) -> f32 {
    let t = (start.elapsed().as_secs_f32() / 0.42).min(1.);
    if t < 1. {
        window.request_animation_frame();
    }
    t * t * (3. - 2. * t)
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
            .font_family(platform::UI_FONT)
            .text_size(px(12.))
            .text_color(theme::TEXT)
            .child(self.0.clone())
    }
}

pub(super) fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}
