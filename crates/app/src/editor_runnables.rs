//! Editor: the gutter marks that start a run or a debug session. In Rust they come from rust-analyzer's runnables; without a
//! server (or before it answers) the project's test finder and the entry point (`fn main`) stand in. In other languages they are
//! the tests the Testing view would find (workbench_test_marks.rs), looked for in the background after a pause.

use super::*;
use crate::lsp::{Runnable, RunnableCommand};
use crate::rust_toolchain::runnables as run;

/// Files with more lines than this get no marks from reading the text (the scan is linear in the file).
const MAX_SCANNED_LINES: usize = 20_000;

#[derive(Default)]
pub(super) struct RunMarks {
    /// What the server offered; `None` until it answered, or when it cannot.
    server: Option<Arc<Vec<Runnable>>>,
    /// Marks found by reading the text, valid for one buffer version.
    scanned: std::cell::RefCell<(Option<u64>, Vec<u32>)>,
    /// The tests of this file get marks (not Rust); its gutter keeps room for them.
    pub(super) tests: bool,
    /// The buffer version the last search for tests read.
    searched: Option<u64>,
    /// The search that waits or runs.
    search: Option<gpui::Task<()>>,
}

impl RunMarks {
    /// The server's answer no longer fits the text (lines moved): the text-based marks stand in until it answers again.
    pub(super) fn reset(&mut self) {
        self.server = None;
    }
}

impl EditorView {
    /// The runnables the server offered for this file, if it did.
    pub fn runnables(&self) -> Option<Arc<Vec<Runnable>>> {
        self.run.server.clone()
    }

    pub(super) fn set_runnables(&mut self, list: Option<Vec<Runnable>>) {
        // A server still loading answers with nothing: that is not a file without runnables, the text stands in.
        self.run.server = list.filter(|l| !l.is_empty()).map(Arc::new);
    }

    /// 0-based lines with a mark, sorted.
    pub fn run_mark_lines(&self) -> Vec<u32> {
        if self.run.tests {
            // They move with the text until the next search.
            return self.buffer.marks(TEST_MARKS).iter().map(|&at| self.buffer.char_to_line(at) as u32).collect();
        }
        if self.language() != "Rust" {
            return Vec::new();
        }
        if let Some(list) = &self.run.server {
            let mut lines: Vec<u32> = list.iter().filter(|r| matches!(r.command, RunnableCommand::Cargo { .. })).filter_map(Runnable::line).collect();
            lines.sort_unstable();
            lines.dedup();
            return lines;
        }
        if self.buffer.len_lines() > MAX_SCANNED_LINES {
            return Vec::new();
        }
        let version = self.buffer.version();
        let mut cache = self.run.scanned.borrow_mut();
        if cache.0 != Some(version) {
            *cache = (Some(version), run::mark_lines(&self.buffer.rope().to_string()));
        }
        cache.1.clone()
    }

    /// Marks the lines `find` gives for the text, after `delay`. A search that still waits is dropped; the same text is
    /// searched again only without a delay (the runner may have changed).
    pub fn find_test_marks(
        &mut self,
        find: impl FnOnce(Arc<dyn Host>, String) -> Vec<usize> + Send + 'static,
        delay: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        if !std::mem::replace(&mut self.run.tests, true) {
            cx.notify();
        }
        if !delay.is_zero() && self.run.searched == Some(self.buffer.version()) {
            return;
        }
        self.run.search = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok((rope, version, host)) = this.update(cx, |e, _| (e.rope_snapshot(), e.version(), e.host_arc())) else { return };
            let lines = cx
                .background_executor()
                .spawn(async move { if rope.len_lines() > MAX_SCANNED_LINES { Vec::new() } else { find(host, rope.to_string()) } })
                .await;
            this.update(cx, |e, cx| {
                // Edited meanwhile: that edit's own search follows.
                if e.version() == version {
                    let marks = lines.into_iter().map(|line| e.buffer.line_to_char(line)).collect();
                    e.buffer.set_marks(TEST_MARKS, marks);
                    e.run.searched = Some(version);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    pub fn clear_test_marks(&mut self, cx: &mut Context<Self>) {
        if self.run.tests {
            (self.run.tests, self.run.searched, self.run.search) = (false, None, None);
            self.buffer.set_marks(TEST_MARKS, Vec::new());
            cx.notify();
        }
    }

    /// A press on the mark of `line`.
    pub fn press_run_mark(&mut self, line: usize, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::RunAt(line as u32));
    }

    /// Where the text begins, right of the gutter.
    #[cfg(test)]
    pub fn text_left_for_test(&self) -> gpui::Pixels {
        self.visible.first().map(|v| v.text_left).expect("a line is painted")
    }

    /// The cursor as the server counts it: (line, UTF-16 column).
    pub fn cursor_lsp_position(&self) -> (u32, u32) {
        self.buffer.lsp_position(self.buffer.cursor())
    }

    /// The end of the document as the server counts it: (line, UTF-16 column).
    pub fn document_end_lsp_position(&self) -> (u32, u32) {
        self.buffer.lsp_position(self.buffer.len_chars())
    }
}

#[cfg(test)]
mod tests {
    /// Marks of different features live in one buffer: a shared key would make one overwrite the other (a snippet filled in
    /// inside a test file, say).
    #[test]
    fn every_feature_keeps_its_marks_under_a_key_of_its_own() {
        use super::super::*;
        const BUFFER_AUTO_CLOSERS: usize = 99;
        let keys = [TEST_MARKS, SNIPPET_STOP_START, LINK_MARKS, BREAKPOINT_MARKS, SNIPPET_MARKS, BOOKMARK_MARKS, BUFFER_AUTO_CLOSERS];
        assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), keys.len(), "{keys:?}");
        assert!(keys.iter().all(|key| *key < FIND_SCOPE_MARKS), "below the keys counted per view");
    }
}
