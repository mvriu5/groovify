//! Slim scrollbar for long track lists.

use super::*;
use gpui::fill;

const WIDTH: f32 = 12.;
const MIN_THUMB: f32 = 36.;

/// Top and height of the thumb within a track of height `view`. `None` if everything fits.
fn thumb(view: f32, hidden: f32, scrolled: f32) -> Option<(f32, f32)> {
    if view <= 0. || hidden <= 0. {
        return None;
    }
    let height = (view * view / (view + hidden)).max(MIN_THUMB).min(view);
    Some(((view - height) * (scrolled / hidden).clamp(0., 1.), height))
}

impl Root {
    fn list_handle(&self) -> ScrollHandle {
        self.list_scroll.0.borrow().base_handle.clone()
    }

    /// Scroll so that the top of the thumb sits at the window position `top`.
    pub(super) fn drag_scrollbar(&mut self, top: Pixels) {
        let handle = self.list_handle();
        let (bounds, hidden) = (handle.bounds(), f32::from(handle.max_offset().y));
        let view = f32::from(bounds.size.height);
        let Some((_, height)) = thumb(view, hidden, 0.) else { return };
        let share = (f32::from(top - bounds.top()) / (view - height).max(1.)).clamp(0., 1.);
        handle.set_offset(gpui::point(handle.offset().x, px(-share * hidden)));
    }

    pub(super) fn render_scrollbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let handle = self.list_handle();
        let color = if self.scroll_grab.is_some() { theme::MUTED } else { theme::TRACK };
        div()
            .id("scrollbar")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(WIDTH))
            .hover(|s| s.bg(theme::HOVER))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let handle = this.list_handle();
                    let (bounds, hidden) = (handle.bounds(), f32::from(handle.max_offset().y));
                    let scrolled = -f32::from(handle.offset().y);
                    let Some((top, height)) = thumb(bounds.size.height.into(), hidden, scrolled) else { return };
                    let inside = f32::from(event.position.y - bounds.top()) - top;
                    // Outside the thumb, jump to the pointer and keep dragging from there.
                    let grab = px(if (0. ..=height).contains(&inside) { inside } else { height / 2. });
                    this.scroll_grab = Some(grab);
                    this.drag_scrollbar(event.position.y - grab);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // Paint after the list so the thumb uses the layout of the same frame.
            .child(
                canvas(
                    |_, _, _| {},
                    move |area, _, window, _| {
                        let hidden = f32::from(handle.max_offset().y);
                        let scrolled = -f32::from(handle.offset().y);
                        if let Some((top, height)) = thumb(area.size.height.into(), hidden, scrolled) {
                            let origin = area.origin + gpui::point(px(4.), px(top));
                            let bounds = Bounds { origin, size: gpui::size(px(4.), px(height)) };
                            window.paint_quad(fill(bounds, color).corner_radii(px(2.)));
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_reaches_both_ends() {
        assert_eq!(thumb(500., 0., 0.), None);
        assert_eq!(thumb(500., 500., 0.), Some((0., 250.)));
        assert_eq!(thumb(500., 500., 500.), Some((250., 250.)));
        let (top, height) = thumb(500., 100_000., 100_000.).unwrap();
        assert_eq!((top, height), (500. - MIN_THUMB, MIN_THUMB));
    }
}
