//! Workbench: test coverage from the reports the project's tools already wrote (`testing.coverageFiles`). While coverage is
//! shown (`testing.toggleCoverage`) the reports are found and parsed in the background, read again when one changes on
//! disk, and shown as gutter marks in the editors and as percentages in the Testing view. Nothing is run to make them here: `workbench_coverage_run.rs` runs the tools.

use std::collections::BTreeMap;

use gpui::{AnyElement, App, Context, Entity, SharedString, Window, div, px};

use super::*;
use crate::coverage::{self, Coverage, FileCoverage, Pattern, Shown};
use crate::testexp::Row;

gpui::actions!(workbench, [ToggleCoverage]);

/// Most entries read while looking for reports that match a glob.
const MAX_GLOB_ENTRIES: usize = 20_000;
/// Most reports read (each is parsed whole; a glob such as `coverage/**` also matches the HTML pages beside a report).
const MAX_REPORTS: usize = 16;
/// Most files of a report kept (each is checked for being newer than the report).
const MAX_FILES: usize = 20_000;
/// Files of a report whose modification time is read after each change when the folder is on another machine: one round
/// trip each, so a report of thousands of files would hold the connection for as long. The files after these are listed and
/// marked, but not checked for being newer than the report. A local folder checks them all (`MAX_FILES`).
const MAX_REMOTE_STATS: usize = 500;
/// A report arrives in pieces while a tool writes it: it is read this long after the last change.
const RELOAD_DELAY: Duration = Duration::from_millis(300);
/// Folders a glob does not look into.
const SKIPPED_DIRS: [&str; 3] = [".git", "node_modules", "target"];

/// One file of the report.
pub(super) struct CoverageEntry {
    pub(super) rel: String,
    pub(super) lines: Arc<FileCoverage>,
    /// The file changed after the report was written.
    pub(super) stale: bool,
}

/// The coverage read for one folder.
pub(super) struct CoverageReport {
    pub(super) root: String,
    /// Sorted by path.
    pub(super) files: Vec<CoverageEntry>,
    pub(super) total: Option<u8>,
}

impl CoverageReport {
    fn index(&self, rel: &str) -> Option<usize> {
        self.files.binary_search_by(|e| e.rel.as_str().cmp(rel)).ok()
    }
}

/// Coverage in the window (kept for the session only).
#[derive(Default)]
pub(super) struct CoverageState {
    /// The marks and percentages are shown; reports are read only while they are.
    pub(super) shown: bool,
    pub(super) report: Option<CoverageReport>,
    /// The coverage rows of the Testing view are open.
    pub(super) expanded: bool,
    /// Report paths watched: the plain entries (which may not exist yet), the reports globs found and the folders they start
    /// in (at most `MAX_REPORTS` reports, so the editors' own watches are never crowded out).
    watch: Vec<String>,
    /// Reading the reports; replacing it cancels the earlier reading.
    task: Option<gpui::Task<()>>,
}

/// What a reading found.
struct Loaded {
    report: CoverageReport,
    watch: Vec<String>,
    /// How many report files were read.
    read: usize,
    /// Reports refused for their size (relative paths).
    too_large: Vec<String>,
}

fn file_mtime(host: &dyn Host, path: &str) -> Option<(u64, i64)> {
    host.stat(path).ok().filter(|m| m.kind == proto::Kind::File).map(|m| (m.size, m.mtime_ms))
}

/// Files under `base` (relative) matching `pattern`, bounded by `budget` entries read.
fn glob_reports(host: &dyn Host, root: &str, base: &str, pattern: &Pattern, budget: &mut usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut dirs = vec![base.to_string()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = host.read_dir(&ui::join(root, &dir)) else { continue };
        for entry in entries {
            if *budget == 0 {
                return found;
            }
            *budget -= 1;
            if found.len() >= MAX_REPORTS {
                return found;
            }
            let rel = if dir.is_empty() { entry.name.clone() } else { format!("{dir}/{}", entry.name) };
            if entry.is_dir() {
                if !SKIPPED_DIRS.contains(&entry.name.as_str()) {
                    dirs.push(rel);
                }
            } else if pattern.matches(&rel) {
                found.push(rel);
            }
        }
    }
    found
}

