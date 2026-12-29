//! Workbench: Session: saving tabs, backups and restoring.

use super::notifications_glue::failures::Area;
use super::*;

/// Layout and view metadata share the tab transaction; document contents remain in backups.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedEditorSession {
    version: u8,
    pub(super) grid: crate::editor_layout::Layout,
    views: Vec<SavedGroupView>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedGroupView {
    group: u8,
    path: String,
    line: usize,
    column: usize,
    scroll_line: usize,
}

impl SavedEditorSession {
    fn parse(text: &str) -> Option<Self> {
        if text.len() > 1024 * 1024 {
            return None;
        }
        let session: Self = serde_json::from_str(text).ok()?;
        if session.version != 1 || session.views.len() > 4096 {
            return None;
        }
        crate::editor_layout::Layout::from_json(&session.grid.to_json().ok()?).ok()?;
        let ids = session.grid.groups();
        let mut seen = std::collections::HashSet::new();
        for view in &session.views {
            if !ids.contains(&view.group) || view.path.len() > 32768 || view.path.contains('\0') || !seen.insert((view.group, &view.path)) {
                return None;
            }
        }
        Some(session)
    }
}

impl Workbench {
    /// Restore arbitrary groups, or migrate a legacy left/right session.
    pub(super) fn restore_layout(
        &mut self,
        layout: &[(String, u8, bool)],
        saved: Option<session_glue::SavedEditorSession>,
        focus_left: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::editor_layout::Direction;
        let all = self.all_editors();
        let mut grid = saved.as_ref().map(|s| s.grid.clone()).unwrap_or_default();
        if saved.is_none() && layout.iter().any(|(_, id, _)| *id == 1) {
            let _ = grid.split(0, Direction::Right);
            if focus_left {
                grid.focus(0);
            }
        }
        let previous = std::mem::take(&mut self.tabs);
        let mut previous_groups = previous.groups;
        previous_groups.insert(previous.layout.focused(), previous.current);
        let mut groups: std::collections::BTreeMap<_, Group> = grid
            .groups()
            .into_iter()
            .map(|id| {
                let mut group = previous_groups.remove(&id).unwrap_or_default();
                group.editors.clear();
                group.active = None;
                (id, group)
            })
            .collect();
        for (path, id, active) in layout {
            let Some(ed) = all.iter().find(|e| e.read(cx).path == *path).cloned() else { continue };
            let target = if groups.contains_key(id) { *id } else { grid.focused() };
            let group = fallback::group_or_empty(&mut groups, target, "a tab names a group that is not in the layout");
            if !group.editors.contains(&ed) {
                group.editors.push(ed);
            }
            if *active {
                group.active = group.editors.iter().position(|e| e.read(cx).path == *path);
            }
        }
        for ed in all {
            if !groups.values().any(|group| group.editors.contains(&ed)) {
                fallback::group_or_empty(&mut groups, grid.focused(), "the focused group").editors.push(ed);
            }
        }
        for group in groups.values_mut() {
            if group.active.is_none() && !group.editors.is_empty() {
                group.active = Some(0);
            }
        }
        // Search Editors of groups the restored layout does not have move to the focused group instead of closing.
        // So do terminals in the editor area: their processes keep running.
        let (mut orphans, mut terminals) = (Vec::new(), Vec::new());
        for g in previous_groups.into_values() {
            orphans.extend(g.searches);
            terminals.extend(g.terminals);
        }
        let focused = fallback::group_or_empty(&mut groups, grid.focused(), "the focused group");
        focused.searches.extend(orphans);
        focused.terminals.extend(terminals);
        let current = fallback::take_group_or_empty(&mut groups, grid.focused());
        self.tabs = state_glue::TabsState { current, groups, layout: grid, ..Default::default() };
        self.sync_slots(cx);
        if let Some(saved) = saved {
            self.restore_group_views(saved, cx);
        }
        self.focus_group_key(self.tabs.current_key(), window, cx);
    }

