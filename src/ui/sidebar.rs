//! Sidebar with search, Home, Liked Songs, playlists, albums and settings.

use super::*;

impl Root {
    pub(super) fn render_sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (count, loaded) = match self.tab {
            Tab::Playlists => (self.playlists.len(), self.playlists_loaded),
            Tab::Albums => (self.albums.len(), self.albums_loaded),
        };
        let tab = |tab: Tab, id: &'static str, cx: &mut Context<Self>| {
            tab_button(id, tab.label(), self.tab == tab).on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
        };
        let empty = match self.tab {
            Tab::Playlists => "No playlists yet. Click + to create one.",
            Tab::Albums => "Saved albums appear here.",
        };
        let home = div().size_9().flex_none().flex().items_center().justify_center().rounded(px(6.)).bg(theme::HOVER);
        div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::SIDEBAR)
            .child(platform::top_bar(div()))
            .child(self.render_search_field(cx))
            .child(
                div()
                    .mt_3()
                    .px_2()
                    .flex_none()
                    .child(
                        sidebar_row("home".into(), "Home".into(), self.view == View::Home)
                            .on_click(cx.listener(|this, _, _, cx| this.open(View::Home, cx)))
                            .child(home.child(glyph("home", 18., theme::TEXT)))
                            .child(sidebar_text("Home".into(), None, theme::TEXT)),
                    )
                    .child(
                        sidebar_row("liked".into(), "Liked Songs".into(), self.view == View::Liked)
                            .on_click(cx.listener(|this, _, _, cx| this.open(View::Liked, cx)))
                            .on_hover(self.prefetch_on_hover(View::Liked, cx))
                            .group("liked-row")
                            .child(div().relative().flex_none().child(liked_tile(36., 6.)).child(self.cover_play(
                                View::Liked,
                                "liked-row".into(),
                                36.,
                                6.,
                                cx,
                            )))
                            .child(sidebar_text("Liked Songs".into(), None, self.name_color(&View::Liked)))
                            .children(self.playing_mark(&View::Liked)),
                    ),
            )
            .child(
                div()
                    .pl_5()
                    .pr_3()
                    .pt_3()
                    .pb_1()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_4()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tab(Tab::Playlists, "tab-playlists", cx))
                    .child(tab(Tab::Albums, "tab-albums", cx))
                    .child(div().flex_1())
                    .when(self.tab == Tab::Playlists, |s| {
                        s.child(
                            round_button("new-playlist", "New playlist", "plus", 16., theme::MUTED)
                                .tooltip(player::tip("New playlist"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_dialog(menu::Dialog::Create { uris: Vec::new() }, window, cx)
                                })),
                        )
                    }),
            )
            .map(|s| match (count, loaded) {
                (0, false) => s.child(div().flex_1().min_h_0().overflow_hidden().px_2().children((0..8).map(|index| {
                    let row = div().h(px(50.)).px_2().flex().items_center().gap_3();
                    skeleton::pulse(
                        ("skeleton-side", index),
                        index as f32 * 0.06,
                        row.child(skeleton::block(36., 6.)).child(skeleton::lines(index, width - 110.)),
                    )
                }))),
                (0, true) => s.child(
                    div().flex_1().min_h_0().px_5().pt_1().text_size(px(13.)).text_color(theme::FAINT).child(empty),
                ),
                _ => s.child(
                    uniform_list(
                        if self.tab == Tab::Playlists { "playlists" } else { "albums" },
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.filter_map(|index| this.render_library_row(index, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .flex_1()
                    .min_h_0()
                    .px_2(),
                ),
            })
            .child(self.render_account_row(cx))
    }

    fn render_search_field(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filled = !self.search.read(cx).text().is_empty();
        div()
            .mx_3()
            .h_9()
            .pl_3()
            .pr_1()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .bg(theme::HOVER)
            .child(glyph("search", 16., theme::FAINT))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.search.focus_handle(cx), cx);
                }),
            )
            .child(self.search.clone())
            .when(filled, |s| {
                s.child(
                    round_button("clear-search", "Clear search", "close", 14., theme::MUTED)
                        .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx))),
                )
            })
    }

    /// Bottom row with account name, settings and any active sleep timer.
    fn render_account_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let initial: String = self.user.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let name = if self.user.is_empty() { "Settings".into() } else { self.user.clone() };
        div().flex_none().p_2().border_t_1().border_color(theme::LINE).child(
            sidebar_row("settings".into(), "Settings".into(), self.view == View::Settings)
                .h(px(44.))
                .on_click(cx.listener(|this, _, _, cx| this.open(View::Settings, cx)))
                .when(!initial.is_empty(), |s| {
                    s.child(
                        div()
                            .size_7()
                            .ml_1()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme::TRACK)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(initial),
                    )
                })
                .child(sidebar_text(name, None, theme::TEXT))
                .when_some(self.sleep_short(), |s, left| {
                    s.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(12.))
                            .text_color(theme::MUTED)
                            .child(glyph("timer", 14., theme::MUTED))
                            .child(left),
                    )
                })
                .child(glyph("settings", 17., theme::MUTED)),
        )
    }

    fn render_library_row(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (view, id, name, detail, cover_url) = match self.tab {
            Tab::Playlists => {
                let p = self.playlists.get(index)?;
                let detail = if p.own {
                    let unit = if p.total == 1 { "track" } else { "tracks" };
                    (p.total > 0).then(|| format!("{} {unit}", p.total).into())
                } else {
                    Some(p.owner.clone())
                };
                (View::Playlist(p.clone()), &p.id, &p.name, detail, &p.cover)
            }
            Tab::Albums => {
                let a = self.albums.get(index)?;
                (View::Album(a.clone()), &a.id, &a.name, Some(a.artists.clone()), &a.cover)
            }
        };
        let playlist = if let View::Playlist(p) = &view { Some(p.clone()) } else { None };
        let group = SharedString::from(format!("row-{id}"));
        let play = self.cover_play(view.clone(), group.clone(), 36., 6., cx);
        let color = self.name_color(&view);
        let playing = self.playing_mark(&view);
        let row = sidebar_row(ElementId::Name(id.clone()), name.clone(), same_view(&self.view, &view))
            .on_hover(self.prefetch_on_hover(view.clone(), cx))
            .on_click(cx.listener(move |this, _, _, cx| this.open(view.clone(), cx)))
            .when_some(playlist, |s, playlist| {
                s.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(event.position, menu::Target::Playlist(playlist.clone()), window, cx)
                    }),
                )
            })
            .group(group.clone())
            .child(div().relative().flex_none().child(cover(cover_url, name, 36., 6.)).child(play))
            .child(sidebar_text(name.clone(), detail, color))
            .children(playing);
        Some(row.into_any_element())
    }

    /// Highlight the playing list with the accent color.
    pub(super) fn name_color(&self, view: &View) -> Rgba {
        if self.is_source(view) { self.accent } else { theme::TEXT }
    }

    fn playing_mark(&self, view: &View) -> Option<impl IntoElement + use<>> {
        (self.playing && self.is_source(view)).then(|| glyph("volume", 15., self.accent))
    }

    /// Prefetch content after a short hover.
    pub(super) fn prefetch_on_hover(
        &self,
        view: View,
        cx: &mut Context<Self>,
    ) -> Box<dyn Fn(&bool, &mut Window, &mut App)> {
        Box::new(cx.listener(move |this, hovered: &bool, _, cx| {
            let run = this.library.hover_run.wrapping_add(1);
            this.library.hover_run = run;
            if !hovered || this.library.prefetched.as_ref() == Some(&view) || same_view(&this.view, &view) {
                return;
            }
            let view = view.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let _ = this.update(cx, |this, _| {
                    if this.library.hover_run == run {
                        this.library.prefetched = Some(view.clone());
                        this.send(Command::Prefetch(view));
                    }
                });
            })
            .detach();
        }))
    }
}

impl Tab {
    pub(super) fn label(self) -> &'static str {
        match self {
            Tab::Playlists => "Playlists",
            Tab::Albums => "Albums",
        }
    }
}

pub(super) fn tab_button(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(label)
        .aria_selected(active)
        .cursor_pointer()
        .text_color(if active { theme::TEXT } else { theme::FAINT })
        .hover(|s| s.text_color(theme::TEXT))
        .child(label)
}

fn sidebar_row(id: ElementId, label: SharedString, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h(px(50.))
        .w_full()
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .rounded_lg()
        .cursor_pointer()
        .when(active, |s| s.bg(theme::ACTIVE))
        .when(!active, |s| s.hover(|s| s.bg(theme::HOVER)))
}

fn sidebar_text(name: SharedString, detail: Option<SharedString>, color: Rgba) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .child(div().text_size(px(14.)).text_color(color).truncate().child(name))
        .when_some(detail.filter(|d| !d.is_empty()), |s, detail| {
            s.child(div().text_size(px(12.)).text_color(theme::FAINT).truncate().child(detail))
        })
}
