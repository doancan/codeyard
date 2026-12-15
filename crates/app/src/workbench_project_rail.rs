//! Projects: a list at the right of the window (the secondary side bar's place, its toggle in the title bar) of every open
//! project, this computer first, then one group per SSH host, each with what it needs from the person (read from its
//! terminals). Choosing one shows that project's window exactly where this one is, with this window's layout, drawn behind it
//! before it comes forward, and this one steps back: the person sees one window whose content changes; nothing stops on a switch
//! (docs/user-guide.md, "Projects").

use std::time::Duration;

use super::notifications_glue::model::{NoticeAction, Notification, Severity};
use super::rail_notify::{Ctx, Effects, Mute, NotifyMode, decide};
use super::*;
use crate::agent_accounts::Limits;
use crate::agent_limits;
use crate::i18n::{t, tf};
use crate::terminal::TerminalView;

pub(super) use super::project_status::{Link, Status};
use super::project_status::{TermSnapshot, project_status};
use project_folders::{Folders, ProjectKey, Row};
use rail_groups::LastProjects;

#[path = "project_folders.rs"]
pub(super) mod project_folders;
#[path = "rail_appearance.rs"]
mod rail_appearance;
#[path = "rail_drag.rs"]
mod rail_drag;
#[path = "rail_folders.rs"]
pub(super) mod rail_folders;
#[path = "rail_groups.rs"]
pub(crate) mod rail_groups;
pub(super) use rail_folders::FolderPick;
#[path = "rail_layout.rs"]
mod rail_layout;
#[path = "rail_menu.rs"]
pub(super) mod rail_menu;
#[path = "rail_recent.rs"]
pub(in crate::workbench) mod rail_recent;
#[path = "rail_shortcuts.rs"]
mod rail_shortcuts;
#[path = "rail_view.rs"]
mod rail_view;
#[cfg(test)]
#[path = "workbench_project_rail_tests.rs"]
mod tests;

/// The most projects the rail lists (the limit an update restart already reopens).
pub(super) const MAX_PROJECTS: usize = 32;

/// Whether the projects list is open (one answer for every window, so a switch keeps it where it was, and kept for the next
/// start), and the person's folders, order, folded groups and mutes (`project_folders`).
#[derive(Default)]
pub(super) struct ProjectsOpen {
    pub open: bool,
    layout: rail_layout::Layout,
    pub(super) folders: Folders,
    /// The list's width as dragged (`rail_drag::clamp_width`; 0: never dragged), the same in every window.
    width: f32,
    /// Saved folders that could not be read, until the first change keeps them aside (`UNREADABLE_FOLDERS_KEY`).
    unreadable: Option<String>,
}
impl gpui::Global for ProjectsOpen {}

impl ProjectsOpen {
    /// The list's width: as dragged, else the default, within its limits.
    pub(super) fn width(&self) -> f32 {
        if self.layout.icons {
            return rail_layout::ICON_WIDTH;
        }
        if self.width > 0. { rail_drag::clamp_width(self.width) } else { rail_view::RAIL_W }
    }
}

const OPEN_KEY: &str = "projects_open";
/// The folded host groups of earlier versions, read once into `FOLDERS_KEY`.
const FOLDED_KEY: &str = "projects_folded";
const FOLDERS_KEY: &str = "projects_folders";
const WIDTH_KEY: &str = "projects_width";
/// Saved folders that could not be read, kept aside before the first change writes new ones over them.
const UNREADABLE_FOLDERS_KEY: &str = "projects_folders_unreadable";

/// The names of the saved projects (`projects.jsonc`) by their key: read the first time, then again only when a look at every
/// project (`look_at_projects`) finds the file changed, so neither a frame nor a command touches the disk for them.
#[derive(Default)]
struct SavedNames {
    stamp: Option<(std::path::PathBuf, Option<std::time::SystemTime>)>,
    names: std::rc::Rc<[(ProjectKey, String)]>,
}
impl gpui::Global for SavedNames {}

/// The saved names of `path`, read now if they were never read (or were read from another file), or if `check` and the file
/// changed since.
fn saved_names(path: Option<std::path::PathBuf>, check: bool, cx: &mut App) -> std::rc::Rc<[(ProjectKey, String)]> {
    let Some(path) = path else { return std::rc::Rc::from([]) };
    let cache = cx.default_global::<SavedNames>();
    let read = cache.stamp.as_ref().is_some_and(|(read, _)| *read == path);
    if read && !check {
        return cache.names.clone();
    }
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let stamp = Some((path.clone(), modified));
    if cache.stamp != stamp {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        cache.names = super::projects::parse_projects(&text).into_iter().map(|p| ((p.host.clone(), saved_path(&p.path, p.host.is_none())), p.name)).collect();
        cache.stamp = stamp;
    }
    cache.names.clone()
}

/// A path of projects.jsonc as the list's keys have it: no trailing `/`, and on this computer (`local`) `~` is the home folder.
fn saved_path(path: &str, local: bool) -> String {
    let normalized;
    let path = if local {
        normalized = ui::local_path(std::path::Path::new(path));
        normalized.as_str()
    } else {
        path
    };
    let expanded = match (local, path.strip_prefix('~')) {
        (true, Some(rest)) if rest.is_empty() || rest.starts_with('/') => {
            dirs::home_dir().map_or_else(|| path.to_string(), |home| format!("{}{rest}", ui::local_path(&home).trim_end_matches('/')))
        }
        _ => path.to_string(),
    };
    if local && cfg!(windows) && expanded.ends_with('/') && std::path::Path::new(&expanded).parent().is_none() {
        return expanded;
    }
    let trimmed = expanded.trim_end_matches('/');
    if trimmed.is_empty() { "/".to_string() } else { trimmed.to_string() }
}

/// What the lists draw from, so that a frame reads no window but its own: every project window as last read (by a look at
/// every project, `rail_tick` and `review_soon`, or by a list drawn after a change no look has read yet), in no order.
#[derive(Default)]
struct RailModel {
    projects: Vec<Project>,
    /// Something changed that the projects read do not show yet (`review_soon`, the list opened): the next list drawn reads
    /// every window again.
    stale: bool,
}
impl gpui::Global for RailModel {}

/// The limit message on each project's main terminal screen at the last look (reading a screen builds its text: never in a
/// frame).
#[derive(Default)]
struct ScreenLimits(std::collections::HashMap<gpui::WindowId, agent_limits::Limit>);
impl gpui::Global for ScreenLimits {}

/// When each window's agent conversation was last written, its subagents' included, as the last look read it (a stat each
/// second, never at a frame).
#[derive(Default)]
struct AgentWrites(std::collections::HashMap<gpui::WindowId, std::time::SystemTime>);
impl gpui::Global for AgentWrites {}

/// The project window on screen: the one in front, or the one that was last while the app is in the background. A new project
/// takes its place; set when a window comes forward, so it is right even before the first tick.
/// The projects shown, most recent first (*Go to Project…* offers the one before first, so Enter goes back).
#[derive(Default)]
struct Shown(Vec<gpui::WindowId>);
impl gpui::Global for Shown {}

pub(crate) fn set_shown(id: gpui::WindowId, cx: &mut App) {
    let recent = &mut cx.default_global::<Shown>().0;
    recent.retain(|w| *w != id);
    recent.insert(0, id);
    recent.truncate(MAX_PROJECTS);
    // The person looks at it: its banners in Notification Center have said their piece.
    crate::system_notifications::clear_project(id.as_u64());
}

/// The project shown last that is still open (a window that closed is never it, or the look at every project would stop).
pub(crate) fn shown_project(cx: &App) -> Option<gpui::WindowId> {
    let open = cx.windows();
    cx.try_global::<Shown>()?.0.iter().copied().find(|id| open.iter().any(|w| w.window_id() == *id))
}

/// The project on screen in `group`: the one of its windows shown last (the window a switch inside the group starts from).
pub(crate) fn shown_in_group(group: u64, cx: &App) -> Option<gpui::WindowId> {
    let open: Vec<gpui::WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    cx.try_global::<Shown>()?.0.iter().copied().find(|id| open.contains(id) && rail_groups::group_of(*id, cx) == group)
}

