//! Project management and favorites.
//!
//! - Project switcher (⌃R): saved projects (★) and recents, local and SSH.
//! - Saved projects live in `projects.jsonc` (settings folder; hand-editable): name, path,
//!   host, tags. Same idea as VS Code's Project Manager extension.
//! - Favorites: files/folders per project (sidebar section, ⇧⌘P list).

use gpui::{AppContext as _, Context, Window};
use serde_json::Value;

use super::{InputPurpose, Notice, NoticeSource, OverlayKind, Workbench};
use crate::i18n::{t, tf};
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::settings::{Seg, insert_item, value_range};
use crate::ui;
use state::RecentWorkspace;

/// A project in `projects.jsonc`.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    pub path: String,
    /// SSH alias (`None`: local).
    pub host: Option<String>,
    pub tags: Vec<String>,
}

/// What a row in the workspace switcher does.
#[derive(Clone, Debug)]
pub enum SwitchChoice {
    /// Saved project or recent (local or SSH).
    Open(RecentWorkspace),
    /// Connect to an SSH server (if already connected, pick a folder on that server).
    Connect(String),
    Disconnect,
    Reconnect,
    OpenFolder,
    CloneRepository,
    /// Connect by typing a server name (not in `~/.ssh/config`, or `user@host`).
    ConnectByName,
    /// Add a new server to `~/.ssh/config`.
    AddHost,
    /// Manage servers: edit, test, key login, remove.
    ManageHosts,
    /// WSL distribution or running container.
    Targets {
        wsl: bool,
    },
}

/// Summary of a connection for the switcher.
#[derive(Clone, Debug, PartialEq)]
pub enum ConnSummary {
    Local,
    Connecting(String),
    Connected(String),
    Reconnecting(String),
    Failed(String, String),
}

/// Switcher entries (pure: `build_switcher` reads no UI state, so it is testable).
pub struct SwitcherInput<'a> {
    pub docker_enabled: bool,
    pub saved: &'a [Project],
    pub recent: &'a [RecentWorkspace],
    /// Pinned folders (`state::State::pinned_workspaces`).
    pub pinned: &'a [(Option<String>, String)],
    /// (alias, `user@host`).
    pub hosts: &'a [(String, Option<String>)],
    pub conn: ConnSummary,
    pub current_root: Option<&'a str>,
    pub now_ms: i64,
    /// *Connect to SSH Host…*: the SSH hosts and the SSH actions alone, no folders, recents or other targets.
    pub ssh_only: bool,
    /// The projects open in a window now (host, path): their recents say so, and picking one shows it where it is.
    pub open: &'a [(Option<String>, String)],
    /// The SSH hosts another project is connected to now: shown connected too (picking one opens a folder picker on it as a
    /// project of its own, over that connection).
    pub live: &'a [String],
}

const PROJECTS_FILE: &str = "projects.jsonc";
const PROJECTS_HEADER: &str = "// Saved projects (⌃R opens the switcher). Edit freely: name, path, host (ssh alias or null), tags.\n";

pub fn parse_projects(text: &str) -> Vec<Project> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)) else { return Vec::new() };
    items
        .iter()
        .filter_map(|p| {
            let path = p["path"].as_str()?.to_string();
            let name = p["name"].as_str().map(str::to_string).unwrap_or_else(|| ui::file_name(&path).to_string());
            Some(Project {
                name,
                path,
                host: p["host"].as_str().map(str::to_string),
                tags: p["tags"].as_array().map(|t| t.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            })
        })
        .collect()
}

/// The text of `projects.jsonc` with the folder `path` on `host` saved as `name`: in place when it is there already, else as
/// the last item. Comments and what the app does not read stay. `Err`: `text` is not a list, so nothing may be written over it.
fn with_project(text: &str, name: &str, path: &str, host: Option<&str>) -> Result<String, String> {
    let read = |text: &str| match serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)) {
        Ok(Value::Array(items)) => Ok(items),
        Ok(_) => Err(t("it is not a list").to_string()),
        Err(e) => Err(e.to_string()),
    };
    let empty = theme::themes::strip_jsonc(text).trim().is_empty();
    let items = if empty { Vec::new() } else { read(text)? };
    let is_it = |p: &Value| p["path"].as_str() == Some(path) && p["host"].as_str() == host;
    let quoted = Value::from(name).to_string();
    let mut out = if text.trim().is_empty() { PROJECTS_HEADER.to_string() } else { text.to_string() };
    if items.iter().any(is_it) {
        // From the end, so the places before stay right.
        for index in (0..items.len()).rev().filter(|i| is_it(&items[*i])) {
            let item = [Seg::Index(index)];
            if let Some(old) = value_range(&out, &[Seg::Index(index), Seg::Key("name")]) {
                out.replace_range(old, &quoted);
            } else if let Some(open) = value_range(&out, &item).map(|r| r.start + 1) {
                out.insert_str(open, &format!(" \"name\": {quoted},"));
            }
        }
    } else {
        let host = Value::from(host);
        out = insert_item(&out, &format!("{{ \"name\": {quoted}, \"path\": {}, \"host\": {host}, \"tags\": [] }}", Value::from(path)), false);
    }
    // A comment left open, for one, would swallow the new item.
    if !read(&out)?.iter().any(|p| is_it(p) && p["name"].as_str() == Some(name)) {
        return Err(t("its structure could not be read safely").into());
    }
    Ok(out)
}

/// Short relative time: "now", "5m", "3h", "4d", "2mo" (same format as Timeline and the graph).
pub(super) fn ago(now_ms: i64, ms: i64) -> String {
    let secs = ((now_ms - ms) / 1000).max(0);
    crate::git::short_ago(&crate::git::relative_time(secs))
}

