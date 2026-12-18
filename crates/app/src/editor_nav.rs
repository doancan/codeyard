//! Editor: navigation commands: go to the matching tag, open a definition in the editor group to the side.

use super::*;
use crate::auto_close_tag::{Flavor, MAX_SCAN, matching_tag};
use crate::i18n::t;
use lsp_glue::Opens;

impl EditorView {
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
