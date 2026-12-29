//! Geräteauswahl über der Playerleiste.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, MouseButton, Rgba, Role, SharedString, Task, Window, div,
    prelude::*, px, rgb,
};

use super::super::{Root, glyph};
use crate::{
    platform,
    model::{Command, Device, DeviceKind, Soloist, View},
    theme,
};

pub(super) struct Menu {
    /// Geöffnet, weil zum Abspielen ein Gerät fehlt.
    needed: bool,
    _refresh: Task<()>,
}

impl Root {
    pub(super) fn open_device_menu(&mut self, needed: bool, cx: &mut Context<Self>) {
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, _| this.send(Command::RefreshDevices)).is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(4)).await;
            }
        });
        self.player.menu = Some(Menu { needed, _refresh: refresh });
        cx.notify();
    }

    fn close_device_menu(&mut self, cx: &mut Context<Self>) {
        self.player.menu = None;
        cx.notify();
    }

    fn transfer(&mut self, device: String, cx: &mut Context<Self>) {
        self.send(Command::Transfer { device: device.clone() });
        self.player.pending = Some(device);
        self.player.pending_run += 1;
        let run = self.player.pending_run;
        // Meldet sich das Gerät nicht, soll die Zeile nicht ewig warten.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(10)).await;
            let _ = this.update(cx, |this, cx| {
                if this.player.pending_run == run {
                    this.player.pending = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ui) fn render_device_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.player.menu.as_ref()?;
        let bottom = super::BAR + 9.;
        let height = (window.viewport_size().height - px(bottom + 48.)).min(px(440.));
        let devices = &self.player.devices;
        let setup = self.player.soloist != Soloist::Ready && devices.iter().all(|device| !device.local);
        let panel = div()
            .id("device-menu")
            .occlude()
            .absolute()
            .right_4()
            .bottom(px(bottom))
            .w(px(320.))
            .max_h(height)
            .overflow_y_scroll()
            .p_2()
            .rounded_xl()
            .bg(rgb(0x1e1e20))
            .border_1()
            .border_color(theme::LINE)
            .shadow_xl()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_2()
                    .pt_1p5()
                    .pb_2()
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Gerät auswählen"))
                    .when(menu.needed, |s| {
                        s.child(note("Wähle aus, wo die Musik laufen soll.").text_color(self.accent).pt_0p5())
                    }),
            )
            .children(devices.iter().enumerate().map(|(index, device)| self.device_row(index, device, cx)))
            .when(devices.is_empty(), |s| {
                s.child(
                    note("Öffne Spotify auf deinem Handy oder PC, dann erscheint das Gerät hier.").px_2().pt_1().pb_3(),
                )
            })
            .when(setup, |s| s.child(self.setup_row(cx)));
        Some(
            div()
                .id("device-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_device_menu(cx)))
                .child(panel.with_animation(
                    "device-menu-in",
                    Animation::new(Duration::from_millis(140)).with_easing(gpui::ease_out_quint()),
                    move |s, t| s.opacity(t).bottom(px(bottom - 6. * (1. - t))),
                ))
                .into_any_element(),
        )
    }

    fn device_row(&self, index: usize, device: &Device, cx: &mut Context<Self>) -> AnyElement {
        let pending = self.player.pending.as_ref() == Some(&device.id);
        let color = if device.active { self.accent } else { theme::TEXT };
        let detail = if pending {
            Some("Verbindet …".into())
        } else if device.restricted {
            Some("Lässt sich nicht fernsteuern".into())
        } else if device.local {
            Some(device.name.clone())
        } else {
            None
        };
        let name = if device.local { platform::THIS_COMPUTER.into() } else { device.name.clone() };
        let usable = !device.restricted && !device.active && !pending;
        let id = device.id.clone();
        row(("device", index).into(), icon(device.kind), name, detail, color)
            .when(device.restricted, |s| s.opacity(0.4))
            .when(usable, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(theme::HOVER))
                    .on_click(cx.listener(move |this, _, _, cx| this.transfer(id.clone(), cx)))
            })
            .map(|s| {
                if pending {
                    s.bg(theme::HOVER).child(waiting(self.accent))
                } else if device.active && self.playing && self.settings.motion {
                    s.child(equalizer(self.accent))
                } else if device.active {
                    s.child(glyph("check", 18., self.accent))
                } else {
                    s
                }
            })
            .into_any_element()
    }

    fn setup_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let detail = match &self.player.soloist {
            Soloist::Working(text) => text.clone(),
            Soloist::NeedsPairing { .. } => "Noch einmal in Spotify auswählen".into(),
            _ => "Einmalig einrichten".into(),
        };
        row("setup-local".into(), "computer", format!("Auf diesem {} abspielen", platform::COMPUTER).into(), Some(detail), theme::TEXT)
            .cursor_pointer()
            .hover(|s| s.bg(theme::HOVER))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_device_menu(cx);
                this.open(View::Settings, cx);
            }))
    }
}

pub(super) fn icon(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "computer",
        DeviceKind::Phone => "phone",
        DeviceKind::Speaker => "speaker",
        DeviceKind::Tv => "tv",
    }
}

fn row(
    id: gpui::ElementId,
    icon: &'static str,
    name: SharedString,
    detail: Option<SharedString>,
    color: Rgba,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name.clone())
        .w_full()
        .min_h(px(48.))
        .px_2()
        .py_1p5()
        .flex()
        .items_center()
        .gap_3()
        .rounded_lg()
        .child(glyph(icon, 20., if color == theme::TEXT { theme::MUTED } else { color }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(14.)).text_color(color).truncate().child(name))
                .children(detail.map(|detail| note(detail).truncate())),
        )
}

fn note(text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::MUTED).child(text.into())
}

/// Drei Balken, die sich zur Musik zu bewegen scheinen.
fn equalizer(color: Rgba) -> impl IntoElement {
    div().h(px(14.)).w(px(18.)).flex_none().flex().items_end().justify_center().gap(px(2.)).with_animation(
        "equalizer",
        Animation::new(Duration::from_millis(2400)).repeat().with_max_fps(30.),
        move |s, t| {
            s.children((0..3).map(|bar| div().w(px(3.)).h(px(bar_height(bar, t))).rounded(px(1.)).bg(color)))
        },
    )
}

/// Ganze Perioden je Durchlauf, damit die Schleife nicht springt.
fn bar_height(bar: usize, t: f32) -> f32 {
    let (fast, slow, shift) = [(3., 1., 0.), (4., 2., 1.9), (5., 1., 3.7)][bar];
    let wave = |cycles: f32| (t * cycles * std::f32::consts::TAU + shift).sin();
    8. + 3.4 * wave(fast) + 1.8 * wave(slow)
}

fn waiting(color: Rgba) -> impl IntoElement {
    div().w(px(18.)).flex_none().flex().justify_center().gap(px(3.)).with_animation(
        "waiting",
        Animation::new(Duration::from_millis(1100)).repeat().with_max_fps(30.),
        move |s, t| {
            s.children((0..3).map(|dot| {
                let wave = ((t - dot as f32 * 0.16) * std::f32::consts::TAU).sin();
                div().size(px(4.)).rounded_full().bg(color.opacity(0.6 + 0.35 * wave))
            }))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equalizer_loops_and_stays_in_its_box() {
        for bar in 0..3 {
            assert!((bar_height(bar, 0.) - bar_height(bar, 1.)).abs() < 0.01);
            assert!((0..100).all(|i| (2.0..=14.).contains(&bar_height(bar, i as f32 / 100.))));
        }
    }
}