/// What reading one report gave.
#[derive(Debug, PartialEq, Eq)]
enum ReportRead {
    Bytes(Vec<u8>),
    /// Over the limit, however it was found out (the size, or the host refusing the read of a file that grew since).
    TooLarge,
    Unreadable,
}

fn report_read(read: host::Result<(Vec<u8>, u64)>) -> ReportRead {
    match read {
        Ok((data, _)) if data.len() as u64 <= coverage::MAX_REPORT_BYTES => ReportRead::Bytes(data),
        Ok(_) | Err(host::HostError::Op(proto::Error::TooLarge { .. })) => ReportRead::TooLarge,
        Err(_) => ReportRead::Unreadable,
    }
}

/// Finds the reports of `entries` under `root`, reads and merges them, and marks the files changed since.
fn load(host: &dyn Host, root: &str, entries: &[String]) -> Loaded {
    load_checking(host, root, entries, if host.is_remote() { MAX_REMOTE_STATS } else { MAX_FILES })
}

/// `load`, checking the modification time of at most `max_checked` files of the merged report.
fn load_checking(host: &dyn Host, root: &str, entries: &[String], max_checked: usize) -> Loaded {
    let mut watch = Vec::new();
    let mut reports = Vec::new();
    let mut budget = MAX_GLOB_ENTRIES;
    for pattern in entries.iter().filter_map(|e| Pattern::parse(e)) {
        match &pattern {
            Pattern::File(rel) => {
                watch.push(ui::join(root, rel));
                reports.push(rel.clone());
            }
            Pattern::Glob { base, .. } => {
                watch.push(if base.is_empty() { root.to_string() } else { ui::join(root, base) });
                reports.extend(glob_reports(host, root, base, &pattern, &mut budget));
            }
        }
    }
    reports.sort();
    reports.dedup();
    reports.truncate(MAX_REPORTS);
    watch.extend(reports.iter().map(|rel| ui::join(root, rel)));
    watch.sort();
    watch.dedup();
    let mut go_module: Option<Option<String>> = None;
    let mut merged = Coverage::new();
    let mut written: BTreeMap<String, i64> = BTreeMap::new();
    let (mut read, mut too_large) = (0, Vec::new());
    for rel in reports {
        let path = ui::join(root, &rel);
        let Some((size, mtime)) = file_mtime(host, &path) else { continue };
        if size > coverage::MAX_REPORT_BYTES {
            too_large.push(rel);
            continue;
        }
        let data = match report_read(host.read(&path)) {
            ReportRead::Bytes(data) => data,
            ReportRead::TooLarge => {
                too_large.push(rel);
                continue;
            }
            ReportRead::Unreadable => continue,
        };
        read += 1;
        let text = String::from_utf8_lossy(&data);
        // Go's import paths start with the module's path, read once from the folder's go.mod.
        let module = if text.trim_start().starts_with("mode:") {
            go_module
                .get_or_insert_with(|| {
                    let go_mod = host.read(&ui::join(root, "go.mod")).ok()?.0;
                    coverage::go_module(&String::from_utf8_lossy(&go_mod)).map(str::to_string)
                })
                .as_deref()
        } else {
            None
        };
        for (file, lines) in coverage::parse(&text, root, module) {
            let when = written.entry(file.clone()).or_insert(mtime);
            *when = (*when).max(mtime);
            coverage::merge(&mut merged, file, lines);
        }
    }
    let files: Vec<CoverageEntry> = merged
        .into_iter()
        .take(MAX_FILES)
        .enumerate()
        .filter_map(|(at, (rel, lines))| {
            if at >= max_checked {
                return Some(CoverageEntry { rel, lines: Arc::new(lines), stale: false });
            }
            // A file that is gone has no lines to mark.
            let (_, mtime) = file_mtime(host, &ui::join(root, &rel))?;
            let stale = coverage::is_stale(written.get(&rel).copied().unwrap_or(i64::MAX), mtime);
            Some(CoverageEntry { rel, lines: Arc::new(lines), stale })
        })
        .collect();
    // Over the files listed, so the total agrees with the rows.
    let total = coverage::total(files.iter().map(|e| e.lines.as_ref()));
    Loaded { report: CoverageReport { root: root.to_string(), files, total }, watch, read, too_large }
}

