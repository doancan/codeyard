//! Editor: Markdown authoring: Enter continues a list, pasting a URL over selected text makes a link. The text rules
//! are in `editor_markdown_text`; this file reads the cursors and writes one edit per cursor.

use super::*;
use crate::editor_markdown_text::{FenceTracker, ListEnter, as_url, in_inline_code, link_over, list_enter};

/// Extensions (after language associations) the Markdown helpers work on.
const MARKDOWN_EXTENSIONS: [&str; 3] = ["md", "markdown", "mdx"];
/// Chars of a line looked at to find a code fence (see `editor_markdown_text`).
const FENCE_PROBE_CHARS: usize = 40;
/// Lines scanned from the top to learn whether a cursor sits in a code block; below that a document is too long to tell, and Enter stays a plain break.
const MAX_FENCE_SCAN_LINES: usize = 200_000;

#[cfg(test)]
thread_local! {
    /// Lines the code block scan has read on this thread: what a key press costs in a long document.
    pub(crate) static SCANNED_LINES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

type Edits = Vec<(Range<usize>, String)>;

impl EditorView {
    fn is_markdown(&self) -> bool {
        let path = syntax_path(&self.path);
        path.rsplit_once('.').is_some_and(|(_, ext)| MARKDOWN_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(ext)))
    }

    /// One edit per selection (ascending, not overlapping), one undo step, each cursor behind the text it wrote.
    fn edit_per_selection(&mut self, edits: Edits) {
        self.buffer.replace_each(edits);
    }

    /// Enter in a list item: every cursor continues its list (or ends it on an empty item). Does nothing and returns
    /// `false` unless all cursors are in list items outside code blocks, so Enter is an ordinary line break otherwise.
    pub(super) fn continue_markdown_list(&mut self, cx: &mut Context<Self>) -> bool {
        if !cx.global::<Settings>().markdown_list_continuation || !self.is_markdown() {
            return false;
        }
        let Some(edits) = self.list_continuation_edits() else { return false };
        self.edit_per_selection(edits);
        self.after_edit(cx);
        true
    }

    fn list_continuation_edits(&self) -> Option<Edits> {
        let selections = self.buffer.selections();
        let lines: Vec<usize> = selections.iter().map(|r| self.buffer.char_to_line(r.start)).collect();
        if selections.iter().any(|r| !r.is_empty()) || lines.windows(2).any(|w| w[0] == w[1]) {
            return None;
        }
        let in_fence = self.fences_open_at(&lines);
        selections
            .iter()
            .zip(&lines)
            .zip(in_fence)
            .map(|((cursor, &line), fenced)| {
                let (start, text) = (self.buffer.line_to_char(line), self.buffer.line(line));
                match list_enter(&text, cursor.start - start).filter(|_| !fenced)? {
                    ListEnter::Continue(item) => Some((cursor.clone(), format!("\n{item}"))),
                    ListEnter::Clear(indent) => Some((start..start + text.chars().count(), indent)),
                }
            })
            .collect()
    }

    /// For each of the ascending `lines`: whether a fenced code block is open at its start.
    fn fences_open_at(&self, lines: &[usize]) -> Vec<bool> {
        let last = lines.last().copied().unwrap_or(0);
        if last >= MAX_FENCE_SCAN_LINES {
            return vec![true; lines.len()];
        }
        let mut tracker = FenceTracker::default();
        let mut wanted = lines.iter().peekable();
        let mut open = Vec::with_capacity(lines.len());
        for (ix, line) in self.buffer.rope().lines().take(last + 1).enumerate() {
            while wanted.next_if(|&&l| l == ix).is_some() {
                open.push(tracker.is_open());
            }
            #[cfg(test)]
            SCANNED_LINES.set(SCANNED_LINES.get() + 1);
            tracker.feed(line.chars().take(FENCE_PROBE_CHARS));
        }
        open
    }

    /// Paste of one URL over selected text: the selection becomes `[text](url)`, a selected URL is replaced by the new one and empty cursors
    /// get the plain URL. `false` (nothing done) when the setting is off, this is not Markdown, no selection exists, one cannot be link
    /// text or any cursor is in a fenced code block or in inline code.
    pub(super) fn paste_markdown_link(&mut self, clipboard: &str, cx: &mut Context<Self>) -> bool {
        if !cx.global::<Settings>().markdown_paste_url_as_link || !self.is_markdown() {
            return false;
        }
        let Some(url) = as_url(clipboard) else { return false };
        let selections = self.buffer.selections();
        if selections.iter().all(|r| r.is_empty()) || self.any_in_code(&selections) {
            return false;
        }
        let texts = self.buffer.selected_texts();
        let edits: Option<Edits> = selections
            .into_iter()
            .zip(texts)
            .map(
                |(range, text)| {
                    if range.is_empty() || as_url(&text).is_some() { Some((range, url.to_string())) } else { link_over(&text, url).map(|link| (range, link)) }
                },
            )
            .collect();
        let Some(edits) = edits else { return false };
        self.edit_per_selection(edits);
        self.after_edit(cx);
        true
    }

    /// Whether the start of any selection sits in a fenced code block or between inline code backticks.
    fn any_in_code(&self, selections: &[Range<usize>]) -> bool {
        let lines: Vec<usize> = selections.iter().map(|r| self.buffer.char_to_line(r.start)).collect();
        let fenced = self.fences_open_at(&lines);
        selections
            .iter()
            .zip(&lines)
            .zip(fenced)
            .any(|((r, &line), fenced)| fenced || in_inline_code(&self.buffer.line(line), r.start - self.buffer.line_to_char(line)))
    }
}