/// Recents and pinned: the first `RECENT_LIMIT` recents plus every pinned one
/// (a pinned folder stays even if old enough to fall off the list). Always ordered by last opened.
pub fn load_recent(state: &state::State) -> (Vec<RecentWorkspace>, Vec<(Option<String>, String)>) {
    let pinned = state.pinned_workspaces();
    let all = state.recent_workspaces(500).unwrap_or_default();
    let keep = all
        .into_iter()
        .enumerate()
        .filter(|(i, r)| *i < super::RECENT_LIMIT || pinned.iter().any(|(h, p)| *h == r.host && *p == r.path))
        .map(|(_, r)| r)
        .collect();
    (keep, pinned)
}

/// Display order: pinned (in pin order) first, then the rest by last opened. Whether each row
/// is pinned is returned alongside.
pub fn ordered_recent(recent: &[RecentWorkspace], pinned: &[(Option<String>, String)]) -> Vec<(RecentWorkspace, bool)> {
    let is_pinned = |r: &RecentWorkspace| pinned.iter().any(|(h, p)| *h == r.host && *p == r.path);
    let mut out: Vec<(RecentWorkspace, bool)> =
        pinned.iter().filter_map(|(h, p)| recent.iter().find(|r| r.host == *h && r.path == *p)).map(|r| (r.clone(), true)).collect();
    out.extend(recent.iter().filter(|r| !is_pinned(r)).map(|r| (r.clone(), false)));
    out
}

fn action_item(label: &str, detail: &str, keys: Option<&str>) -> PickItem {
    PickItem { label: label.to_string().into(), detail: Some(detail.to_string().into()), keys: keys.map(|k| k.to_string().into()) }
}

/// Workspace switcher rows, in order: Reconnect after a lost connection, saved projects (★), recents,
/// SSH servers (with live status), actions, and Disconnect last (never the row Enter picks at once). All in one list, filtered
/// as you type.
pub fn build_switcher(i: &SwitcherInput) -> Vec<(PickItem, SwitchChoice)> {
    let mut rows = switcher_rows(i);
    if let ConnSummary::Connected(alias) = &i.conn {
        rows.push((
            action_item(&tf("Disconnect from {}", &[alias]), t("Back to this computer; files with unsaved changes must be saved or closed first"), None),
            SwitchChoice::Disconnect,
        ));
    }
    rows
}