/// Show project window `id` where its group is (`rail_groups`): that group's window on screen switches to it (it takes that
/// window's place, which steps back), else it just comes forward. Never placed over a window of another group.
pub(crate) fn show_project(id: gpui::WindowId, cx: &mut App) {
    let there = shown_in_group(rail_groups::group_of(id, cx), cx).filter(|v| *v != id).and_then(|v| Workbench::rail_handle(v, cx));
    let shown = there.is_some_and(|there| there.update(cx, |wb, window, cx| wb.switch_to_project(id, window, cx)).is_ok());
    if !shown && let Some(handle) = Workbench::rail_handle(id, cx) {
        set_shown(id, cx);
        handle.update(cx, |_, window, _| window.activate_window()).ok();
    }
}

/// `projects` in the order *Go to Project…* lists them: the most recently shown first, then the rest in the list's order.
fn by_recency(projects: &[Project], recent: &[gpui::WindowId]) -> Vec<usize> {
    let mut order: Vec<usize> = recent.iter().filter_map(|id| projects.iter().position(|p| p.id == *id)).collect();
    let rest: Vec<usize> = (0..projects.len()).filter(|i| !order.contains(i)).collect();
    order.extend(rest);
    order
}

/// What a switch carries to the project shown so the frame of the window does not move: the side bar's view and the sizes.
/// Whether the panel is open or maximized stays with each project (one reads files, another runs an agent full size).
#[derive(Clone, Copy)]
struct Layout {
    panel: Option<Panel>,
    sidebar_w: f32,
    panel_h: f32,
    panel_dock: super::docks_glue::PanelDock,
}

/// What each project was at the last look, to say only what changed (kept once for the app, not per window), and per group
/// how many of its projects wait for the person out of sight (the title bar's bell: a click walks within the group, so it
/// counts the group; the Dock's count is every window's).
#[derive(Default)]
struct Seen(std::collections::HashMap<gpui::WindowId, Status>, std::collections::HashMap<u64, usize>, usize);
impl gpui::Global for Seen {}

/// A look at every project is due once the current update is over (`review_soon`).
#[derive(Default)]
struct ReviewDue(bool);
impl gpui::Global for ReviewDue {}

/// When a project window was opened, counted up across the run: the list's order of opening. A window id is no such
/// count, since a new window may take the place of one that closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Opened(u64);

impl Default for Opened {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// The rail's state in one window.
#[derive(Default)]
pub(super) struct RailState {
    /// When this window was opened (`Opened`).
    pub(super) opened: Opened,
    /// The once-a-second refresh.
    pub(super) tick: Option<gpui::Task<()>>,
    /// What a program out of sight said when it called for the person (OSC 9/777), for the banner: never the terminal's text.
    note: Option<(gpui::WeakEntity<TerminalView>, String)>,
    /// The row under the pointer: its right slot shows the close button.
    hovered: Option<gpui::WindowId>,
    /// The folder whose name is edited in its header.
    renaming: Option<rail_folders::Renaming>,
    /// The list's keyboard: its focus and the header or row under its cursor.
    focus: Option<gpui::FocusHandle>,
    cursor: Option<rail_menu::RailItem>,
    /// What had the keyboard before the list took it (`rail_give_back_keys`).
    keys_from: Option<gpui::WeakFocusHandle>,
    /// What was typed in the list to jump to a name (`rail_menu::jump_to`), and when the last letter came.
    typed: Option<(String, std::time::Instant)>,
    /// A click on a folder's header that folds it once no second click made it a double click (which renames it).
    fold_later: Option<(u64, gpui::Task<()>)>,
    /// The wait for the running signs' next step (`turn_rail_spinners`).
    spin: Option<gpui::Task<()>>,
    /// The list's scroll position: a cursor move brings its item into view.
    scroll: gpui::ScrollHandle,
    /// What the open menu of the list acts on, and where it opened (its submenus open there too).
    menu_on: Option<(rail_menu::RailItem, gpui::Point<gpui::Pixels>)>,
    /// The folders the *Recent Projects ▸* submenu offered when it opened (`RailCmd::OpenRecent` picks one of them).
    recent_offered: Vec<state::RecentWorkspace>,
    /// The list's left edge is being dragged (`rail_drag`).
    resizing: bool,
    /// The project window this one was opened from as a new project of its group, until it holds a folder: a connection that
    /// fails or a folder picker closed before any folder was chosen closes it and shows that one again (`give_up_new_project`).
    pub(super) opened_by: Option<gpui::WindowId>,
}

/// A terminal or a connection changed: look at every project, from the window that speaks for all, once the current update is
/// over (a window being updated cannot be read, and several changes at once make one look). The tick looks again each second
/// for what no event says (an agent gone quiet, a limit message).
pub(super) fn review_soon(cx: &mut App) {
    cx.default_global::<RailModel>().stale = true;
    if std::mem::replace(&mut cx.default_global::<ReviewDue>().0, true) {
        return;
    }
    cx.defer(|cx| {
        cx.default_global::<ReviewDue>().0 = false;
        if let Some(handle) = shown_project(cx).and_then(|id| Workbench::rail_handle(id, cx)) {
            handle.update(cx, |wb, window, cx| wb.rail_review(window, cx)).ok();
        }
        // The lists of the other groups' windows on screen show the change too.
        cx.refresh_windows();
    });
}

/// A project changed what its row shows (its folder, its branch) without anything to say about it: the next list drawn reads
/// every window again.
pub(super) fn projects_changed(cx: &mut App) {
    cx.default_global::<RailModel>().stale = true;
}

/// What a change of `project` to its status says, for a notice and the banner's title.
fn news(project: &Project) -> String {
    let name = &project.name;
    match project.status {
        Status::Attention => tf("{} needs you", &[name]),
        Status::Limit => tf("{}: limit reached", &[name]),
        Status::Failed if matches!(project.link, Some(Link::Lost(_))) => tf("{}: connection lost", &[name]),
        Status::Failed => tf("{} stopped with an error", &[name]),
        Status::Done => tf("{} finished", &[name]),
        // Never news (`decide`); the name alone.
        Status::Running | Status::Idle => name.clone(),
    }
}

impl Status {
    pub(super) fn label(self) -> SharedString {
        match self {
            Self::Attention => t("Needs you").into(),
            Self::Limit => t("Limit reached").into(),
            Self::Failed => t("Failed").into(),
            Self::Running => t("Running").into(),
            Self::Done => t("Done").into(),
            Self::Idle => t("Idle").into(),
        }
    }

    /// The row's glyph, in the colour of its stripe, so the status is not told by colour alone. Idle has none.
    fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Attention => Some("bell"),
            Self::Limit => Some("gauge"),
            Self::Failed => Some("circle-x"),
            Self::Done => Some("check"),
            // A sign of its own in the row (`rail_view::RowSign::Running`), not a still icon.
            Self::Running => None,
            Self::Idle => None,
        }
    }
}

/// What the status reads from `term`. `launcher`: it is the agent launcher's session; `written`: when its conversation was
/// last written.
fn snapshot(term: &TerminalView, launcher: bool, written: Option<std::time::SystemTime>) -> TermSnapshot {
    TermSnapshot {
        exited: term.has_exited(),
        exit_code: term.exit_code(),
        launcher,
        unseen: term.unseen_finish(),
        activity: term.activity(),
        quiet_for: term.last_output_at().map(|at| at.elapsed()),
        // A time ahead of the clock (it was set back) says nothing.
        transcript_quiet_for: written.and_then(|at| at.elapsed().ok()),
    }
}

