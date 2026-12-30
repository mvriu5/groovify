//! Eigenes Fenster, die Wiedergabe bleibt im Hauptfenster.
use super::*;
use crate::ui::round_button;
use gpui::{Bounds, WeakEntity, WindowBounds, WindowKind, WindowOptions, size};

struct Mini {
    root: WeakEntity<Root>,
}

impl Root {
    pub(super) fn close_mini(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.player.mini.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(super) fn toggle_mini(&mut self, cx: &mut Context<Self>) {
        if self.player.mini.is_some() {
            self.close_mini(cx);
            return;
        }
        let root = cx.entity();
        let mut bounds = Bounds::centered(None, size(px(368.), px(114.)), cx);
        if let Some(display) = cx.primary_display() {
            let screen = display.visible_bounds();
            bounds.origin.x = screen.right() - bounds.size.width - px(24.);
            bounds.origin.y = screen.bottom() - bounds.size.height - px(24.);
        }
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        let opening = cx.open_window(options, move |window, cx| {
            window.set_window_title("Groovify Mini-Player");
            let handle = window.window_handle();
            let view = cx.new(|cx| {
                cx.observe(&root, |_, _, cx| cx.notify()).detach();
                cx.observe_release(&root, move |_, _, cx| {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                })
                .detach();
                Mini { root: root.downgrade() }
            });
            root.update(cx, |this, cx| {
                this.player.mini = Some(handle);
                cx.observe_release(&view, |this, _, cx| {
                    this.player.mini = None;
                    cx.notify();
                })
                .detach();
                cx.notify();
            });
            view
        });
        cx.spawn(async move |this, cx| {
            if opening.await.is_err() {
                let _ = this.update(cx, |this, cx| {
                    this.show_notice("Mini-Player konnte nicht geöffnet werden.".into(), cx)
                });
            }
        })
        .detach();
    }
}

impl Render for Mini {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(root) = self.root.upgrade() else { return div() };
        let app = root.read(cx);
        let tint = app.tint(window);
        let (title, artist, duration) = app.now.as_ref().map_or_else(
            || ("Groovify".into(), "Nichts ausgewählt".into(), 0),
            |t| (t.name.clone(), t.artists.clone(), t.duration_ms),
        );
        let position = app.position_ms();
        let progress = (position as f32 / duration.max(1) as f32).min(1.);
        let control = |id: &'static str, label: &'static str, icon, command: fn() -> Command| {
            let root = self.root.clone();
            round_button(id, label, icon, 17., theme::TEXT).on_click(move |_, _, cx| {
                if let Some(app) = root.upgrade() {
                    app.read(cx).send(command());
                }
            })
        };
        let play = self.root.clone();
        let body = app
            .ambient_bar(window)
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .child(platform::drag_area(app.player_cover(window, 80.)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(platform::drag_area(
                        div()
                            .cursor_move()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme::MUTED)
                                    .child(artist),
                            ),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(control("prev", "Zurück", "prev", || Command::Previous))
                            .child(
                                app.play_button("play", 32., app.playing, tint)
                                    .on_click(move |_, _, cx| {
                                        let _ = play.update(cx, |app, cx| app.play_pause(cx));
                                    }),
                            )
                            .child(control("next", "Weiter", "next", || Command::Next))
                            .child(
                                div()
                                    .ml_2()
                                    .text_color(theme::MUTED)
                                    .text_size(px(11.))
                                    .child(clock(position)),
                            ),
                    ),
            )
            .child(
                round_button("close", "Mini-Player schließen", "close", 15., theme::MUTED)
                    .self_start()
                    .mt_2()
                    .on_click(|_, window, _| window.remove_window()),
            );
        div()
            .size_full()
            .relative()
            .bg(theme::SIDEBAR)
            .text_color(theme::TEXT)
            .font_family(platform::UI_FONT)
            .child(body)
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .w_full()
                    .h(px(3.))
                    .bg(theme::TRACK)
                    .child(div().h_full().w(relative(progress)).bg(tint)),
            )
    }
}
