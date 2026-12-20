//! The platform input handler (IME and text-input protocol) of the editor.

use super::*;

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.enter_focused(window);
        let start = self.buffer.utf16_to_char(range_utf16.start);
        let end = self.buffer.utf16_to_char(range_utf16.end);
        actual_range.replace(self.buffer.char_to_utf16(start)..self.buffer.char_to_utf16(end));
        Some(self.buffer.text_range(start..end))
    }

    fn selected_text_range(&mut self, _: bool, window: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        self.enter_focused(window);
        let r = self.buffer.selection_or_cursor();
        Some(UTF16Selection { range: self.buffer.char_to_utf16(r.start)..self.buffer.char_to_utf16(r.end), reversed: self.buffer.selection_reversed() })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| self.buffer.char_to_utf16(m.start)..self.buffer.char_to_utf16(m.end))
    }

    fn unmark_text(&mut self, window: &mut Window, _: &mut Context<Self>) {
        self.enter_focused(window);
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_focused(window);
        // Composition ending (dead key "´" + "e" -> "é"): at every cursor, a single undo step.
        if range_utf16.is_none() && self.marked.is_some() {
            let ranges = self.compose_ranges();
            self.marked = None;
            self.buffer.compose(ranges, new_text);
            self.buffer.end_compose();
            self.after_edit(cx);
            self.after_typed(new_text, cx);
            return;
        }
        let range = range_utf16.map(|r| self.buffer.utf16_to_char(r.start)..self.buffer.utf16_to_char(r.end)).or(self.marked.take());
        match range {
            Some(range) => {
                let typing = new_text.chars().count() == 1 && range.is_empty();
                self.buffer.replace(range, new_text, typing);
            }
            // Plain typing: at every cursor (IME composition only at the primary one).
            None => {
                // Single character: auto-close brackets/quotes (per setting).
                let mut chars = new_text.chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) => match self.closing_tag_text(ch, cx) {
                        Some(extra) => self.buffer.type_char_around(ch, &extra),
                        None => self.buffer.type_char(ch, cx.global::<Settings>().auto_close_brackets),
                    },
                    _ => self.buffer.insert(new_text),
                }
                self.marked = None;
                let open = self.completion.take();
                let sig = self.signature.take();
                self.after_edit(cx);
                self.completion = open;
                self.signature = sig;
                self.after_typed(new_text, cx);
                return;
            }
        }
        self.marked = None;
        self.after_edit(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enter_focused(window);
        let start = match range_utf16 {
            // Open range (IMEs with a single cursor): the old path.
            Some(r) => {
                let range = self.buffer.utf16_to_char(r.start)..self.buffer.utf16_to_char(r.end);
                let start = range.start;
                self.buffer.compose(vec![range], new_text);
                start
            }
            // Dead key/IME: the composition continues at every cursor.
            None => {
                let ranges = self.compose_ranges();
                self.buffer.compose(ranges, new_text);
                // Cursor at the end of the inserted text.
                self.buffer.cursor().saturating_sub(new_text.chars().count())
            }
        };
        let len = new_text.chars().count();
        self.marked = (len > 0).then(|| start..start + len);
        if len == 0 {
            self.buffer.end_compose();
        }
        if let Some(sel) = new_selected_range_utf16.filter(|_| self.buffer.cursor_count() == 1) {
            // Range in UTF-16, relative to the start of the inserted text.
            let to_chars = |cu: usize| {
                let mut units = 0;
                new_text
                    .chars()
                    .take_while(|ch| {
                        units += ch.len_utf16();
                        units <= cu
                    })
                    .count()
            };
            self.buffer.set_selection(start + to_chars(sel.start)..start + to_chars(sel.end), false);
        }
        self.sync_syntax(cx);
        let row = self.row_of_char(self.buffer.cursor());
        self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.enter_focused(window);
        let start = self.buffer.utf16_to_char(range_utf16.start);
        let (v, x) = self.screen_pos(start)?;
        Some(Bounds::new(point(x, v.bounds.top()), size(px(2.), v.bounds.size.height)))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, window: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        self.enter_focused(window);
        self.index_for_position(point).map(|ix| self.buffer.char_to_utf16(ix))
    }
}
