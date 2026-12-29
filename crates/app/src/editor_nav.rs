//! Editor: navigation commands: go to the matching tag, show a search result, open a definition in the editor group to the side.

use super::*;
use crate::auto_close_tag::{Flavor, MAX_SCAN, matching_tag};
use crate::i18n::t;
use crate::search::lines::Extent;
use lsp_glue::Opens;

impl EditorView {
    /// Open a search result: `reveal`, but a match that spans lines is looked up in the text and selected whole.
    pub fn reveal_match(&mut self, line: usize, column: usize, extent: &Extent, window: &mut Window, cx: &mut Context<Self>) {
        let (query, chars) = match extent {
            Extent::Chars(chars) => return self.reveal(line, column, *chars as usize, window, cx),
            Extent::Match { query, chars } => (query, *chars),
        };
        match self.match_at(line, column, query) {
            Some(range) => self.show_selected(range, window, cx),
            None => self.reveal(line, column, chars as usize, window, cx),
        }
    }

    /// The characters the match of `query` covers that starts at this place, if there is (still) one.
    fn match_at(&self, line: usize, column: usize, query: &proto::SearchQuery) -> Option<Range<usize>> {
        let ix = line.checked_sub(1).filter(|&ix| ix < self.buffer.len_lines())?;
        let start = self.buffer.line_to_char(ix) + column;
        let text = self.buffer_text();
        let from = text.char_indices().map(|(at, _)| at).nth(start)?;
        let to = agent::search::Matcher::new(query).ok()?.match_end(&text, from)?;
        Some(start..start + text[from..to].chars().count())
    }

    /// Select `range` (characters), center its first line, take focus.
    pub(super) fn show_selected(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let start = range.start;
        self.buffer.set_selection(range, false);
        self.unfold_at_cursors();
        let row = self.row_of_char(start);
        self.scroll.scroll_to_item_strict(row, ScrollStrategy::Center);
        window.focus(&self.focus_handle);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// Jump between an opening tag and its closing tag (see `auto_close_tag::matching_tag`); the main cursor decides.
    pub(super) fn go_to_matching_tag(&mut self, _: &GoToMatchingTag, _: &mut Window, cx: &mut Context<Self>) {
        let Some(flavor) = Flavor::for_path(&syntax_path(&self.path)) else {
            return cx.emit(EditorEvent::Message(t("Matching tags are found in HTML, XML, SVG, JSX, TSX, Vue and Svelte files").into()));
        };
        let cursor = self.buffer.cursor();
        let chars: Vec<char> = self.buffer.rope().slice(..self.buffer.len_chars().min(MAX_SCAN)).chars().collect();
        match matching_tag(&chars, cursor, flavor) {
            Some(to) => {
                self.buffer.set_cursor(to, false);
                self.after_move(cx);
            }
            None => cx.emit(EditorEvent::Message(t("The cursor is not on a tag with a matching tag").into())),
        }
    }

    /// Go to the definition of the symbol at the cursor, in the editor group to the side.
    pub(super) fn go_to_definition_to_side(&mut self, _: &GoToDefinitionToSide, _: &mut Window, cx: &mut Context<Self>) {
        self.locate_in(self.buffer.cursor(), "textDocument/definition", "definition", Opens::ToSide, cx);
    }
}