    /// Tabs and views (when the folder changes, when a tab is opened or closed, on exit).
    pub(super) fn persist_session(&self, cx: &mut App) {
        if let (Some(b), Some(s)) = (self.chrome.window_bounds, &self.persist.state)
            && let Err(e) = s.set(WINDOW_BOUNDS_KEY, &format_bounds(b))
        {
            self.persist_failed(Area::WindowPosition, &e);
        }
        let (Some(ws), Some(s)) = (self.persist.workspace_id, &self.persist.state) else { return };
        let mut tabs = Vec::new();
        let mut views = Vec::new();
        for id in self.tabs.layout.groups() {
            let Some(group) = self.tabs.group(id) else {
                crate::diagnostics::log::warn("session", format_args!("editor group {id} is in the layout but has no state; its tabs are not saved"));
                continue;
            };
            for (index, ed) in group.editors.iter().enumerate() {
                let e = ed.read(cx);
                if !e.uses_host(&self.remote.host) {
                    continue;
                }
                let Some(path) = self.rel(&e.path, cx) else { continue };
                let pinned = e.pinned;
                let view = ed.update(cx, |e, _| e.view_for_slot(usize::from(id)));
                if let Err(e) = s.save_view(ws, &path, view) {
                    self.persist_failed(Area::Tabs, &e);
                }
                self.save_bookmarks(ed, cx);
                views.push(SavedGroupView { group: id, path: path.clone(), line: view.line, column: view.column, scroll_line: view.scroll_line });
                tabs.push(state::Tab { rel_path: path, active: group.active == Some(index), pinned, group: id });
            }
        }
        let session = SavedEditorSession { version: 1, grid: self.tabs.layout.clone(), views };
        match serde_json::to_string(&session) {
            Ok(json) => {
                if let Err(e) = s.save_tabs_with_layout(ws, &tabs, Some(&json)) {
                    self.persist_failed(Area::Tabs, &e);
                }
            }
            Err(e) => self.persist_failed(Area::Tabs, &e),
        }
        self.persist_moved_terminals(cx);
        self.persist_editor_windows(cx);
        self.persist_view_windows();
        self.persist_search_editors(cx);
        self.persist_terminals(cx);
    }

    pub(super) fn restore_group_views(&self, saved: SavedEditorSession, cx: &mut App) {
        let Some(root) = self.root(cx) else { return };
        for view in saved.views {
            let Some(group) = self.tabs.group(view.group) else { continue };
            let path = ui::join(&root, &view.path);
            if let Some(ed) = group.editors.iter().find(|ed| ed.read(cx).path == path) {
                ed.update(cx, |e, _| {
                    e.set_view_for_slot(usize::from(view.group), state::View { line: view.line, column: view.column, scroll_line: view.scroll_line })
                });
            }
        }
    }

