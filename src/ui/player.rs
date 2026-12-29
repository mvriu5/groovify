//! Playerleiste, Geräteauswahl, Einrichtung von Soloist und Vollbildansicht.

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, relative};

use super::{Root, Slider, clock, cover};
use crate::{
    model::{Command, Event, Repeat},
    theme,
};

pub struct State {}

impl State {
    pub fn new(_window: &mut Window, _cx: &mut Context<Root>) -> Self {
        Self {}
    }
}

impl Root {
    pub(super) fn player_event(&mut self, _event: &Event, _cx: &mut Context<Self>) {}

    /// Abschnitt „Dieser PC“, eingebettet in die Einstellungen.
    pub(super) fn render_soloist_setup(&self, _cx: &mut Context<Self>) -> AnyElement {
        div().into_any_element()
    }

    pub(super) fn render_device_menu(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }

    pub(super) fn render_fullscreen(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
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
                        .child(div().text_size(px(12.5)).text_color(theme::MUTED).truncate().child(now.artists.clone())),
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
}