/// What the rail reads from one project window.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Project {
    pub(super) id: gpui::WindowId,
    pub(super) name: String,
    /// The SSH host, `None` for this computer.
    pub(super) host: Option<String>,
    /// When its window was opened: the order of the projects no group of the person's orders.
    pub(super) opened: Opened,
    technology: Option<crate::icon_theme::Technology>,
    branch: Option<String>,
    changes: usize,
    sync: String,
    round_trip: Option<Duration>,
    pub(super) status: Status,
    /// What the program that calls for the person said (OSC 9/777), while that call is not seen yet: never the terminal's text.
    osc_message: Option<String>,
    /// The project's own say over its banners (*Notify When Waiting*); Off: it says nothing out of sight, its colour still shows.
    pub(super) mute: Mute,
    /// Another project of the group has the same name: what tells this one apart (`mark_twins`).
    twin: Option<String>,
    /// The person's folder the project is in; else it is in its host's group.
    pub(super) folder: Option<u64>,
    /// The SSH alias of the connection whatever its state (`conn_alias`) and the folder the window holds, `None` while it holds
    /// none: what the person's folders, order and mutes know it by.
    pub(super) key: Option<ProjectKey>,
    /// The panel terminal that asks for the person, to show when walking to the project.
    urgent_tab: Option<usize>,
    /// A limit message on the agent session's screen: its account (provider key, profile) and when it resets.
    limit: Option<(String, u32, Option<String>)>,
    /// The SSH connection when it is not up: being made, being made again, or failed (with why).
    link: Option<Link>,
}

impl Project {
    /// Whether the project out of sight says nothing (*Notify When Waiting* ▸ Off).
    pub(super) fn muted(&self) -> bool {
        self.mute == Mute::Off
    }

    /// What `decide` reads for this project's change: its own *Notify When Waiting* over the setting's `mode`.
    fn notify_ctx(&self, mode: NotifyMode, sound: bool, me: gpui::WindowId, app_active: bool) -> Ctx {
        Ctx { mode, mute: self.mute, watching: app_active && self.id == me, app_active, sound }
    }

    /// Another project shown next to this one, of the same host: in the same folder of the person, or both in their host's group.
    fn beside(&self, other: &Project) -> bool {
        self.id != other.id && self.host == other.host && self.folder == other.folder
    }
}

/// What a row shows after the project's name so two rows never read the same: the parent folder for two of one host in one
/// group (a folder of the person, or the host's group) with that name, the SSH host for a name of another host too (in a
/// folder of projects from several hosts as much as across groups; this computer's own goes without).
pub(super) fn row_detail(project: &Project, all: &[Project]) -> Option<String> {
    if all.iter().any(|q| project.beside(q) && q.name == project.name) {
        return project.key.as_ref().and_then(|(_, path)| std::path::Path::new(path).parent()).map(|d| ui::file_name(&d.to_string_lossy()).to_string());
    }
    host_detail(project, all)
}

/// The SSH host of a project whose name another group has too (this computer's own goes without).
pub(super) fn host_detail(project: &Project, all: &[Project]) -> Option<String> {
    project.host.clone().filter(|_| all.iter().any(|q| q.id != project.id && q.name == project.name && q.host != project.host))
}

/// A line of the list: a folder's header, a host group's header, or `projects[ix]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Line {
    Folder(u64),
    Host(Option<String>),
    Project(usize),
}

/// What the folders know `project` by. A window without a folder gets a key of its own that is never kept (`project_folders`
/// keeps no key with a control character), so it stays in its host's group, in the order it was opened.
fn rail_key(project: &Project) -> ProjectKey {
    project.key.clone().unwrap_or_else(|| (project.host.clone(), format!("\0{}", project.id.as_u64())))
}

/// The list's lines for `projects` as `Folders::display_order` lays them out (the one source of the order): the person's
/// folders, then this computer, then each SSH host in the order its first project was opened, and within a host's group its
/// own order, else the order the projects were opened. Attention never moves a row (the keys and the eye stay on the same place).
pub(super) fn arrange(projects: &[Project], folders: &Folders) -> Vec<Line> {
    let mut by_opening: Vec<usize> = (0..projects.len()).collect();
    by_opening.sort_by_key(|&i| projects[i].opened);
    let open: Vec<ProjectKey> = by_opening.iter().map(|&i| rail_key(&projects[i])).collect();
    let mut lines = Vec::with_capacity(projects.len() + 4);
    for row in folders.display_order(&open) {
        match row {
            Row::Folder(id) => lines.push(Line::Folder(id)),
            Row::Host(host) => lines.push(Line::Host(host)),
            // Two windows of one folder are both listed.
            Row::Project(key) => lines.extend(by_opening.iter().filter(|&&i| rail_key(&projects[i]) == key).map(|&i| Line::Project(i))),
        }
    }
    lines
}

/// `projects` in the order the list shows them (`arrange`), each with its folder (the lists draw from `ordered_lines`).
#[cfg(test)]
pub(super) fn ordered(projects: Vec<Project>, folders: &Folders) -> Vec<Project> {
    ordered_lines(projects, folders).0
}

/// `projects` in the order the list shows them, each with its folder, and the list's lines, whose projects count in that order.
fn ordered_lines(projects: Vec<Project>, folders: &Folders) -> (Vec<Project>, Vec<Line>) {
    let mut lines = arrange(&projects, folders);
    let mut slots: Vec<Option<Project>> = projects.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    let mut folder = None;
    for line in &mut lines {
        match line {
            Line::Folder(id) => folder = Some(*id),
            Line::Host(_) => folder = None,
            Line::Project(ix) => {
                if let Some(p) = slots[*ix].take() {
                    *ix = out.len();
                    out.push(Project { folder, ..p });
                }
            }
        }
    }
    (out, lines)
}

/// `projects` (read from their windows) as a list shows them, with `folders`: in order, each with its mute, the twins named.
fn in_order(projects: Vec<Project>, folders: &Folders) -> (Vec<Project>, Vec<Line>) {
    let (mut out, lines) = ordered_lines(projects, folders);
    for p in &mut out {
        p.mute = p.key.as_ref().map_or(Mute::Default, |k| folders.mute_of(k));
        // Override the saved or folder name only in the list, before disambiguating duplicate names.
        if let Some(name) = p.key.as_ref().and_then(|key| folders.project_label(key)) {
            p.name = name.to_owned();
        }
    }
    mark_twins(&mut out);
    (out, lines)
}

/// The person's folders as a list shows them, for the projects `here` (its own) with `elsewhere` (the keys of the projects of
/// other lists): a folder whose open projects are all elsewhere is left out (it belongs to another window's set); one with
/// none open anywhere (a new one, say) shows in every list.
fn folders_shown(folders: &Folders, here: &[Project], elsewhere: &[ProjectKey]) -> Folders {
    let here: Vec<&ProjectKey> = here.iter().filter_map(|p| p.key.as_ref()).collect();
    let mut folders = folders.clone();
    folders.folders.retain(|f| f.members.iter().any(|k| here.contains(&k)) || !f.members.iter().any(|k| elsewhere.contains(k)));
    folders
}

/// `project` called by its saved name, if it has one.
fn name_as_saved(project: &mut Project, saved: &[(ProjectKey, String)]) {
    if let Some((_, name)) = saved.iter().find(|(key, _)| Some(key) == project.key.as_ref()) {
        project.name = name.clone();
    }
}

/// `projects` (just read) are what the lists draw from now; a window that could not be read keeps what was read of it last.
fn keep_model(mut projects: Vec<Project>, cx: &mut App) {
    let open: Vec<gpui::WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    let model = cx.default_global::<RailModel>();
    let unread: Vec<Project> = model.projects.iter().filter(|p| open.contains(&p.id) && !projects.iter().any(|q| q.id == p.id)).cloned().collect();
    projects.extend(unread);
    model.projects = projects;
    model.stale = false;
}

/// Name the twins (projects of one host in one group with the same name): by branch when their branches differ, else by
/// parent folder.
fn mark_twins(projects: &mut [Project]) {
    for i in 0..projects.len() {
        let p = &projects[i];
        let mut twins = projects.iter().filter(|q| p.beside(q) && q.name == p.name).peekable();
        if twins.peek().is_none() {
            continue;
        }
        let branch_differs = twins.any(|q| q.branch != p.branch);
        let parent = || p.key.as_ref().and_then(|(_, path)| std::path::Path::new(path).parent()).map(|d| ui::file_name(&d.to_string_lossy()).to_string());
        let twin = if branch_differs { p.branch.clone().or_else(parent) } else { parent() };
        projects[i].twin = twin;
    }
}

