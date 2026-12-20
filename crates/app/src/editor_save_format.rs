//! Editor: formatting on save (`editor.formatOnSave`) and what it formats (`editor.formatOnSaveMode`). What to format is
//! decided in save_format.rs; here are the original the modified lines are found against (the gutter's), and the requests
//! to the formatter. Whatever happens, the save goes on: a formatter that fails or is too slow leaves the text as it is.

use std::time::Instant;

use gpui::{AsyncApp, WeakEntity};

use super::lsp_glue::FORMAT_TIMEOUT;
use super::*;
use crate::lsp::Range16;
use crate::save_format::{Baseline, FormatOnSaveMode, SaveFormat, SkipReason};

impl EditorView {
    /// `editor.formatOnSaveMode` for this file: its folder's own setting first.
    pub(super) fn format_on_save_mode(&self, global: FormatOnSaveMode) -> FormatOnSaveMode {
        self.folder.as_deref().and_then(|f| f.format_on_save_mode).unwrap_or(global)
    }

    /// The buffer version now and what source control knows of the original at that version, compared in the background
    /// as the gutter's marks are. The whole file is formatted under `file`, so nothing is compared then.
    fn save_baseline(&self, mode: FormatOnSaveMode, cx: &App) -> (u64, gpui::Task<Baseline>) {
        let version = self.buffer.version();
        let baseline = match &self.git_base {
            _ if mode == FormatOnSaveMode::File => Baseline::Unknown,
            Some(original) => {
                let (original, text) = (original.clone(), self.buffer.rope().clone());
                let compare =
                    async move { if original == text { Baseline::Marks(Vec::new()) } else { Baseline::compare(&original.to_string(), &text.to_string()) } };
                return (version, cx.background_executor().spawn(compare));
            }
            None if self.git_base_unknown => Baseline::Unknown,
            // A source control provider without an original, or git without the file in HEAD: a new file.
            None if self.scm_owned || self.in_git_root() => Baseline::Untracked,
            None => Baseline::Unknown,
        };
        (version, gpui::Task::ready(baseline))
    }

    /// Tell the user why the save skipped formatting. Outside a repository every save would say it, so that one is said
    /// once for this file.
    fn emit_skip_notice(&mut self, reason: SkipReason, cx: &mut Context<Self>) {
        if reason == SkipReason::NoBaseline && std::mem::replace(&mut self.no_original_noticed, true) {
            return;
        }
        cx.emit(EditorEvent::Message(skip_notice(reason)));
    }

    fn in_git_root(&self) -> bool {
        self.git_root.as_deref().is_some_and(|root| self.path.starts_with(&format!("{}/", root.trim_end_matches('/'))))
    }

    /// Zero-based lines (end exclusive) as UTF-16 ranges, from the first line's start to the start of the line after the
    /// last (the end of the text for the last line).
    fn line_ranges16(&self, lines: &[Range<usize>]) -> Vec<Range16> {
        let count = self.buffer.len_lines();
        lines
            .iter()
            .filter(|l| l.start < count)
            .map(|l| {
                let to = if l.end < count { self.buffer.line_to_char(l.end) } else { self.buffer.len_chars() };
                (self.buffer.lsp_position(self.buffer.line_to_char(l.start)), self.buffer.lsp_position(to))
            })
            .collect()
    }

    /// The document for an extension's formatter, for `lines` only when there are some; `None` when the text changed
    /// since `version` (the lines would be the wrong ones).
    fn save_format_job(&self, version: u64, lines: &[Range<usize>]) -> Option<FormatJob> {
        if lines.is_empty() {
            return Some(self.format_job());
        }
        (self.buffer.version() == version).then(|| FormatJob { ranges: self.line_ranges16(lines), ..self.format_job() })
    }

    /// One `textDocument/rangeFormatting` request per range of `lines`; `None` without a server or when the text changed
    /// since `version`.
    fn range_format_requests(&mut self, version: u64, lines: &[Range<usize>]) -> Option<(Arc<crate::lsp::Client>, Vec<serde_json::Value>)> {
        if self.buffer.version() != version {
            return None;
        }
        let (client, params) = self.format_request()?;
        let requests = self
            .line_ranges16(lines)
            .into_iter()
            .map(|((l0, c0), (l1, c1))| {
                let mut p = params.clone();
                p["range"] = serde_json::json!({ "start": { "line": l0, "character": c0 }, "end": { "line": l1, "character": c1 } });
                p
            })
            .collect();
        Some((client, requests))
    }
}