fn switcher_rows(i: &SwitcherInput) -> Vec<(PickItem, SwitchChoice)> {
    let mut rows: Vec<(PickItem, SwitchChoice)> = Vec::new();
    // 1) A lost connection: Reconnect first.
    if let ConnSummary::Failed(alias, why) = &i.conn {
        rows.push((action_item(&tf("Reconnect to {}", &[alias]), why, None), SwitchChoice::Reconnect));
    }
    // 2) Saved projects, 3) recents.
    let folders = !i.ssh_only;
    for p in i.saved.iter().filter(|_| folders).filter(|p| i.docker_enabled || !p.host.as_deref().is_some_and(crate::docker::is_target)) {
        let place = p.host.as_ref().map_or(p.path.clone(), |h| format!("{h}:{}", p.path));
        let tags = if p.tags.is_empty() { String::new() } else { format!(" · {}", p.tags.join(", ")) };
        rows.push((
            PickItem { label: format!("★ {}", p.name).into(), detail: Some(format!("{place}{tags}").into()), keys: None },
            SwitchChoice::Open(RecentWorkspace { host: p.host.clone(), path: p.path.clone(), last_opened_at: 0 }),
        ));
    }
    for (r, pinned) in ordered_recent(i.recent, i.pinned).into_iter().filter(|_| folders) {
        if !i.docker_enabled && r.host.as_deref().is_some_and(crate::docker::is_target) {
            continue;
        }
        let r = &r;
        if i.saved.iter().any(|p| p.path == r.path && p.host == r.host) {
            continue;
        }
        let place = r.host.as_ref().map_or(r.path.clone(), |h| format!("{h}:{}", r.path));
        let here = if i.current_root == Some(r.path.as_str()) {
            format!(" · {}", t("current"))
        } else if i.open.iter().any(|(h, p)| *h == r.host && *p == r.path) {
            format!(" · {}", t("open"))
        } else {
            String::new()
        };
        let pin = if pinned { format!(" · {}", t("pinned")) } else { String::new() };
        rows.push((
            PickItem {
                label: ui::file_name(&r.path).to_string().into(),
                detail: Some(format!("{place} · {}{here}{pin}", ago(i.now_ms, r.last_opened_at)).into()),
                keys: None,
            },
            SwitchChoice::Open(r.clone()),
        ));
    }
    // 4) SSH servers, with their status.
    for (alias, detail) in i.hosts {
        let state = match &i.conn {
            ConnSummary::Connected(a) if a == alias => Some(("● ".to_string(), t("connected").to_string())),
            ConnSummary::Connecting(a) if a == alias => Some(("… ".to_string(), t("connecting").to_string())),
            ConnSummary::Reconnecting(a) if a == alias => Some(("… ".to_string(), t("reconnecting").to_string())),
            ConnSummary::Failed(a, why) if a == alias => Some(("✖ ".to_string(), why.clone())),
            _ if i.live.contains(alias) => Some(("● ".to_string(), t("connected").to_string())),
            _ => None,
        };
        let (mark, status) = state.unwrap_or_default();
        let detail =
            [Some(t("SSH host").to_string()), detail.clone(), (!status.is_empty()).then_some(status)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        rows.push((PickItem { label: format!("{mark}{alias}").into(), detail: Some(detail.into()), keys: None }, SwitchChoice::Connect(alias.clone())));
    }
    // 5) Actions.
    if folders {
        rows.push((
            action_item(t("Open Folder…"), t("On this computer"), Some(if cfg!(target_os = "macos") { "⌘O" } else { "Ctrl+O" })),
            SwitchChoice::OpenFolder,
        ));
    }
    rows.push((action_item(t("Connect by Name…"), t("Type a name from ~/.ssh/config or user@host"), None), SwitchChoice::ConnectByName));
    rows.push((action_item(t("Add SSH Host…"), t("Save user@host to ~/.ssh/config and connect"), None), SwitchChoice::AddHost));
    rows.push((action_item(t("Manage SSH Hosts…"), t("Edit, test, set up key login, remove"), None), SwitchChoice::ManageHosts));
    if i.ssh_only {
        return rows;
    }
    rows.push((action_item(t("Clone Git Repository…"), t("Into a folder on this computer or the connected host"), None), SwitchChoice::CloneRepository));
    if i.docker_enabled {
        rows.push((action_item(t("Connect to a Running Container…"), t("Docker, then open a folder inside it"), None), SwitchChoice::Targets { wsl: false }));
    }
    if cfg!(windows) {
        rows.push((action_item(t("Connect to WSL…"), t("Open a folder in a Linux distribution"), None), SwitchChoice::Targets { wsl: true }));
    }
    rows
}

impl Workbench {
    pub(super) fn projects_path(&self) -> Option<std::path::PathBuf> {
        self.cfg.dir.as_ref().map(|d| d.join(PROJECTS_FILE))
    }

    pub fn saved_projects(&self) -> Vec<Project> {
        self.projects_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse_projects(&t)).unwrap_or_default()
    }

    /// Workspace switcher: ⌃R, the status bar connection indicator, the welcome screen and the menus open it; the Remote
    /// Explorer view shows the same hosts and folders as a tree.
    pub(super) fn show_project_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_switcher(false, window, cx);
    }

    /// *Connect to SSH Host…*: the switcher with the SSH hosts (and their state) and the SSH actions only.
    pub(super) fn show_ssh_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_switcher(true, window, cx);
    }

    fn show_switcher(&mut self, ssh_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        // The server list is refreshed on every open (the config file may have changed).
        self.remote.ssh_hosts = host::ssh::list_hosts();
        let hosts = self.ssh_host_rows();
        let conn = self.conn_summary();
        let saved = self.saved_projects();
        let current = self.root(cx);
        let me = self.window_handle;
        let open: Vec<(Option<String>, String)> = cx
            .windows()
            .into_iter()
            .filter(|w| *w != me)
            .filter_map(|w| w.downcast::<Workbench>())
            .filter_map(|w| w.read(cx).ok()?.workspace_key(cx))
            .collect();
        let live: Vec<String> =
            cx.windows().into_iter().filter(|w| *w != me).filter_map(|w| w.downcast::<Workbench>()).filter_map(|w| w.read(cx).ok()?.host_alias()).collect();
        let rows = build_switcher(&SwitcherInput {
            docker_enabled: cx.global::<crate::settings::Settings>().docker_enabled,
            saved: &saved,
            recent: &self.persist.recent,
            pinned: &self.persist.pinned,
            hosts: &hosts,
            conn,
            current_root: current.as_deref(),
            now_ms: state::now_ms(),
            ssh_only,
            open: &open,
            live: &live,
        });
        let (items, choices): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let placeholder = if ssh_only { t("Connect to an SSH host") } else { t("Open a project, connect to a host, or switch workspace") };
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], placeholder, "", None, cx));
        self.show_overlay(picker, OverlayKind::Projects(choices), window, cx);
    }

    pub(super) fn pick_switch(&mut self, choice: SwitchChoice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            SwitchChoice::Open(r) => self.open_recent(r, window, cx),
            // Already connected to this server: pick a folder on it instead of reconnecting, opened as a project of its own.
            SwitchChoice::Connect(alias) if matches!(&self.remote.conn, super::Conn::Connected { alias: a } if *a == alias) && self.remote.host.is_remote() => {
                self.open_remote_folder_as_project(window, cx)
            }
            // This project's own host, its connection lost: it comes back to its folder, no folder picker.
            SwitchChoice::Connect(alias) if self.conn_alias().as_deref() == Some(alias.as_str()) && matches!(self.remote.conn, super::Conn::Failed { .. }) => {
                self.reconnect_lost(window, cx)
            }
            SwitchChoice::Connect(alias) => self.connect(alias, window, cx),
            SwitchChoice::Disconnect => self.disconnect_asking(window, cx),
            SwitchChoice::Reconnect => self.reconnect_lost(window, cx),
            // A folder of this computer, as a project of its own when this window already holds one.
            SwitchChoice::OpenFolder if self.holds_workspace(cx) => self.rail_open_folder(window, cx),
            SwitchChoice::OpenFolder => self.open_folder(&super::OpenFolder, window, cx),
            SwitchChoice::CloneRepository => self.clone_repository(&super::CloneRepository, window, cx),
            SwitchChoice::ConnectByName => {
                self.show_input(InputPurpose::ConnectHost, t("Connect"), t("Host name (from ~/.ssh/config) or user@host"), "", window, cx)
            }
            SwitchChoice::AddHost => self.add_ssh_host(&super::AddSshHost, window, cx),
            SwitchChoice::ManageHosts => self.show_host_menu(window, cx),
            SwitchChoice::Targets { wsl } => self.show_remote_targets(wsl, window, cx),
        }
    }

    /// How many commands (a panel terminal whose command runs) and agents (the launcher's session) run in this project: what
    /// disconnecting or closing it ends.
    pub(super) fn running_work(&self, cx: &gpui::App) -> usize {
        use crate::terminal::Activity;
        let launcher = self.agent_terminal();
        // An agent that is the terminal's own program (a profile) is no command of a shell.
        let works = |t: &gpui::Entity<crate::terminal::TerminalView>| {
            let view = t.read(cx);
            !view.has_exited() && (matches!(view.activity(), Activity::Running(_)) || launcher.as_ref() != Some(t) && view.runs_agent_program())
        };
        self.terminals.iter().filter(|t| works(t)).count() + launcher.as_ref().filter(|t| !t.read(cx).has_exited()).map_or(0, |_| 1)
    }

    /// Disconnect from the host, asking first while commands or an agent run in this project (they end with the connection).
    fn disconnect_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.running_work(cx);
        let Some(alias) = self.host_alias().filter(|_| running > 0) else { return self.disconnect(cx) };
        let answer = crate::questions::disconnect(&alias, running).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update(cx, |this, cx| this.disconnect(cx)).ok();
            }
        })
        .detach();
    }

    /// "Projects: Add Folder to Projects…": save the open folder under a name.
    pub(super) fn start_save_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            self.notify(NoticeSource::App, Notice::Info(t("Open a folder first, then save it as a project.").into()));
            cx.notify();
            return;
        };
        let name = ui::file_name(&root).to_string();
        self.show_input(InputPurpose::SaveProject { path: root }, t("Save project as"), t("Project name"), &name, window, cx);
    }

    pub(super) fn save_project(&mut self, path: String, name: String, cx: &mut Context<Self>) {
        let Some(file) = self.projects_path() else { return };
        let host = match &self.remote.conn {
            super::Conn::Connected { alias } if self.remote.host.is_remote() => Some(alias.clone()),
            _ => None,
        };
        let current = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            read => read.map_err(|e| e.to_string()),
        };
        let text = match current.and_then(|text| with_project(&text, &name, &path, host.as_deref())) {
            Ok(text) => text,
            Err(e) => {
                let message = tf("Project not saved: {0} could not be read ({1}). Correct the file and save the project again.", &[&file.display(), &e]);
                self.notify(NoticeSource::App, Notice::Error(message.into()));
                return cx.notify();
            }
        };
        let result = std::fs::create_dir_all(file.parent().unwrap_or(&file)).and_then(|_| crate::fsutil::write_atomic(&file, text));
        self.notify(
            NoticeSource::App,
            match result {
                Ok(()) => Notice::Info(tf("Saved project “{}” (⌃R to switch)", &[&name]).into()),
                Err(e) => Notice::Error(tf("Could not write {0}: {1}", &[&file.display(), &e]).into()),
            },
        );
        cx.notify();
    }

    pub(super) fn edit_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.projects_path() else { return };
        if !file.exists() {
            let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
            let _ = crate::fsutil::write_atomic(&file, format!("{PROJECTS_HEADER}[]\n"));
        }
        let host = self.remote.local_host.clone();
        self.open_file_on(host, file.to_string_lossy().into_owned(), window, cx);
    }

    /// Remove from recents (picker).
    pub(super) fn show_forget_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self
            .persist
            .recent
            .iter()
            .map(|r| PickItem {
                label: ui::file_name(&r.path).to_string().into(),
                detail: Some(r.host.as_ref().map_or(r.path.clone(), |h| format!("{h}:{}", r.path)).into()),
                keys: None,
            })
            .collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Remove from recent"), "", None, cx));
        self.show_overlay(picker, OverlayKind::ForgetRecent(self.persist.recent.clone()), window, cx);
    }

    pub(super) fn forget_recent(&mut self, r: RecentWorkspace, cx: &mut Context<Self>) {
        if let Some(s) = &self.persist.state {
            let _ = s.forget_workspace(r.host.as_deref(), &r.path);
        }
        self.reload_recent(cx);
    }

    /// Re-read recents and pinned from state; refresh menus and the screen.
    pub(super) fn reload_recent(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &self.persist.state {
            (self.persist.recent, self.persist.pinned) = load_recent(s);
            if cx.has_global::<super::project_rail::ProjectsOpen>() {
                cx.global_mut::<super::project_rail::ProjectsOpen>().folders.pinned.clone_from(&self.persist.pinned);
                cx.refresh_windows();
            }
            self.sync_dock_menu(cx);
        }
        cx.notify();
    }

    /// Pin on Welcome: pin the folder to the top of the list or unpin it.
    pub(super) fn toggle_pin_recent(&mut self, r: RecentWorkspace, cx: &mut Context<Self>) {
        let Some(s) = &self.persist.state else { return };
        let pinned = !self.persist.pinned.iter().any(|(h, p)| *h == r.host && *p == r.path);
        if let Err(e) = s.set_workspace_pinned(r.host.as_deref(), &r.path, pinned) {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::Projects, &e);
        }
        self.reload_recent(cx);
    }

    /// Ask about a recent that fails to open: "remove from list?" (folder deleted, server gone…).
    pub(super) fn ask_forget_unreachable(&mut self, r: RecentWorkspace, why: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = ui::file_name(&r.path).to_string();
        let place = r.host.as_ref().map_or(r.path.clone(), |h| format!("{h}:{}", r.path));
        let answer = crate::questions::forget_recent(&name, &place, &why).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update(cx, |this, cx| this.forget_recent(r, cx)).ok();
            }
        })
        .detach();
    }

    // --- Favorites ---

    pub(super) fn load_favorites(&mut self) {
        self.roots.favorites = match (&self.persist.state, self.persist.workspace_id) {
            (Some(s), Some(ws)) => s.favorites(ws).unwrap_or_default(),
            _ => Vec::new(),
        };
    }

    /// Add/remove a file or folder from favorites (tree menu, active file).
    pub fn toggle_favorite(&mut self, path: &str, cx: &mut Context<Self>) {
        let (Some(s), Some(ws)) = (&self.persist.state, self.persist.workspace_id) else { return };
        let Some(rel) = self.rel(path, cx) else { return };
        let added = s.toggle_favorite(ws, &rel).unwrap_or(false);
        self.load_favorites();
        self.notify(
            NoticeSource::App,
            Notice::Info(if added { tf("★ Added to favorites: {}", &[&rel]) } else { tf("Removed from favorites: {}", &[&rel]) }.into()),
        );
        cx.notify();
    }

    /// File/folder was renamed or deleted (`to` = `None`): favorites follow
    /// (including favorites under a folder).
    pub(super) fn favorites_moved(&mut self, from: &str, to: Option<&str>, cx: &mut Context<Self>) {
        let (Some(s), Some(ws)) = (&self.persist.state, self.persist.workspace_id) else { return };
        let (Some(from_rel), to_rel) = (self.rel(from, cx), to.and_then(|t| self.rel(t, cx))) else { return };
        let under = format!("{from_rel}/");
        for fav in self.roots.favorites.clone() {
            let new = if fav == from_rel {
                to_rel.clone()
            } else if let Some(rest) = fav.strip_prefix(&under) {
                to_rel.as_ref().map(|t| format!("{t}/{rest}"))
            } else {
                continue;
            };
            let _ = s.move_favorite(ws, &fav, new.as_deref());
        }
        self.load_favorites();
    }

    pub(super) fn toggle_active_favorite(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.active_editor().map(|e| e.read(cx).path.clone()) {
            self.toggle_favorite(&path, cx);
        }
    }

    pub(super) fn show_favorites(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.favorites.is_empty() {
            self.notify(
                NoticeSource::App,
                Notice::Info(t("No favorites yet: right-click a file → Add to Favorites, or “Favorites: Toggle Active File”.").into()),
            );
            cx.notify();
            return;
        }
        let items = self
            .roots
            .favorites
            .iter()
            .map(|rel| PickItem { label: format!("★ {}", ui::file_name(rel)).into(), detail: Some(rel.clone().into()), keys: None })
            .collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Favorites"), "", None, cx));
        self.show_overlay(picker, OverlayKind::Favorites(self.roots.favorites.clone()), window, cx);
    }

    /// Favorite picked: open it if a file, reveal in the tree if a folder.
    pub(super) fn open_favorite(&mut self, rel: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let path = ui::join(&root, &rel);
        let host = self.remote.host.clone();
        let p = path.clone();
        let task = cx.background_executor().spawn(async move { host.stat(&p).map(|m| m.kind == proto::Kind::Dir) });
        cx.spawn_in(window, async move |this, cx| {
            let is_dir = task.await;
            this.update_in(cx, |this, window, cx| match is_dir {
                Ok(true) => {
                    this.chrome.panel = Some(super::Panel::Explorer);
                    this.roots.primary.update(cx, |t, cx| t.reveal_dir(&path, cx));
                    cx.notify();
                }
                Ok(false) => this.open_file(path, window, cx),
                Err(e) => {
                    this.notify(NoticeSource::App, Notice::Error(format!("{rel}: {e}").into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

// --- Line bookmarks ---

impl Workbench {
    /// Place saved bookmarks when an editor opens.
    pub(super) fn load_bookmarks(&self, ed: &gpui::Entity<crate::editor::EditorView>, cx: &mut Context<Self>) {
        let (Some(s), Some(ws)) = (&self.persist.state, self.persist.workspace_id) else { return };
        let Some(rel) = self.rel(&ed.read(cx).path, cx) else { return };
        let lines: Vec<usize> = s.bookmarks(ws).unwrap_or_default().into_iter().filter(|b| b.rel_path == rel).map(|b| b.line).collect();
        if !lines.is_empty() {
            ed.update(cx, |e, cx| e.set_bookmark_lines(&lines, cx));
        }
    }

    /// Save bookmarks (on change, and on session save: lines shifted by edits).
    pub(super) fn save_bookmarks(&self, ed: &gpui::Entity<crate::editor::EditorView>, cx: &gpui::App) {
        let (Some(s), Some(ws)) = (&self.persist.state, self.persist.workspace_id) else { return };
        let e = ed.read(cx);
        let Some(rel) = self.rel(&e.path, cx) else { return };
        let lines: Vec<(usize, Option<String>)> = e.bookmark_lines().into_iter().map(|l| (l, None)).collect();
        if let Err(e) = s.save_file_bookmarks(ws, &rel, &lines) {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::Bookmarks, &e);
        }
    }

    /// "Bookmarks: List…": all bookmarks in the project (current lines in open files).
    pub(super) fn show_bookmarks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(s), Some(ws), Some(root)) = (&self.persist.state, self.persist.workspace_id, self.root(cx)) else { return };
        for ed in self.all_editors() {
            self.save_bookmarks(&ed, cx);
        }
        let marks = s.bookmarks(ws).unwrap_or_default();
        if marks.is_empty() {
            self.notify(NoticeSource::App, Notice::Info(t("No bookmarks yet: ⌥⌘K toggles one on the cursor's line.").into()));
            cx.notify();
            return;
        }
        let locs = marks.into_iter().map(|b| (ui::join(&root, &b.rel_path), (b.line as u32, 0))).collect();
        self.show_locations(locs, "bookmarks", window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_file_round_trip() {
        let p = vec![
            Project { name: "Kod".into(), path: "/a/kod".into(), host: None, tags: vec![] },
            Project { name: "Sunucu".into(), path: "/srv/app".into(), host: Some("node-dev".into()), tags: vec![] },
        ];
        let text = p.iter().fold(String::new(), |text, p| with_project(&text, &p.name, &p.path, p.host.as_deref()).unwrap());
        assert!(text.starts_with("//"), "comment line");
        assert_eq!(parse_projects(&text), p);
        assert_eq!(parse_projects(r#"[{ "path": "/x/y" }]"#)[0].name, "y", "folder name when there is no name");
        assert_eq!(with_project(r#"[{ "path": "/x/y" }]"#, "Ü \"q\"", "/x/y", None).unwrap(), r#"[{ "name": "Ü \"q\"", "path": "/x/y" }]"#);
        assert!(with_project("/* open", "a", "/a", None).is_err(), "the item would be inside the comment");
    }

    /// Saves `/srv/new` as "New" over a `projects.jsonc` holding `before`; what the file then holds, and the notice.
    fn save_over(cx: &mut gpui::TestAppContext, name: &str, before: &[u8]) -> (Vec<u8>, Notice) {
        let config = crate::qa_workbench_tests::fresh(name);
        let file = config.join(PROJECTS_FILE);
        std::fs::write(&file, before).unwrap();
        let (wb, cx) = crate::qa_workbench_tests::setup_with_config(cx, &config);
        wb.update(cx, |wb, cx| wb.save_project("/srv/new".into(), "New".into(), cx));
        (std::fs::read(&file).unwrap(), wb.read_with(cx, |wb, _| wb.notice()).expect("a notice"))
    }

    #[gpui::test]
    fn saving_a_project_never_writes_over_a_file_it_cannot_read(cx: &mut gpui::TestAppContext) {
        let broken: [&[u8]; 4] = [
            b"[\n  { \"name\": \"Kod\", \"path\": \"/a/kod\" }\n  { \"path\": \"/b\" }\n]\n",
            b"[ { \"path\": \"/a\" }, ",
            b"{ \"projects\": [] }\n",
            // Not UTF-8.
            b"[ { \"path\": \"/a/\xe7ay\" } ]\n",
        ];
        for (n, before) in broken.iter().enumerate() {
            let (after, notice) = save_over(cx, &format!("cfg-projects-broken-{n}"), before);
            assert_eq!(String::from_utf8_lossy(&after), String::from_utf8_lossy(before), "case {n}: left as it was");
            assert!(matches!(&notice, Notice::Error(m) if m.contains(PROJECTS_FILE)), "case {n}: the reason is shown");
        }
    }

    #[gpui::test]
    fn saving_a_project_keeps_comments_and_what_the_app_does_not_read(cx: &mut gpui::TestAppContext) {
        let before = "// my projects ]\n[\n  // work\n  { \"name\": \"Kod\", \"path\": \"/a/kod\", \"color\": \"red\" }, // daily\n  { \"name\": \"Old\", \"path\": \"/srv/new\", \"tags\": [\"x\"] } // renamed\n  // the end\n]\n";
        let (after, _) = save_over(cx, "cfg-projects-comments", before.as_bytes());
        assert_eq!(String::from_utf8(after).unwrap(), before.replace("\"Old\"", "\"New\""), "a saved folder gets the new name in place");
        let before = before.replace("/srv/new", "/srv/other");
        let (after, _) = save_over(cx, "cfg-projects-comments-add", before.as_bytes());
        let after = String::from_utf8(after).unwrap();
        for kept in ["// my projects ]", "// work", "\"color\": \"red\" }, // daily", "// renamed", "// the end"] {
            assert!(after.contains(kept), "{kept}: {after}");
        }
        let names: Vec<String> = parse_projects(&after).into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Kod", "Old", "New"], "{after}");
    }

    #[gpui::test]
    fn the_first_project_is_saved_into_a_missing_empty_or_comment_only_file(cx: &mut gpui::TestAppContext) {
        for (n, before) in ["", "// only a note\n", "[]\n", PROJECTS_HEADER].iter().enumerate() {
            let (after, notice) = save_over(cx, &format!("cfg-projects-first-{n}"), before.as_bytes());
            let after = String::from_utf8(after).unwrap();
            assert!(matches!(notice, Notice::Info(_)), "case {n}");
            assert_eq!(parse_projects(&after).len(), 1, "case {n}: {after}");
            assert!(before.lines().filter(|l| l.starts_with("//")).all(|l| after.contains(l)), "case {n}: {after}");
        }
    }

    fn recent(host: Option<&str>, path: &str, ago_secs: i64) -> RecentWorkspace {
        RecentWorkspace { host: host.map(str::to_string), path: path.into(), last_opened_at: 1_000_000_000 - ago_secs * 1000 }
    }

    fn labels(rows: &[(PickItem, SwitchChoice)]) -> Vec<String> {
        rows.iter().map(|(i, _)| i.label.to_string()).collect()
    }

    fn input<'a>(saved: &'a [Project], recent_list: &'a [RecentWorkspace], hosts: &'a [(String, Option<String>)], conn: ConnSummary) -> SwitcherInput<'a> {
        SwitcherInput {
            docker_enabled: true,
            saved,
            recent: recent_list,
            pinned: &[],
            hosts,
            conn,
            current_root: Some("/a/kod"),
            now_ms: 1_000_000_000,
            ssh_only: false,
            open: &[],
            live: &[],
        }
    }

    #[test]
    fn the_switcher_lists_projects_recent_hosts_and_actions_in_one_list_in_that_order() {
        let saved = vec![Project { name: "Kod".into(), path: "/a/kod".into(), host: None, tags: vec!["rust".into()] }];
        let recents = vec![recent(None, "/a/kod", 60), recent(Some("devbox"), "/srv/app", 7200), recent(None, "/b/notes", 86_400 * 4)];
        let hosts = vec![("devbox".to_string(), Some("me@10.0.0.5".to_string())), ("build".to_string(), None)];
        let rows = build_switcher(&input(&saved, &recents, &hosts, ConnSummary::Local));
        let l = labels(&rows);
        assert_eq!(&l[..4], ["★ Kod", "app", "notes", "devbox"], "{l:?}");
        assert!(l.contains(&"build".to_string()));
        let mut actions =
            vec!["Open Folder…", "Connect by Name…", "Add SSH Host…", "Manage SSH Hosts…", "Clone Git Repository…", "Connect to a Running Container…"];
        if cfg!(windows) {
            actions.push("Connect to WSL…");
        }
        assert_eq!(&l[5..], actions.as_slice(), "{l:?}");
        // A saved project is not repeated in recents; a remote recent comes with its server; time is written short.
        assert_eq!(l.iter().filter(|x| x.contains("kod")).count(), 0, "{l:?}");
        let detail = |label: &str| rows.iter().find(|(i, _)| i.label == label).and_then(|(i, _)| i.detail.clone()).map(|d| d.to_string()).unwrap_or_default();
        assert!(detail("app").starts_with("devbox:/srv/app") && detail("app").contains("2h"), "{}", detail("app"));
        assert!(detail("notes").contains("4d"), "{}", detail("notes"));
        assert!(detail("devbox").contains("SSH host") && detail("devbox").contains("me@10.0.0.5"), "{}", detail("devbox"));
    }

    #[test]
    fn the_switcher_shows_connection_state_and_the_right_action() {
        let hosts = vec![("devbox".to_string(), Some("me@10.0.0.5".to_string())), ("build".to_string(), None)];
        // Connected: the disconnect row is last (Enter never picks it at once), the server row has ●.
        let rows = build_switcher(&input(&[], &[], &hosts, ConnSummary::Connected("devbox".into())));
        assert_eq!(labels(&rows).last().map(String::as_str), Some("Disconnect from devbox"));
        assert!(matches!(rows.last().unwrap().1, SwitchChoice::Disconnect));
        assert!(!matches!(rows[0].1, SwitchChoice::Disconnect));
        assert!(labels(&rows).contains(&"● devbox".to_string()), "{:?}", labels(&rows));
        assert!(!labels(&rows).iter().any(|l| l.starts_with("Reconnect")));
        // Dropped: "Reconnect" with the reason on top, the server row has ✖ and the reason.
        let rows = build_switcher(&input(&[], &[], &hosts, ConnSummary::Failed("devbox".into(), "Connection lost: broken pipe".into())));
        assert_eq!(labels(&rows)[0], "Reconnect to devbox");
        assert!(rows[0].0.detail.as_ref().unwrap().contains("broken pipe"));
        let host_row = rows.iter().find(|(i, _)| i.label == "✖ devbox").expect("failed host row");
        assert!(host_row.0.detail.as_ref().unwrap().contains("broken pipe"));
        // Local: no connection action.
        let rows = build_switcher(&input(&[], &[], &hosts, ConnSummary::Local));
        assert!(!labels(&rows).iter().any(|l| l.starts_with("Disconnect") || l.starts_with("Reconnect")));
        // Connecting / reconnecting: the state is shown, no extra action.
        let rows = build_switcher(&input(&[], &[], &hosts, ConnSummary::Reconnecting("build".into())));
        let r = rows.iter().find(|(i, _)| i.label == "… build").expect("reconnecting row");
        assert!(r.0.detail.as_ref().unwrap().contains("reconnecting"));
    }

    /// *Connect to SSH Host…*: the SSH hosts with their state and the SSH actions only; no saved or recent folders (of this
    /// computer or a host), no times, nothing of this computer, no containers.
    #[test]
    fn the_ssh_switcher_lists_only_the_hosts_and_the_ssh_actions() {
        let saved = vec![Project { name: "Kod".into(), path: "/a/kod".into(), host: None, tags: vec![] }];
        let recents = vec![recent(None, "/a/notes", 60), recent(Some("devbox"), "/srv/app", 7200)];
        let hosts = vec![("devbox".to_string(), Some("me@10.0.0.5".to_string())), ("build".to_string(), None)];
        let mut i = input(&saved, &recents, &hosts, ConnSummary::Local);
        i.ssh_only = true;
        let rows = build_switcher(&i);
        assert_eq!(labels(&rows), ["devbox", "build", "Connect by Name…", "Add SSH Host…", "Manage SSH Hosts…"]);
        assert!(
            rows.iter()
                .all(|(_, c)| !matches!(c, SwitchChoice::Open(_) | SwitchChoice::OpenFolder | SwitchChoice::CloneRepository | SwitchChoice::Targets { .. }))
        );
        assert!(rows.iter().all(|(i, _)| !i.detail.as_ref().is_some_and(|d| d.contains("2h"))), "no recents times");
        // The connection's own action and state stay: they are about SSH.
        let mut i = input(&saved, &recents, &hosts, ConnSummary::Connected("devbox".into()));
        i.ssh_only = true;
        let rows = build_switcher(&i);
        assert_eq!(labels(&rows)[..2], ["● devbox", "build"]);
        assert_eq!(labels(&rows).last().map(String::as_str), Some("Disconnect from devbox"));
    }

    /// A recent open in another window says so (picking it shows it where it is: `open_recent`).
    #[test]
    fn the_switcher_marks_recents_that_are_open() {
        let recents = vec![recent(None, "/a/one", 10), recent(Some("devbox"), "/srv/app", 20)];
        let open = vec![(Some("devbox".to_string()), "/srv/app".to_string())];
        let mut i = input(&[], &recents, &[], ConnSummary::Local);
        i.open = &open;
        let rows = build_switcher(&i);
        let detail = |label: &str| rows.iter().find(|(r, _)| r.label == label).and_then(|(r, _)| r.detail.clone()).unwrap().to_string();
        assert!(detail("app").ends_with(&format!(" · {}", t("open"))), "{}", detail("app"));
        assert!(!detail("one").contains(t("open")), "{}", detail("one"));
    }

    /// A host another project is connected to shows connected here too, not as never connected.
    #[test]
    fn a_host_live_in_another_project_shows_connected() {
        let hosts = vec![("mess-d".to_string(), None), ("build".to_string(), None)];
        let live = vec!["mess-d".to_string()];
        let mut i = input(&[], &[], &hosts, ConnSummary::Local);
        i.live = &live;
        let l = labels(&build_switcher(&i));
        assert!(l.contains(&"● mess-d".to_string()) && l.contains(&"build".to_string()), "{l:?}");
    }

    #[test]
    fn every_row_has_a_choice_and_every_host_connects() {
        let hosts = vec![("a".to_string(), None), ("b".to_string(), None)];
        let rows = build_switcher(&input(&[], &[recent(None, "/x", 5)], &hosts, ConnSummary::Local));
        assert_eq!(rows.iter().filter(|(_, c)| matches!(c, SwitchChoice::Connect(a) if a == "a" || a == "b")).count(), 2);
        assert!(rows.iter().all(|(i, _)| !i.label.is_empty()));
    }

    #[test]
    fn docker_module_off_hides_container_actions_projects_and_recents() {
        let recents =
            vec![recent(Some("docker:web"), "/app", 1), recent(Some("devcontainer:default/abc/def"), "/workspace", 2), recent(Some("devbox"), "/srv", 3)];
        let saved = vec![Project { name: "Container".into(), path: "/app".into(), host: Some("docker-context:remote/abc".into()), tags: vec![] }];
        let mut input = input(&saved, &recents, &[], ConnSummary::Local);
        input.docker_enabled = false;
        let rows = build_switcher(&input);
        assert!(!rows.iter().any(|(_, c)| matches!(c, SwitchChoice::Targets { wsl: false })));
        assert!(!rows.iter().any(|(_, c)| matches!(c, SwitchChoice::Open(r) if r.host.as_deref().is_some_and(crate::docker::is_target))));
        assert!(rows.iter().any(|(_, c)| matches!(c, SwitchChoice::Open(r) if r.host.as_deref() == Some("devbox"))));
    }

    #[test]
    fn pinned_recents_come_first_in_pin_order_and_the_rest_keep_recency() {
        let recents = vec![recent(None, "/c", 10), recent(None, "/a", 20), recent(Some("devbox"), "/srv", 30), recent(None, "/b", 40)];
        let pinned = vec![(Some("devbox".to_string()), "/srv".to_string()), (None, "/b".to_string())];
        let ordered = ordered_recent(&recents, &pinned);
        let flat: Vec<(String, bool)> = ordered.iter().map(|(r, p)| (r.path.clone(), *p)).collect();
        assert_eq!(flat, vec![("/srv".into(), true), ("/b".into(), true), ("/c".into(), false), ("/a".into(), false)]);
        // A pinned entry that is missing from the list (deleted) produces no ghost row; with no pins the order is unchanged.
        let ghost = vec![(None, "/gone".to_string())];
        assert_eq!(ordered_recent(&recents, &ghost).len(), recents.len());
        assert!(ordered_recent(&recents, &[]).iter().all(|(_, p)| !p));
        assert_eq!(ordered_recent(&recents, &[]).iter().map(|(r, _)| r.path.as_str()).collect::<Vec<_>>(), vec!["/c", "/a", "/srv", "/b"]);
        // The same path on two hosts is a different entry.
        let both = vec![recent(None, "/x", 1), recent(Some("h"), "/x", 2)];
        let ordered = ordered_recent(&both, &[(Some("h".to_string()), "/x".to_string())]);
        assert_eq!((ordered[0].0.host.as_deref(), ordered[0].1), (Some("h"), true));
        assert_eq!((ordered[1].0.host.as_deref(), ordered[1].1), (None, false));
    }

    #[test]
    fn the_switcher_marks_pinned_recents_and_lists_them_first() {
        let recents = vec![recent(None, "/a/one", 10), recent(None, "/a/two", 20)];
        let pinned = vec![(None, "/a/two".to_string())];
        let mut i = input(&[], &recents, &[], ConnSummary::Local);
        i.pinned = &pinned;
        let rows = build_switcher(&i);
        assert_eq!(labels(&rows)[..2], ["two", "one"]);
        assert!(rows[0].0.detail.as_ref().unwrap().contains("pinned"));
        assert!(!rows[1].0.detail.as_ref().unwrap().contains("pinned"));
    }
}
