//! Remote "Open Folder": path input with a live subfolder list (like VS Code).
//! After connecting this picker opens instead of the home directory; ⌘O does the same on a remote host.

use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, Context, Window};

use super::project_rail::rail_recent::parent_shown;
use super::{Notice, NoticeSource, Overlay, OverlayKind, Workbench};
use crate::picker::{DirRecents, Pick, PickItem, Picker, RecentDir, Source as PickSource};
use crate::ui;
use host::Host;

/// At most this many folders are shown in the list.
const MAX_DIRS: usize = 200;

/// Per SSH host, the parent of the folder last opened there: the next folder picker on that host starts there (the siblings
/// of the folder opened are one step away).
#[derive(Default)]
struct LastBrowsed(std::collections::HashMap<String, String>);
impl gpui::Global for LastBrowsed {}

/// Where a folder picker on `alias` starts: the folder last browsed there, else the parent of `root` (the folder open now), else
/// `home`; always ending in "/".
pub fn picker_start(last: Option<&str>, root: Option<&str>, home: &str) -> String {
    let parent = root.map(|r| r.trim_end_matches('/')).and_then(|r| r.rsplit_once('/')).map(|(up, _)| if up.is_empty() { "/" } else { up });
    let start = last.or(parent).unwrap_or(home);
    format!("{}/", start.trim_end_matches('/'))
}

/// Split the typed path into (dir, prefix): dir ends with "/", prefix is the last segment.
/// "~" is the home directory; a relative path is relative to home.
pub fn split_query(query: &str, home: &str) -> (String, String) {
    // Interpret paths according to the host, independently of the editor's OS.
    let (normalized_home, normalized_query);
    let (home, query) = if ui::windows_path(home) {
        normalized_home = home.replace('\\', "/");
        normalized_query = query.replace('\\', "/");
        if ui::windows_path(&normalized_query) {
            let (dir, rest) = normalized_query.rsplit_once('/').unwrap();
            return (format!("{dir}/"), rest.to_string());
        }
        (normalized_home.as_str(), normalized_query.as_str())
    } else {
        (home, query)
    };
    let home = home.trim_end_matches('/');
    let q = match query.strip_prefix('~') {
        Some("") => format!("{home}/"),
        Some(rest) if rest.starts_with('/') => format!("{home}{rest}"),
        _ if !query.starts_with('/') => format!("{home}/{query}"),
        _ => query.to_string(),
    };
    match q.rfind('/') {
        Some(i) => (q[..=i].to_string(), q[i + 1..].to_string()),
        None => (format!("{home}/"), q),
    }
}

/// Normal path of the folder to open: "~" is expanded, a relative path is joined to home,
/// the trailing "/" is dropped (except for the root).
pub fn normalize(query: &str, home: &str) -> String {
    let (dir, rest) = split_query(query.trim(), home);
    let joined = format!("{dir}{rest}");
    if ui::windows_path(home) && ui::windows_path(&joined) && joined.len() == 3 {
        return joined;
    }
    let trimmed = joined.trim_end_matches('/');
    if trimmed.is_empty() { "/".to_string() } else { trimmed.to_string() }
}

/// Folders in `dir` that start with `partial` (case-insensitive, the Turkish dotted and dotless i as i; hidden
/// folders when requested or when the prefix starts with "."), sorted by name.
pub fn subdirs(host: &dyn Host, dir: &str, partial: &str, hidden: bool) -> Result<Vec<String>, String> {
    let entries = host.read_dir(dir).map_err(|e| e.to_string())?;
    // Folded as the explorer's filter folds names, so "ist" finds "İstanbul" and "iz" finds "ızgara".
    let p = crate::tree::matching::folded(partial);
    let mut names: Vec<String> = entries
        .into_iter()
        .filter(|e| e.is_dir())
        .map(|e| e.name)
        .filter(|n| (hidden || !n.starts_with('.') || p.starts_with('.')) && crate::tree::matching::folded(n).starts_with(&p))
        .collect();
    names.sort_by_cached_key(|n| crate::tree::matching::folded(n));
    names.truncate(MAX_DIRS);
    Ok(names)
}

