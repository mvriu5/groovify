//! Kontextmenüs und Dialoge für Titel und Playlists.

use super::*;

/// Ab so vielen eigenen Playlists lohnt sich ein Filterfeld.
const FILTER_FROM: usize = 9;

pub enum Target {
    Track { track: Track, index: usize, liked: bool },
    Playlist(Playlist),
}

impl Target {
    pub fn track(track: Track, index: usize) -> Self {
        Self::Track { track, index, liked: false }
    }
}

pub struct Menu {
    at: Point<Pixels>,
    target: Target,
    /// Zweiter Schritt: Playlist auswählen.
    picking: bool,
}

impl Menu {
    pub fn set_liked(&mut self, uri: &str, now: bool) {
        if let Target::Track { track, liked, .. } = &mut self.target
            && track.uri == uri
        {
            *liked = now;
        }
    }
}

#[derive(Clone)]
pub enum Dialog {
    Create { uris: Vec<String> },
    Rename(Playlist),
    Delete(Playlist),
}

impl Root {
    pub(super) fn open_menu(
        &mut self,
        at: Point<Pixels>,
        mut target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Target::Track { track, liked, .. } = &mut target {
            let playing = self.now.as_ref().is_some_and(|now| now.uri == track.uri);
            *liked = self.view == View::Liked || playing && self.liked;
            if self.view != View::Liked {
                self.send(Command::CheckLiked(track.uri.to_string()));
            }
        }
        self.library.menu = Some(Menu { at, target, picking: false });
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.menu = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Zeile, zu der das offene Menü gehört.
    pub(super) fn menu_row(&self) -> Option<(usize, &SharedString)> {
        match &self.library.menu.as_ref()?.target {
            Target::Track { track, index, .. } => Some((*index, &track.uri)),
            Target::Playlist(_) => None,
        }
    }

    pub(super) fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.library.menu = None;
        let name = match &dialog {
            Dialog::Create { .. } => Some(SharedString::default()),
            Dialog::Rename(playlist) => Some(playlist.name.clone()),
            Dialog::Delete(_) => None,
        };
        if let Some(name) = name {
            self.library.name.update(cx, |input, cx| {
                input.set_text(name, cx);
                input.select_everything(cx);
            });
            window.focus(&self.library.name.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        self.library.dialog = Some(dialog);
        cx.notify();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.dialog = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.library.name.read(cx).text().trim().to_string();
        let Some(dialog) = &self.library.dialog else { return };
        if name.is_empty() && !matches!(dialog, Dialog::Delete(_)) {
            return;
        }
        match dialog.clone() {
            Dialog::Create { uris } => self.send(Command::CreatePlaylist { name, uris }),
            Dialog::Rename(playlist) => {
                if playlist.name != name {
                    self.send(Command::RenamePlaylist { id: playlist.id.to_string(), name });
                }
            }
            Dialog::Delete(playlist) => {
                self.send(Command::DeletePlaylist { id: playlist.id.to_string() });
                if matches!(&self.view, View::Playlist(open) if open.id == playlist.id) {
                    self.open(View::Home, cx);
                }
            }
        }
        self.close_dialog(window, cx);
    }

    /// Tasten für ein offenes Menü oder einen Dialog. `None`: Es ist nichts offen.
    /// `Some(false)`: Taste geht nur an ein Textfeld, keinesfalls an die Tastenkürzel.
    pub(super) fn overlay_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        if self.library.dialog.is_some() {
            match key {
                "escape" => self.close_dialog(window, cx),
                "enter" => self.submit_dialog(window, cx),
                _ => return Some(false),
            }
            return Some(true);
        }
        self.library.menu.as_ref()?;
        if key == "escape" {
            self.close_menu(window, cx);
        }
        Some(key == "escape")
    }

    /// Dialoge und Menüs, die über allem liegen.
    pub(super) fn render_dialog(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(dialog) = &self.library.dialog {
            return Some(self.render_modal(dialog, cx));
        }
        let menu = self.library.menu.as_ref()?;
        let items = match &menu.target {
            Target::Track { track, .. } if menu.picking => self.render_picker(track, cx),
            Target::Track { track, index, liked } => self.track_items(track, *index, *liked, cx),
            Target::Playlist(playlist) => self.playlist_items(playlist, cx),
        };
        let panel = div()
            .id("menu")
            .role(Role::Menu)
            .occlude()
            .w(px(248.))
            .p_1()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(theme::PANEL)
            .border_1()
            .border_color(theme::LINE)
            .shadow_lg()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .children(items);
        let layer = div()
            .id("menu-layer")
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_menu(window, cx);
            }))
            .child(anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(panel));
        Some(layer.into_any_element())
    }

    fn menu_item(
        &self,
        id: impl Into<ElementId>,
        icon: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let label = label.into();
        div()
            .id(id)
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .h(px(34.))
            .px_2()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(7.))
            .text_size(px(13.5))
            .cursor_pointer()
            .hover(|s| s.bg(theme::ACTIVE))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_menu(window, cx);
                action(this, window, cx);
            }))
            .child(glyph(icon, 16., theme::MUTED))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .into_any_element()
    }

    fn track_items(&self, track: &Track, index: usize, liked: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut items = Vec::new();
        let on_home = self.view == View::Home;
        items.push(self.menu_item("menu-play", "play", "Abspielen", cx, move |this, _, cx| {
            if on_home { this.play_home(Some(index), cx) } else { this.play(Some(index), cx) }
        }));
        let uri = track.uri.to_string();
        items.push(self.menu_item("menu-queue", "queue", "Zur Warteschlange", cx, move |this, _, _| {
            this.send(Command::AddToQueue(uri.clone()));
        }));
        items.push(line());
        items.push(
            div()
                .id("menu-add")
                .role(Role::MenuItem)
                .aria_label("Zu Playlist hinzufügen")
                .h(px(34.))
                .px_2()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(7.))
                .text_size(px(13.5))
                .cursor_pointer()
                .hover(|s| s.bg(theme::ACTIVE))
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(menu) = &mut this.library.menu {
                        menu.picking = true;
                    }
                    this.library.filter.update(cx, |input, cx| input.set_text("", cx));
                    if this.own_playlists().count() >= FILTER_FROM {
                        window.focus(&this.library.filter.focus_handle(cx), cx);
                    }
                    cx.notify();
                }))
                .child(glyph("plus", 16., theme::MUTED))
                .child(div().flex_1().child("Zu Playlist hinzufügen"))
                .child(glyph("forward", 14., theme::FAINT))
                .into_any_element(),
        );
        if let View::Playlist(playlist) = &self.view
            && playlist.own
        {
            let (id, track) = (playlist.id.clone(), track.clone());
            items.push(self.menu_item("menu-remove", "trash", "Aus dieser Playlist entfernen", cx, move |this, _, cx| {
                this.remove_from_playlist(id.clone(), &track, cx);
            }));
        }
        let (icon, label) = if liked {
            ("heart-filled", "Aus Lieblingssongs entfernen")
        } else {
            ("heart", "Zu Lieblingssongs")
        };
        let song = track.clone();
        items.push(self.menu_item("menu-like", icon, label, cx, move |this, _, cx| {
            this.set_liked(song.clone(), !liked, cx);
        }));
        if !track.album_id.is_empty() && !matches!(&self.view, View::Album(open) if open.id == track.album_id) {
            let album = tracks::album_of(track);
            items.push(line());
            items.push(self.menu_item("menu-album", "playlist", "Zum Album", cx, move |this, _, cx| {
                this.open(View::Album(album.clone()), cx);
            }));
        }
        items
    }

    fn own_playlists(&self) -> impl Iterator<Item = &Playlist> {
        self.playlists.iter().filter(|p| p.own)
    }

    fn render_picker(&self, track: &Track, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let filter = self.library.filter.read(cx).text().trim().to_lowercase();
        let uri = track.uri.to_string();
        let many = self.own_playlists().count() >= FILTER_FROM;
        let back = div()
            .h(px(34.))
            .px_1()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(round_button("menu-back", "Zurück", "back", 14., theme::MUTED).on_click(cx.listener(
                |this, _, window, cx| {
                    if let Some(menu) = &mut this.library.menu {
                        menu.picking = false;
                    }
                    window.focus(&this.focus, cx);
                    cx.notify();
                },
            )))
            .child(div().text_size(px(13.)).text_color(theme::MUTED).child("Zu Playlist hinzufügen"));
        let mut items = vec![back.into_any_element()];
        if many {
            items.push(field(&self.library.filter).mx_1().mb_1().h_8().into_any_element());
        }
        let new_uri = uri.clone();
        items.push(self.menu_item("menu-new", "plus", "Neue Playlist …", cx, move |this, window, cx| {
            this.open_dialog(Dialog::Create { uris: vec![new_uri.clone()] }, window, cx);
        }));
        let open = if let View::Playlist(open) = &self.view { Some(open.id.clone()) } else { None };
        let rows: Vec<AnyElement> = self
            .own_playlists()
            .filter(|p| Some(&p.id) != open.as_ref() && p.name.to_lowercase().contains(&filter))
            .map(|playlist| {
                let (id, uri) = (playlist.id.to_string(), uri.clone());
                let key = ElementId::Name(format!("pick-{id}").into());
                self.menu_item(key, "playlist", playlist.name.clone(), cx, move |this, _, _| {
                    this.send(Command::AddToPlaylist { id: id.clone(), uris: vec![uri.clone()] });
                })
            })
            .collect();
        if rows.is_empty() && !filter.is_empty() {
            let text = div().px_2().py_2().text_size(px(13.)).text_color(theme::FAINT);
            items.push(text.child("Keine passende Playlist.").into_any_element());
        } else if !rows.is_empty() {
            items.push(line());
            items.push(
                div()
                    .id("menu-playlists")
                    .max_h(px(238.))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(rows)
                    .into_any_element(),
            );
        }
        items
    }

    fn playlist_items(&self, playlist: &Playlist, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (rename, delete) = (playlist.clone(), playlist.clone());
        let mut items = Vec::new();
        if playlist.own {
            items.push(self.menu_item("menu-rename", "edit", "Umbenennen", cx, move |this, window, cx| {
                this.open_dialog(Dialog::Rename(rename.clone()), window, cx);
            }));
        }
        let label = if playlist.own { "Löschen" } else { "Aus Bibliothek entfernen" };
        items.push(self.menu_item("menu-delete", "trash", label, cx, move |this, window, cx| {
            this.open_dialog(Dialog::Delete(delete.clone()), window, cx);
        }));
        items
    }

    fn render_modal(&self, dialog: &Dialog, cx: &mut Context<Self>) -> AnyElement {
        let (title, action): (&str, &str) = match dialog {
            Dialog::Create { .. } => ("Neue Playlist", "Anlegen"),
            Dialog::Rename(_) => ("Playlist umbenennen", "Speichern"),
            Dialog::Delete(p) if p.own => ("Playlist löschen?", "Löschen"),
            Dialog::Delete(_) => ("Playlist entfernen?", "Entfernen"),
        };
        let question = match dialog {
            Dialog::Delete(p) if p.own => {
                Some(format!("„{}“ verschwindet aus deiner Bibliothek. Die Titel selbst bleiben bei Spotify.", p.name))
            }
            Dialog::Delete(p) => Some(format!("„{}“ verschwindet aus deiner Bibliothek.", p.name)),
            _ => None,
        };
        let ready = question.is_some() || !self.library.name.read(cx).text().trim().is_empty();
        let style = if question.is_some() { ButtonStyle::Danger } else { ButtonStyle::Primary };
        let panel = div()
            .id("dialog")
            .role(Role::Dialog)
            .aria_label(title)
            .occlude()
            .w(px(380.))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .rounded(px(14.))
            .bg(theme::PANEL)
            .border_1()
            .border_color(theme::LINE)
            .shadow_xl()
            // Klicks neben das Textfeld sollen ihm nicht den Fokus nehmen.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .map(|s| match question {
                Some(text) => s.child(div().text_size(px(14.)).text_color(theme::MUTED).child(text)),
                None => s.child(field(&self.library.name).h_10()),
            })
            .child(
                div()
                    .pt_1()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        text_button("dialog-cancel", "Abbrechen", ButtonStyle::Quiet)
                            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))),
                    )
                    .child(
                        text_button("dialog-submit", action, style)
                            .when(!ready, |s| s.opacity(0.4).cursor_default())
                            .on_click(cx.listener(|this, _, window, cx| this.submit_dialog(window, cx))),
                    ),
            );
        div()
            .id("dialog-layer")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(Rgba { a: 0.6, ..rgb(0) })
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_dialog(window, cx);
            }))
            .child(panel)
            .into_any_element()
    }
}

fn line() -> AnyElement {
    div().h(px(1.)).mx_2().my_1().flex_none().bg(theme::LINE).into_any_element()
}

/// Rahmen für ein Textfeld.
fn field(input: &Entity<TextInput>) -> Div {
    let inner = input.clone();
    div()
        .px_3()
        .flex_none()
        .flex()
        .items_center()
        .rounded_lg()
        .bg(theme::HOVER)
        .border_1()
        .border_color(theme::LINE)
        .text_size(px(14.))
        .cursor(CursorStyle::IBeam)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.focus(&inner.focus_handle(cx), cx);
        })
        .child(input.clone())
}
