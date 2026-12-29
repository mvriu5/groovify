//! Startseite: Schnellzugriff, zuletzt und oft Gehörtes.

use super::*;
use tracks::{Place, album_of};

const GAP: f32 = 16.;

impl Root {
    /// Spielt von der Startseite aus: `top` ab dem Index oder, ohne Index, das zuletzt Gehörte.
    pub(super) fn play_home(&mut self, top: Option<usize>, cx: &mut Context<Self>) {
        let home = &self.library.home;
        let list = if top.is_some() || home.recent.is_empty() { &home.top } else { &home.recent };
        let chosen = top.and_then(|index| list.get(index).cloned());
        self.play_list(list, top);
        self.expect(chosen);
        cx.notify();
    }

    pub(super) fn render_home(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let inner = width - 48.;
        let state = &self.library;
        let waiting = !state.home_loaded && self.loading;
        let hello = greeting(local_hour());
        let title = if self.user.is_empty() { hello.to_string() } else { format!("{hello}, {}", self.user) };
        let nothing = state.home_loaded && state.home.recent.is_empty() && state.home.top.is_empty();
        self.backdrop()
            .child(title_bar())
            .child(
                div()
                    .id("home-scroll")
                    .track_scroll(&state.home_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_6()
                    .child(
                        div()
                            .px_6()
                            .pb_5()
                            .text_size(px(30.))
                            .line_height(px(38.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title),
                    )
                    .children(self.render_load_error(cx))
                    .child(self.render_quick_access(inner, cx))
                    .when(waiting && self.skeletons, |s| {
                        let (columns, size) = columns(inner, 124., 8);
                        let (_, half) = top_columns(inner);
                        let art = if self.settings.compact { 30. } else { 38. };
                        s.child(section("Zuletzt gehört", None))
                            .child(
                                div()
                                    .px_6()
                                    .flex()
                                    .gap(px(GAP))
                                    .children((0..columns).map(|index| skeleton::card(index, size))),
                            )
                            .child(section("Oft gehört", None))
                            .child(div().px_3().flex().flex_wrap().children((0..8).map(|index| {
                                div().w(px(half)).child(skeleton::track(index, self.row_height(), Some(art), false))
                            })))
                    })
                    .when(!state.recent_albums.is_empty(), |s| s.child(self.render_recent(inner, cx)))
                    .when(!state.home.top.is_empty(), |s| {
                        let (_, half) = top_columns(inner);
                        s.child(section("Oft gehört", None)).child(div().px_3().flex().flex_wrap().children(
                            state.home.top.iter().enumerate().map(|(index, track)| {
                                div().w(px(half)).child(self.track_row(track, index, Place::Top, cx))
                            }),
                        ))
                    })
                    .when(nothing, |s| {
                        s.child(
                            div()
                                .px_6()
                                .pt_6()
                                .text_size(px(14.))
                                .text_color(theme::MUTED)
                                .child("Sobald du etwas gehört hast, findest du es hier wieder."),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_quick_access(&self, inner: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let gap = 10.;
        let count = if inner < 620. { 2 } else if inner < 1100. { 3 } else { 4 };
        let size = ((inner - gap * (count - 1) as f32) / count as f32).floor();
        let tile = |id: ElementId, name: SharedString, art: Div, view: View, cx: &mut Context<Self>| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name.clone())
                .w(px(size))
                .h(px(56.))
                .pr_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .bg(theme::HOVER)
                .cursor_pointer()
                .hover(|s| s.bg(theme::ACTIVE))
                .on_hover(self.prefetch_on_hover(view.clone(), cx))
                .on_click(cx.listener(move |this, _, _, cx| this.open(view.clone(), cx)))
                .child(art)
                .child(
                    div().flex_1().min_w_0().text_size(px(14.)).font_weight(FontWeight::MEDIUM).truncate().child(name),
                )
        };
        let liked = tile("quick-liked".into(), "Lieblingssongs".into(), liked_tile(56., 8.), View::Liked, cx);
        let playlists: Vec<_> = self
            .playlists
            .iter()
            .take(count * 2 - 1)
            .map(|p| {
                let id = ElementId::Name(format!("quick-{}", p.id).into());
                tile(id, p.name.clone(), cover(&p.cover, &p.name, 56., 8.), View::Playlist(p.clone()), cx)
            })
            .collect();
        div().px_6().flex().flex_wrap().gap(px(gap)).child(liked).children(playlists)
    }

    fn render_recent(&self, inner: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let state = &self.library;
        let (columns, size) = columns(inner, 124., 8);
        let more = state.recent_albums.len() > columns;
        let shown = if state.all_recent { usize::MAX } else { columns };
        let toggle = more.then(|| {
            let label = if state.all_recent { "Weniger" } else { "Alle anzeigen" };
            div()
                .id("all-recent")
                .role(Role::Button)
                .aria_label(label)
                .text_size(px(13.))
                .text_color(theme::MUTED)
                .cursor_pointer()
                .hover(|s| s.text_color(theme::TEXT))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.library.all_recent = !this.library.all_recent;
                    cx.notify();
                }))
                .child(label)
                .into_any_element()
        });
        let cards: Vec<_> = state
            .recent_albums
            .iter()
            .take(shown)
            .enumerate()
            .map(|(position, (album, index))| {
                let index = *index;
                let group = SharedString::from(format!("recent-{position}"));
                let here = self.playing && self.now.as_ref().is_some_and(|now| now.album_id == album.id);
                self.album_card("recent", album, size, cx).group(group.clone()).child(
                    div()
                        .absolute()
                        .top(px(size - 46.))
                        .left(px(size - 46.))
                        .when(!here, |s| s.invisible().group_hover(group, |s| s.visible()))
                        .child(self.play_button("play-recent", 38., here, self.accent).shadow_md().on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if here {
                                    this.play_pause(cx);
                                } else {
                                    this.play_list(&this.library.home.recent, Some(index));
                                }
                            }),
                        )),
                )
            })
            .collect();
        div()
            .child(section("Zuletzt gehört", toggle))
            .child(div().px_6().flex().flex_wrap().gap(px(GAP)).children(cards))
    }
}