/// The project `step` places from `from` in `list` (wrapping), or the first one that needs the person after it (`urgent`).
pub(super) fn step_from(list: &[Project], from: gpui::WindowId, step: isize, urgent: bool) -> Option<gpui::WindowId> {
    let at = list.iter().position(|p| p.id == from)?;
    let n = list.len() as isize;
    (1..n).map(|k| &list[(at as isize + step * k).rem_euclid(n) as usize]).find(|p| !urgent || p.status.needs_you()).map(|p| p.id)
}

/// The last switch begun in each group (`begin_switch`).
#[derive(Default)]
struct Switches(std::collections::HashMap<u64, u64>);
impl gpui::Global for Switches {}

/// A switch begins in `group`: the earlier ones of the group no longer bring their window forward. Its number.
fn begin_switch(group: u64, cx: &mut App) -> u64 {
    let last = cx.default_global::<Switches>().0.entry(group).or_default();
    *last += 1;
    *last
}

/// Whether switch `number` is still the last one begun in `group`.
fn switch_is_current(group: u64, number: u64, cx: &App) -> bool {
    cx.try_global::<Switches>().and_then(|s| s.0.get(&group)) == Some(&number)
}

/// Bring `target` forward once it has drawn where it was put (behind the window in front), and hide `previous` then; a window
/// that does not draw within a moment comes forward anyway. A switch of its group begun since wins: this one's window, which
/// one that drew sooner or came forward late, steps back instead.
pub(crate) fn bring_forward_when_drawn(target: &mut Window, previous: Option<gpui::AnyWindowHandle>, cx: &mut App) {
    let group = rail_groups::group_of(target.window_handle().window_id(), cx);
    let number = begin_switch(group, cx);
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finish = {
        let done = done.clone();
        move |target: &mut Window, cx: &mut App| {
            if done.replace(true) {
                return;
            }
            if !switch_is_current(group, number, cx) {
                let id = target.window_handle().window_id();
                if shown_in_group(group, cx) != Some(id) {
                    target.hide_window();
                }
                return;
            }
            target.activate_window();
            if let Some(previous) = previous {
                previous.update(cx, |_, window, _| window.hide_window()).ok();
            }
        }
    };
    let late = finish.clone();
    let handle = target.window_handle();
    target.on_next_frame(finish);
    target.refresh();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(250)).await;
        cx.update_window(handle, |_, window, cx| late(window, cx)).ok();
    })
    .detach();
}

/// The projects open when Codeyard last quit, set by set (`rail_groups::LastProjects`), for *Reopen Last Projects* and a start
/// with `window.restoreSession` or `window.startup: continue`.
const LAST_KEY: &str = "projects_last";

/// What was last written under `LAST_KEY`, so the tick writes only a change.
#[derive(Default)]
struct LastWritten(Option<String>);
impl gpui::Global for LastWritten {}

/// Note the open projects (this computer's and SSH ones), each set (window group) in the order its windows were opened, and
/// the one on screen, for the next start. Kept up to date by the tick (a crash or a forced quit keeps them too) and once more
/// as the app quits, before any window goes.
pub(crate) fn remember_open_projects(cx: &mut App) {
    let mut windows: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    windows.sort_by_cached_key(|w| w.read_with(cx, |wb, _| wb.chrome.rail.opened).ok());
    let ids: Vec<gpui::WindowId> = windows.iter().map(|w| w.window_id()).collect();
    let mut seen: Vec<rail_groups::Key> = Vec::new();
    let mut last = rail_groups::LastProjects::default();
    for group in rail_groups::split_by_group(&ids, cx) {
        let mut keys = Vec::new();
        for id in group {
            let Some(w) = windows.iter().find(|w| w.window_id() == id) else { continue };
            if let Ok(Some(key)) = w.read_with(cx, |wb, cx| wb.workspace_key(cx))
                && !seen.contains(&key)
            {
                seen.push(key.clone());
                keys.push(key);
            }
        }
        if !keys.is_empty() {
            last.groups.push(keys);
        }
    }
    let front = shown_project(cx).and_then(|id| windows.iter().find(|w| w.window_id() == id).copied());
    last.front = front.and_then(|w| w.read_with(cx, |wb, cx| wb.workspace_key(cx)).ok().flatten());
    let Some(first) = windows.first() else { return };
    let saved = first.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(LAST_KEY))).ok().flatten();
    // A saved set of several is kept until this run wrote one; a saved single project (or none) is simply replaced.
    let may_shrink = cx.try_global::<LastWritten>().is_some_and(|l| l.0.is_some()) || saved.is_none_or(|s| LastProjects::parse(&s).all().count() <= 1);
    let Some(value) = rail_groups::set_to_keep(&last, may_shrink) else { return };
    if cx.try_global::<LastWritten>().and_then(|l| l.0.as_ref()) == Some(&value) {
        return;
    }
    cx.default_global::<LastWritten>().0 = Some(value.clone());
    let _ = first.read_with(cx, |wb, _| wb.persist.state.as_ref().map(|s| s.set(LAST_KEY, &value)));
}

impl Workbench {
    /// The SSH alias of the window's connection whatever its state (`None` on this computer).
    pub(super) fn conn_alias(&self) -> Option<String> {
        let alias = match &self.remote.conn {
            Conn::Local => return None,
            Conn::Connecting { alias, .. } | Conn::Connected { alias } | Conn::Reconnecting { alias, .. } | Conn::Failed { alias, .. } => alias,
        };
        (alias != LOCAL_AGENT_ALIAS && !alias.is_empty()).then(|| alias.clone())
    }

    /// The projects of the last run that are not open now, set after set.
    pub(super) fn last_projects(&self, cx: &App) -> Vec<(Option<String>, String)> {
        self.last_sets(cx).all().cloned().collect()
    }

    /// The last run's sets of projects without those open now.
    fn last_sets(&self, cx: &App) -> LastProjects {
        let Some(saved) = self.persist.state.as_ref().and_then(|s| s.get(LAST_KEY)) else { return LastProjects::default() };
        // This window is asked itself: it may be drawing (the Welcome page), and reading a window from inside its own update panics.
        let open: Vec<_> = cx
            .windows()
            .into_iter()
            .filter(|w| *w != self.window_handle)
            .filter_map(|w| w.downcast::<Workbench>())
            .filter_map(|w| w.read_with(cx, |wb, cx| wb.workspace_key(cx)).ok().flatten())
            .chain(self.workspace_key(cx))
            .collect();
        LastProjects::parse(&saved).without(&open, MAX_PROJECTS)
    }

    /// "Projects: Reopen Last Projects" (and a start with `window.restoreSession`): every project of the last run comes back
    /// (with its terminals, which the terminal daemon kept), each set as it was: the first set in this window's list, each in its
    /// own window behind this one (this window takes the set's front project if it is empty), every other set in a window of its
    /// own beside this one. The project that was on screen is in front again. SSH projects come back on their own hosts.
    pub(super) fn reopen_last_projects(&mut self, _: &ReopenLastProjects, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.last_sets(cx).fronts_first();
        if last.groups.is_empty() {
            self.notify(NoticeSource::App, Notice::Info(t("No other project was open when Codeyard last quit.").into()));
            return cx.notify();
        }
        let front = last.front.clone();
        let mut sets = last.groups.into_iter();
        let first = sets.next().unwrap_or_default();
        let others: Vec<_> = sets.collect();
        let (here, rest) = crate::update_restart::split_last(first, self.workspace_key(cx).is_none());
        if let Some((host, path)) = here {
            self.reopen(host, path, window, cx);
        }
        let asking = window.window_handle();
        cx.defer(move |cx| crate::update_restart::reopen_sets(asking, rest, others, front, cx));
    }

    /// The limit message on the main terminal's screen (the agent session's, else the first terminal's), if any. It reads the
    /// screen's text: only a look at every project does (`look_at_projects`), never a frame.
    fn scan_limit(&self, cx: &App) -> Option<agent_limits::Limit> {
        let main = self.agent_terminal().or_else(|| self.terminals.first().cloned())?;
        agent_limits::detect(&main.read(cx).a11y_view().0)
    }

