//! Startseite, Einstellungen, Playlist-Dialoge und Kontextmenü der Titel.

use gpui::{AnyElement, Context, Window, div, prelude::*};

use super::{Root, title_bar};
use crate::{model::Event, theme};

pub struct State {}

impl State {
    pub fn new(_window: &mut Window, _cx: &mut Context<Root>) -> Self {
        Self {}
    }
}

impl Root {
    pub(super) fn library_event(&mut self, _event: &Event, _cx: &mut Context<Self>) {}

    pub(super) fn render_home(&self, _wide: bool, _cx: &mut Context<Self>) -> AnyElement {
        div().flex_1().min_w_0().h_full().bg(theme::BACKGROUND).child(title_bar()).into_any_element()
    }

    pub(super) fn render_settings(&self, _cx: &mut Context<Self>) -> AnyElement {
        div().flex_1().min_w_0().h_full().bg(theme::BACKGROUND).child(title_bar()).into_any_element()
    }

    /// Dialoge und Menüs, die über allem liegen.
    pub(super) fn render_dialog(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}
