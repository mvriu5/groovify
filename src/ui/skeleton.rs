//! Platzhalter, solange Inhalte laden. Nur sie sind animiert, im Ruhezustand läuft nichts.

use std::time::Duration;

use gpui::{Animation, AnimationExt as _, AnyElement, Div, ElementId, prelude::*, div, px, relative};

use crate::theme;

/// Lässt `element` sanft pulsieren. `phase` verschiebt den Takt, so läuft eine Welle durch Listen.
pub fn pulse(id: impl Into<ElementId>, phase: f32, element: Div) -> AnyElement {
    let animation = Animation::new(Duration::from_millis(1700)).repeat_synced().with_max_fps(30.);
    element.with_animation(id, animation, move |s, time| s.opacity(brightness(time - phase))).into_any_element()
}

fn brightness(time: f32) -> f32 {
    0.7 + 0.3 * (time * std::f32::consts::TAU).sin()
}

pub fn bar(width: f32, height: f32) -> Div {
    div().w(px(width)).max_w_full().h(px(height)).rounded(px(height / 2.)).bg(theme::ACTIVE)
}

pub fn block(size: f32, radius: f32) -> Div {
    div().size(px(size)).flex_none().rounded(px(radius)).bg(theme::ACTIVE)
}

/// Breiten wechseln, damit die Zeilen nach Text aussehen und nicht nach Gitter.
fn varied(index: usize, base: f32) -> f32 {
    base * [1., 0.72, 0.88, 0.6, 0.8][index % 5]
}

/// Zwei Textzeilen untereinander.
pub fn lines(index: usize, width: f32) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(bar(varied(index, width), 10.))
        .child(bar(varied(index + 2, width * 0.6), 8.))
}

/// Form einer Titelzeile. Maße wie in `track_row`.
pub fn track(index: usize, height: f32, art: Option<f32>, album: bool) -> AnyElement {
    let row = div()
        .h(px(height))
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .child(div().w_8().flex_none().flex().justify_center().child(bar(12., 8.)))
        .when_some(art, |s, size| s.child(block(size, 5.)))
        .child(lines(index, 210.))
        .when(album, |s| s.child(div().w(relative(0.32)).flex_none().child(bar(varied(index + 1, 130.), 9.))))
        .child(div().w_10().flex_none().flex().justify_end().child(bar(30., 8.)))
        .child(div().w_8().flex_none());
    pulse(("skeleton-track", index), index as f32 * 0.06, row)
}

pub fn card(index: usize, size: f32) -> AnyElement {
    let card = div()
        .w(px(size))
        .flex_none()
        .child(block(size, 8.))
        .child(div().mt_3().flex().child(lines(index, size)));
    pulse(("skeleton-card", index), index as f32 * 0.06, card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_visible_through_the_whole_wave() {
        for step in 0..100 {
            let value = brightness(step as f32 / 100. - 3.);
            assert!((0.39..=1.01).contains(&value));
        }
    }
}
