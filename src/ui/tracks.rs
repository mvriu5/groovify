//! Titellisten: Lieblingssongs, Playlists, Alben und Suchergebnisse.

use super::*;
use sidebar::tab_button;

/// Wo eine Titelzeile steht.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// In der offenen Ansicht, mit Albumspalte wenn Platz ist.
    List { wide: bool },
    /// Unter „Oft gehört“ auf der Startseite.
    Top,
}

impl Root {
    pub(super) fn row_height(&self) -> f32 {
        if self.settings.compact { 42. } else { 54. }
    }

    /// Zeilen der Liste, beim Laden mit Platzhaltern bis zur bekannten Gesamtzahl.
    fn rows(&self) -> usize {
        let loaded = self.tracks.len();
        if !self.loading || self.stale {
            return loaded;
        }
        let expected = match &self.view {
            View::Playlist(p) if p.total > 0 => p.total as usize,
            _ => 14,
        };
        self.total.unwrap_or(if loaded == 0 { expected } else { loaded }).max(loaded)
    }

    /// Farbverlauf hinter dem Kopf einer Ansicht.
    pub(super) fn backdrop(&self) -> Div {
        let idle = self.now.is_none() && self.settings.accent.is_none() && self.view == View::Liked;
        let glow = if idle { Rgba { a: 0.2, ..rgb(theme::LIKED) } } else { Rgba { a: 0.13, ..self.accent } };
        div().flex_1().min_w_0().h_full().flex().flex_col().bg(linear_gradient(
            180.,
            linear_color_stop(theme::BACKGROUND.blend(glow), 0.),
            linear_color_stop(theme::BACKGROUND, 0.45),
        ))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (kind, title, detail, tile) = match &self.view {
            View::Liked => ("Sammlung", "Lieblingssongs".into(), None, liked_tile(112., 10.)),
            View::Playlist(p) => {
                let art = large_cover(&p.cover, &p.cover_large, &p.name, 112., 10.);
                ("Playlist", p.name.clone(), Some(p.owner.clone()), art)
            }
            View::Album(a) => {
                let art = large_cover(&a.cover, &a.cover_large, &a.name, 112., 10.);
                ("Album", a.name.clone(), Some(a.artists.clone()), art)
            }
            View::Search(query) => ("Suche", query.clone(), None, div()),
            View::Home | View::Settings => return div(),
        };
        let is_search = matches!(self.view, View::Search(_));
        let mut meta: Vec<String> = detail.iter().filter(|d| !d.is_empty()).map(|d| d.to_string()).collect();
        let known = match &self.view {
            _ if !self.loading => Some(self.tracks.len()),
            View::Playlist(p) if self.total.is_none() && p.total > 0 => Some(p.total as usize),
            _ => self.total,
        };
        if let Some(count) = known.filter(|count| *count > 0 && !is_search) {
            meta.push(format!("{count} Titel"));
        }
        if !self.loading && self.duration > 0 && !is_search {
            meta.push(long_duration(self.duration));
        }
        let waiting = !is_search && self.loading && self.skeletons && known.is_none();
        // Aus der Suche gespielt gibt es keine Liste, dort zählt der Titel.
        let mine = match &self.source {
            Some(_) => self.is_source(&self.view),
            None => self.now.as_ref().is_some_and(|n| self.tracks.iter().any(|t| t.uri == n.uri)),
        };
        let shuffle = if self.shuffle { self.accent } else { theme::MUTED };
        let playlist = match &self.view {
            View::Playlist(p) if self.playlists.iter().any(|own| own.id == p.id) => Some(p.clone()),
            _ => None,
        };
        div()
            .px_6()
            .pb_5()
            .flex_none()
            .flex()
            .items_center()
            .gap_5()
            .when(!is_search, |s| s.child(tile))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_size(px(12.)).text_color(theme::MUTED).child(kind))
                    .child(
                        div()
                            .text_size(px(30.))
                            .line_height(px(38.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title),
                    )
                    .when(!is_search, |s| {
                        s.child(
                            div()
                                .h_5()
                                .flex()
                                .items_center()
                                .gap_3()
                                .text_size(px(13.))
                                .text_color(theme::MUTED)
                                .when(!meta.is_empty(), |s| {
                                    s.child(div().min_w_0().truncate().child(meta.join("  ·  ")))
                                })
                                .when(waiting, |s| {
                                    s.child(skeleton::pulse("skeleton-meta", 0., skeleton::bar(120., 9.)))
                                }),
                        )
                    }),
            )
            .when_some(playlist, |s, playlist| {
                s.child(round_button("playlist-more", "Mehr zur Playlist", "more", 20., theme::MUTED).on_click(
                    cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.open_menu(event.position(), menu::Target::Playlist(playlist.clone()), window, cx)
                    }),
                ))
            })
            .when(!self.tracks.is_empty(), |s| {
                s.child(
                    round_button("shuffle-all", "Zufallswiedergabe", "shuffle", 20., shuffle)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_shuffle(cx))),
                )
                .child(self.play_button("play-all", 48., mine && self.playing, self.accent).on_click(cx.listener(
                    move |this, _, _, cx| if mine { this.play_pause(cx) } else { this.play(None, cx) },
                )))
            })
    }

    /// Gefundene Alben und Playlists als eine Reihe, umschaltbar wie in der Seitenleiste.
    fn render_found(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (albums, playlists) = (!self.found_albums.is_empty(), !self.found_playlists.is_empty());
        let waiting = !albums && !playlists && self.loading && self.tracks.is_empty();
        if !matches!(self.view, View::Search(_)) || !(albums || playlists || waiting) {
            return None;
        }
        // Ohne Treffer im gewählten Reiter zeigt die Reihe den anderen.
        let shown = match self.found_tab {
            Tab::Albums if !albums => Tab::Playlists,
            Tab::Playlists if !playlists => Tab::Albums,
            tab => tab,
        };
        let tab = |tab: Tab, id: &'static str, cx: &mut Context<Self>| {
            tab_button(id, tab.label(), shown == tab).on_click(cx.listener(move |this, _, _, cx| {
                this.found_tab = tab;
                cx.notify();
            }))
        };
        let cards: Vec<AnyElement> = if waiting {
            let count = if self.skeletons { 10 } else { 0 };
            (0..count).map(|index| skeleton::card(index, 104.)).collect()
        } else if shown == Tab::Albums {
            self.found_albums.iter().map(|a| self.album_card("found", a, 104., cx).into_any_element()).collect()
        } else {
            self.found_playlists
                .iter()
                .map(|p| {
                    let art = cover(if p.cover_large.is_empty() { &p.cover } else { &p.cover_large }, &p.name, 104., 8.);
                    let id = ElementId::Name(format!("found-{}", p.id).into());
                    let detail = p.owner.clone();
                    self.card(id, View::Playlist(p.clone()), art, &p.name, detail, 104., cx).into_any_element()
                })
                .collect()
        };
        let row = div()
            .flex_none()
            .pb_3()
            .when(!waiting, |s| {
                s.child(
                    div()
                        .px_6()
                        .pb_3()
                        .flex()
                        .gap_4()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .when(albums, |s| s.child(tab(Tab::Albums, "found-tab-albums", cx)))
                        .when(playlists, |s| s.child(tab(Tab::Playlists, "found-tab-playlists", cx))),
                )
            })
            .child(
                div()
                    .id(if shown == Tab::Albums { "found-albums" } else { "found-playlists" })
                    .h(px(152.))
                    .px_6()
                    .flex()
                    .gap_4()
                    .overflow_x_scroll()
                    .children(cards),
            )
            .when(self.stale_found, |s| s.opacity(0.4));
        Some(row.into_any_element())
    }

    pub(super) fn album_card(&self, prefix: &str, album: &Album, size: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let art = cover(if album.cover_large.is_empty() { &album.cover } else { &album.cover_large }, &album.name, size, 8.);
        let id = ElementId::Name(format!("{prefix}-{}", album.id).into());
        self.card(id, View::Album(album.clone()), art, &album.name, album.artists.clone(), size, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn card(
        &self,
        id: ElementId,
        view: View,
        art: Div,
        name: &SharedString,
        detail: SharedString,
        size: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let group = SharedString::from(format!("card-{id}"));
        let playing = self.playing && self.is_source(&view);
        let target = view.clone();
        let play = div()
            .absolute()
            .top(px(size - 44.))
            .left(px(size - 44.))
            .when(!playing, |s| s.invisible().group_hover(group.clone(), |s| s.visible()))
            .child(self.play_button("play-card", 36., playing, self.accent).shadow_md().on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.play_view(&target, cx);
                },
            )));
        div()
            .id(id)
            .group(group)
            .role(Role::Button)
            .aria_label(name.clone())
            .relative()
            .w(px(size))
            .flex_none()
            .cursor_pointer()
            .hover(|s| s.opacity(0.85))
            .on_hover(self.prefetch_on_hover(view.clone(), cx))
            .on_click(cx.listener(move |this, _, _, cx| this.open(view.clone(), cx)))
            .child(art)
            .child(div().mt_2().text_size(px(13.)).truncate().child(name.clone()))
            .child(div().text_size(px(12.)).text_color(theme::MUTED).truncate().child(detail))
            .child(play)
    }

    pub(super) fn track_row(
        &self,
        track: &Track,
        index: usize,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let compact = self.settings.compact;
        let current = self.now.as_ref().is_some_and(|now| now.uri == track.uri);
        let in_album = place != Place::Top && matches!(self.view, View::Album(_));
        let group = SharedString::from(format!("track-{index}"));
        let start = move |this: &mut Self, cx: &mut Context<Self>| match place {
            Place::List { .. } => this.play(Some(index), cx),
            Place::Top => this.play_home(Some(index), cx),
        };
        let number = div()
            .id("start")
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{} abspielen", track.name)))
            .relative()
            .w_8()
            .h_8()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if current { this.play_pause(cx) } else { start(this, cx) }
            }))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(if current { self.accent } else { theme::FAINT })
                    .group_hover(group.clone(), |s| s.invisible())
                    .map(|s| {
                        if current && self.playing {
                            s.child(equalizer(self.accent))
                        } else {
                            s.child((index + 1).to_string())
                        }
                    }),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .child(glyph(if current && self.playing { "pause" } else { "play" }, 15., theme::TEXT)),
            );
        let menu_open = self.menu_row() == Some((index, &track.uri));
        let (for_button, for_row) = (track.clone(), track.clone());
        let more = round_button("more", "Mehr zum Titel", "more", 17., theme::MUTED)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_menu(event.position(), menu::Target::track(for_button.clone(), index), window, cx);
            }))
            .when(!menu_open, |s| s.invisible().group_hover(group.clone(), |s| s.visible()));
        let line = |size: f32| div().text_size(px(size)).when(compact, |s| s.line_height(px(size + 3.5)));
        div()
            .id(index)
            .group(group)
            .h(px(self.row_height()))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .hover(|s| s.bg(theme::HOVER))
            .when(menu_open, |s| s.bg(theme::HOVER))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    start(this, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, menu::Target::track(for_row.clone(), index), window, cx);
                }),
            )
            .child(number)
            .when(!in_album, |s| s.child(cover(&track.cover, &track.album, if compact { 30. } else { 38. }, 5.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        line(if compact { 13.5 } else { 14. })
                            .text_color(if current { self.accent } else { theme::TEXT })
                            .truncate()
                            .child(track.name.clone()),
                    )
                    .child(
                        line(if compact { 12. } else { 12.5 })
                            .text_color(theme::MUTED)
                            .truncate()
                            .child(track.artists.clone()),
                    ),
            )
            .when(place == Place::List { wide: true } && !in_album, |s| {
                let album = album_of(track);
                s.child(
                    div().w(relative(0.32)).flex_none().flex().child(
                        div()
                            .id("album")
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(theme::MUTED)
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::TEXT))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !album.id.is_empty() {
                                    this.open(View::Album(album.clone()), cx);
                                }
                            }))
                            .child(track.album.clone()),
                    ),
                )
            })
            .child(
                div()
                    .w_10()
                    .flex_none()
                    .text_right()
                    .text_size(px(13.))
                    .text_color(theme::FAINT)
                    .child(clock(track.duration_ms)),
            )
            .child(more)
    }

    fn render_row(&self, index: usize, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        // Die Liste misst Zeilen ohne feste Breite, der Rand gehört deshalb nach außen.
        let outer = div().w_full().px_3();
        let in_album = matches!(self.view, View::Album(_));
        match self.tracks.get(index) {
            Some(track) => outer.child(self.track_row(track, index, Place::List { wide }, cx)).into_any_element(),
            None if self.skeletons => {
                let art = if self.settings.compact { 30. } else { 38. };
                let art = (!in_album).then_some(art);
                outer.child(skeleton::track(index, self.row_height(), art, wide && !in_album)).into_any_element()
            }
            None => outer.h(px(self.row_height())).into_any_element(),
        }
    }

    pub(super) fn render_content(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let empty = self.tracks.is_empty() && !self.loading;
        let message: Option<SharedString> = match &self.view {
            _ if self.load_error.is_some() || !empty => None,
            View::Search(_) if !self.found_albums.is_empty() || !self.found_playlists.is_empty() => {
                Some("Dazu gibt es keine einzelnen Titel.".into())
            }
            View::Search(_) => Some("Dazu gibt es nichts. Versuch es mit weniger Wörtern.".into()),
            View::Liked => Some("Titel, die du mit dem Herz markierst, landen hier.".into()),
            View::Playlist(p) if p.own => {
                Some("Noch leer. Klick mit rechts auf einen Titel und wähle „Zu Playlist hinzufügen“.".into())
            }
            _ => Some("Hier sind noch keine Titel.".into()),
        };
        self.backdrop()
            .child(title_bar())
            .child(self.render_header(cx))
            .children(self.render_found(cx))
            .children(self.render_load_error(cx))
            .when_some(message, |s, message| {
                s.child(div().px_6().py_4().text_size(px(14.)).text_color(theme::MUTED).child(message))
            })
            .child(
                uniform_list(
                    "tracks",
                    self.rows(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|index| this.render_row(index, wide, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.list_scroll)
                .flex_1()
                .min_h_0()
                .pb_4()
                .when(self.stale, |s| s.opacity(0.4)),
            )
    }

    /// Fehlermeldung mit der Möglichkeit, es noch einmal zu versuchen.
    pub(super) fn render_load_error(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let error = self.load_error.clone()?;
        let row = div()
            .px_6()
            .py_3()
            .flex_none()
            .flex()
            .items_center()
            .gap_4()
            .text_size(px(14.))
            .text_color(theme::MUTED)
            .child(div().min_w_0().child(error))
            .child(
                text_button("retry", "Erneut versuchen", ButtonStyle::Quiet)
                    .on_click(cx.listener(|this, _, _, cx| this.load(this.view.clone(), cx))),
            );
        Some(row.into_any_element())
    }
}

fn equalizer(color: Rgba) -> impl IntoElement {
    use gpui::{Animation, AnimationExt as _};
    div().h(px(16.)).flex().items_end().gap(px(2.)).children(
        [0.83, 0.59, 0.71].into_iter().enumerate().map(move |(i, period)| {
            let beat = Animation::new(Duration::from_secs_f32(period)).repeat_synced().with_max_fps(24.);
            div().w(px(3.)).rounded(px(1.5)).bg(color).with_animation(("eq", i), beat, move |bar, t| {
                let wave = (t * std::f32::consts::TAU + i as f32 * 2.).sin();
                bar.h(px(9. + wave * 6.))
            })
        }),
    )
}

pub(super) fn album_of(track: &Track) -> Album {
    Album {
        id: track.album_id.clone(),
        name: track.album.clone(),
        artists: track.artists.clone(),
        cover: track.cover.clone(),
        cover_large: cover_at(&track.cover, 300),
    }
}
