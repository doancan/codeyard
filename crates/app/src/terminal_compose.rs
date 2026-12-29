//! Text that comes from the system instead of from single keys: dead keys (`´` and `e`), input methods (Japanese, Chinese),
//! dictation, the character picker. What is being composed is drawn at the cursor and reaches the program once it is done.

use std::ops::Range;

use gpui::{EntityInputHandler, UTF16Selection, UnderlineStyle};

use super::*;

#[derive(Default)]
pub(super) struct Composing {
    /// The text so far; `None` when nothing is being composed.
    text: Option<String>,
    /// The input method's own cursor in it, in UTF-16 units.
    caret: usize,
    /// It ended with the key that is being handled now.
    ended_now: bool,
    /// Its text, until that key is known: macOS hands over a lone accent before it says that the key was Escape.
    held: Option<String>,
}

impl Composing {
    /// Drop what is being composed; whether there was something.
    pub(super) fn cancel(&mut self) -> bool {
        self.caret = 0;
        self.text.take().is_some()
    }
}

/// Whether a key that would send `bytes` is plain text. Then it goes to the input method, which gives the text back, whole.
pub(super) fn is_text(k: &gpui::Keystroke, bytes: &[u8]) -> bool {
    // AltGr can arrive as Ctrl+Alt, and Linux gives no text back for a key with Alt.
    let given_back = !k.modifiers.control && !k.modifiers.platform && (cfg!(target_os = "macos") || !k.modifiers.alt);
    given_back && k.key_char.as_ref().is_some_and(|text| text.as_bytes() == bytes && !text.chars().any(char::is_control))
}

/// The byte at `units` UTF-16 units into `text`.
fn byte_at(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, ch) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

impl TerminalView {
    /// Escape gives up what is being composed. Some systems hand it on after that: the program must not get it too.
    pub(super) fn cancels_composing(&mut self, k: &gpui::Keystroke) -> bool {
        // Letters that an input method finishes with Escape are kept, and the key goes on.
        let finished = self.composing.held.as_ref().is_some_and(|text| text.chars().any(char::is_alphabetic));
        let cancels = k.key == "escape" && !k.modifiers.modified() && (self.composing.cancel() || (self.composing.ended_now && !finished));
        if cancels {
            self.composing.held = None;
        }
        cancels
    }

    /// Sends the finished text that was held back.
    pub(super) fn send_held(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.composing.held.take() {
            self.send_typed(text.into_bytes(), false, cx);
        }
    }