fn section(title: &'static str, action: Option<AnyElement>) -> impl IntoElement {
    div()
        .px_6()
        .pt_8()
        .pb_3()
        .flex()
        .items_center()
        .justify_between()
        .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .children(action)
}

/// Wie viele Karten nebeneinander passen und wie breit jede dann ist.
fn columns(inner: f32, min: f32, most: usize) -> (usize, f32) {
    let count = (((inner + GAP) / (min + GAP)) as usize).clamp(2, most);
    (count, ((inner - GAP * (count - 1) as f32) / count as f32).floor())
}

fn top_columns(inner: f32) -> (usize, f32) {
    let count = if inner >= 720. { 2 } else { 1 };
    (count, ((inner + 24.) / count as f32).floor())
}

/// Alben der zuletzt gehörten Titel ohne Wiederholung, dazu der Platz ihres jüngsten Titels.
pub(super) fn recent_albums(recent: &[Track]) -> Vec<(Album, usize)> {
    let mut albums: Vec<(Album, usize)> = Vec::new();
    for (index, track) in recent.iter().enumerate() {
        if !track.album_id.is_empty() && albums.iter().all(|(album, _)| album.id != track.album_id) {
            albums.push((album_of(track), index));
        }
    }
    albums
}

fn greeting(hour: u16) -> &'static str {
    match hour {
        5..=10 => "Guten Morgen",
        11..=17 => "Guten Tag",
        _ => "Guten Abend",
    }
}

/// Stunde der Ortszeit. Die Standardbibliothek kennt nur UTC.
fn local_hour() -> u16 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        /// Füllt eine SYSTEMTIME: Jahr, Monat, Wochentag, Tag, Stunde, Minute, Sekunde, Millisekunde.
        fn GetLocalTime(time: *mut [u16; 8]);
    }
    let mut time = [0u16; 8];
    // SAFETY: SYSTEMTIME besteht aus genau acht u16, der Zeiger gilt für die Dauer des Aufrufs.
    unsafe { GetLocalTime(&mut time) };
    time[4]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greets_by_time_of_day() {
        assert_eq!(greeting(5), "Guten Morgen");
        assert_eq!(greeting(12), "Guten Tag");
        assert_eq!(greeting(18), "Guten Abend");
        assert_eq!(greeting(2), "Guten Abend");
        assert!(local_hour() < 24);
    }

    #[test]
    fn recent_albums_appear_once() {
        let track = |album: &'static str| Track { album_id: album.into(), ..Default::default() };
        let albums = recent_albums(&[track("a"), track("b"), track("a"), track(""), track("c")]);
        let seen: Vec<_> = albums.iter().map(|(album, index)| (album.id.as_ref(), *index)).collect();
        assert_eq!(seen, [("a", 0), ("b", 1), ("c", 4)]);
    }

    #[test]
    fn cards_fill_the_row() {
        for inner in [420., 640., 1000., 1800.] {
            let (count, size) = columns(inner, 124., 8);
            let used = count as f32 * size + (count - 1) as f32 * GAP;
            assert!(used <= inner && inner - used < count as f32, "{inner}: {count} x {size}");
        }
    }
}