/// Format before the text is written: with the extension chosen to format the file (`editor.formatters`), else with the
/// language server. The part formatted follows `mode`; the edits apply as one undo step, and only if the text did not
/// change while the formatter worked.
pub(super) async fn format_for_save(this: &WeakEntity<EditorView>, mode: FormatOnSaveMode, ext_format: Option<SaveFormatter>, cx: &mut AsyncApp) {
    let Ok((version, baseline)) = this.update(cx, |e, cx| e.save_baseline(mode, cx)) else { return };
    let baseline = baseline.await;
    // An extension's formatter is asked for the ranges (the extension API's `format` request); its answer shows whether it
    // kept to them.
    if let Some(formatter) = &ext_format {
        let lines = match crate::save_format::plan(mode, &baseline, true) {
            SaveFormat::Document => Some(Vec::new()),
            SaveFormat::Lines(lines) => Some(lines),
            SaveFormat::Unchanged => None,
            SaveFormat::Skipped(reason) => {
                this.update(cx, |e, cx| e.emit_skip_notice(reason, cx)).ok();
                return;
            }
        };
        if let Some(lines) = lines {
            let Ok(Some(job)) = this.update(cx, |e, _| e.save_format_job(version, &lines)) else { return };
            let (job_version, asked) = (job.version, job.ranges.clone());
            if let Some(answer) = formatter(job, cx) {
                let Ok(edits) = answer.await else { return };
                if !crate::save_format::accept_range_answer(mode, &asked, &edits) {
                    this.update(cx, |_, cx| cx.emit(EditorEvent::Message(skip_notice(SkipReason::NoRangeFormatting)))).ok();
                    return;
                }
                this.update(cx, |e, cx| e.apply_lsp_edits_if_unchanged(job_version, &edits, cx)).ok();
                return;
            }
        }
    }
    // No extension formats this file: the language server does, if there is one.
    let Ok(Some(can_format_ranges)) = this.update(cx, |e, _| e.lsp.as_ref().map(|c| c.supports("documentRangeFormattingProvider"))) else { return };
    match crate::save_format::plan(mode, &baseline, can_format_ranges) {
        SaveFormat::Document => format_document_with_server(this, cx).await,
        SaveFormat::Lines(lines) => format_lines_with_server(this, version, &lines, cx).await,
        SaveFormat::Unchanged => {}
        SaveFormat::Skipped(reason) => {
            this.update(cx, |e, cx| e.emit_skip_notice(reason, cx)).ok();
        }
    }
}

/// Why the file was saved without formatting.
fn skip_notice(reason: SkipReason) -> String {
    match reason {
        SkipReason::NoBaseline => {
            crate::i18n::t("Saved without formatting: source control has no original of this file to find the modified lines (editor.formatOnSaveMode)")
        }
        SkipReason::TooManyRanges => crate::i18n::t("Saved without formatting: too many modified places to format one by one (editor.formatOnSaveMode)"),
        SkipReason::NoRangeFormatting => {
            crate::i18n::t("Saved without formatting: the formatter cannot format only the modified lines (editor.formatOnSaveMode)")
        }
    }
    .to_string()
}

async fn format_document_with_server(this: &WeakEntity<EditorView>, cx: &mut AsyncApp) {
    let format = this.update(cx, |e, _| e.format_request().map(|(c, p)| (c, p, e.lsp_buffer_version()))).ok().flatten();
    let Some((client, params, version)) = format else { return };
    let result = cx.background_executor().spawn(async move { client.request("textDocument/formatting", params, FORMAT_TIMEOUT) }).await;
    match result {
        Ok(answer) => {
            this.update(cx, |e, cx| e.apply_lsp_edits_if_unchanged(version, &crate::lsp::parse_text_edits(&answer), cx)).ok();
        }
        Err(error) => {
            this.update(cx, |_, cx| cx.emit(EditorEvent::Message(format_failed_notice(&error)))).ok();
        }
    }
}

/// The file was saved as it was because the formatter failed or was too slow.
fn format_failed_notice(error: &str) -> String {
    crate::i18n::tf("Saved without formatting: {}", &[&error])
}

/// Each range is asked in turn within one deadline for all; the edits apply together only if every range answered.
async fn format_lines_with_server(this: &WeakEntity<EditorView>, version: u64, lines: &[Range<usize>], cx: &mut AsyncApp) {
    let Ok(Some((client, requests))) = this.update(cx, |e, _| e.range_format_requests(version, lines)) else { return };
    let answers = cx
        .background_executor()
        .spawn(async move {
            let deadline = Instant::now() + FORMAT_TIMEOUT;
            requests
                .into_iter()
                .map(|params| {
                    let left = deadline.saturating_duration_since(Instant::now());
                    client.request("textDocument/rangeFormatting", params, left).map(|answer| crate::lsp::parse_text_edits(&answer))
                })
                .collect::<Result<Vec<_>, String>>()
        })
        .await;
    match answers.map(crate::save_format::combine_range_edits) {
        Ok(Some(edits)) => {
            this.update(cx, |e, cx| e.apply_lsp_edits_if_unchanged(version, &edits, cx)).ok();
        }
        Ok(None) => {}
        Err(error) => {
            this.update(cx, |_, cx| cx.emit(EditorEvent::Message(format_failed_notice(&error)))).ok();
        }
    }
}

#[cfg(test)]
impl EditorView {
    /// The repository root git gave this file, if any.
    pub fn git_root_for_test(&self) -> Option<String> {
        self.git_root.clone()
    }
}
