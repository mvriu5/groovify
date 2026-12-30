//! Apply and save settings immediately.

use super::*;
use crate::model::Normalization;
use library::Sleep;

const SWATCHES: [(&str, u32); 8] = [
    ("Green", 0x6fd3a4),
    ("Turquoise", 0x74cfd6),
    ("Blue", 0x8fb4f5),
    ("Purple", 0xb8a2f0),
    ("Pink", 0xeb9cc3),
    ("Coral", 0xf09a88),
    ("Orange", 0xeeb277),
    ("Yellow", 0xe5d07c),
];

const SHORTCUTS: [(&str, &[&str]); 8] = [
    ("Play or pause", &["Space"]),
    ("Next track", &[platform::MAIN_KEY, "→"]),
    ("Previous track", &[platform::MAIN_KEY, "←"]),
    ("Volume up", &[platform::MAIN_KEY, "↑"]),
    ("Volume down", &[platform::MAIN_KEY, "↓"]),
    ("Search", &[platform::MAIN_KEY, "K"]),
    ("Full screen", &[platform::FULLSCREEN_KEY]),
    ("Clear search or close dialog", &["Esc"]),
];

impl Root {
    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let sleep = match self.sleep() {
            None => "Pause playback after a set time.".into(),
            Some(Sleep::At { .. }) => format!("Pauses in {}.", self.sleep_short().unwrap_or_default()),
            Some(Sleep::TrackEnd) => "Pauses at the end of this track.".into(),
        };
        let sleep_choices = [15u64, 30, 45, 60].map(|minutes| {
            let active = matches!(self.sleep(), Some(Sleep::At { minutes: chosen, .. }) if chosen == minutes);
            let label = ["15", "30", "45", "60 min"][(minutes / 15 - 1) as usize];
            (label, active, minutes)
        });
        let normalization = self.settings.normalization;
        let start = self.settings.start;
        let body = div()
            .w_full()
            .max_w(px(720.))
            .px_6()
            .pb_8()
            .child(div().text_size(px(30.)).line_height(px(38.)).font_weight(FontWeight::SEMIBOLD).child("Settings"))
            .child(group("Appearance"))
            .child(row("Accent color", "Match the cover art or pick a fixed color.", self.render_swatches(cx)))
            .child(row(
                "Compact rows",
                "See more tracks at once.",
                self.switch("compact", "Compact rows", self.settings.compact, cx, |s| s.compact = !s.compact),
            ))
            .child(row(
                "Full-screen animation",
                "Slowly blend the colors of the cover art.",
                self.switch("motion", "Full-screen animation", self.settings.motion, cx, |s| s.motion = !s.motion),
            ))
            .child(group("Startup"))
            .child(row(
                "Open on launch",
                "",
                segments()
                    .child(self.choice("start-home", "Home", start == StartView::Home, cx, |this, cx| {
                        this.change_settings(|s| s.start = StartView::Home, cx)
                    }))
                    .child(self.choice("start-liked", "Liked Songs", start == StartView::Liked, cx, |this, cx| {
                        this.change_settings(|s| s.start = StartView::Liked, cx)
                    })),
            ))
            .child(group("Playback"))
            .child(row(
                "Normalize volume",
                "Balance loud and quiet tracks on this computer.",
                segments().children(
                    [
                        ("norm-off", "Off", Normalization::Off),
                        ("norm-quiet", "Quiet", Normalization::Quiet),
                        ("norm-normal", "Normal", Normalization::Normal),
                        ("norm-loud", "Loud", Normalization::Loud),
                    ]
                    .map(|(id, label, value)| {
                        self.choice(id, label, normalization == value, cx, move |this, cx| {
                            this.change_settings(|s| s.normalization = value, cx)
                        })
                    }),
                ),
            ))
            .child(row(
                "Sleep timer",
                sleep,
                segments()
                    .child(self.choice("sleep-off", "Off", self.sleep().is_none(), cx, |this, cx| {
                        this.set_sleep(None, cx)
                    }))
                    .children(sleep_choices.map(|(label, active, minutes)| {
                        self.choice(("sleep", minutes), label, active, cx, move |this, cx| {
                            let end = Instant::now() + Duration::from_secs(minutes * 60);
                            this.set_sleep(Some(Sleep::At { minutes, end }), cx);
                        })
                    }))
                    .child(self.choice("sleep-end", "End of track", self.sleep() == Some(Sleep::TrackEnd), cx, |this, cx| {
                        this.set_sleep(Some(Sleep::TrackEnd), cx)
                    })),
            ))
            .child(group(platform::THIS_COMPUTER))
            .child(self.render_soloist_setup(cx))
            .child(group("Storage"))
            .child(row(
                "Cache",
                "Saved lists open faster. The cache rebuilds automatically.",
                text_button("clear-cache", "Clear", ButtonStyle::Quiet).on_click(cx.listener(|this, _, _, _| {
                    this.send(Command::ClearCache);
                    this.library.prefetched = None;
                })),
            ))
            .child(group("Keyboard shortcuts"))
            .children(SHORTCUTS.map(|(label, keys)| {
                let keys = keys.iter().map(|key| {
                    div()
                        .min_w(px(26.))
                        .px_2()
                        .py(px(2.))
                        .flex()
                        .justify_center()
                        .rounded(px(6.))
                        .bg(theme::ACTIVE)
                        .text_size(px(12.))
                        .text_color(theme::MUTED)
                        .child(*key)
                });
                div()
                    .h(px(38.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(div().min_w_0().truncate().child(label))
                    .child(div().flex_none().flex().gap_1().children(keys))
            }))
            .child(group("Account"))
            .child(row(
                if self.user.is_empty() { "Spotify".into() } else { self.user.clone() },
                "Connected to Spotify.",
                text_button("logout", "Sign out", ButtonStyle::Quiet)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Logout))),
            ));
        self.backdrop()
            .child(title_bar())
            .child(
                div()
                    .id("settings-scroll")
                    .track_scroll(&self.library.settings_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_swatches(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.settings.accent;
        let ring = |active: bool| {
            div()
                .size(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if active { theme::TEXT } else { Rgba { a: 0., ..theme::TEXT } })
                .cursor_pointer()
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                segments().mr_2().child(self.choice("accent-cover", "From cover art", chosen.is_none(), cx, |this, cx| {
                    this.change_settings(|s| s.accent = None, cx)
                })),
            )
            .children(SWATCHES.map(|(name, color)| {
                ring(chosen == Some(color))
                    .id(name)
                    .role(Role::RadioButton)
                    .aria_label(name)
                    .aria_selected(chosen == Some(color))
                    .on_click(cx.listener(move |this, _, _, cx| this.change_settings(|s| s.accent = Some(color), cx)))
                    .child(div().size(px(18.)).rounded_full().bg(rgb(color)))
            }))
    }

    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        change: fn(&mut Settings),
    ) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .w(px(40.))
            .h(px(24.))
            .p(px(3.))
            .flex_none()
            .flex()
            .rounded_full()
            .cursor_pointer()
            .bg(if on { self.accent } else { theme::TRACK })
            .when(on, |s| s.justify_end())
            .on_click(cx.listener(move |this, _, _, cx| this.change_settings(change, cx)))
            .child(div().size(px(18.)).rounded_full().bg(if on { theme::SIDEBAR } else { theme::TEXT }))
    }

    fn choice(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        active: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::RadioButton)
            .aria_label(label)
            .aria_selected(active)
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_size(px(13.))
            .cursor_pointer()
            .text_color(if active { theme::TEXT } else { theme::MUTED })
            .when(active, |s| s.bg(theme::TRACK))
            .when(!active, |s| s.hover(|s| s.text_color(theme::TEXT)))
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }
}

fn segments() -> Div {
    div().p(px(3.)).flex_none().flex().rounded(px(9.)).bg(theme::HOVER)
}

fn group(title: &'static str) -> impl IntoElement {
    div()
        .mt_8()
        .pb_2()
        .mb_2()
        .border_b_1()
        .border_color(theme::LINE)
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

/// Place the control to the right of its label or below it in narrow windows.
fn row(label: impl Into<SharedString>, hint: impl Into<SharedString>, control: impl IntoElement) -> impl IntoElement {
    let hint = hint.into();
    div()
        .min_h(px(56.))
        .py_2()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_6()
        .gap_y_2()
        .child(
            div()
                .flex_1()
                .min_w(px(200.))
                .child(div().child(label.into()))
                .when(!hint.is_empty(), |s| s.child(div().text_size(px(12.5)).text_color(theme::MUTED).child(hint))),
        )
        .child(control)
}