    fn end_composing(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let text = self.composing.text.take()?;
        self.composing.caret = 0;
        self.composing.ended_now = true;
        // The system handles the key to its end before the next task runs.
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, cx| {
                this.composing.ended_now = false;
                this.send_held(cx);
            })
            .ok()
        })
        .detach();
        cx.notify();
        Some(text)
    }

    /// The keyboard goes to another part of the window. On macOS what is being composed is written as it stands, as other apps do
    /// it. The other systems go on composing in the next field, so here it only goes away.
    pub(super) fn leave_composing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cfg!(target_os = "macos") {
            self.composing.cancel();
            return;
        }
        let Some(text) = self.end_composing(cx) else { return };
        // It was no key that ended it.
        self.composing.ended_now = false;
        self.insert_text(&text, window, cx);
        // Otherwise the next field would get it once more. Outside this update: the system may call back.
        #[cfg(all(target_os = "macos", not(test)))]
        cx.spawn(async |_, _| discard_marked_text()).detach();
    }

    fn insert_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.send_held(cx);
        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if text.is_empty() || self.exit.is_some() || self.error.is_some() || crate::workbench::switching_terminal_input(window, Some(&text), cx) {
            return;
        }
        if self.composing.ended_now { self.composing.held = Some(text) } else { self.send_typed(text.into_bytes(), false, cx) }
    }

    /// Where the text being composed starts, for `width` of it: at the cursor, further left if it would leave the grid.
    fn composing_origin(&self, width: Pixels, right: Pixels) -> Point<Pixels> {
        let (origin, cell_w) = self.grid;
        let cursor = self.term.renderable_content();
        let row = (cursor.cursor.point.line.0 + cursor.display_offset as i32).clamp(0, self.size.rows.saturating_sub(1) as i32);
        point((origin.x + cell_w * cursor.cursor.point.column.0 as f32).min(right - width), origin.y + self.line_h() * row as f32)
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let text = self.composing.text.as_deref()?;
        let bytes = byte_at(text, range.start)..byte_at(text, range.end.max(range.start));
        let start = text[..bytes.start].encode_utf16().count();
        let part = text[bytes].to_string();
        *adjusted = Some(start..start + part.encode_utf16().count());
        Some(part)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.composing.caret..self.composing.caret, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.text.as_ref().map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.end_composing(cx) {
            self.insert_text(&text, window, cx);
        }
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.end_composing(cx);
        self.insert_text(text, window, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        if text.is_empty() {
            self.end_composing(cx);
            return;
        }
        if self.exit.is_some() || self.error.is_some() {
            return;
        }
        // It is shown at the cursor.
        self.term.scroll_display(Scroll::Bottom);
        self.composing.caret = selected.map_or_else(|| text.encode_utf16().count(), |range| range.end);
        self.composing.text = Some(text.to_string());
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let right = bounds.right() - px(PAD_X);
        let (width, x) = match &self.composing.text {
            Some(text) => {
                let line = shape(text, 0, window);
                (line.width, line.x_for_index(byte_at(text, range.start)))
            }
            None => (px(0.), px(0.)),
        };
        let at = self.composing_origin(width, right);
        Some(Bounds::new(point(at.x + x, at.y), size(self.grid.1, self.line_h())))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

/// Tells the input method that its text is done with.
#[cfg(all(target_os = "macos", not(test)))]
fn discard_marked_text() {
    use objc2::{class, msg_send, runtime::AnyObject};
    // SAFETY: documented AppKit methods without arguments, on the main thread (gpui's foreground); `currentInputContext` may be
    // nil, and a message to nil does nothing.
    unsafe {
        let context: *mut AnyObject = msg_send![class!(NSTextInputContext), currentInputContext];
        let _: () = msg_send![context, discardMarkedText];
    }
}

/// The text as it is drawn while it is being composed.
fn shape(text: &str, color: u32, window: &Window) -> gpui::ShapedLine {
    let style = window.text_style();
    let color = c(color).into();
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color,
        background_color: None,
        underline: Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
        strikethrough: None,
    };
    window.text_system().shape_line(text.to_string().into(), style.font_size.to_pixels(window.rem_size()), &[run], None)
}

impl TerminalElement {
    /// Take text from the system while the terminal has the keyboard, and draw what is being composed. `true`: it is drawn
    /// in place of the cursor.
    pub(super) fn paint_composing(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> bool {
        let handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(&handle, gpui::ElementInputHandler::new(bounds, self.view.clone()), cx);
        if !self.focused {
            return false;
        }
        let view = self.view.read(cx);
        let Some(text) = &view.composing.text else { return false };
        let line = shape(text, self.palette.text, window);
        let caret = line.x_for_index(byte_at(text, view.composing.caret));
        let (at, line_h) = (view.composing_origin(line.width, bounds.right() - px(PAD_X)), view.line_h());
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            window.paint_quad(fill(Bounds::new(at, size(line.width, line_h)), c(self.palette.bg)));
            let _ = line.paint(at, line_h, window, cx);
            window.paint_quad(fill(Bounds::new(point(at.x + caret, at.y), size(px(2.), line_h)), c(self.palette.accent)));
        });
        true
    }
}

#[cfg(test)]
#[path = "terminal_compose_tests.rs"]
mod tests;
