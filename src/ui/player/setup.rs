//! Set up Spotify Soloist for local playback.

use gpui::{
    AnyElement, App, Context, CursorStyle, Div, Focusable, FontWeight, MouseButton, Role, SharedString, Stateful, div,
    prelude::*, px, rgb,
};

use super::super::{Root, glyph};
use crate::{
    platform,
    model::{Command, Soloist},
    theme,
};

const KEYS: &str = "https://developer.spotify.com/dashboard/soloist";

impl Root {
    pub(super) fn setup_soloist(&mut self, cx: &mut Context<Self>) {
        let key = self.player.key.read(cx).text().trim().to_string();
        if key.is_empty() {
            return;
        }
        self.player.key.update(cx, |input, cx| input.set_text("", cx));
        self.player.soloist = Soloist::Working("Setting up…".into());
        self.send(Command::SetupSoloist { key });
        cx.notify();
    }

    /// Local playback section embedded in Settings.
    pub(in crate::ui) fn render_soloist_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = match &self.player.soloist {
            Soloist::Off => self.soloist_steps(None, cx),
            Soloist::Failed(message) => self.soloist_steps(Some(message.clone()), cx),
            Soloist::Working(step) => status(glyph("timer", 18., self.accent), text(step.clone())).into_any_element(),
            Soloist::NeedsPairing { name } => self.soloist_pairing(name),
            Soloist::Ready => self.soloist_ready(cx),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(platform::THIS_COMPUTER))
            .when(self.player.soloist != Soloist::Ready, |s| {
                s.child(text(format!(
                    "Groovify uses Spotify’s Soloist service to play music on this {}. \
                     Enter your personal key once to get started.",
                    platform::COMPUTER,
                )))
            })
            .child(body)
            .into_any_element()
    }

    fn soloist_steps(&self, error: Option<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        let ready = !self.player.key.read(cx).text().trim().is_empty();
        card()
            .children(error.map(|error| div().text_size(px(13.)).text_color(rgb(0xf0a39a)).child(error)))
            .child(step(
                "1",
                button("soloist-key", "Create a key on Spotify", false)
                    .on_click(|_, _, cx: &mut App| cx.open_url(KEYS)),
            ))
            .child(step(
                "2",
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_9()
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
                                    window.focus(&this.player.key.focus_handle(cx), cx);
                                }),
                            )
                            .child(self.player.key.clone()),
                    )
                    .child(
                        button("soloist-setup", "Set up", true)
                            .when(!ready, |s| s.opacity(0.4).cursor_default())
                            .on_click(cx.listener(|this, _, _, cx| this.setup_soloist(cx))),
                    ),
            ))
            .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::FAINT).child(
                "Setup downloads Soloist from Spotify (a few dozen MB). \
                 Spotify’s terms apply.",
            ))
            .into_any_element()
    }

    fn soloist_pairing(&self, name: &SharedString) -> AnyElement {
        card()
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child("Almost done. You only need to do this once."))
            .child(step("1", text(format!("Open Spotify on this {}.", platform::COMPUTER))))
            .child(step(
                "2",
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(text("Click the devices icon."))
                    .child(glyph("devices", 18., self.accent)),
            ))
            .child(step(
                "3",
                div().min_w_0().flex().flex_wrap().items_center().gap_x_1().child(text("Select")).child(
                    text(name.clone()).text_color(self.accent).font_weight(FontWeight::SEMIBOLD),
                ),
            ))
            .into_any_element()
    }

    fn soloist_ready(&self, cx: &mut Context<Self>) -> AnyElement {
        let sure = self.player.confirm_remove;
        status(glyph("check", 18., self.accent), text("Ready"))
            .child(div().flex_1())
            .when(sure, |s| {
                s.child(button("soloist-keep", "Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                    this.player.confirm_remove = false;
                    cx.notify();
                })))
            })
            .child(
                button("soloist-remove", if sure { "Confirm removal" } else { "Remove" }, false)
                    .when(sure, |s| s.text_color(rgb(0xf0a39a)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.player.confirm_remove {
                            this.send(Command::RemoveSoloist);
                        }
                        this.player.confirm_remove = !this.player.confirm_remove;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

fn card() -> Div {
    div().w_full().p_4().flex().flex_col().gap_4().rounded_xl().bg(theme::HOVER).border_1().border_color(theme::LINE)
}

fn status(icon: impl IntoElement, text: Div) -> Div {
    card().flex_row().items_center().gap_3().child(icon).child(text)
}

fn step(number: &'static str, content: impl IntoElement) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .size_6()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme::ACTIVE)
                .text_size(px(12.))
                .text_color(theme::MUTED)
                .child(number),
        )
        .child(content)
}

fn text(content: impl Into<SharedString>) -> Div {
    div().text_size(px(14.)).line_height(px(21.)).text_color(theme::MUTED).child(content.into())
}

fn button(id: &'static str, label: &'static str, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h_9()
        .px_4()
        .flex_none()
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|s| s.opacity(0.88))
        .map(|s| if primary { s.bg(theme::TEXT).text_color(theme::SIDEBAR) } else { s.bg(theme::ACTIVE) })
        .child(label)
}