    /// Back up 1 s after an edit. The file write (fsync included, hundreds of ms for a big file) runs in the background; only scheduling and
    /// the DB record stay on the UI thread.
    pub(super) fn schedule_backup(&mut self, cx: &mut Context<Self>) {
        self.persist.backup_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            let Ok(Some(plan)) = this.update(cx, |this, cx| this.plan_backups(cx)) else { return };
            let (dir, ws, order, generation) = (plan.dir.clone(), plan.ws, plan.order.clone(), plan.generation);
            let writes = plan.writes;
            let removals = plan.removals;
            let written = cx.background_executor().spawn(async move { write_blobs(&dir, writes, &order, generation) }).await;
            this.update(cx, |this, cx| this.finish_backups(ws, written, removals, generation, cx)).ok();
        }));
    }

    /// Write dirty contents and delete backups of cleaned files. Synchronous, for exit and folder switch where the task
    /// can't be awaited.
    pub(super) fn flush_backups(&mut self, cx: &App) {
        let Some(plan) = self.plan_backups(cx) else { return };
        let written = write_blobs(&plan.dir, plan.writes, &plan.order, plan.generation);
        self.finish_backups(plan.ws, written, plan.removals, plan.generation, cx);
    }

    /// Collect what to write and delete (so the map doesn't change while editors are read); doesn't touch files.
    fn plan_backups(&self, cx: &App) -> Option<BackupPlan> {
        if !cx.global::<Settings>().hot_exit {
            return None;
        }
        let (Some(ws), Some(data)) = (self.persist.workspace_id, self.persist.data_dir.clone()) else { return None };
        self.persist.state.as_ref()?;
        let dir = data.join("backups");
        let mut writes = Vec::new();
        let mut removals = Vec::new();
        for ed in &self.all_editors() {
            let e = ed.read(cx);
            if !e.uses_host(&self.remote.host) {
                continue;
            }
            let Some(rel) = self.rel(&e.path, cx) else { continue };
            if e.is_dirty() {
                if self.persist.backed_up.get(&e.path) != Some(&e.revision()) {
                    let blob = dir.join(format!("{ws}-{:016x}.bak", proto::content_hash(rel.as_bytes())));
                    writes.push(BackupWrite { path: e.path.clone(), rel, revision: e.revision(), bytes: e.content_bytes(), base_hash: e.disk_hash(), blob });
                }
            } else if self.persist.backed_up.contains_key(&e.path) {
                removals.push((e.path.clone(), rel));
            }
        }
        let order = self.persist.backup_order.clone();
        let generation = order.next_generation();
        Some(BackupPlan { ws, dir, writes, removals, order, generation })
    }

    /// Commit the written blobs to the database, delete the backups of cleaned ones. A blob whose editor was closed or
    /// saved while it was written (Don't Save dropped its backup meanwhile) is deleted instead, so it does not come back,
    /// unless a newer backup of the file (the one written when the folder was switched) has replaced it.
    fn finish_backups(&mut self, ws: i64, written: Vec<(BackupWrite, bool)>, removals: Vec<(String, String)>, generation: u64, cx: &App) {
        let Some(s) = &self.persist.state else { return };
        for (w, ok) in written {
            if !self.still_dirty(&w.path, cx) {
                if ok {
                    self.persist.backup_order.remove_if_newest(&w.blob, generation);
                }
                continue;
            }
            let backup = state::Backup { rel_path: w.rel, blob_path: w.blob.to_string_lossy().into_owned(), base_hash: w.base_hash };
            if ok && s.save_backup(ws, &backup).is_ok() {
                self.persist.backed_up.insert(w.path, w.revision);
            }
        }
        for (path, rel) in removals {
            if let Ok(Some(blob)) = s.remove_backup(ws, &rel) {
                let _ = std::fs::remove_file(blob);
            }
            self.persist.backed_up.remove(&path);
        }
    }

    /// An editor of this host still has unsaved changes to `path`.
    fn still_dirty(&self, path: &str, cx: &App) -> bool {
        self.all_editors().iter().any(|ed| {
            let e = ed.read(cx);
            e.path == path && e.uses_host(&self.remote.host) && e.is_dirty()
        })
    }

    /// A tab was closed on purpose: its backup should go too.
    pub(super) fn drop_backup(&mut self, path: &str, cx: &App) {
        let (Some(ws), Some(s)) = (self.persist.workspace_id, &self.persist.state) else { return };
        if let Some(rel) = self.rel(path, cx)
            && let Ok(Some(blob)) = s.remove_backup(ws, &rel)
        {
            let _ = std::fs::remove_file(blob);
        }
        self.persist.backed_up.remove(path);
    }

    /// Restore the folder's tabs and backups (in order, in one go).
    pub(super) fn restore_tabs(&mut self, ws: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_tabs_for_open(ws, None, window, cx);
    }

    /// Coalesce an explicit open with its saved document read, including any unsaved backup.
    /// Returns whether the open will be completed by the restore task.
    pub(super) fn restore_tabs_for_open(&mut self, ws: i64, request: Option<(String, bool)>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.persist.state.is_none() || self.root(cx).is_none() {
            return false;
        }
        if !cx.global::<Settings>().restore_session {
            return self.restore_files(ws, SavedFiles::default(), request, window, cx);
        }
        self.restore_search_editors(ws, window, cx);
        self.restore_terminals(ws, window, cx);
        // Read now (before anything saves the session again); opened after this window is drawn (a folder from the
        // last session is opened while drawing).
        let view_windows = self.saved_view_windows(ws);
        cx.defer_in(window, move |this, window, cx| this.restore_view_windows(view_windows, window, cx));
        // Terminals that were in the editor area or in windows of their own: new shells, once the groups exist.
        let moved = self.saved_moved_terminals(ws);
        // Files in windows of their own: loaded with the tabs, then shown in their windows again.
        let windows = self.saved_editor_windows(ws);
        let Some(s) = &self.persist.state else { return false };
        let tabs = s.tabs(ws).unwrap_or_default();
        let stored_layout = s.tab_layout(ws);
        let saved = stored_layout.as_deref().and_then(SavedEditorSession::parse);
        let layout_unreadable = stored_layout.is_some() && saved.is_none();
        if let Some(text) = stored_layout.as_deref().filter(|_| layout_unreadable) {
            fallback::keep_copy(s, ws, text);
        }
        if layout_unreadable && fallback::first_announcement(ws) {
            // Deferred: the saved state is still borrowed here.
            cx.defer_in(window, |this, _, cx| {
                this.notify(
                    NoticeSource::App,
                    Notice::Warning(crate::i18n::t("The saved editor layout could not be read: the files are shown in one group.").into()),
                );
                cx.notify();
            });
        }
        self.restore_files(ws, SavedFiles { tabs, layout: saved, windows, moved }, request, window, cx)
    }

    /// Open the files of `files` and those with unsaved text in a backup, which come back whatever is restored of the session
    /// (`files.hotExit` keeps them, and the next backup would replace what was not brought back).
    fn restore_files(&mut self, ws: i64, files: SavedFiles, request: Option<(String, bool)>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let SavedFiles { mut tabs, layout: saved, windows, moved } = files;
        let (Some(s), Some(root)) = (&self.persist.state, self.root(cx)) else { return false };
        let focus_left = s.get(&format!("focus_left:{ws}")).is_none_or(|v| v != "0");

        let backups = if cx.global::<Settings>().hot_exit { s.backups(ws).unwrap_or_default() } else { Vec::new() };
        // Tab not saved but has a backup (crash): open it anyway, so changes aren't lost.
        for b in &backups {
            if !tabs.iter().any(|t| t.rel_path == b.rel_path) {
                tabs.push(state::Tab { rel_path: b.rel_path.clone(), active: false, pinned: false, group: 0 });
            }
        }
        // Loaded only to go back into their windows (not saved as tabs): those tabs are taken away again.
        let mut for_windows: Vec<String> = Vec::new();
        for rel in windows.iter().flat_map(|w| w.only_here()) {
            if !tabs.iter().any(|t| t.rel_path == rel) {
                tabs.push(state::Tab { rel_path: rel.to_string(), active: false, pinned: false, group: 0 });
                for_windows.push(rel.to_string());
            }
        }
        if tabs.is_empty() {
            if saved.is_some() && self.tabs.opening.is_none() {
                self.restore_layout(&[], saved, focus_left, window, cx);
            }
            self.restore_moved_terminals(moved, window, cx);
            return false;
        }
        // Don't load a file that's being opened from the command line (or is already open)
        // twice: a 500 KB file's syntax tree is ~20 MB, and the dropped copy
        // lingered in the allocator.
        let busy = |rel: &str| {
            let path = ui::join(&root, rel);
            self.tabs.opening.as_deref() == Some(path.as_str()) || self.all_editors().iter().any(|e| e.read(cx).path == path)
        };
        tabs.retain(|t| !busy(&t.rel_path));
        // A file already open (or being opened, from the command line) keeps its tab; its window shows the same document.
        for_windows.retain(|rel| tabs.iter().any(|t| t.rel_path == *rel));
        if tabs.is_empty() {
            self.restore_moved_terminals(moved, window, cx);
            self.restore_editor_windows(windows, &[], window, cx);
            return false;
        }
        let request = request.filter(|(path, _)| tabs.iter().any(|tab| ui::join(&root, &tab.rel_path) == *path));
        // The file asked for (the command line, Quick Open) is wanted as a tab as well as in its window.
        for_windows.retain(|rel| request.as_ref().is_none_or(|(path, _)| ui::join(&root, rel) != *path));
        let requested = request.is_some();
        // Layout: the tab order and active tabs of the two groups; the file is loaded once.
        let layout: Vec<(String, u8, bool)> = tabs.iter().map(|t| (ui::join(&root, &t.rel_path), t.group, t.active)).collect();
        let mut seen = std::collections::HashSet::new();
        tabs.retain(|t| seen.insert(t.rel_path.clone()));
        let views: Vec<Option<state::View>> = tabs.iter().map(|t| s.view(ws, &t.rel_path)).collect();
        let pinned: Vec<bool> = tabs.iter().map(|t| t.pinned).collect();
        let host = self.remote.host.clone();
        let restore_host = host.clone();
        let restore_group = self.tabs.current_key();
        let jobs: Vec<(String, Option<state::Backup>)> =
            tabs.iter().map(|t| (ui::join(&root, &t.rel_path), backups.iter().find(|b| b.rel_path == t.rel_path).cloned())).collect();
        let fallback = cx.global::<Settings>().fallback_encoding;
        let task = cx.background_executor().spawn(async move {
            jobs.into_iter()
                .map(|(path, backup)| {
                    let loaded = editor::load(host.as_ref(), &path, fallback);
                    let blob = backup.as_ref().and_then(|b| std::fs::read(&b.blob_path).ok().map(|d| (d, b.base_hash)));
                    (path, loaded, blob)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let results = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.persist.workspace_id != Some(ws) || !Arc::ptr_eq(&this.remote.host, &restore_host) || !this.tabs.contains_key(restore_group) {
                    return; // switched to another folder in the meantime
                }
                for (((path, loaded, blob), view), pin) in results.into_iter().zip(views).zip(pinned) {
                    if this.all_editors().iter().any(|e| e.read(cx).path == path) {
                        continue;
                    }
                    let (loaded, missing) = match (loaded, &blob) {
                        (Ok(l), _) => (l, false),
                        // File deleted but a backup exists: keep the content.
                        (Err(editor::OpenError::Host(host::HostError::Op(proto::Error::NotFound(_)))), Some(_)) => (
                            editor::Loaded {
                                buffer: buffer::Buffer::empty(),
                                hash: 0,
                                syntax: None,
                                encoding: crate::encoding::Encoding::Utf8,
                                rules: Default::default(),
                            },
                            true,
                        ),
                        // The file is there but cannot be opened (binary, too large, unreadable): an editor would save the
                        // backup over it, so none opens and the backup is kept for when the file can be opened again.
                        (Err(e), Some(_)) => {
                            let name = tilde(&path);
                            let message = crate::i18n::tf(
                                "{0} could not be opened ({1}), so its unsaved changes from the last run were not restored. They are kept for the next start; opening and closing the file before then discards them.",
                                &[&name, &e],
                            );
                            this.notify(NoticeSource::App, Notice::Error(message.into()));
                            continue;
                        }
                        (Err(_), None) => continue,
                    };
                    let ed = this.add_editor(this.remote.host.clone(), path.clone(), loaded, window, cx);
                    ed.update(cx, |e, cx| {
                        if let Some((bytes, base)) = &blob {
                            e.apply_backup(bytes, if missing { 0 } else { *base }, cx);
                        }
                        if missing {
                            e.mark_deleted_on_disk();
                        }
                        if let Some(v) = view {
                            e.set_view(v);
                        }
                        e.pinned = pin;
                    });
                    // Replacing the whole text moves line marks to its start; the saved breakpoints match the backed-up text.
                    if blob.is_some() {
                        this.apply_breakpoints_to(&ed, cx);
                    }
                }
                this.restore_layout(&layout, saved, focus_left, window, cx);
                this.restore_moved_terminals(moved, window, cx);
                this.restore_editor_windows(windows, &for_windows, window, cx);
                if let Some((path, preview)) = request {
                    this.open_file_as(restore_host, path, preview, window, cx);
                }
            })
            .ok();
        })
        .detach();
        requested
    }

    /// At app startup (if there are no arguments): the last folder and its tabs.
    pub fn restore_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>();
        let (continues, restores) = (settings.startup == crate::settings::Startup::Continue, settings.restore_session);
        // Every project of the last run, one or several, each set as it was and the one you were in in front: by themselves with
        // `window.restoreSession` (the Welcome page offers them only without it), or with `window.startup = "continue"`.
        let last = self.last_projects(cx).len();
        if (continues || restores) && last > 0 {
            return self.reopen_last_projects(&ReopenLastProjects, window, cx);
        }
        // Else the welcome screen; only `window.startup = "continue"` opens the last folder (including SSH).
        if !continues {
            return self.say_where_unsaved_edits_are(cx);
        }
        let Some(last) = self.persist.recent.first().cloned() else { return };
        self.reopen(last.host, last.path, window, cx);
    }

    /// No folder opens by itself at this start: name the ones with unsaved text in backups, which comes back only with them.
    fn say_where_unsaved_edits_are(&mut self, cx: &mut Context<Self>) {
        const NAMED: usize = 3;
        if !cx.global::<Settings>().hot_exit {
            return;
        }
        let kept = self.persist.state.as_ref().and_then(|s| s.workspaces_with_backups().ok()).unwrap_or_default();
        let places: Vec<String> = kept
            .into_iter()
            // A folder that was deleted cannot be opened; one on a server is not asked for here.
            .filter(|(host, path)| host.is_some() || std::path::Path::new(path).exists())
            .map(|(host, path)| host.map_or_else(|| tilde(&path), |host| format!("{host}:{path}")))
            .collect();
        if places.is_empty() {
            return;
        }
        let more = if places.len() > NAMED { ", …" } else { "" };
        let named = places.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
        self.notify(
            NoticeSource::App,
            Notice::Info(crate::i18n::tf("Unsaved changes are kept for {}. They come back when you open the folder.", &[&format!("{named}{more}")]).into()),
        );
        cx.notify();
    }

    /// Opens a folder from an earlier session (this computer, or an SSH host: it connects, which may ask for a password).
    pub fn reopen(&mut self, host: Option<String>, path: String, window: &mut Window, cx: &mut Context<Self>) {
        match host {
            // A workspace file: its folders, order, names and settings come back from it.
            None if crate::workspace_file::is_workspace_file(&path) && std::path::Path::new(&path).is_file() => self.open_path(&path, window, cx),
            None if std::path::Path::new(&path).is_dir() => self.set_root(path, cx),
            // Folder deleted or moved: stay on the welcome screen and say why.
            None => {
                self.notify(NoticeSource::App, Notice::Info(crate::i18n::tf("{} no longer exists, so it was not reopened.", &[&tilde(&path)]).into()));
                cx.notify();
            }
            Some(alias) => {
                self.remote.pending_path = Some(path);
                self.connect(alias, window, cx);
            }
        }
    }

    /// Before exit: write backups and the session. If hot exit is off and there are dirty
    /// files, `false`: the caller should ask.
    pub fn prepare_quit(&mut self, cx: &mut App) -> bool {
        let hot_exit = cx.global::<Settings>().hot_exit;
        if !hot_exit && self.any_dirty(cx) {
            return false;
        }
        self.flush_backups(cx);
        self.persist_session(cx);
        // Hot exit only covers what it could actually write down (files outside the folders, no database, a full disk): ask for the rest.
        if self.has_unbacked_dirty(cx) {
            return false;
        }
        self.cancel_all_forwards();
        true
    }

    /// A dirty buffer whose current text is not in a backup: closing or switching away would lose it.
    pub(super) fn has_unbacked_dirty(&self, cx: &App) -> bool {
        self.all_editors().iter().any(|ed| {
            let e = ed.read(cx);
            e.is_dirty() && self.persist.backed_up.get(&e.path) != Some(&e.revision())
        })
    }
}

