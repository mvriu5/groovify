//! Einzeiliges Textfeld. GPUI bringt keines mit, Grundlage ist das offizielle Beispiel.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
    actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme;

actions!(
    input,
    [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, Home, End, Paste, Cut, Copy, Submit]
);

/// Taste zusammen mit Strg oder, auf dem Mac, mit ⌘.
macro_rules! main {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

pub fn bind_keys(cx: &mut App) {
    let context = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new(main!("a"), SelectAll, context),
        KeyBinding::new(main!("v"), Paste, context),
        KeyBinding::new(main!("c"), Copy, context),
        KeyBinding::new(main!("x"), Cut, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("enter", Submit, context),
    ]);
}

pub enum InputEvent {
    Changed,
    Submitted,
}

pub struct TextInput {
    blink: Option<gpui::Task<()>>,
    caret_hidden: bool,
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    /// Zeigt nur Punkte und gibt den Inhalt nicht an die Zwischenablage.
    masked: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            blink: None,
            caret_hidden: false,
            content: "".into(),
            placeholder: placeholder.into(),
            selected: 0..0,
            reversed: false,
            marked: None,
            layout: None,
            bounds: None,
            selecting: false,
            masked: false,
        }
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub fn text(&self) -> &SharedString {
        &self.content
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.selected = self.content.len()..self.content.len();
        self.marked = None;
        self.reset_caret(cx);
    }

    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.content.len();
        self.reversed = false;
        self.reset_caret(cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.previous(self.cursor()) } else { self.selected.start };
        self.move_to(to, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.next(self.cursor()) } else { self.selected.end };
        self.move_to(to, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous(self.cursor()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next(self.cursor()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_everything(cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.previous(self.cursor()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.next(self.cursor()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace(['\r', '\n'], " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() && !self.masked {
            let text = self.content[self.selected.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        self.copy(&Copy, window, cx);
        if !self.selected.is_empty() {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Submitted);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Sonst holt sich die Fläche dahinter den Fokus zurück.
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        self.selecting = true;
        let index = self.index_at(event.position);
        if event.click_count == 2 {
            self.select_everything(cx);
        } else if event.modifiers.shift {
            self.select_to(index, window, cx);
        } else {
            self.move_to(index, window, cx);
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            self.select_to(self.index_at(event.position), window, cx);
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        self.reset_caret(cx);
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        self.reset_caret(cx);
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        match (&self.bounds, &self.layout) {
            (Some(bounds), Some(line)) if !self.content.is_empty() => {
                self.from_shown(line.closest_index_for_x(position.x - bounds.left()))
            }
            _ => 0,
        }
    }

    /// Stelle im angezeigten Text, bei verdeckten Feldern also in den Punkten.
    fn to_shown(&self, offset: usize) -> usize {
        if self.masked { masked_offset(&self.content, offset) } else { offset }
    }

    fn from_shown(&self, offset: usize) -> usize {
        if self.masked { unmasked_offset(&self.content, offset) } else { offset }
    }

    fn previous(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().map(|(i, _)| i).find(|i| *i < offset).unwrap_or(0)
    }

    fn next(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|i| *i > offset)
            .unwrap_or(self.content.len())
    }

    fn from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf8_offset(&self.content, range.start)..utf8_offset(&self.content, range.end)
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf16_offset(&self.content, range.start)..utf16_offset(&self.content, range.end)
    }

    /// Ersetzt Text und gibt den Anfang der Einfügung zurück.
    fn splice(&mut self, range: Option<Range<usize>>, text: &str) -> usize {
        let range = range
            .map(|range| self.from_utf16(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.content = format!("{}{text}{}", &self.content[..range.start], &self.content[range.end..]).into();
        self.reversed = false;
        range.start
    }
}

const DOT: &str = "•";

fn masked_offset(text: &str, offset: usize) -> usize {
    text[..offset].graphemes(true).count() * DOT.len()
}

fn unmasked_offset(text: &str, shown: usize) -> usize {
    text.grapheme_indices(true).nth(shown / DOT.len()).map_or(text.len(), |(i, _)| i)
}

fn utf8_offset(text: &str, utf16: usize) -> usize {
    let mut count = 0;
    for (index, ch) in text.char_indices() {
        if count >= utf16 {
            return index;
        }
        count += ch.len_utf16();
    }
    text.len()
}

fn utf16_offset(text: &str, utf8: usize) -> usize {
    text.char_indices().take_while(|(i, _)| *i < utf8).map(|(_, ch)| ch.len_utf16()).sum()
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.masked {
            return None;
        }
        let range = self.from_utf16(&range);
        actual.replace(self.to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.to_utf16(&self.selected), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.from_utf16(&range);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        self.reset_caret(cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus_handle);
        self.reset_caret(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.splice(range, text) + text.len();
        self.selected = end..end;
        self.marked = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        self.reset_caret(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.splice(range, text);
        self.marked = (!text.is_empty()).then_some(start..start + text.len());
        self.selected = match selected {
            Some(s) => start + utf8_offset(text, s.start)..start + utf8_offset(text, s.end),
            None => start + text.len()..start + text.len(),
        };
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        self.reset_caret(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.layout.as_ref().filter(|line| self.masked || line.text == self.content)?;
        let range = self.from_utf16(&range);
        let range = self.to_shown(range.start)..self.to_shown(range.end);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, bounds, window, cx).into_iter().collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(utf16_offset(&self.content, self.index_at(point)))
    }
}

struct TextElement(Entity<TextInput>);

struct Prepared {
    line: ShapedLine,
    marker: PaintQuad,
    is_cursor: bool,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepared>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.0.read(cx);
        let style = window.text_style();
        let empty = input.content.is_empty();
        let text = if empty {
            input.placeholder.clone()
        } else if input.masked {
            DOT.repeat(input.content.graphemes(true).count()).into()
        } else {
            input.content.clone()
        };
        let run = |len, underline| TextRun {
            len,
            font: style.font(),
            color: if empty { theme::FAINT.into() } else { style.color },
            background_color: None,
            underline,
            strikethrough: None,
        };
        let underline = UnderlineStyle { color: None, thickness: px(1.), wavy: false };
        let runs: Vec<_> = match input.marked.as_ref().filter(|_| !empty && !input.masked) {
            Some(marked) => vec![
                run(marked.start, None),
                run(marked.len(), Some(underline)),
                run(text.len() - marked.end, None),
            ],
            None => vec![run(text.len(), None)],
        };
        let runs: Vec<_> = runs.into_iter().filter(|run| run.len > 0).collect();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(text, font_size, &runs, None);

        let x = |index| bounds.left() + if empty { px(0.) } else { line.x_for_index(input.to_shown(index)) };
        let is_cursor = input.selected.is_empty();
        let marker = if is_cursor {
            let origin = point(x(input.cursor()), bounds.top() + px(2.));
            fill(Bounds::new(origin, size(px(1.5), bounds.size.height - px(4.))), theme::TEXT)
        } else {
            let corners = (
                point(x(input.selected.start), bounds.top()),
                point(x(input.selected.end), bounds.bottom()),
            );
            fill(Bounds::from_corners(corners.0, corners.1), theme::SELECTION)
        };
        Some(Prepared { line, marker, is_cursor })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepared: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(Prepared { line, marker, is_cursor }) = prepared.take() else { return };
        let focus = self.0.read(cx).focus_handle.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        if !is_cursor || (focus.is_focused(window) && window.is_window_active() && !self.0.read(cx).caret_hidden) {
            window.paint_quad(marker);
        }
        let _ = line.paint(bounds.origin, window.line_height(), TextAlign::Left, None, window, cx);
        self.0.update(cx, |input, _| {
            input.layout = Some(line);
            input.bounds = Some(bounds);
        });
    }
}

impl TextInput {
    fn reset_caret(&mut self, cx: &mut Context<Self>) {
        self.blink = None;
        self.caret_hidden = false;
        cx.notify();
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus_handle.is_focused(window) || !window.is_window_active() || !self.selected.is_empty() {
            self.blink = None;
            self.caret_hidden = false;
        } else if self.blink.is_none() {
            self.blink = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(530)).await;
                let _ = this.update(cx, |input, cx| {
                    input.caret_hidden = !input.caret_hidden;
                    input.blink = None;
                    cx.notify();
                });
            }));
        }
        div()
            .key_context("TextInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(TextElement(cx.entity()))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_offsets_of_masked_text() {
        let text = "aä🎧b";
        assert_eq!(masked_offset(text, 3), 2 * DOT.len());
        assert_eq!(unmasked_offset(text, 2 * DOT.len()), 3);
        assert_eq!(unmasked_offset(text, masked_offset(text, text.len())), text.len());
    }

    #[test]
    fn converts_offsets_around_umlauts_and_emoji() {
        let text = "ä🎧b";
        assert_eq!(utf8_offset(text, 1), 2);
        assert_eq!(utf8_offset(text, 3), 6);
        assert_eq!(utf16_offset(text, 6), 3);
        assert_eq!(utf16_offset(text, text.len()), 4);
        assert_eq!(utf8_offset(text, 99), text.len());
    }
}
