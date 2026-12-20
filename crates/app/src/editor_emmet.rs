//! Editor: Emmet. The kinds of file it applies to, and "Emmet: Wrap with Abbreviation…".

use super::*;
use crate::emmet::WrapError;

/// What an Emmet abbreviation expands to in a file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EmmetSyntax {
    Html,
    /// JSX/TSX: `className` instead of `class`.
    Jsx,
    Css,
}

impl EmmetSyntax {
    pub(super) fn of_path(path: &str) -> Option<Self> {
        let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "html" | "htm" | "xhtml" | "vue" | "php" | "svelte" | "xml" => Some(Self::Html),
            "jsx" | "tsx" => Some(Self::Jsx),
            "css" | "scss" | "less" => Some(Self::Css),
            _ => None,
        }
    }
}

impl EditorView {
    /// Why "Emmet: Wrap with Abbreviation…" cannot run in this file; `None`: it can.
    pub fn emmet_wrap_unavailable(&self) -> Option<String> {
        match EmmetSyntax::of_path(&self.path) {
            Some(EmmetSyntax::Html | EmmetSyntax::Jsx) => None,
            Some(EmmetSyntax::Css) => Some(crate::i18n::t("Emmet wrapping does not apply to style sheets: it wraps text in tags.").into()),
            None => Some(crate::i18n::t("Emmet wrapping works in HTML, XML, Vue, Svelte, PHP, JSX and TSX files.").into()),
        }
    }

    /// Wraps each selection (the current line's text where nothing is selected) with the abbreviation, as one undo step.
    /// `Err`: the reason, with the text left as it was.
    pub fn wrap_with_emmet(&mut self, abbr: &str, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(reason) = self.emmet_wrap_unavailable() {
            return Err(reason);
        }
        if abbr.trim().is_empty() {
            return Err(crate::i18n::t("Type an abbreviation").into());
        }
        let jsx = EmmetSyntax::of_path(&self.path) == Some(EmmetSyntax::Jsx);
        let mut parts: Vec<(Range<usize>, String)> = Vec::new();
        for range in self.emmet_wrap_ranges() {
            let line = self.buffer.char_to_line(range.start);
            let lead: String = self.buffer.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let selected = self.buffer.text_range(range.clone());
            let content = selected.replace(&format!("\n{lead}"), "\n");
            let wrapped = crate::emmet::wrap_html(abbr, &content, jsx, &self.indent).map_err(wrap_error_text)?;
            let text =
                wrapped.split('\n').enumerate().map(|(i, l)| if i == 0 || l.is_empty() { l.to_string() } else { format!("{lead}{l}") }).collect::<Vec<_>>();
            parts.push((range, text.join("\n")));
        }
        let mut shift = 0isize;
        let selections: Vec<Range<usize>> = parts
            .iter()
            .map(|(range, text)| {
                let start = range.start.saturating_add_signed(shift);
                let len = text.chars().count();
                shift += len as isize - (range.end - range.start) as isize;
                start..start + len
            })
            .collect();
        self.buffer.replace_all(parts);
        self.buffer.set_selections(&selections);
        self.sync_snippet_mirrors();
        self.end_snippet();
        self.after_edit(cx);
        Ok(())
    }

    /// What each cursor wraps, ascending and apart: the selection without its edge whitespace, or the line's text
    /// (indentation stays) where nothing is selected.
    fn emmet_wrap_ranges(&self) -> Vec<Range<usize>> {
        let rope = self.buffer.rope();
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for sel in self.buffer.selections() {
            let (mut start, mut end) = if sel.is_empty() {
                let line = self.buffer.char_to_line(sel.start);
                let from = self.buffer.line_to_char(line);
                (from, from + self.buffer.line(line).trim_end_matches(['\r', '\n']).chars().count())
            } else {
                (sel.start, sel.end)
            };
            while start < end && rope.char(start).is_whitespace() {
                start += 1;
            }
            while end > start && rope.char(end - 1).is_whitespace() {
                end -= 1;
            }
            if start == end {
                start = sel.start;
                end = sel.start;
            }
            if ranges.last().is_none_or(|prev| prev.end <= start && *prev != (start..end)) {
                ranges.push(start..end);
            }
        }
        ranges
    }
}

fn wrap_error_text(error: WrapError) -> String {
    match error {
        WrapError::Invalid => crate::i18n::t("Not a valid Emmet abbreviation.").into(),
        WrapError::NoPlace => crate::i18n::t("The text has nowhere to go: the last element cannot hold text (img, br…). Use $# to place it.").into(),
        WrapError::TooLarge => crate::i18n::t("The result would be too large.").into(),
    }
}