/// What a folder's session brings back; empty without `window.restoreSession`.
#[derive(Default)]
struct SavedFiles {
    tabs: Vec<state::Tab>,
    layout: Option<SavedEditorSession>,
    windows: Option<editor_windows_glue::SavedEditorWindows>,
    moved: Option<term_tabs_glue::restore::SavedTerminals>,
}

/// A single backup to be written.
struct BackupWrite {
    path: String,
    rel: String,
    revision: (u64, u64),
    bytes: Vec<u8>,
    base_hash: u64,
    blob: std::path::PathBuf,
}

struct BackupPlan {
    ws: i64,
    dir: std::path::PathBuf,
    writes: Vec<BackupWrite>,
    removals: Vec<(String, String)>,
    order: BlobOrder,
    generation: u64,
}

/// Keeps backup writes in order: each plan takes the next generation, and a blob is never replaced by an older
/// generation's text (the timer's write in the background can end after the one quitting or closing the folder makes at once).
#[derive(Clone, Default)]
pub(super) struct BlobOrder(Arc<BlobGenerations>);

#[derive(Default)]
struct BlobGenerations {
    last: std::sync::atomic::AtomicU64,
    /// Blob -> the generation whose text it holds. Locked only around a rename (never while data is written and synced), so
    /// the UI thread waits at most for one rename.
    written: std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, u64>>,
}