    fn rail_project(&self, id: gpui::WindowId, cx: &App) -> Project {
        let launcher = self.agent_terminal();
        let summary = launcher.as_ref().and_then(|_| self.agent_summary());
        // As the last look read it (`look_at_projects`).
        let written = cx.try_global::<AgentWrites>().and_then(|w| w.0.get(&id).copied());
        let main = launcher.clone().or_else(|| self.terminals.first().cloned());
        let (limited, limit) = match &main {
            None => (false, None),
            Some(main) => {
                let main = main.read(cx);
                // A limit message the person has said to ignore (the account was marked available) is not one.
                let quiet = summary
                    .as_ref()
                    .is_some_and(|agent| cx.try_global::<Limits>().is_some_and(|limits| limits.is_quiet(agent.provider.key(), agent.profile, now_secs())));
                // As the last look read the screen (`scan_limit`).
                let limit = cx.try_global::<ScreenLimits>().and_then(|s| s.0.get(&id).cloned()).filter(|_| !quiet);
                // A limit seen earlier (it may have scrolled away) or marked by hand still counts until it can have reset.
                let marked = summary.as_ref().is_some_and(|agent| {
                    cx.try_global::<Limits>().is_some_and(|limits| limits.limited(agent.provider.key(), agent.profile, now_secs()).is_some())
                });
                // A session that ended has no limit to wait for.
                let limited = !main.has_exited() && (limit.is_some() || marked);
                let limit = limit.zip(summary.as_ref()).map(|(limit, agent)| (agent.provider.key().to_string(), agent.profile, limit.resets));
                (limited, limit)
            }
        };
        let link = match &self.remote.conn {
            Conn::Connecting { .. } | Conn::Reconnecting { .. } => Some(Link::Connecting),
            Conn::Failed { message, .. } => Some(Link::Lost(message.to_string())),
            Conn::Local | Conn::Connected { .. } => None,
        };
        // Every terminal counts, a dev server or a watcher in another tab as much as the agent, and those in the editor area or
        // a window of their own as much as the panel's. Those and the launcher's session come after the panel's tabs, so an
        // urgent index past them is not a tab to show.
        let moved = self.editor_terminals().chain(self.chrome.detached.iter().map(|d| &d.term)).filter(|t| launcher.as_ref() != Some(*t));
        let terms: Vec<TermSnapshot> = self
            .terminals
            .iter()
            .map(|t| snapshot(t.read(cx), false, None))
            .chain(moved.map(|t| snapshot(t.read(cx), false, None)))
            .chain(launcher.as_ref().map(|t| snapshot(t.read(cx), true, written)))
            .collect();
        let (status, urgent) = project_status(&terms, link.as_ref(), limited);
        let urgent_tab = urgent.filter(|ix| *ix < self.terminals.len());
        let osc_message = self
            .chrome
            .rail
            .note
            .as_ref()
            .filter(|(term, _)| term.upgrade().is_some_and(|t| t.read(cx).unseen_finish() == Some(crate::terminal::Finished::Attention)))
            .map(|(_, note)| note.clone());
        Project {
            id,
            name: self.root(cx).or_else(|| self.remote.wanted_path.clone()).map(|p| ui::file_name(&p).to_string()).unwrap_or_else(|| match self.conn_alias() {
                Some(alias) => t("No folder yet").to_string() + " · " + &alias,
                None => "Codeyard".to_string(),
            }),
            // The SSH alias (its group), also while it connects or after it failed.
            host: self.conn_alias(),
            opened: self.chrome.rail.opened,
            mute: Mute::Default,
            folder: None,
            technology: self.roots.primary.read(cx).technology(),
            branch: self.vcs.branch.as_ref().map(ToString::to_string),
            round_trip: self.remote.host.round_trip(),
            sync: self.vcs.status.as_ref().map(|s| crate::git::counts_label(s.ahead, s.behind)).unwrap_or_default(),
            changes: self.vcs.status.as_ref().map_or(0, |s| s.changes.len()),
            status,
            osc_message,
            twin: None,
            // The connection's alias in every state of the link (`folder_alias` has none while a link is first made), so the
            // project keeps its folder, order and mute.
            key: self.rail_key_here(cx),
            urgent_tab,
            limit,
            link,
        }
    }

    /// The projects of this window's group (`rail_groups`) in rail order: what its list shows and walks. A window being updated
    /// right now (one that opened this one, say) cannot be read and is left out: `update` says so where `read_with` would panic.
    pub(super) fn rail_projects(&self, window: &Window, cx: &mut App) -> Vec<Project> {
        self.read_projects(true, window, cx)
    }

    /// Every open project window, of every group: what the Dock's count, the banners and the limits look at.
    pub(super) fn all_projects(&self, window: &Window, cx: &mut App) -> Vec<Project> {
        self.read_projects(false, window, cx)
    }

    fn read_projects(&self, group_only: bool, window: &Window, cx: &mut App) -> Vec<Project> {
        self.load_projects_state(cx);
        let me = window.window_handle().window_id();
        let mut projects = self.read_windows(window, cx);
        if group_only {
            projects.retain(|p| rail_groups::same_group(p.id, me, cx));
        }
        in_order(projects, &cx.global::<ProjectsOpen>().folders).0
    }