impl Workbench {
    /// "Testing: Toggle Coverage": shows the coverage of the reports found, or hides it.
    pub(super) fn toggle_coverage(&mut self, _: &ToggleCoverage, _: &mut Window, cx: &mut Context<Self>) {
        let c = &mut self.jobs.coverage;
        c.shown = !c.shown;
        if c.shown {
            c.expanded = true;
            self.load_coverage(true, Duration::ZERO, cx);
        } else {
            *c = CoverageState::default();
            self.apply_coverage_all(cx);
        }
        cx.notify();
    }

    /// Reads the reports after `delay`, replacing a reading in progress. `asked`: the person turned coverage on, so finding
    /// no report is said.
    pub(super) fn load_coverage(&mut self, asked: bool, delay: Duration, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            self.jobs.coverage.report = None;
            self.jobs.coverage.watch.clear();
            if asked {
                self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Open a folder to show its test coverage.").into()));
            }
            return;
        };
        let host = self.remote.host.clone();
        let entries = self.coverage_entries(cx);
        self.jobs.coverage.task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let (r, e) = (root.clone(), entries.clone());
            let loaded = cx.background_executor().spawn(async move { load(host.as_ref(), &r, &e) }).await;
            this.update(cx, |this, cx| {
                if !this.jobs.coverage.shown || this.root(cx).as_deref() != Some(root.as_str()) {
                    return;
                }
                if !loaded.too_large.is_empty() {
                    let names = loaded.too_large.join(", ");
                    this.notify(NoticeSource::App, Notice::Warning(crate::i18n::tf("Coverage report over 32 MB not read: {}", &[&names]).into()));
                } else if loaded.read == 0 && asked {
                    let looked = entries.join(", ");
                    this.notify(NoticeSource::App, Notice::Info(crate::i18n::tf("No coverage report found (looked for {}).", &[&looked]).into()));
                }
                let c = &mut this.jobs.coverage;
                c.watch = loaded.watch;
                c.report = Some(loaded.report);
                c.task = None;
                this.apply_coverage_all(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// `testing.coverageFiles`.
    pub(super) fn coverage_entries(&self, cx: &App) -> Vec<String> {
        cx.global::<Settings>().testing_coverage_files.clone()
    }

    /// The folder changed: the report of the old one goes, the new one's is read if coverage is shown.
    pub(super) fn coverage_root_changed(&mut self, cx: &mut Context<Self>) {
        let c = &mut self.jobs.coverage;
        c.report = None;
        c.watch.clear();
        c.task = None;
        self.apply_coverage_to_trees(cx);
        if self.jobs.coverage.shown {
            self.load_coverage(false, Duration::ZERO, cx);
        }
    }

    /// Paths to watch for coverage (none while it is hidden).
    pub(super) fn coverage_watch_paths(&self) -> impl Iterator<Item = &String> {
        self.jobs.coverage.watch.iter().filter(|_| self.jobs.coverage.shown)
    }

    /// Files changed on disk: a changed report is read again; a changed source file's marks are dimmed.
    pub(super) fn coverage_files_changed(&mut self, changed: &[String], cx: &mut Context<Self>) {
        if !self.jobs.coverage.shown {
            return;
        }
        if changed.iter().any(|p| self.jobs.coverage.watch.contains(p)) {
            self.load_coverage(false, RELOAD_DELAY, cx);
            return;
        }
        self.mark_coverage_stale(changed, cx);
    }

    /// `ed` was saved: its file is newer than the report now.
    pub(super) fn coverage_file_saved(&mut self, ed: &Entity<EditorView>, cx: &mut Context<Self>) {
        let e = ed.read(cx);
        if e.uses_host(&self.remote.host) {
            let path = e.path.clone();
            self.mark_coverage_stale(&[path], cx);
        }
    }

    /// `paths` are newer than the report now (saved here or changed outside).
    pub(super) fn mark_coverage_stale(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let Some(report) = self.jobs.coverage.report.as_mut() else { return };
        let mut changed = false;
        for path in paths {
            let Some(rel) = coverage::relative_to(&report.root, path) else { continue };
            if let Some(i) = report.index(&rel)
                && !report.files[i].stale
            {
                report.files[i].stale = true;
                changed = true;
            }
        }
        if changed {
            self.apply_coverage_all(cx);
            cx.notify();
        }
    }

    /// What `ed` shows: its file's lines while coverage is shown and the report has them.
    fn coverage_for(&self, ed: &Entity<EditorView>, cx: &App) -> Option<Shown> {
        let report = self.jobs.coverage.report.as_ref().filter(|_| self.jobs.coverage.shown)?;
        let e = ed.read(cx);
        if !e.uses_host(&self.remote.host) {
            return None;
        }
        let entry = &report.files[report.index(&coverage::relative_to(&report.root, &e.path)?)?];
        Some(Shown { lines: entry.lines.clone(), stale: entry.stale })
    }

    /// Gives a newly opened editor its file's coverage.
    pub(super) fn apply_coverage_to(&mut self, ed: &Entity<EditorView>, cx: &mut Context<Self>) {
        let shown = self.coverage_for(ed, cx);
        if shown.is_some() || ed.read(cx).has_coverage() {
            ed.update(cx, |e, cx| e.set_coverage(shown, cx));
        }
    }

    fn apply_coverage_all(&mut self, cx: &mut Context<Self>) {
        for ed in self.all_editors() {
            self.apply_coverage_to(&ed, cx);
        }
        self.apply_coverage_to_trees(cx);
    }

    /// The Explorer's percentages: each file of the report that has one, keyed like the tree's rows, for the tree of the
    /// report's folder only (coverage is read for the first folder; an added one shows none, even inside it).
    fn apply_coverage_to_trees(&self, cx: &mut Context<Self>) {
        let report = self.jobs.coverage.report.as_ref().filter(|_| self.jobs.coverage.shown);
        let marks: crate::tree::CoverageMarks = Arc::new(report.map_or_else(Default::default, |r| {
            r.files
                .iter()
                .filter_map(|e| Some((ui::join(&r.root, &e.rel), crate::tree::CoverageMark { percent: e.lines.percent()?, stale: e.stale })))
                .collect()
        }));
        for tree in self.all_trees() {
            let own = report.is_some_and(|r| tree.read(cx).root() == Some(r.root.as_str()));
            let marks = if own { marks.clone() } else { Arc::default() };
            tree.update(cx, |t, cx| t.set_coverage(marks, cx));
        }
    }

    /// The Testing view's coverage rows: the total (it opens and closes the list), then each file whose path matches
    /// `filter`.
    pub(super) fn coverage_rows(&self, filter: &str) -> Vec<Row> {
        let c = &self.jobs.coverage;
        let Some(report) = c.report.as_ref().filter(|r| c.shown && !r.files.is_empty()) else { return Vec::new() };
        let needle = filter.trim().to_lowercase();
        let open = c.expanded || !needle.is_empty();
        let mut rows = vec![Row::Coverage { open }];
        if open {
            rows.extend(
                report
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| needle.is_empty() || e.rel.to_lowercase().contains(&needle))
                    .map(|(file, _)| Row::CoverageFile { file }),
            );
        }
        rows
    }

    /// (path, percentage, stale) of the report's `file`-th file.
    pub(super) fn coverage_file(&self, file: usize) -> Option<(&str, Option<u8>, bool)> {
        let e = self.jobs.coverage.report.as_ref()?.files.get(file)?;
        Some((e.rel.as_str(), e.lines.percent(), e.stale))
    }

    /// The index of the report's file `rel` (the report may have been read again since a row named it).
    pub(super) fn coverage_file_index(&self, rel: &str) -> Option<usize> {
        self.jobs.coverage.report.as_ref()?.index(rel)
    }

    pub(super) fn coverage_total(&self) -> Option<u8> {
        self.jobs.coverage.report.as_ref()?.total
    }

    pub(super) fn toggle_coverage_rows(&mut self, cx: &mut Context<Self>) {
        self.jobs.coverage.expanded = !self.jobs.coverage.expanded;
        cx.notify();
    }

    /// Opens the report's `file`-th file.
    pub(super) fn open_coverage_file(&mut self, file: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(report) = self.jobs.coverage.report.as_ref() else { return };
        let Some(e) = report.files.get(file) else { return };
        let path = ui::join(&report.root, &e.rel);
        self.open_location(path, 0, 0, window, cx);
    }

    /// A coverage row of the Testing view.
    pub(super) fn coverage_row(&self, ix: usize, row: &Row, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let base = |depth: f32| {
            div()
                .id(("coverage-row", ix))
                .w_full()
                .h(px(layout::ROW_H))
                .flex()
                .items_center()
                .gap(px(theme::SPACE[2]))
                .pl(px(theme::SPACE[3] + depth * layout::TREE_INDENT))
                .pr(px(theme::SPACE[3]))
                .cursor_pointer()
                .hover(|d| d.bg(c(p.surface_hover)))
        };
        let percent =
            |v: Option<u8>| div().flex_none().text_color(c(p.text_muted)).text_size(px(text::XS.0)).child(v.map_or("–".to_string(), |v| format!("{v}%")));
        match row {
            Row::Coverage { open } => base(0.)
                .child(icon(if *open { "chevron-down" } else { "chevron-right" }, layout::ICON - 2., p.text_muted))
                .child(div().flex_1().child(crate::i18n::t("Coverage")))
                .child(percent(self.coverage_total()))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_coverage_rows(cx)))
                .into_any_element(),
            Row::CoverageFile { file } => {
                let Some((rel, value, stale)) = self.coverage_file(*file) else { return div().into_any_element() };
                let (name, dir) = rel.rsplit_once('/').map_or((rel, ""), |(d, n)| (n, d));
                let tip: SharedString =
                    if stale { crate::i18n::t("The file changed after the coverage report was written.").into() } else { rel.to_string().into() };
                let file = *file;
                base(1.)
                    .map(|d| stale_style(d, stale))
                    .child(div().flex_none().child(name.to_string()))
                    .child(div().flex_shrink().min_w_0().truncate().text_color(c(p.text_muted)).text_size(px(text::XS.0)).child(dir.to_string()))
                    .child(div().flex_1())
                    .child(percent(value))
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                    .on_click(cx.listener(move |this, _, w, cx| this.open_coverage_file(file, w, cx)))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    #[cfg(test)]
    pub fn coverage_rows_for_test(&self) -> Vec<String> {
        self.coverage_rows("")
            .into_iter()
            .map(|r| match r {
                Row::Coverage { .. } => format!("coverage:{:?}", self.coverage_total()),
                Row::CoverageFile { file } => {
                    let (rel, percent, stale) = self.coverage_file(file).unwrap_or_default();
                    format!("{rel}:{percent:?}{}", if stale { ":stale" } else { "" })
                }
                _ => String::new(),
            })
            .collect()
    }
}

/// A file changed after the report is set in italic, as in the Explorer. Not dimmed: the row's text would be too faint to read.
fn stale_style<E: gpui::Styled>(element: E, stale: bool) -> E {
    if stale { element.italic() } else { element }
}

#[cfg(test)]
#[path = "workbench_coverage_tests.rs"]
mod tests;