impl BlobOrder {
    fn next_generation(&self) -> u64 {
        self.0.last.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }

    fn written(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<std::path::PathBuf, u64>> {
        self.0.written.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Write `bytes` to `blob` unless a newer generation already has (`Ok(false)`). The data is written and synced to a
    /// temporary file first; the check and the rename are one locked step.
    fn write(&self, blob: &std::path::Path, bytes: &[u8], generation: u64) -> std::io::Result<bool> {
        use std::io::Write;
        let dir = blob.parent().unwrap_or(std::path::Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        let mut written = self.written();
        if written.get(blob).is_some_and(|&newest| newest > generation) {
            return Ok(false);
        }
        staged.persist(blob).map_err(|e| e.error)?;
        written.insert(blob.to_path_buf(), generation);
        Ok(true)
    }

    /// Delete `blob` if `generation` wrote the text it holds now.
    fn remove_if_newest(&self, blob: &std::path::Path, generation: u64) {
        if self.written().get(blob) == Some(&generation) {
            let _ = std::fs::remove_file(blob);
        }
    }
}

/// Write blobs atomically (a partial backup must not overwrite the real one); success info for each (`false` also when
/// a newer backup of the file was written meanwhile).
fn write_blobs(dir: &std::path::Path, writes: Vec<BackupWrite>, order: &BlobOrder, generation: u64) -> Vec<(BackupWrite, bool)> {
    writes
        .into_iter()
        .map(|w| {
            let ok = std::fs::create_dir_all(dir).and_then(|_| order.write(&w.blob, &w.bytes, generation)).unwrap_or(false);
            (w, ok)
        })
        .collect()
}

#[cfg(test)]
#[path = "workbench_session_tests.rs"]
mod tests;

#[path = "workbench_session_fallback.rs"]
pub(super) mod fallback;