    /// Every project window that can be read now (this one first), each called by its saved name if it has one (projects.jsonc,
    /// the ★ of ⌃R), in no order. A window being updated right now (one that opened this one, say) cannot be read and is left
    /// out: `update` says so where `read_with` would panic.
    fn read_windows(&self, window: &Window, cx: &mut App) -> Vec<Project> {
        let me = window.window_handle().window_id();
        let mut out = vec![self.rail_project(me, cx)];
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()) {
            if handle.window_id() != me
                && let Ok(project) = handle.update(cx, |wb, _, cx| wb.rail_project(handle.window_id(), cx))
            {
                out.push(project);
            }
        }
        let saved = saved_names(self.projects_path(), false, cx);
        for p in &mut out {
            name_as_saved(p, &saved);
        }
        out
    }

    /// Look at every project: read each main terminal's screen for a limit message and the saved names' file for a change, then
    /// every window, for the lists to draw from (`RailModel`). Every project, in the lists' order, for what is said of them.
    fn look_at_projects(&self, window: &Window, cx: &mut App) -> Vec<Project> {
        self.load_projects_state(cx);
        let me = window.window_handle().window_id();
        let mut limits: std::collections::HashMap<gpui::WindowId, agent_limits::Limit> = std::collections::HashMap::new();
        let mut writes: std::collections::HashMap<gpui::WindowId, std::time::SystemTime> = std::collections::HashMap::new();
        limits.extend(self.scan_limit(cx).map(|l| (me, l)));
        writes.extend(self.agent_last_written().map(|at| (me, at)));
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).filter(|h| h.window_id() != me) {
            if let Ok((limit, written)) = handle.update(cx, |wb, _, cx| (wb.scan_limit(cx), wb.agent_last_written())) {
                limits.extend(limit.map(|limit| (handle.window_id(), limit)));
                writes.extend(written.map(|at| (handle.window_id(), at)));
            }
        }
        cx.set_global(ScreenLimits(limits));
        cx.set_global(AgentWrites(writes));
        saved_names(self.projects_path(), true, cx);
        let projects = self.read_windows(window, cx);
        keep_model(projects.clone(), cx);
        in_order(projects, &cx.global::<ProjectsOpen>().folders).0
    }

    /// What this window's list draws: its projects in order, the folders it shows and its lines, from what was read of every
    /// window (`RailModel`) and this window's own project read now. Every window is read again only after a change no look
    /// has read yet (`review_soon`, the list opened) or when a window opened or closed.
    fn rail_view_model(&self, window: &Window, cx: &mut App) -> (Vec<Project>, Folders, Vec<Line>) {
        self.load_projects_state(cx);
        let me = window.window_handle().window_id();
        let open: Vec<gpui::WindowId> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).map(|w| w.window_id()).collect();
        let model = cx.default_global::<RailModel>();
        let same_windows = model.projects.len() == open.len() && model.projects.iter().all(|p| open.contains(&p.id));
        if model.stale || !same_windows {
            let projects = self.read_windows(window, cx);
            keep_model(projects, cx);
        } else {
            let saved = saved_names(self.projects_path(), false, cx);
            let mut own = self.rail_project(me, cx);
            name_as_saved(&mut own, &saved);
            if let Some(entry) = cx.default_global::<RailModel>().projects.iter_mut().find(|p| p.id == me) {
                *entry = own;
            }
        }
        let group = rail_groups::group_of(me, cx);
        let (here, elsewhere): (Vec<Project>, Vec<Project>) =
            cx.global::<RailModel>().projects.iter().cloned().partition(|p| rail_groups::group_of(p.id, cx) == group);
        let elsewhere: Vec<ProjectKey> = elsewhere.into_iter().filter_map(|p| p.key).collect();
        let folders = folders_shown(&cx.global::<ProjectsOpen>().folders, &here, &elsewhere);
        let (projects, lines) = in_order(here, &folders);
        (projects, folders, lines)
    }

    /// The person's folders as this window's list shows them (`folders_shown`), the other lists' projects read now.
    pub(super) fn rail_folders_shown(&self, projects: &[Project], window: &Window, cx: &mut App) -> Folders {
        let me = window.window_handle().window_id();
        let mut elsewhere: Vec<ProjectKey> = Vec::new();
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()) {
            if handle.window_id() != me
                && !rail_groups::same_group(handle.window_id(), me, cx)
                && let Ok(Some(key)) = handle.update(cx, |wb, _, cx| wb.rail_key_here(cx))
            {
                elsewhere.push(key);
            }
        }
        folders_shown(&cx.global::<ProjectsOpen>().folders, projects, &elsewhere)
    }

    /// The windows this window's list shows, in its order.
    #[cfg(test)]
    pub(crate) fn rail_project_ids_for_test(&self, window: &Window, cx: &mut App) -> Vec<gpui::WindowId> {
        self.rail_projects(window, cx).into_iter().map(|p| p.id).collect()
    }

    fn rail_handle(id: gpui::WindowId, cx: &App) -> Option<gpui::WindowHandle<Workbench>> {
        cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).find(|h| h.window_id() == id)
    }

    fn layout(&self) -> Layout {
        let c = &self.chrome;
        Layout { panel: c.panel, sidebar_w: c.sidebar_w, panel_h: c.panel_h, panel_dock: c.panel_dock }
    }

    fn take_layout(&mut self, l: Layout) {
        let c = &mut self.chrome;
        (c.panel, c.sidebar_w, c.panel_h, c.panel_dock) = (l.panel, l.sidebar_w, l.panel_h, l.panel_dock);
    }

    /// Show project `id` where this window is: it takes this window's layout, is put just behind it without animation, and once
    /// it has drawn there it comes forward and this one steps back, so nothing on screen but the content changes. Its waiting
    /// terminal, if any, gets the keyboard. In native fullscreen (a Space of its own) the other window is only brought forward.
    pub(crate) fn switch_to_project(&mut self, id: gpui::WindowId, window: &mut Window, cx: &mut Context<Self>) {
        let me = window.window_handle();
        if id == me.window_id() {
            return;
        }
        let Some(handle) = Self::rail_handle(id, cx) else { return };
        // A project of another group (a banner, a notice, a folder already open there) is shown where its own group is: that
        // group's window on screen switches to it, and this window stays as it is.
        if !rail_groups::same_group(id, me.window_id(), cx) {
            cx.defer(move |cx| show_project(id, cx));
            return;
        }
        self.rail_give_back_keys(window, cx);
        let frame = (!window.is_fullscreen()).then(|| window.platform_frame()).flatten();
        let layout = self.layout();
        set_shown(id, cx);
        handle
            .update(cx, |wb, target, cx| {
                wb.take_layout(layout);
                if let Some(ix) = wb.rail_project(id, cx).urgent_tab {
                    wb.chrome.panel_open = true;
                    wb.chrome.bottom = Bottom::Terminal;
                    wb.select_terminal(ix, target, cx);
                }
                cx.notify();
                match frame {
                    Some(frame) => {
                        target.place_window_at(frame);
                        bring_forward_when_drawn(target, Some(me), cx);
                    }
                    None => target.activate_window(),
                }
            })
            .ok();
    }

    fn rail_step(&mut self, step: isize, urgent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let projects = self.rail_projects(window, cx);
        // Nobody waits: nothing to say while the person moves around.
        if let Some(id) = step_from(&projects, window.window_handle().window_id(), step, urgent) {
            self.switch_to_project(id, window, cx);
        }
    }

    pub(super) fn next_project(&mut self, _: &NextProject, window: &mut Window, cx: &mut Context<Self>) {
        self.rail_step(1, false, window, cx);
    }

    pub(super) fn previous_project(&mut self, _: &PreviousProject, window: &mut Window, cx: &mut Context<Self>) {
        self.rail_step(-1, false, window, cx);
    }

    pub(super) fn next_project_needing_me(&mut self, _: &NextProjectNeedingMe, window: &mut Window, cx: &mut Context<Self>) {
        self.rail_step(1, true, window, cx);
    }

    pub(super) fn toggle_project_rail(&mut self, _: &ToggleProjectRail, _: &mut Window, cx: &mut Context<Self>) {
        self.flip_projects(cx);
    }

    /// Open or close the projects list in every window.
    pub(super) fn flip_projects(&mut self, cx: &mut Context<Self>) {
        self.load_projects_state(cx);
        let open = {
            let state = cx.global_mut::<ProjectsOpen>();
            state.open = !state.open;
            state.open
        };
        // Opened, it reads every window once: they were not looked at for it while it was closed.
        cx.default_global::<RailModel>().stale = true;
        if let Some(s) = &self.persist.state {
            let _ = s.set(OPEN_KEY, if open { "1" } else { "0" });
        }
        cx.refresh_windows();
    }

    /// Read whether the list was open, and the folders, from the last run (once per run). A store that holds no folders yet
    /// takes the folded groups of an earlier version; a damaged or oversized one is not read (`Folders::parse`).
    pub(super) fn load_projects_state(&self, cx: &mut App) {
        if cx.has_global::<ProjectsOpen>() {
            return;
        }
        let state = self.persist.state.as_ref();
        let open = state.and_then(|s| s.get(OPEN_KEY)).is_some_and(|v| v == "1");
        let (folders, unreadable) = match state.and_then(|s| s.get(FOLDERS_KEY)) {
            Some(saved) => match Folders::parse(&saved) {
                Some(folders) => (folders, None),
                None => (Folders::default(), Some(saved)),
            },
            None => (state.and_then(|s| s.get(FOLDED_KEY)).map(|old| Folders::migrate_folded(&old)).unwrap_or_default(), None),
        };
        let width = state.and_then(|s| s.get(WIDTH_KEY)).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.);
        let mut folders = folders;
        folders.pinned = state.map(|s| s.pinned_workspaces()).unwrap_or_default();
        cx.set_global(ProjectsOpen { open, folders, width, layout: self.saved_project_layout(), unreadable });
    }

    /// Change the folders (`edit`), keep them for the next start and redraw every window's list. Saved folders that could not
    /// be read are kept aside first, never written over.
    pub(super) fn edit_folders<R>(&self, cx: &mut App, edit: impl FnOnce(&mut Folders) -> R) -> R {
        self.load_projects_state(cx);
        let state = cx.global_mut::<ProjectsOpen>();
        let out = edit(&mut state.folders);
        if let Some(s) = &self.persist.state {
            let kept = state.unreadable.as_ref().is_none_or(|raw| s.set(UNREADABLE_FOLDERS_KEY, raw).is_ok());
            if kept {
                state.unreadable = None;
                if let Some(v) = state.folders.to_json() {
                    let _ = s.set(FOLDERS_KEY, &v);
                }
            }
        }
        cx.refresh_windows();
        out
    }

    fn toggle_group(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        self.edit_folders(cx, |f| f.toggle_host(host));
    }

    /// "Projects: Go to Project…" (*Cmd+Alt+P*): every project by name, the last one you were in first, so Enter goes back and a
    /// few letters reach any other.
    pub(super) fn go_to_project(&mut self, _: &GoToProject, window: &mut Window, cx: &mut Context<Self>) {
        let me = window.window_handle().window_id();
        let projects = self.rail_projects(window, cx);
        let recent = cx.try_global::<Shown>().map(|s| s.0.clone()).unwrap_or_default();
        let order: Vec<usize> = by_recency(&projects, &recent).into_iter().filter(|&i| projects[i].id != me).collect();
        if order.is_empty() {
            self.notify(NoticeSource::App, Notice::Info(t("No other project is open.").into()));
            return cx.notify();
        }
        let items: Vec<PickItem> = order
            .iter()
            .map(|&i| {
                let p = &projects[i];
                PickItem { label: p.name.clone().into(), detail: Some(go_to_detail(p).into()), keys: None }
            })
            .collect();
        let ids = order.iter().map(|&i| projects[i].id).collect();
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Go to a project"), "", None, cx));
        self.show_overlay(picker, OverlayKind::GoToProject(ids), window, cx);
    }

    /// In the title bar: a bell with how many other projects wait for you; a click goes to the next one (*Cmd+Alt+A*). It
    /// shows whether the list is open or not, so a waiting agent is seen from anywhere.
    pub(super) fn waiting_chip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let group = rail_groups::group_of(self.window_handle.window_id(), cx);
        let waiting = cx.try_global::<Seen>().and_then(|s| s.1.get(&group).copied()).unwrap_or(0);
        if waiting == 0 || self.chrome.zen.is_some() {
            return None;
        }
        let tip: SharedString = crate::i18n::tn("{} project waits for you", "{} projects wait for you", waiting, &[&waiting]).into();
        Some(
            div()
                .id("tb-waiting")
                .flex()
                .items_center()
                .gap(px(3.))
                .h(px(22.))
                .px(px(theme::SPACE[2]))
                .mr(px(theme::SPACE[2]))
                .rounded(px(theme::radius::MD))
                .border_1()
                .border_color(c(p.border))
                .cursor_pointer()
                .text_size(px(text::XS.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(c(p.text))
                .hover(|d| d.bg(c(p.surface_hover)))
                .child(ui::icon("bell", 12., p.text))
                .child(waiting.to_string())
                .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.next_project_needing_me(&NextProjectNeedingMe, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// Whether the projects list is open (the title bar's right toggle shows it when no view lives in the secondary side bar).
    pub(super) fn projects_open(cx: &App) -> bool {
        cx.try_global::<ProjectsOpen>().is_some_and(|o| o.open)
    }

    /// This window is closing: the next project in the rail (else the one before) takes its place, so closing one project never
    /// leaves an empty screen while others are open behind it.
    pub(crate) fn rail_hand_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_closed(window, cx);
        let me = window.window_handle().window_id();
        let projects = self.rail_projects(window, cx);
        let at = projects.iter().position(|p| p.id == me);
        let next = at.and_then(|at| projects.get(at + 1).or_else(|| at.checked_sub(1).and_then(|before| projects.get(before))));
        if let Some(next) = next.map(|p| p.id) {
            self.switch_to_project(next, window, cx);
        }
    }

    /// The "+" of the rail: a folder of this computer, opened as a project where this window is.
    pub(super) fn rail_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked =
            cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t("Open").to_string().into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                for path in paths {
                    this.update_in(cx, |this, window, cx| this.rail_open_path(&path.to_string_lossy(), window, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Opens the folder `path` as a project: the window that already holds it if there is one, else a new one with a terminal.
    pub(super) fn rail_open_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(dir) = std::fs::canonicalize(path)
            .map(|dir| ui::local_path(&dir))
            .and_then(|dir| std::fs::metadata(&dir).and_then(|meta| if meta.is_dir() { Ok(dir) } else { Err(std::io::ErrorKind::NotADirectory.into()) }))
        else {
            self.notify(NoticeSource::App, Notice::Info(tf("{} is not a folder, or it no longer exists.", &[&tilde(path)]).into()));
            return cx.notify();
        };
        // Open anywhere already (this list or another window's): shown where it is, never opened twice.
        if let Some(project) = self.all_projects(window, cx).iter().find(|p| p.key.as_ref() == Some(&(None, dir.clone()))) {
            return self.switch_to_project(project.id, window, cx);
        }
        let projects = self.rail_projects(window, cx);
        if projects.len() >= MAX_PROJECTS {
            return self.list_is_full(cx);
        }
        // An empty window takes the folder itself; one connected to an SSH host would open that path on the server.
        if !self.holds_workspace(cx) {
            self.open_path(&dir, window, cx);
            return;
        }
        self.open_as_new_project(window, cx, move |wb, window, cx| {
            wb.open_path(&dir, window, cx);
            wb.new_terminal(&NewTerminal, window, cx);
        });
    }

    /// No project more fits in the list: say so.
    pub(super) fn list_is_full(&mut self, cx: &mut Context<Self>) {
        self.notify(NoticeSource::App, Notice::Info(tf("The list holds up to {} projects; close one first.", &[&MAX_PROJECTS]).into()));
        cx.notify();
    }

    /// When this window already holds a project, run `open` (a folder, a recent, an SSH connection) in a new project window that
    /// takes this one's place instead of replacing the project here, whose terminals (an agent at work) would stop. `false`: this
    /// window is empty, so the caller opens it here.
    pub(super) fn open_as_new_project(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) -> bool {
        if !self.holds_workspace(cx) {
            return false;
        }
        if self.rail_projects(window, cx).len() >= MAX_PROJECTS {
            self.list_is_full(cx);
            return true;
        }
        // Once this window's update is over: the new window takes its exact place, which cannot be read while it is updating.
        let me = window.window_handle();
        cx.defer(move |cx| {
            if let Some(handle) = crate::update_restart::project_window(cx, crate::NewWindow::Beside(me)) {
                handle
                    .update(cx, |wb, window, cx| {
                        wb.chrome.rail.opened_by = Some(me.window_id());
                        open(wb, window, cx);
                        // A folder of this computer is there at once: nothing to go back from.
                        if wb.root(cx).is_some() {
                            wb.chrome.rail.opened_by = None;
                        }
                    })
                    .ok();
            }
        });
        true
    }

    /// A new project window that never got a folder (its connection failed, or its folder picker was closed before one was
    /// chosen) closes, and the project it was opened from is shown again, with `message` (why) said there.
    pub(super) fn give_up_new_project(&mut self, message: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(opener) = self.chrome.rail.opened_by else { return };
        if self.root(cx).is_some() {
            return;
        }
        self.chrome.rail.opened_by = None;
        let Some(back) = Self::rail_handle(opener, cx) else { return };
        let me = window.window_handle();
        self.switch_to_project(opener, window, cx);
        cx.defer(move |cx| {
            if let Some(message) = message {
                back.update(cx, |wb, _, cx| {
                    wb.notify(NoticeSource::Remote, Notice::Error(message));
                    cx.notify();
                })
                .ok();
            }
            me.update(cx, |_, window, _| window.remove_window()).ok();
        });
    }

    /// Close project `id` the way closing its window does (unsaved changes are backed up or asked about in that window), asking
    /// first while a command or an agent runs in it, since closing it ends them. A project out of sight closes where it is, and
    /// the person stays where they are; it is shown only when it has to ask.
    fn rail_close(&mut self, id: gpui::WindowId, window: &mut Window, cx: &mut Context<Self>) {
        let here = window.window_handle();
        let Some(handle) = Self::rail_handle(id, cx) else { return };
        let shown = id == here.window_id();
        // Deferred: this window is being updated, and the one to close may have to be read.
        cx.defer(move |cx| {
            // `None`: an update is being installed and holds the window, or it closed; else whether it has to ask first.
            let ask = handle
                .update(cx, |wb, window, cx| {
                    if wb.hold_close_for_install(window, cx) {
                        return None;
                    }
                    let running = wb.running_work(cx);
                    if running > 0 || !wb.prepare_quit(cx) {
                        return Some(true);
                    }
                    wb.remove_closed_project(shown, window, cx);
                    Some(false)
                })
                .ok()
                .flatten();
            if ask != Some(true) {
                return;
            }
            // It asks: in front, so the question is seen.
            if !shown {
                here.update(cx, |_, window, cx| {
                    if let Some(wb) = window.root::<Workbench>().flatten() {
                        wb.update(cx, |wb, cx| wb.switch_to_project(id, window, cx));
                    }
                })
                .ok();
            }
            cx.defer(move |cx| {
                handle.update(cx, |wb, window, cx| wb.close_asking(window, cx)).ok();
            });
        });
    }

    /// Close this project once the person said so: first whether to end what runs in it, then (unless its changes are backed
    /// up) whether to leave its unsaved changes.
    fn close_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.running_work(cx);
        if running == 0 {
            return self.close_unless_unsaved(window, cx);
        }
        let name = self.root(cx).map(|root| ui::file_name(&root).to_string()).unwrap_or_else(|| t("this project").to_string());
        let answer = crate::questions::close_project(&name, running).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update_in(cx, |this, window, cx| this.close_unless_unsaved(window, cx)).ok();
            }
        })
        .detach();
    }

    /// Close this project (on screen: the next one takes its place), or ask about its unsaved changes first.
    fn close_unless_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prepare_quit(cx) {
            self.remove_closed_project(true, window, cx);
        } else {
            self.confirm_close(window, cx);
        }
    }

    /// This project's window goes; on screen (`shown`), the next project of the list takes its place first.
    fn remove_closed_project(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if shown {
            self.rail_hand_over(window, cx);
        } else {
            self.remember_closed(window, cx);
        }
        window.remove_window();
    }

    /// Once a second, from the window that speaks for all: note limit messages, and look at every
    /// project for what no event says (`review_soon` says the rest at once).
    pub(super) fn start_rail_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chrome.rail.tick.is_some() {
            return;
        }
        self.chrome.rail.tick = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this
                    .update_in(cx, |this, window, cx| {
                        // One window speaks for all: the one in front, or the last one that was while the app is in the background.
                        let me = window.window_handle().window_id();
                        if window.is_window_active() {
                            set_shown(me, cx);
                        }
                        if shown_project(cx) == Some(me) {
                            this.rail_tick(window, cx);
                        } else if shown_in_group(rail_groups::group_of(me, cx), cx) == Some(me) {
                            // The window on screen of another group redraws its own list.
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    fn rail_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A minimized window may not render when a system banner is clicked.
        #[cfg(windows)]
        self.open_clicked_banner(window, cx);
        let projects = self.look_at_projects(window, cx);
        // What was kept of windows that closed since.
        let open: Vec<gpui::WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
        rail_groups::forget_closed(&open, cx);
        cx.default_global::<Shown>().0.retain(|id| open.contains(id));
        // A limit message marks its account, for the Agents panel's account choice.
        let now = now_secs();
        for (provider, profile, resets) in projects.iter().filter_map(|p| p.limit.clone()) {
            cx.default_global::<Limits>().mark(&provider, profile, resets, now);
        }
        self.announce(&projects, window, cx);
        // Deferred: every project window is read, this one among them.
        cx.defer(remember_open_projects);
        cx.notify();
    }

    /// Look at every project now and say what changed (`review_soon`).
    fn rail_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let projects = self.look_at_projects(window, cx);
        self.announce(&projects, window, cx);
        cx.notify();
    }

    /// Count the projects that need the person on the Dock, and say what changed in each since the last look as
    /// `rail_notify::decide` rules: a notice here, a banner, the chime, a bounce.
    fn announce(&mut self, projects: &[Project], window: &Window, cx: &mut Context<Self>) {
        let me = window.window_handle().window_id();
        let active = cx.active_window().is_some();
        let settings = cx.global::<crate::settings::Settings>();
        let (mode, sound, bells) = (settings.terminal_system_notifications, settings.terminal_notification_sound, settings.terminal_notifications);
        let needs = projects.iter().filter(|p| p.status.needs_you() && (p.id != me || !active)).count();
        // Per group, the projects that wait other than the one on screen there.
        let mut by_group: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
        for p in projects.iter().filter(|p| p.status.needs_you()) {
            let group = rail_groups::group_of(p.id, cx);
            if !active || shown_in_group(group, cx) != Some(p.id) {
                *by_group.entry(group).or_default() += 1;
            }
        }
        let seen = cx.default_global::<Seen>();
        seen.1 = by_group;
        #[cfg(all(windows, not(test)))]
        crate::windows_attention::badge(window, needs);
        if needs != seen.2 {
            #[cfg(not(windows))]
            crate::dock_attention::set_badge(needs);
            seen.2 = needs;
        }
        let mut said = Vec::new();
        let mut bounce = false;
        for project in projects {
            let prev = seen.0.insert(project.id, project.status);
            let ctx = project.notify_ctx(mode, sound, me, active);
            // With `terminal.notifications` off a call for the person flags the project and says nothing.
            let fx = if project.status == Status::Attention && !bells { Effects::default() } else { decide(prev, project.status, &ctx) };
            bounce |= fx.bounce;
            if fx != Effects::default() {
                // What the program said belongs to its call for the person, not to a failure or a lost link after it.
                let note = project.osc_message.clone().filter(|_| project.status == Status::Attention);
                said.push((project.id, news(project), note, fx));
            }
        }
        seen.0.retain(|id, _| projects.iter().any(|p| p.id == *id));
        if bounce {
            #[cfg(windows)]
            super::terminals_glue::request_attention(window);
            #[cfg(not(windows))]
            crate::dock_attention::bounce();
        }
        let mut chime = false;
        for (id, message, note, fx) in said {
            let posted = fx.banner && crate::system_notifications::post(&message, note.as_deref(), id.as_u64(), sound);
            chime |= fx.chime_unless(posted);
            if fx.notice {
                self.notify_with(Notification::new(Severity::Info, NoticeSource::Terminal, message).action(NoticeAction::AgentProject(id.as_u64())));
            }
        }
        // One sound for the look, unless every project that called for it had a banner that carries it.
        if chime {
            #[cfg(all(windows, not(test)))]
            crate::windows_attention::chime();
            #[cfg(not(all(windows, not(test))))]
            crate::dock_attention::chime();
        }
    }

    /// A terminal of this window called for the person (`message`: what its program said, OSC 9/777): keep the words for the
    /// project's banner and look at the projects.
    pub(super) fn rail_attention(&mut self, term: &Entity<TerminalView>, message: Option<String>, cx: &mut Context<Self>) {
        let rail = &mut self.chrome.rail;
        match message {
            Some(message) => rail.note = Some((term.downgrade(), message)),
            // A bare bell says nothing of its own; it does not take the words of another terminal's call.
            None if rail.note.as_ref().is_some_and(|(t, _)| *t == term.downgrade()) => rail.note = None,
            None => {}
        }
        review_soon(cx);
    }

    /// A banner of Notification Center was clicked: the project it names, here.
    pub(super) fn open_clicked_banner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for project in crate::system_notifications::take_opened() {
            let id = gpui::WindowId::from(project);
            if id == window.window_handle().window_id() {
                window.activate_window();
            } else {
                self.switch_to_project(id, window, cx);
            }
        }
    }
}

/// Go to Project's detail of `project`: its host, then the state of its connection while it is not up, else its status when
/// it is not idle.
pub(super) fn go_to_detail(project: &Project) -> String {
    let place = project.host.clone().unwrap_or_else(|| t("This computer").to_string());
    let state = match &project.link {
        Some(Link::Connecting) => Some(t("Connecting…").to_string()),
        Some(Link::Lost(_)) => Some(t("Connection lost").to_string()),
        None if project.status == Status::Idle => None,
        None => Some(project.status.label().to_string()),
    };
    match state {
        Some(state) => format!("{place} · {state}"),
        None => place,
    }
}
