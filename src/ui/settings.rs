//! Einstellungen. Jede Änderung wirkt sofort und wird gleich gespeichert.

use super::*;
use crate::model::Normalization;
use library::Sleep;

const SWATCHES: [(&str, u32); 8] = [
    ("Grün", 0x6fd3a4),
    ("Türkis", 0x74cfd6),
    ("Blau", 0x8fb4f5),
    ("Violett", 0xb8a2f0),
    ("Rosa", 0xeb9cc3),
    ("Koralle", 0xf09a88),
    ("Orange", 0xeeb277),
    ("Gelb", 0xe5d07c),
];

const SHORTCUTS: [(&str, &[&str]); 8] = [
    ("Abspielen oder anhalten", &["Leertaste"]),
    ("Nächster Titel", &[platform::MAIN_KEY, "→"]),
    ("Vorheriger Titel", &[platform::MAIN_KEY, "←"]),
    ("Lauter", &[platform::MAIN_KEY, "↑"]),
    ("Leiser", &[platform::MAIN_KEY, "↓"]),
    ("Suchen", &[platform::MAIN_KEY, "K"]),
    ("Vollbild", &[platform::FULLSCREEN_KEY]),
    ("Suche leeren, Dialog schließen", &["Esc"]),
];

impl Root {
    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let sleep = match self.sleep() {
            None => "Hält die Musik nach einer Weile an.".into(),
            Some(Sleep::At { .. }) => format!("Hält in {} an.", self.sleep_short().unwrap_or_default()),
            Some(Sleep::TrackEnd) => "Hält am Ende dieses Titels an.".into(),
        };
        let sleep_choices = [15u64, 30, 45, 60].map(|minutes| {
            let active = matches!(self.sleep(), Some(Sleep::At { minutes: chosen, .. }) if chosen == minutes);
            let label = ["15", "30", "45", "60 Min."][(minutes / 15 - 1) as usize];
            (label, active, minutes)
        });
        let normalization = self.settings.normalization;
        let start = self.settings.start;
        let body = div()
            .w_full()
            .max_w(px(720.))
            .px_6()
            .pb_8()
            .child(div().text_size(px(30.)).line_height(px(38.)).font_weight(FontWeight::SEMIBOLD).child("Einstellungen"))
            .child(group("Aussehen"))
            .child(row("Akzentfarbe", "Vom Cover des laufenden Titels oder immer gleich.", self.render_swatches(cx)))
            .child(row(
                "Kompakte Zeilen",
                "Mehr Titel auf einen Blick.",
                self.switch("compact", "Kompakte Zeilen", self.settings.compact, cx, |s| s.compact = !s.compact),
            ))
            .child(row(
                "Bewegung im Vollbild",
                "Die Farben des Covers fließen langsam.",
                self.switch("motion", "Bewegung im Vollbild", self.settings.motion, cx, |s| s.motion = !s.motion),
            ))
            .child(group("Start"))
            .child(row(
                "Beim Öffnen zeigen",
                "",
                segments()
                    .child(self.choice("start-home", "Startseite", start == StartView::Home, cx, |this, cx| {
                        this.change_settings(|s| s.start = StartView::Home, cx)
                    }))
                    .child(self.choice("start-liked", "Lieblingssongs", start == StartView::Liked, cx, |this, cx| {
                        this.change_settings(|s| s.start = StartView::Liked, cx)
                    })),
            ))
            .child(group("Wiedergabe"))
            .child(row(
                "Lautstärke angleichen",
                "Gleicht laute und leise Titel an, wenn dieser Rechner spielt.",
                segments().children(
                    [
                        ("norm-off", "Aus", Normalization::Off),
                        ("norm-quiet", "Leise", Normalization::Quiet),
                        ("norm-normal", "Normal", Normalization::Normal),
                        ("norm-loud", "Laut", Normalization::Loud),
                    ]
                    .map(|(id, label, value)| {
                        self.choice(id, label, normalization == value, cx, move |this, cx| {
                            this.change_settings(|s| s.normalization = value, cx)
                        })
                    }),
                ),
            ))
            .child(row(
                "Einschlaftimer",
                sleep,
                segments()
                    .child(self.choice("sleep-off", "Aus", self.sleep().is_none(), cx, |this, cx| {
                        this.set_sleep(None, cx)
                    }))
                    .children(sleep_choices.map(|(label, active, minutes)| {
                        self.choice(("sleep", minutes), label, active, cx, move |this, cx| {
                            let end = Instant::now() + Duration::from_secs(minutes * 60);
                            this.set_sleep(Some(Sleep::At { minutes, end }), cx);
                        })
                    }))
                    .child(self.choice("sleep-end", "Titelende", self.sleep() == Some(Sleep::TrackEnd), cx, |this, cx| {
                        this.set_sleep(Some(Sleep::TrackEnd), cx)
                    })),
            ))
            .child(group(platform::THIS_COMPUTER))
            .child(self.render_soloist_setup(cx))
            .child(group("Speicher"))
            .child(row(
                "Zwischenspeicher",
                "Gemerkte Listen, damit alles schneller öffnet. Wird von selbst neu gefüllt.",
                text_button("clear-cache", "Leeren", ButtonStyle::Quiet).on_click(cx.listener(|this, _, _, _| {
                    this.send(Command::ClearCache);
                    this.library.prefetched = None;
                })),
            ))
            .child(group("Tastenkürzel"))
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
            .child(group("Konto"))
            .child(row(
                if self.user.is_empty() { "Spotify".into() } else { self.user.clone() },
                "Mit Spotify verbunden.",
                text_button("logout", "Abmelden", ButtonStyle::Quiet)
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
                segments().mr_2().child(self.choice("accent-cover", "Vom Cover", chosen.is_none(), cx, |this, cx| {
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

/// Beschriftung links, Bedienelement rechts. Reicht die Breite nicht, rutscht es darunter.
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