impl Workbench {
    /// Open the folder picker (remote host). Start path: the open folder, else home.
    pub(crate) fn open_remote_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_remote_folder(false, window, cx);
    }

    /// The host this window is on was chosen again to connect to (or *Open Folder on <host>…*): the folder picked opens as a
    /// project of its own next to this one, on the same host over the same connection.
    pub(super) fn open_remote_folder_as_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_remote_folder(true, window, cx);
    }

    /// "Open Folder on <host>…" (the projects list's "+" and an SSH project's menu, *Remote: Open Folder on This SSH Host…*):
    /// the folder picker on this project's host, no host to choose and no new connection; the folder chosen opens as a project
    /// of its own in this window's list.
    pub(super) fn open_folder_on_host(&mut self, _: &super::OpenFolderOnHost, window: &mut Window, cx: &mut Context<Self>) {
        if self.host_alias().is_none() {
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("This project is not on a connected SSH host.").into()));
            return cx.notify();
        }
        self.open_remote_folder_as_project(window, cx);
    }

    fn pick_remote_folder(&mut self, new_project: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking() {
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let last = self.conn_alias().and_then(|alias| cx.try_global::<LastBrowsed>().and_then(|l| l.0.get(&alias).cloned()));
        let start = picker_start(last.as_deref(), self.root(cx).as_deref(), &self.remote.host.info().home);
        let message = crate::i18n::tf("Open a folder on {}", &[&self.remote.host.label()]);
        // A folder for a project of its own (*Open Folder on <host>…* from a project that holds one): the host's recent folders
        // come first. A window without a folder opens the one picked in itself, but a recent opens as a project of its own
        // (`open_recent`), so none are offered there.
        let recents = match self.conn_alias().filter(|_| new_project && self.root(cx).is_some()) {
            Some(alias) => self.host_recent_folders(&alias, window, cx),
            None => Vec::new(),
        };
        let offered = Self::recent_dirs(&recents, &start);
        let pins = self.remote_pins();
        let many = new_project && self.root(cx).is_some();
        let picker = cx.new(|cx| {
            let picker = Picker::new(
                vec![PickSource::Dirs { items: Vec::new(), status: crate::i18n::t("Loading…").into() }],
                crate::i18n::t("Path of the folder (~ is your home folder)"),
                &start,
                None,
                cx,
            )
            .with_message(message)
            .with_browser(pins, many);
            match offered {
                Some(offered) => picker.with_dir_recents(offered),
                None => picker,
            }
        });
        let recents = recents.into_iter().map(|(r, _)| r).collect();
        self.show_overlay(picker, OverlayKind::RemoteFolder { dir: String::new(), names: Vec::new(), new_project, recents }, window, cx);
        self.list_remote_dirs(start, cx);
    }

    /// The picker's *Recent on <host>* rows (none when the host has no recent folder): the name, its parent and how long ago it
    /// was opened, and whether it is open now.
    fn recent_dirs(recents: &[(state::RecentWorkspace, bool)], start: &str) -> Option<DirRecents> {
        let (first, _) = recents.first()?;
        let alias = first.host.clone().unwrap_or_default();
        let now = state::now_ms();
        let items = recents
            .iter()
            .map(|(r, open)| RecentDir {
                item: PickItem {
                    label: ui::file_name(&r.path).to_string().into(),
                    detail: Some(format!("{} · {}", parent_shown(&r.path, &str::to_string), super::projects::ago(now, r.last_opened_at)).into()),
                    keys: None,
                },
                tag: open.then(|| crate::i18n::t("open").into()),
            })
            .collect();
        Some(DirRecents {
            query: start.to_string(),
            title: crate::i18n::tf("Recent on {}", &[&alias]).into(),
            list_title: crate::i18n::tf("In {}", &[&start]).into(),
            items,
        })
    }

    fn remote_pins(&self) -> Vec<String> {
        let Some(alias) = self.conn_alias() else { return Vec::new() };
        self.persist
            .state
            .as_ref()
            .map(|s| s.pinned_workspaces())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(host, path)| (host.as_deref() == Some(&alias) && !crate::workspace_file::is_workspace_file(&path)).then_some(path))
            .collect()
    }

    /// List the typed path's subfolders after a 100 ms pause, not per keystroke;
    /// a new query drops the old one.
    pub(super) fn list_remote_dirs(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(Overlay { picker, kind: OverlayKind::RemoteFolder { names, .. }, .. }) = &mut self.overlay else { return };
        names.clear();
        let (dir, partial) = split_query(&query, &self.remote.host.info().home);
        let hidden = picker.update(cx, |p, cx| p.listing(dir.clone(), cx));
        let picker = picker.downgrade();
        let host: Arc<dyn Host> = self.remote.host.clone();
        self.folder_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let typed_partial = !partial.is_empty();
            let d = dir.clone();
            let found = cx.background_executor().spawn(async move { subdirs(host.as_ref(), &d, &partial, hidden) }).await;
            this.update(cx, |this, cx| {
                let Some(Overlay { kind: OverlayKind::RemoteFolder { dir: shown, names, .. }, picker: current, .. }) = &mut this.overlay else { return };
                if current.downgrade() != picker || current.read(cx).query() != query {
                    return;
                }
                let readable = found.is_ok();
                let (list, status) = match found {
                    Ok(list) if list.is_empty() => (list, crate::i18n::t("No matching folders").to_string()),
                    Ok(list) => (list, String::new()),
                    Err(e) => (Vec::new(), crate::i18n::tf("Can't read {0}: {1}", &[&dir, &e])),
                };
                *shown = dir;
                *names = list.clone();
                let items = list.into_iter().map(|n| PickItem { label: format!("{n}/").into(), detail: None, keys: None }).collect();
                current.update(cx, |p, cx| {
                    p.listed(readable);
                    p.set_dirs(items, status, typed_partial, cx)
                });
            })
            .ok();
        }));
    }

    /// Picker events. `true`: handled.
    pub(super) fn on_folder_event(&mut self, event: &crate::picker::PickerEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use crate::picker::PickerEvent;
        let Some(Overlay { kind: OverlayKind::RemoteFolder { dir, names, new_project, recents }, picker, .. }) = &self.overlay else { return false };
        match event {
            PickerEvent::PinDirectory(path, pin) => {
                let picker = picker.clone();
                if let (Some(store), Some(alias)) = (&self.persist.state, self.conn_alias()) {
                    match store.set_workspace_pinned(Some(&alias), path, *pin) {
                        Ok(()) => {
                            self.reload_recent(cx);
                            let pins = self.remote_pins();
                            picker.update(cx, |p, cx| p.update_pins(pins, cx));
                        }
                        Err(e) => picker.update(cx, |p, cx| p.set_query_message(&crate::i18n::tf("Could not save: {}", &[&e]), cx)),
                    }
                }
            }
            PickerEvent::Confirm(Pick::Input) if picker.read(cx).naming_folder() => {
                let Some(path) = picker.update(cx, |p, cx| p.start_create(cx)) else { return true };
                let picker = picker.downgrade();
                let host = self.remote.host.clone();
                let target = host.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { target.create_dir(&path).map_err(|e| crate::i18n::tf("Could not create {0}: {1}", &[&path, &e])).map(|()| path) })
                        .await;
                    this.update(cx, |this, cx| {
                        if Arc::ptr_eq(&this.remote.host, &host)
                            && let Some(ov) = &this.overlay
                            && ov.picker.downgrade() == picker
                        {
                            ov.picker.update(cx, |p, cx| p.finish_create(result, cx));
                        }
                    })
                    .ok();
                })
                .detach();
            }
            PickerEvent::ConfirmMany(indices) if *new_project => {
                let paths: Vec<_> = indices.iter().filter_map(|i| names.get(*i)).map(|name| format!("{dir}{name}")).collect();
                if !paths.is_empty() {
                    self.open_remote_batch(paths, window, cx);
                }
            }
            PickerEvent::Query(q) => {
                let q = q.clone();
                self.list_remote_dirs(q, cx);
            }
            // Tab completes the typed path with the subfolder under the cursor: the path becomes "dir/name/" and the list refreshes.
            PickerEvent::Complete(Pick::Item { index, .. }) => {
                if let Some(name) = names.get(*index) {
                    let next = format!("{dir}{name}/");
                    picker.clone().update(cx, |p, cx| p.set_query(next, cx));
                }
            }
            // A subfolder picked (Enter or a click): after a partial name ("/mess-apps/er") it is the folder meant, and opens;
            // at a folder's end ("/mess-apps/") it is descended into, as Tab does.
            PickerEvent::Confirm(Pick::Item { index, .. }) => {
                let Some(name) = names.get(*index).cloned() else { return true };
                let (dir, new_project) = (dir.clone(), *new_project);
                let home = self.remote.host.info().home.clone();
                if split_query(picker.read(cx).query(), &home).1.is_empty() {
                    picker.clone().update(cx, |p, cx| p.set_query(format!("{dir}{name}/"), cx));
                } else {
                    self.open_picked(format!("{dir}{name}"), new_project, window, cx);
                }
            }
            // A recent folder: the way the switcher opens one (shown where it is if open, else a project of its own).
            PickerEvent::Confirm(Pick::Recent(index)) => {
                let Some(recent) = recents.get(*index).cloned() else { return true };
                self.remember_browsed(&recent.path, cx);
                self.chrome.rail.opened_by = None;
                self.close_overlay(window, cx);
                self.open_recent(recent, window, cx);
            }
            PickerEvent::Confirm(Pick::Input) => {
                let (typed, new_project) = (picker.read(cx).query().to_string(), *new_project);
                self.open_picked(typed, new_project, window, cx);
            }
            PickerEvent::Dismiss if picker.update(cx, |p, cx| p.cancel_name(cx)) => {}
            PickerEvent::Dismiss => {
                self.close_overlay(window, cx);
                // A new project window closed before it had a folder: back to the project it came from.
                self.give_up_new_project(None, window, cx);
            }
            _ => {}
        }
        true
    }

    fn open_remote_batch(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(alias) = self.host_alias() else { return };
        let all = self.all_projects(window, cx);
        let additional = paths.iter().filter(|path| !all.iter().any(|p| p.key.as_ref().is_some_and(|(h, r)| h.as_ref() == Some(&alias) && r == *path))).count();
        if self.rail_projects(window, cx).len() + additional > super::project_rail::MAX_PROJECTS {
            return self.list_is_full(cx);
        }
        let host = self.remote.host.clone();
        let reader = host.clone();
        let Some(picker) = self.overlay.as_ref().map(|o| o.picker.downgrade()) else { return };
        self.folder_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    for path in &paths {
                        reader.read_dir(path).map_err(|e| crate::i18n::tf("Can't open {0}: {1}", &[path, &e]))?;
                    }
                    Ok::<_, String>(paths)
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&host, &this.remote.host) || !this.connected_to(&alias) || this.overlay.as_ref().is_none_or(|o| o.picker.downgrade() != picker)
                {
                    return;
                }
                match result {
                    Ok(paths) => {
                        this.close_overlay(window, cx);
                        for path in paths {
                            this.remember_browsed(&path, cx);
                            this.open_remote_project(path, window, cx);
                        }
                    }
                    Err(e) => {
                        picker.update(cx, |p, cx| p.set_query_message(&e, cx)).ok();
                    }
                }
            })
            .ok();
        }));
    }

    /// Open `path` from the picker: the next picker on this host starts at its parent (its siblings one step away).
    fn open_picked(&mut self, path: String, new_project: bool, window: &mut Window, cx: &mut Context<Self>) {
        let full = normalize(&path, &self.remote.host.info().home);
        self.remember_browsed(&full, cx);
        self.chrome.rail.opened_by = None;
        self.close_overlay(window, cx);
        self.open_remote_path(path, new_project, window, cx);
    }

    /// The next folder picker on this host starts at the parent of `full`, the folder opened (its siblings one step away).
    fn remember_browsed(&mut self, full: &str, cx: &mut Context<Self>) {
        let parent = full.rsplit_once('/').map(|(up, _)| if up.is_empty() { "/".to_string() } else { up.to_string() });
        if let (Some(alias), Some(parent)) = (self.conn_alias(), parent) {
            cx.default_global::<LastBrowsed>().0.insert(alias, parent);
        }
    }

    /// Validate the typed path (is it a folder, is it readable) and make it the root.
    fn open_remote_path(&mut self, typed: String, new_project: bool, window: &mut Window, cx: &mut Context<Self>) {
        let host: Arc<dyn Host> = self.remote.host.clone();
        let path = normalize(&typed, &host.info().home);
        let p = path.clone();
        let reader = host.clone();
        self.folder_task = Some(cx.spawn_in(window, async move |this, cx| {
            let check = cx.background_executor().spawn(async move { reader.read_dir(&p).map(|_| ()).map_err(|e| e.to_string()) }).await;
            this.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&host, &this.remote.host) {
                    return;
                }
                match check {
                    Ok(()) if new_project && this.root(cx).is_some() => this.open_remote_project(path, window, cx),
                    Ok(()) => this.set_root(path, cx),
                    Err(e) => {
                        this.notify(NoticeSource::App, Notice::Error(crate::i18n::tf("Can't open {0}: {1}", &[&path, &e]).into()));
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }

    /// `path` on this window's host as a project of its own: the project that holds it comes forward, else a new one connects to
    /// the host for it (with its own terminal session), and this project stays as it is.
    fn open_remote_project(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(alias) = self.folder_alias() else { return self.set_root(path, cx) };
        let key = Some((Some(alias.clone()), path.clone()));
        // Open anywhere already (this list or another window's): shown where it is, never opened twice.
        if let Some(project) = self.all_projects(window, cx).into_iter().find(|p| p.key == key) {
            return self.switch_to_project(project.id, window, cx);
        }
        self.open_as_new_project(window, cx, move |wb, window, cx| {
            wb.remote.pending_path = Some(path);
            // With a shell once it is connected, as a folder from the list's "+" has.
            wb.remote.docker.monitor.browser.terminal_target = Some(alias.clone());
            wb.connect(alias, window, cx);
        });
    }
}

impl Workbench {
    /// "File: Open Workspace from File…"
    pub(super) fn pick_workspace_file(&mut self, _: &super::OpenWorkspaceFile, _: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::t("Open").to_string().into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path = path.to_string_lossy().into_owned();
                let handle = this.update(cx, |t, _| t.window_handle).ok();
                if let Some(h) = handle {
                    cx.update_window(h, |_, window, cx| {
                        // The dialog lists this computer's files: an SSH window hands them to a local window.
                        this.update(
                            cx,
                            |t, cx| if t.remote.host.is_remote() { t.open_external_file(&path, window, cx) } else { t.open_path(&path, window, cx) },
                        )
                        .ok();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// "File: Add Folder in New Window…": open another folder alongside, in a separate window.
    pub(super) fn add_folder_in_new_window(&mut self, _: &super::AddFolderInNewWindow, _: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(crate::i18n::t("Open").to_string().into()),
        });
        cx.spawn(async move |_this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                cx.update(|cx| {
                    for p in paths {
                        let p = p.to_string_lossy().into_owned();
                        // A folder open already is shown where it is, never opened twice.
                        let dir = std::fs::canonicalize(&p).map(|d| d.to_string_lossy().into_owned()).unwrap_or_else(|_| p.clone());
                        let open =
                            cx.windows().into_iter().filter_map(|w| w.downcast::<super::Workbench>()).find(|w| {
                                w.read(cx).is_ok_and(|wb| wb.workspace_key(cx).is_some_and(|(host, path)| host.is_none() && (path == dir || path == p)))
                            });
                        if let Some(open) = open {
                            super::show_project(open.window_id(), cx);
                        } else if let Some(w) = crate::open_project_window(cx, crate::NewWindow::Apart) {
                            w.update(cx, |wb, window, cx| wb.open_path(&p, window, cx)).ok();
                        }
                    }
                })
                .ok();
            }
        })
        .detach();
    }
}

/// At most this many additional folders.
pub(super) const MAX_EXTRA_ROOTS: usize = 32;

impl Workbench {
    /// Explorer trees: the first root and additional folders.
    pub(super) fn all_trees(&self) -> Vec<gpui::Entity<crate::tree::FileTree>> {
        std::iter::once(self.roots.primary.clone()).chain(self.roots.extra_trees.iter().cloned()).collect()
    }

    /// All roots of the workspace: the first and the added ones.
    pub fn all_roots(&self, cx: &gpui::App) -> Vec<String> {
        self.root(cx).into_iter().chain(self.roots.extra_roots.iter().cloned()).collect()
    }

    /// The root containing the file (the longest match for nested roots).
    pub fn root_of(&self, path: &str, cx: &gpui::App) -> Option<String> {
        self.all_roots(cx)
            .into_iter()
            .chain(self.roots.pending_extra_roots.iter().cloned())
            .filter(|r| path == r || path.starts_with(&format!("{}/", r.trim_end_matches('/'))))
            .max_by_key(|r| r.len())
    }

    /// Give the path as relative to its root (works for additional folders too).
    pub fn rel_in_roots(&self, path: &str, cx: &gpui::App) -> Option<String> {
        let root = self.root_of(path, cx)?;
        path.strip_prefix(&format!("{}/", root.trim_end_matches('/'))).map(str::to_string)
    }

    /// Go to file pick: `folder › path` resolves to the additional folder, a plain path to the first root.
    pub(super) fn palette_path(&self, root: &str, rel: &str) -> String {
        if let Some((label, inner)) = rel.split_once(super::ROOT_SEP)
            && let Some(extra) = self.roots.extra_roots.iter().find(|e| ui::file_name(e) == label)
        {
            return ui::join(extra, inner);
        }
        ui::join(root, rel)
    }

    /// Target for a new file/folder: the tree with a selection; if several, the one at the active file's root comes first.
    pub(super) fn target_dir_any(&self, cx: &gpui::App) -> Option<String> {
        let active = self.active_root(cx);
        let mut trees = self.all_trees();
        trees.sort_by_key(|t| t.read(cx).root().map(str::to_string) != active);
        trees.iter().find_map(|t| t.read(cx).target_dir())
    }

    /// The path's explorer tree (else the first).
    pub(super) fn tree_for(&self, path: &str, cx: &gpui::App) -> gpui::Entity<crate::tree::FileTree> {
        let root = self.root_of(path, cx);
        self.all_trees().into_iter().find(|t| t.read(cx).root() == root.as_deref()).unwrap_or_else(|| self.roots.primary.clone())
    }

    /// The active file's root (else the first root): tasks, tests and debugging run from there.
    pub fn active_root(&self, cx: &gpui::App) -> Option<String> {
        self.active_editor().and_then(|e| self.root_of(&e.read(cx).path, cx)).or_else(|| self.root(cx))
    }

    /// Reload the path in every tree that has it loaded; `false` if none did.
    pub(super) fn reload_in_trees(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let mut any = false;
        for t in self.all_trees() {
            if t.read(cx).is_loaded_dir(path) {
                t.update(cx, |t, cx| t.reload(path, cx));
                any = true;
            }
        }
        any
    }

    /// Reveal the active file in its own root's tree (the others are left alone).
    pub(super) fn reveal_in_trees(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root_of(path, cx) else { return };
        for t in self.all_trees() {
            if t.read(cx).root() == Some(root.as_str()) {
                t.update(cx, |t, cx| t.reveal(path, cx));
            }
        }
    }

    /// Add the folder to the workspace without checking it exists (out-of-bounds entries and duplicates are dropped).
    pub fn add_workspace_folder_now(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path = if self.remote.host.is_remote() { path } else { ui::local_path(std::path::Path::new(&path)) };
        let path = path.trim_end_matches('/').to_string();
        let refuse = |this: &mut Self, why: String, cx: &mut Context<Self>| {
            this.notify(NoticeSource::App, Notice::Info(why.into()));
            cx.notify();
            false
        };
        if self.root(cx).is_none() {
            return refuse(self, crate::i18n::t("Open a folder first; folders are added to it.").into(), cx);
        }
        if self.all_roots(cx).iter().any(|r| r.trim_end_matches('/') == path) {
            return refuse(self, crate::i18n::tf("{} is already in the workspace.", &[&ui::file_name(&path)]), cx);
        }
        if self.roots.extra_roots.len() >= MAX_EXTRA_ROOTS {
            return refuse(self, crate::i18n::tf("At most {} extra folders fit in one workspace.", &[&MAX_EXTRA_ROOTS]), cx);
        }
        let host = self.remote.host.clone();
        let tree = cx.new(|cx| crate::tree::FileTree::new(host.clone(), cx));
        let settings = cx.global::<crate::settings::Settings>();
        let view = crate::tree::ViewOptions::from_settings(settings);
        tree.update(cx, |t, cx| {
            t.set_options(view, cx);
            t.set_root(host, Some(path.clone()), cx);
        });
        self._subs.push(cx.subscribe_in(&tree, window, |this, _, event: &crate::tree::TreeEvent, window, cx| this.on_tree_event(event, window, cx)));
        self.roots.pending_extra_roots.retain(|p| *p != path);
        self.load_folder_settings(path.clone(), cx);
        self.roots.extra_roots.push(path);
        self.roots.extra_trees.push(tree);
        self.roots.file_index = None;
        self.persist_extra_roots();
        self.sync_search_roots(cx);
        self.refresh_git(0, cx);
        self.workspace_folder_added(cx);
        self.discover_repos(cx);
        cx.notify();
        true
    }

    pub fn remove_workspace_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.roots.extra_roots.iter().position(|r| r == path) {
            self.roots.extra_roots.remove(i);
            self.roots.extra_trees.remove(i);
            self.roots.file_index = None;
            self.persist_extra_roots();
            self.sync_search_roots(cx);
            self.vcs.tree_marks.remove(path);
            self.cfg.folders.remove(path);
            self.cfg.folder_texts.remove(path);
            self.apply_folder_settings(cx);
            self.workspace_folder_removed(path, cx);
            // Source Control was on this folder or on a repository inside it.
            let inside = |p: &str| p == path || p.starts_with(&format!("{}/", path.trim_end_matches('/')));
            if self.vcs.scm_root.as_deref().is_some_and(inside) {
                self.vcs.scm_root = None;
                self.refresh_git(0, cx);
            }
            self.discover_repos(cx);

            // The closed folder's language servers and diagnostics must not linger.
            self.lsp.diagnostics.retain(|p, _| !p.starts_with(&format!("{}/", path.trim_end_matches('/'))));
            cx.notify();
        }
    }

    /// Read the additional folder's settings files (in the background), parse them and apply to that folder's open files.
    pub(super) fn load_folder_settings(&mut self, root: String, cx: &mut Context<Self>) {
        let (host, paths) = (self.remote.host.clone(), super::folder_settings_paths(&root));
        let task = cx.background_executor().spawn(async move {
            paths.iter().filter_map(|p| Some((p.clone(), String::from_utf8_lossy(&host.read(p).ok()?.0).into_owned()))).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let texts = task.await;
            this.update(cx, |this, cx| {
                if !this.roots.extra_roots.contains(&root) && !this.roots.pending_extra_roots.contains(&root) {
                    return;
                }
                let before = this.added_folder_warnings();
                this.cfg.folder_texts.insert(root, texts);
                // Given (or taken back) with the other settings warnings, by reading the settings again.
                this.cfg.dirty |= this.added_folder_warnings() != before;
                this.resolve_folder_settings(cx);
            })
            .ok();
        })
        .detach();
    }

    /// What is wrong in the language blocks of the extra folders' settings files, each named with its folder.
    pub(super) fn added_folder_warnings(&self) -> Vec<String> {
        let roots = self.roots.extra_roots.iter().chain(&self.roots.pending_extra_roots);
        let files = roots.filter_map(|root| Some((root, self.cfg.folder_texts.get(root)?)));
        files
            .flat_map(|(root, texts)| texts.iter().map(move |file| (root, file)))
            .flat_map(|(root, (path, text))| {
                let name = format!("{}{}", ui::file_name(root), path.strip_prefix(root.as_str()).unwrap_or(path));
                // `.vscode` files are shared with other programs, which know other languages and settings.
                crate::settings::language_warnings(&name, text, !path.ends_with(".vscode/settings.json"))
            })
            .collect()
    }

    /// Settings of every extra folder from its files, the workspace file and the user file (user < workspace < folder),
    /// applied to that folder's open files.
    pub(super) fn resolve_folder_settings(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace_settings().map(|(_, s)| s);
        self.cfg.folder_texts.retain(|root, _| self.roots.extra_roots.contains(root) || self.roots.pending_extra_roots.contains(root));
        self.cfg.folders.clear();
        for (root, texts) in &self.cfg.folder_texts {
            let layers: Vec<&str> = texts.iter().map(|(_, text)| text.as_str()).collect();
            // Without a user settings file (tests), unset values fall back to the global settings as before.
            let resolved = match (&self.cfg.user_text, self.cfg.dir.is_some()) {
                (user, true) => crate::folder_settings::FolderSettings::resolve(user.as_deref().unwrap_or("{}"), workspace.as_deref(), &layers),
                (_, false) => crate::folder_settings::FolderSettings::parse(&workspace.iter().map(String::as_str).chain(layers).collect::<Vec<_>>()),
            };
            if !resolved.is_empty() {
                self.cfg.folders.insert(root.clone(), Arc::new(resolved));
            }
        }
        self.apply_folder_settings(cx);
    }

    /// Give each open editor its own folder's settings (none for those in the first folder and folderless ones).
    pub(super) fn apply_folder_settings(&mut self, cx: &mut Context<Self>) {
        for ed in self.all_editors() {
            self.apply_folder_settings_to(&ed, cx);
        }
    }

    pub(super) fn apply_folder_settings_to(&mut self, ed: &gpui::Entity<crate::editor::EditorView>, cx: &mut Context<Self>) {
        let path = ed.read(cx).path.clone();
        let primary = self.root(cx);
        let folder = self.root_of(&path, cx).filter(|r| Some(r) != primary.as_ref()).and_then(|r| self.cfg.folders.get(&r).cloned());
        ed.update(cx, |e, cx| e.set_folder_settings(folder, cx));
    }

    pub(super) fn sync_search_roots(&mut self, cx: &mut Context<Self>) {
        let roots = self.roots.extra_roots.clone();
        self.search.update(cx, |s, cx| s.set_extra_roots(roots, cx));
        self.sync_search_editors(cx);
    }

    /// The folder's own list of extra folders. A workspace file's folders are not written into it: they come back from
    /// the file, and opening the folder alone keeps its own list.
    pub(super) fn persist_extra_roots(&self) {
        if self.roots.workspace.is_some() {
            return;
        }
        if let (Some(ws), Some(s)) = (self.persist.workspace_id, &self.persist.state)
            && let Err(e) = s.set(&format!("folders:{ws}"), &self.roots.extra_roots.join("\n"))
        {
            self.persist_failed(super::notifications_glue::failures::Area::ExtraFolders, &e);
        }
    }

    /// Restore the folder's own additional folders from the previous session (deferred because it needs a window). A
    /// workspace file is never attached here: it comes back only when it is opened (Recents, a restart).
    pub(super) fn restore_extra_roots(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(s)) = (self.persist.workspace_id, &self.persist.state) else { return };
        let folders: Vec<String> =
            s.get(&format!("folders:{ws}")).map(|text| text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default();
        if folders.is_empty() {
            return;
        }
        self.roots.pending_extra_roots = folders.clone();
        self.persist.pending_restore_workspace = Some(ws);
        let (handle, host) = (self.window_handle, self.remote.host.clone());
        cx.spawn(async move |this, cx| {
            // Deleted folders are dropped silently.
            let alive = cx.background_executor().spawn(async move { folders.into_iter().filter(|f| host.stat(f).is_ok()).collect::<Vec<_>>() }).await;
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    // Opening a workspace file meanwhile decides the folders instead.
                    if this.persist.pending_restore_workspace != Some(ws) {
                        return;
                    }
                    this.persist.pending_restore_workspace = None;
                    for f in alive {
                        this.add_workspace_folder_now(f, window, cx);
                    }
                    this.roots.pending_extra_roots.clear();
                })
                .ok();
            })
            .ok();
        })
        .detach();
    }

    #[cfg(test)]
    pub fn extra_tree_rows_for_test(&self, i: usize, cx: &gpui::App) -> Vec<String> {
        self.roots.extra_trees.get(i).map(|t| t.read(cx).row_names()).unwrap_or_default()
    }

    /// Go to file list (tests): empty if there is no cache.
    #[cfg(test)]
    pub fn palette_path_for_test(&self, root: &str, rel: &str) -> String {
        self.palette_path(root, rel)
    }

    #[cfg(test)]
    pub fn editor_for_path_for_test(&self, path: &str, cx: &gpui::App) -> Option<gpui::Entity<crate::editor::EditorView>> {
        self.all_editors().into_iter().find(|e| e.read(cx).path == path)
    }

    #[cfg(test)]
    pub fn load_folder_settings_for_test(&mut self, root: String, cx: &mut Context<Self>) {
        self.load_folder_settings(root, cx);
    }

    #[cfg(test)]
    pub fn folder_settings_for_test(&self, root: &str) -> Option<crate::folder_settings::FolderSettings> {
        self.cfg.folders.get(root).map(|f| (**f).clone())
    }

    #[cfg(test)]
    pub fn extra_roots_for_test(&self) -> Vec<String> {
        self.roots.extra_roots.clone()
    }

    /// "File: Add Folder to Workspace…"
    pub(super) fn add_folder_to_workspace(&mut self, _: &super::AddFolderToWorkspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.root(cx).is_none() {
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Open a folder first; folders are added to it.").into()));
            cx.notify();
            return;
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(crate::i18n::t("Add").to_string().into()),
        });
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                cx.update_window(handle, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        for p in paths {
                            let p = ui::local_path(&std::fs::canonicalize(&p).unwrap_or(p));
                            this.add_workspace_folder_now(p, window, cx);
                        }
                    })
                    .ok();
                })
                .ok();
            }
        })
        .detach();
    }

    /// "File: Remove Folder from Workspace…"
    pub(super) fn show_remove_folder(&mut self, _: &super::RemoveFolderFromWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.extra_roots.is_empty() {
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("The workspace has no extra folders.").into()));
            cx.notify();
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let items = self
            .roots
            .extra_roots
            .iter()
            .map(|r| PickItem { label: ui::file_name(r).to_string().into(), detail: Some(r.clone().into()), keys: None })
            .collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Remove folder from workspace"), "", None, cx));
        self.show_overlay(picker, OverlayKind::RemoveFolder(self.roots.extra_roots.clone()), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_splits_into_directory_and_prefix() {
        assert_eq!(split_query("D:/work/sub", r"C:\Users\Ada"), ("D:/work/".into(), "sub".into()));
        assert_eq!(normalize(r"~\work", r"C:\Users\Ada"), "C:/Users/Ada/work");
        assert_eq!(normalize("D:/", "C:/Users/Ada"), "D:/");
        assert_eq!(normalize("D:/work", "/home/ada"), "/home/ada/D:/work");
        let home = "/home/ada";
        assert_eq!(split_query("/srv/app/sr", home), ("/srv/app/".into(), "sr".into()));
        assert_eq!(split_query("/srv/app/", home), ("/srv/app/".into(), String::new()));
        assert_eq!(split_query("/", home), ("/".into(), String::new()));
        assert_eq!(split_query("~", home), ("/home/ada/".into(), String::new()));
        assert_eq!(split_query("~/pro", home), ("/home/ada/".into(), "pro".into()));
        assert_eq!(split_query("~/a/b", "/home/ada/"), ("/home/ada/a/".into(), "b".into()));
        assert_eq!(split_query("work/sub", home), ("/home/ada/work/".into(), "sub".into()));
        assert_eq!(split_query("work", home), ("/home/ada/".into(), "work".into()));
    }

    #[test]
    fn typed_path_is_normalized() {
        let home = "/home/ada";
        assert_eq!(normalize("/srv/app/", home), "/srv/app");
        assert_eq!(normalize("  /srv/app  ", home), "/srv/app");
        assert_eq!(normalize("/", home), "/");
        assert_eq!(normalize("~", home), "/home/ada");
        assert_eq!(normalize("~/code/", home), "/home/ada/code");
        assert_eq!(normalize("code/sub/", home), "/home/ada/code/sub");
        assert_eq!(normalize("code", home), "/home/ada/code");
    }

    #[test]
    fn lists_matching_folders_only() {
        let dir = crate::test_tmp::root().join("folders");
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["Alpha", "alps", "beta", ".hidden"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("alpha.txt"), "").unwrap();
        let host = host::local();
        let d = format!("{}/", dir.display());
        assert_eq!(subdirs(&host, &d, "", false).unwrap(), ["Alpha", "alps", "beta"], "no files or hidden folders");
        assert_eq!(subdirs(&host, &d, "AL", false).unwrap(), ["Alpha", "alps"], "case-insensitive");
        assert_eq!(subdirs(&host, &d, "", true).unwrap(), [".hidden", "Alpha", "alps", "beta"]);
        assert_eq!(subdirs(&host, &d, ".", false).unwrap(), [".hidden"], "a dot shows hidden folders");
        assert!(subdirs(&host, &format!("{d}missing/"), "", false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Typed letters match a folder name as the Turkish alphabet has them: "ist" finds "İstanbul", "IZ" finds "ızgara".
    #[test]
    fn folder_names_match_the_dotted_and_dotless_i() {
        let dir = crate::test_tmp::root().join("folders-tr");
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["İstanbul", "ızgara", "Ankara"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let host = host::local();
        let d = format!("{}/", dir.display());
        assert_eq!(subdirs(&host, &d, "ist", false).unwrap(), ["İstanbul"]);
        assert_eq!(subdirs(&host, &d, "IZ", false).unwrap(), ["ızgara"]);
        assert_eq!(subdirs(&host, &d, "", false).unwrap(), ["Ankara", "İstanbul", "ızgara"], "sorted as the alphabet folds them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_picker_starts_where_the_last_one_was_else_at_the_open_folders_parent() {
        assert_eq!(picker_start(Some("/mess-apps"), Some("/mess"), "/home/me"), "/mess-apps/");
        assert_eq!(picker_start(None, Some("/mess-apps/erp/"), "/home/me"), "/mess-apps/");
        assert_eq!(picker_start(None, Some("/mess"), "/home/me"), "/", "the parent of a folder at the root is the root");
        assert_eq!(picker_start(None, None, "/home/me"), "/home/me/");
    }
}
