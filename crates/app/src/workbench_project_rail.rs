//! Projects: a list at the right of the window (the secondary side bar's place, its toggle in the title bar) of every open
//! project, this computer first, then one group per SSH host, each with what it needs from the person (read from its
//! terminals). Choosing one shows that project's window exactly where this one is, with this window's layout, drawn behind it
//! before it comes forward, and this one steps back: the person sees one window whose content changes; nothing stops on a switch
//! (docs/user-guide.md, "Projects").

use std::time::Duration;

use super::notifications_glue::model::{NoticeAction, Notification, Severity};
use super::rail_notify::{Ctx, Effects, Mute, decide};
use super::*;
use crate::agent_accounts::Limits;
use crate::agent_limits;
use crate::i18n::{t, tf};
use crate::terminal::TerminalView;

pub(super) use super::project_status::{Link, Status};
use super::project_status::{TermSnapshot, project_status};

/// The most projects the rail lists (the limit an update restart already reopens).
pub(super) const MAX_PROJECTS: usize = 32;
/// The list's width: room for a project name next to its status.
const RAIL_W: f32 = 200.;

/// Whether the projects list is open (one answer for every window, so a switch keeps it where it was, and kept for the next
/// start), and the groups the person folded (`None`: this computer, else the SSH host).
#[derive(Default)]
pub(super) struct ProjectsOpen {
    pub open: bool,
    folded: std::collections::HashSet<Option<String>>,
}
impl gpui::Global for ProjectsOpen {}

const OPEN_KEY: &str = "projects_open";
const FOLDED_KEY: &str = "projects_folded";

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

pub(crate) fn shown_project(cx: &App) -> Option<gpui::WindowId> {
    cx.try_global::<Shown>().and_then(|s| s.0.first().copied())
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

/// What each project was at the last look, to say only what changed (kept once for the app, not per window).
#[derive(Default)]
struct Seen(std::collections::HashMap<gpui::WindowId, Status>, usize);
impl gpui::Global for Seen {}

/// A look at every project is due once the current update is over (`review_soon`).
#[derive(Default)]
struct ReviewDue(bool);
impl gpui::Global for ReviewDue {}

/// The rail's state in one window.
#[derive(Default)]
pub(super) struct RailState {
    /// The once-a-second refresh.
    pub(super) tick: Option<gpui::Task<()>>,
    /// What a program out of sight said when it called for the person (OSC 9/777), for the banner: never the terminal's text.
    note: Option<(gpui::WeakEntity<TerminalView>, String)>,
}

/// A terminal or a connection changed: look at every project, from the window that speaks for all, once the current update is
/// over (a window being updated cannot be read, and several changes at once make one look). The tick looks again each second
/// for what no event says (an agent gone quiet, a limit message).
pub(super) fn review_soon(cx: &mut App) {
    if std::mem::replace(&mut cx.default_global::<ReviewDue>().0, true) {
        return;
    }
    cx.defer(|cx| {
        cx.default_global::<ReviewDue>().0 = false;
        if let Some(handle) = shown_project(cx).and_then(|id| Workbench::rail_handle(id, cx)) {
            handle.update(cx, |wb, window, cx| wb.rail_review(window, cx)).ok();
        }
    });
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

    /// The row's glyph; the list has no status colours, the glyph and the weight of the name say it. Idle has none.
    fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Attention => Some("bell"),
            Self::Limit => Some("gauge"),
            Self::Failed => Some("circle-x"),
            Self::Done => Some("check"),
            Self::Running => Some("loader"),
            Self::Idle => None,
        }
    }
}

/// What the status reads from `term`. `launcher`: it is the agent launcher's session.
fn snapshot(term: &TerminalView, launcher: bool) -> TermSnapshot {
    TermSnapshot {
        exited: term.has_exited(),
        exit_code: term.exit_code(),
        launcher,
        unseen: term.unseen_finish(),
        activity: term.activity(),
        quiet_for: term.last_output_at().map(|at| at.elapsed()),
    }
}

/// What the rail reads from one project window.
#[derive(Clone)]
pub(super) struct Project {
    pub(super) id: gpui::WindowId,
    pub(super) name: String,
    /// The SSH host, `None` for this computer.
    pub(super) host: Option<String>,
    branch: Option<String>,
    changes: usize,
    terminals: usize,
    pub(super) status: Status,
    /// The terminal's last line, for the tooltip only.
    last_line: String,
    /// What the program that calls for the person said, while that call is not seen yet.
    note: Option<String>,
    /// The folder and host the window holds (`Workbench::workspace_key`), `None` while it holds none.
    pub(super) key: Option<(Option<String>, String)>,
    /// The panel terminal that asks for the person, to show when walking to the project.
    urgent_tab: Option<usize>,
    /// A limit message on the agent session's screen: its account (provider key, profile) and when it resets.
    limit: Option<(String, u32, Option<String>)>,
    /// The SSH connection when it is not up: being made, being made again, or failed (with why).
    link: Option<Link>,
}

/// The last row with text.
fn last_line(rows: &[String]) -> String {
    rows.iter().rev().map(|r| r.trim()).find(|r| !r.is_empty()).unwrap_or_default().chars().take(120).collect()
}

/// The rail's order: this computer first, then each SSH host in the order its first project was opened; within a group, the order
/// the projects were opened. Attention never moves a row (the keys and the eye stay on the same place).
pub(super) fn ordered(mut projects: Vec<Project>) -> Vec<Project> {
    projects.sort_by_key(|p| p.id.as_u64());
    let mut hosts: Vec<Option<String>> = vec![None];
    for p in &projects {
        if !hosts.contains(&p.host) {
            hosts.push(p.host.clone());
        }
    }
    projects.sort_by_key(|p| (hosts.iter().position(|h| *h == p.host).unwrap_or(usize::MAX), p.id.as_u64()));
    projects
}

/// The project `step` places from `from` in `list` (wrapping), or the first one that needs the person after it (`urgent`).
pub(super) fn step_from(list: &[Project], from: gpui::WindowId, step: isize, urgent: bool) -> Option<gpui::WindowId> {
    let at = list.iter().position(|p| p.id == from)?;
    let n = list.len() as isize;
    (1..n).map(|k| &list[(at as isize + step * k).rem_euclid(n) as usize]).find(|p| !urgent || p.status.needs_you()).map(|p| p.id)
}

/// Bring `target` forward once it has drawn where it was put (behind the window in front), and hide `previous` then; a window
/// that does not draw within a moment comes forward anyway.
pub(crate) fn bring_forward_when_drawn(target: &mut Window, previous: Option<gpui::AnyWindowHandle>, cx: &mut App) {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finish = {
        let done = done.clone();
        move |target: &mut Window, cx: &mut App| {
            if done.replace(true) {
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

/// The projects open when Codeyard last quit, in their order, for *Reopen Last Projects* (and `window.startup: continue`).
const LAST_KEY: &str = "projects_last";

/// What to write under `LAST_KEY` for the projects open now (`None`: leave it). Only a set is worth keeping. Before this run had
/// one (the welcome screen at a start, a folder opened before reopening the rest) the last run's set stays to be offered; once
/// this run's set is down to one project, the others were closed on purpose and are not offered again. With none open (all
/// closed, back to the welcome screen) they stay to be reopened.
fn set_to_keep(keys: &[(Option<String>, String)], wrote_a_set: bool) -> Option<String> {
    match keys.len() {
        0 => None,
        1 if !wrote_a_set => None,
        1 => Some(String::new()),
        _ => serde_json::to_string(keys).ok(),
    }
}

/// What was last written under `LAST_KEY`, so the tick writes only a change.
#[derive(Default)]
struct LastWritten(Option<String>);
impl gpui::Global for LastWritten {}

/// Note the open projects (this computer's and SSH ones, in the order they were opened) for the next start. Kept up to date by
/// the tick (a crash or a forced quit keeps them too) and once more as the app quits, before any window goes.
pub(crate) fn remember_open_projects(cx: &mut App) {
    let mut windows: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    windows.sort_by_key(|w| w.window_id().as_u64());
    let mut keys: Vec<(Option<String>, String)> = Vec::new();
    for w in &windows {
        if let Ok(Some(key)) = w.read_with(cx, |wb, cx| wb.workspace_key(cx))
            && !keys.contains(&key)
        {
            keys.push(key);
        }
    }
    let wrote_a_set = cx.try_global::<LastWritten>().is_some_and(|l| l.0.as_ref().is_some_and(|v| !v.is_empty()));
    let Some(value) = set_to_keep(&keys, wrote_a_set) else { return };
    if cx.try_global::<LastWritten>().and_then(|l| l.0.as_ref()) == Some(&value) {
        return;
    }
    cx.default_global::<LastWritten>().0 = Some(value.clone());
    if let Some(w) = windows.first() {
        let _ = w.read_with(cx, |wb, _| wb.persist.state.as_ref().map(|s| s.set(LAST_KEY, &value)));
    }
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

    /// The projects of the last run that are not open now.
    pub(super) fn last_projects(&self, cx: &App) -> Vec<(Option<String>, String)> {
        let Some(saved) = self.persist.state.as_ref().and_then(|s| s.get(LAST_KEY)) else { return Vec::new() };
        // This window is asked itself: it may be drawing (the Welcome page), and reading a window from inside its own update panics.
        let open: Vec<_> = cx
            .windows()
            .into_iter()
            .filter(|w| *w != self.window_handle)
            .filter_map(|w| w.downcast::<Workbench>())
            .filter_map(|w| w.read_with(cx, |wb, cx| wb.workspace_key(cx)).ok().flatten())
            .chain(self.workspace_key(cx))
            .collect();
        serde_json::from_str::<Vec<(Option<String>, String)>>(&saved).unwrap_or_default().into_iter().filter(|k| !open.contains(k)).take(MAX_PROJECTS).collect()
    }

    /// "Projects: Reopen Last Projects": every project of the last run comes back, each in its own window behind this one (with
    /// its terminals, which the terminal daemon kept); this window takes the first one if it is empty.
    pub(super) fn reopen_last_projects(&mut self, _: &ReopenLastProjects, window: &mut Window, cx: &mut Context<Self>) {
        let mut last = self.last_projects(cx);
        if last.is_empty() {
            self.notify(NoticeSource::App, Notice::Info(t("No other project was open when Codeyard last quit.").into()));
            return cx.notify();
        }
        if self.workspace_key(cx).is_none() {
            let (host, path) = last.remove(0);
            self.reopen(host, path, window, cx);
        }
        cx.defer(move |cx| {
            for (host, path) in last {
                let Some(handle) = crate::open_workbench_window_shown(cx, false) else { continue };
                handle.update(cx, |wb, window, cx| wb.reopen(host, path, window, cx)).ok();
            }
        });
    }

    fn rail_project(&self, id: gpui::WindowId, cx: &App) -> Project {
        let launcher = self.agent_terminal();
        let summary = launcher.as_ref().and_then(|_| self.agent_summary());
        let main = launcher.clone().or_else(|| self.terminals.first().cloned());
        let (limited, last, limit) = match &main {
            None => (false, String::new(), None),
            Some(main) => {
                let main = main.read(cx);
                let rows = main.a11y_view().0;
                // A limit message the person has said to ignore (the account was marked available) is not one.
                let quiet = summary
                    .as_ref()
                    .is_some_and(|agent| cx.try_global::<Limits>().is_some_and(|limits| limits.is_quiet(agent.provider.key(), agent.profile, now_secs())));
                let limit = agent_limits::detect(&rows).filter(|_| !quiet);
                // A limit seen earlier (it may have scrolled away) or marked by hand still counts until it can have reset.
                let marked = summary.as_ref().is_some_and(|agent| {
                    cx.try_global::<Limits>().is_some_and(|limits| limits.limited(agent.provider.key(), agent.profile, now_secs()).is_some())
                });
                // A session that ended has no limit to wait for.
                let limited = !main.has_exited() && (limit.is_some() || marked);
                let limit = limit.zip(summary.as_ref()).map(|(limit, agent)| (agent.provider.key().to_string(), agent.profile, limit.resets));
                (limited, last_line(&rows), limit)
            }
        };
        let link = match &self.remote.conn {
            Conn::Connecting { .. } | Conn::Reconnecting { .. } => Some(Link::Connecting),
            Conn::Failed { message, .. } => Some(Link::Lost(message.to_string())),
            Conn::Local | Conn::Connected { .. } => None,
        };
        // Every terminal counts, a dev server or a watcher in another tab as much as the agent. The launcher's session comes
        // after the panel's tabs, so an urgent index past them is not a tab to show.
        let terms: Vec<TermSnapshot> =
            self.terminals.iter().map(|t| snapshot(t.read(cx), false)).chain(launcher.as_ref().map(|t| snapshot(t.read(cx), true))).collect();
        let (status, urgent) = project_status(&terms, link.as_ref(), limited);
        let urgent_tab = urgent.filter(|ix| *ix < self.terminals.len());
        let note = self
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
            branch: self.vcs.branch.as_ref().map(ToString::to_string),
            changes: self.vcs.status.as_ref().map_or(0, |s| s.changes.len()),
            terminals: self.terminals.len(),
            status,
            last_line: last,
            note,
            key: self.workspace_key(cx),
            urgent_tab,
            limit,
            link,
        }
    }

    /// Every open project window in rail order. A window being updated right now (one that opened this one, say) cannot be read
    /// and is left out: `update` says so where `read_with` would panic.
    pub(super) fn rail_projects(&self, window: &Window, cx: &mut App) -> Vec<Project> {
        let me = window.window_handle().window_id();
        let mut out = vec![self.rail_project(me, cx)];
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()) {
            if handle.window_id() != me
                && let Ok(project) = handle.update(cx, |wb, _, cx| wb.rail_project(handle.window_id(), cx))
            {
                out.push(project);
            }
        }
        ordered(out)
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
    pub(super) fn switch_to_project(&mut self, id: gpui::WindowId, window: &mut Window, cx: &mut Context<Self>) {
        let me = window.window_handle();
        if id == me.window_id() {
            return;
        }
        let Some(handle) = Self::rail_handle(id, cx) else { return };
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
        match step_from(&projects, window.window_handle().window_id(), step, urgent) {
            Some(id) => self.switch_to_project(id, window, cx),
            None if urgent => self.notify(NoticeSource::App, Notice::Info(t("No other project needs you.").into())),
            None => {}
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
        if let Some(s) = &self.persist.state {
            let _ = s.set(OPEN_KEY, if open { "1" } else { "0" });
        }
        cx.refresh_windows();
    }

    /// Read whether the list was open, and the folded groups, from the last run (once per run).
    fn load_projects_state(&self, cx: &mut App) {
        if cx.has_global::<ProjectsOpen>() {
            return;
        }
        let state = self.persist.state.as_ref();
        let open = state.and_then(|s| s.get(OPEN_KEY)).is_some_and(|v| v == "1");
        let folded =
            state.and_then(|s| s.get(FOLDED_KEY)).and_then(|v| serde_json::from_str::<Vec<Option<String>>>(&v).ok()).unwrap_or_default().into_iter().collect();
        cx.set_global(ProjectsOpen { open, folded });
    }

    fn toggle_group(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        let folded = {
            let state = cx.global_mut::<ProjectsOpen>();
            if !state.folded.remove(&host) {
                state.folded.insert(host);
            }
            state.folded.iter().cloned().collect::<Vec<_>>()
        };
        if let (Some(s), Ok(v)) = (&self.persist.state, serde_json::to_string(&folded)) {
            let _ = s.set(FOLDED_KEY, &v);
        }
        cx.refresh_windows();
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
                let place = p.host.clone().unwrap_or_else(|| t("This computer").to_string());
                let detail = match p.status {
                    Status::Idle => place,
                    status => format!("{place} · {}", status.label()),
                };
                PickItem { label: p.name.clone().into(), detail: Some(detail.into()), keys: None }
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
        let waiting = cx.try_global::<Seen>().map_or(0, |s| s.1);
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
            .map(|dir| dir.to_string_lossy().into_owned())
            .and_then(|dir| std::fs::metadata(&dir).and_then(|meta| if meta.is_dir() { Ok(dir) } else { Err(std::io::ErrorKind::NotADirectory.into()) }))
        else {
            self.notify(NoticeSource::App, Notice::Info(tf("{} is not a folder, or it no longer exists.", &[&tilde(path)]).into()));
            return;
        };
        let projects = self.rail_projects(window, cx);
        if let Some(project) = projects.iter().find(|p| p.key.as_ref() == Some(&(None, dir.clone()))) {
            return self.switch_to_project(project.id, window, cx);
        }
        if projects.len() >= MAX_PROJECTS {
            self.notify(NoticeSource::App, Notice::Info(tf("The rail holds up to {} projects; close one first.", &[&MAX_PROJECTS]).into()));
            return;
        }
        // An empty window takes the folder itself; one connected to an SSH host would open that path on the server.
        if !self.holds_workspace(cx) {
            self.open_path(&dir, window, cx);
            return;
        }
        // Once this window's update is over: the new window takes its exact place, which cannot be read while it is updating.
        cx.defer(move |cx| {
            let Some(handle) = crate::open_workbench_window(cx) else { return };
            handle
                .update(cx, |wb, window, cx| {
                    wb.open_path(&dir, window, cx);
                    wb.new_terminal(&NewTerminal, window, cx);
                })
                .ok();
        });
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
            self.notify(NoticeSource::App, Notice::Info(tf("The rail holds up to {} projects; close one first.", &[&MAX_PROJECTS]).into()));
            cx.notify();
            return true;
        }
        // Once this window's update is over: the new window takes its exact place, which cannot be read while it is updating.
        cx.defer(move |cx| {
            if let Some(handle) = crate::open_workbench_window(cx) {
                handle.update(cx, |wb, window, cx| open(wb, window, cx)).ok();
            }
        });
        true
    }

    /// Close project `id` the way closing its window does (unsaved changes are backed up or asked about in that window). A
    /// project out of sight closes where it is, and the person stays where they are; it is shown only when it has to ask.
    fn rail_close(&mut self, id: gpui::WindowId, window: &mut Window, cx: &mut Context<Self>) {
        let here = window.window_handle();
        let Some(handle) = Self::rail_handle(id, cx) else { return };
        let shown = id == here.window_id();
        // Deferred: this window is being updated, and the one to close may have to be read.
        cx.defer(move |cx| {
            // `None`: an update is being installed and holds the window; `Some(false)`: it has to ask first.
            let closed = handle
                .update(cx, |wb, window, cx| {
                    if wb.hold_close_for_install(window, cx) {
                        return None;
                    }
                    if !wb.prepare_quit(cx) {
                        return Some(false);
                    }
                    if shown {
                        wb.rail_hand_over(window, cx);
                    }
                    window.remove_window();
                    Some(true)
                })
                .ok()
                .flatten();
            if closed != Some(false) {
                return;
            }
            // It asks about unsaved changes: in front, so the question is seen.
            if !shown {
                here.update(cx, |_, window, cx| {
                    if let Some(wb) = window.root::<Workbench>().flatten() {
                        wb.update(cx, |wb, cx| wb.switch_to_project(id, window, cx));
                    }
                })
                .ok();
            }
            cx.defer(move |cx| {
                handle.update(cx, |wb, window, cx| wb.confirm_close(window, cx)).ok();
            });
        });
    }

    /// Once a second, from the window that speaks for all: redraw the elapsed times, note limit messages, and look at every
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
        let projects = self.rail_projects(window, cx);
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
        let projects = self.rail_projects(window, cx);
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
        let seen = cx.default_global::<Seen>();
        if needs != seen.1 {
            crate::dock_attention::set_badge(needs);
            seen.1 = needs;
        }
        let mut said = Vec::new();
        let mut bounce = false;
        for project in projects {
            let prev = seen.0.insert(project.id, project.status);
            // Mute per project comes with its store; until then every project follows the setting.
            let ctx = Ctx { mode, mute: Mute::Default, watching: active && project.id == me, app_active: active, sound };
            // With `terminal.notifications` off a call for the person flags the project and says nothing.
            let fx = if project.status == Status::Attention && !bells { Effects::default() } else { decide(prev, project.status, &ctx) };
            bounce |= fx.bounce;
            if fx != Effects::default() {
                // What the program said belongs to its call for the person, not to a failure or a lost link after it.
                let note = project.note.clone().filter(|_| project.status == Status::Attention);
                said.push((project.id, news(project), note, fx));
            }
        }
        seen.0.retain(|id, _| projects.iter().any(|p| p.id == *id));
        if bounce {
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
            self.switch_to_project(gpui::WindowId::from(project), window, cx);
        }
    }

    /// The projects list at the right of the window, or nothing when it is closed.
    pub(super) fn project_rail(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The tick runs closed too: the notices, banners and the Dock count say a project needs you.
        self.start_rail_tick(window, cx);
        self.load_projects_state(cx);
        if self.chrome.zen.is_some() || !Self::projects_open(cx) {
            return None;
        }
        let projects = self.rail_projects(window, cx);
        let me = window.window_handle().window_id();
        let mut list = div().id("project-rail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().py(px(theme::SPACE[2]));
        let mut host: Option<Option<String>> = None;
        let folded = cx.global::<ProjectsOpen>().folded.clone();
        for (ix, project) in projects.iter().enumerate() {
            if host.as_ref() != Some(&project.host) {
                host = Some(project.host.clone());
                let in_group = projects.iter().filter(|q| q.host == project.host).count();
                let waiting = projects.iter().filter(|q| q.host == project.host && q.status.needs_you()).count();
                let is_folded = folded.contains(&project.host);
                let label: SharedString = match &project.host {
                    None => t("This computer").into(),
                    Some(h) => h.clone().into(),
                };
                let key = project.host.clone();
                let tip: SharedString = if is_folded { t("Show the projects of this group") } else { t("Fold this group") }.into();
                list = list.child(
                    div()
                        .id(gpui::ElementId::Name(format!("rail-group-{ix}").into()))
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[2]))
                        .mx(px(theme::SPACE[2]))
                        .px(px(theme::SPACE[2]))
                        .mt(px(if ix == 0 { 0. } else { theme::SPACE[4] }))
                        .h(px(22.))
                        .rounded(px(theme::radius::SM))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .text_size(px(text::BADGE.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c(p.text_muted))
                        .child(ui::icon(if is_folded { "chevron-right" } else { "chevron-down" }, 11., p.text_muted))
                        .child(ui::icon(if project.host.is_some() { "server" } else { "folder" }, 11., p.text_muted))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                        // Waiting projects show on the group even folded; otherwise the number of its projects.
                        .map(|d| {
                            if waiting > 0 {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_color(c(p.text))
                                        .child(ui::icon("bell", 10., p.text))
                                        .child(waiting.to_string()),
                                )
                            } else {
                                d.child(in_group.to_string())
                            }
                        })
                        .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(key.clone(), cx))),
                );
            }
            if !folded.contains(&project.host) {
                list = list.child(self.rail_row(project, project.id == me, &projects, p, cx));
            }
        }
        let plus = div()
            .id("project-rail-open")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .mb(px(theme::SPACE[2]))
            .px(px(theme::SPACE[3]))
            .h(px(28.))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
            .child(ui::icon("plus", 14., p.text_muted))
            .child(t("Open Folder…"))
            .on_click(cx.listener(|this, _, window, cx| this.rail_open_folder(window, cx)));
        let ssh = div()
            .id("project-rail-ssh")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .mb(px(theme::SPACE[3]))
            .px(px(theme::SPACE[3]))
            .h(px(28.))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
            .child(ui::icon("server", 14., p.text_muted))
            .child(t("Connect to SSH Host…"))
            .on_click(cx.listener(|_, _, window, cx| window.dispatch_action(Box::new(SwitchProject), cx)));
        Some(
            div()
                .id("project-rail")
                .debug_selector(|| "project-rail".into())
                .flex_none()
                .w(px(RAIL_W))
                .h_full()
                .flex()
                .flex_col()
                .bg(c(p.surface))
                .border_l_1()
                .border_color(c(p.border))
                .child(
                    div()
                        .flex_none()
                        .mx(px(theme::SPACE[2]))
                        .px(px(theme::SPACE[2]))
                        .pt(px(theme::SPACE[4]))
                        .pb(px(theme::SPACE[2]))
                        .text_size(px(text::XS.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c(p.text_muted))
                        .child(t("Projects")),
                )
                .child(list)
                .child(plus)
                .child(ssh)
                .into_any_element(),
        )
    }

    fn rail_row(&self, project: &Project, current: bool, all: &[Project], p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = project.id;
        // Two projects of the same group with the same name: the parent folder tells them apart.
        let twin = all.iter().any(|q| q.id != id && q.host == project.host && q.name == project.name);
        let parent = twin
            .then(|| project.key.as_ref().and_then(|(_, path)| std::path::Path::new(path).parent()).map(|d| ui::file_name(&d.to_string_lossy()).to_string()))
            .flatten();
        let mut tip = format!("{} — {}", project.name, project.status.label());
        if let Some(host) = &project.host {
            tip.push_str(&format!(" · {host}"));
        }
        if let Some(branch) = &project.branch {
            tip.push_str(&format!("\n{branch}"));
            if project.changes > 0 {
                tip.push_str(&format!(" · {}", tf("{} changes", &[&project.changes])));
            }
        }
        if project.terminals > 0 {
            tip.push_str(&format!("\n{}", crate::i18n::tn("{} terminal", "{} terminals", project.terminals, &[])));
        }
        if !project.last_line.is_empty() {
            tip.push_str(&format!("\n{}", project.last_line));
        }
        match &project.link {
            Some(Link::Connecting) => tip.push_str(&format!("\n{}", t("Connecting…"))),
            Some(Link::Lost(why)) => tip.push_str(&format!("\n{}", tf("Not connected: {}", &[why]))),
            None => {}
        }
        let tip: SharedString = tip.into();
        let status = project.status;
        let tone = if status.needs_you() { p.text } else { p.text_muted };
        // The connection, when it is not up, says more than the terminals of a project that cannot be reached.
        let glyph = match &project.link {
            Some(Link::Connecting) => Some("loader"),
            Some(Link::Lost(_)) => Some("plug"),
            None => status.glyph(),
        };
        let badge = div().size(px(14.)).flex_none().flex().items_center().justify_center().children(glyph.map(|g| ui::icon(g, 12., tone)));
        let group: SharedString = format!("rail-row-{}", id.as_u64()).into();
        div()
            .id(gpui::ElementId::Name(group.clone()))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .px(px(theme::SPACE[3]))
            .h(px(28.))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::SM.0))
            .text_color(c(if current || status.needs_you() { p.text } else { p.text_muted }))
            .when(status.needs_you(), |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
            .when(current, |d| d.bg(c(p.surface_active)))
            .when(!current, |d| d.hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text))))
            // The current project: a bar at the edge too, so it is not told by the background alone.
            .when(current, |d| d.child(div().absolute().left(px(0.)).top(px(4.)).h(px(20.)).w(px(3.)).rounded_full().bg(c(p.text))))
            .child(badge)
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(project.name.clone()))
            .when_some(parent, |d, parent| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(56.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(text::XS.0))
                        .text_color(c(p.text_muted))
                        .child(parent),
                )
            })
            .child(
                div()
                    .id(gpui::ElementId::Name(format!("rail-close-{}", id.as_u64()).into()))
                    .flex_none()
                    .invisible()
                    .group_hover(group, |d| d.visible())
                    .rounded(px(theme::radius::SM))
                    .hover(|d| d.bg(c(p.surface_active)))
                    .child(ui::icon("x", 12., p.text_muted))
                    .tooltip(|_, cx| cx.new(|_| crate::workbench::Tooltip(t("Close Project").into())).into())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.rail_close(id, window, cx);
                    })),
            )
            .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if id != window.window_handle().window_id() {
                        this.switch_to_project(id, window, cx);
                    }
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    fn open_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Workbench> {
        cx.update(|app| {
            app.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx)))
                .expect("a window")
        })
    }

    /// Two projects: the rail lists both in every window, a terminal that asks for the person marks its project and is the one
    /// shown on the way there, and hiding the rail hides it everywhere.
    #[gpui::test]
    fn the_rail_lists_every_project_and_walks_to_the_one_that_needs_you(cx: &mut TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let (first, second) = (open_window(cx), open_window(cx));
        second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
        cx.run_until_parked();
        let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
        term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Claude needs your permission\x07", cx));
        cx.run_until_parked();
        let second_id = second.window_id();
        first
            .update(cx, |wb, window, cx| {
                let projects = wb.rail_projects(window, cx);
                assert_eq!(projects.len(), 2, "both windows are listed");
                let other = projects.iter().find(|p| p.id == second_id).expect("the other window is read");
                assert_eq!(other.status, Status::Attention);
                assert_eq!(other.urgent_tab, Some(0));
                assert_eq!(projects[0].id, window.window_handle().window_id(), "in the order they were opened");
            })
            .unwrap();
        // Closed until the title bar's right toggle (or Cmd+Alt+B) opens it, then drawn at the right.
        let mut visual = VisualTestContext::from_window(first.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-rail").is_none());
        first.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
        let mut visual = VisualTestContext::from_window(first.into(), cx);
        visual.run_until_parked();
        let rail = visual.debug_bounds("project-rail").expect("the list is drawn once opened");
        assert_eq!(rail.size.width, px(RAIL_W));
        first
            .update(cx, |wb, window, cx| {
                wb.chrome.sidebar_w = 333.;
                wb.next_project_needing_me(&NextProjectNeedingMe, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(second_id), "the project that waits is in front");
        assert!(second.read_with(cx, |wb, _| wb.chrome.panel_open).unwrap(), "with its terminals on screen");
        let (w1, w2) = (first.read_with(cx, |wb, _| wb.chrome.sidebar_w).unwrap(), second.read_with(cx, |wb, _| wb.chrome.sidebar_w).unwrap());
        assert_eq!((w1, w2), (333., 333.), "the project shown takes the layout of the one left");
        first
            .update(cx, |wb, window, cx| {
                let p = *palette(cx);
                wb.toggle_project_rail(&ToggleProjectRail, window, cx);
                assert!(wb.project_rail(window, &p, cx).is_none(), "closed again");
            })
            .unwrap();
    }

    /// Two projects, the first one shown and looked at once; then the second one's agent asks for the person, out of sight,
    /// after printing `screen`. Returns the windows and the second project as the rail reads it.
    fn a_call_out_of_sight(cx: &mut TestAppContext, notifications: bool, screen: &str) -> (gpui::WindowHandle<Workbench>, Project) {
        crate::qa_workbench_tests::globals(cx);
        cx.update(|cx| cx.global_mut::<crate::settings::Settings>().terminal_notifications = notifications);
        let (first, second) = (open_window(cx), open_window(cx));
        second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
        cx.run_until_parked();
        cx.update(|cx| set_shown(first.window_id(), cx));
        first.update(cx, |wb, window, cx| wb.rail_review(window, cx)).unwrap();
        let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
        let bytes = format!("{screen}\r\n\x1b]9;Claude needs your permission\x07");
        term.update(cx, |t, cx| t.feed_and_report_for_test(bytes.as_bytes(), cx));
        // The call is said at once, not at the next tick.
        cx.run_until_parked();
        let id = second.window_id();
        let other = first.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == id)).unwrap().expect("read");
        (first, other)
    }

    #[gpui::test]
    fn a_call_out_of_sight_keeps_the_programs_words_for_the_banner_and_says_so_at_once(cx: &mut TestAppContext) {
        let (first, other) = a_call_out_of_sight(cx, true, "export TOKEN=hunter2");
        assert_eq!(other.status, Status::Attention);
        assert_eq!(other.note.as_deref(), Some("Claude needs your permission"), "the banner's body: what the program said");
        assert!(!other.note.as_deref().unwrap_or_default().contains("hunter2"), "never the terminal's text");
        let notice = first.read_with(cx, |wb, _| wb.notice_text()).unwrap().unwrap_or_default();
        assert!(notice.contains(&tf("{} needs you", &[&other.name])), "{notice:?}");
    }

    #[gpui::test]
    fn with_terminal_notifications_off_a_call_still_flags_the_project_but_says_nothing(cx: &mut TestAppContext) {
        let (first, other) = a_call_out_of_sight(cx, false, "");
        assert_eq!(other.status, Status::Attention, "the flag shows whatever the setting says");
        let notice = first.read_with(cx, |wb, _| wb.notice_text()).unwrap().unwrap_or_default();
        assert!(!notice.contains(&tf("{} needs you", &[&other.name])), "{notice:?}");
    }

    fn project(id: u64, host: Option<&str>, status: Status) -> Project {
        Project {
            id: gpui::WindowId::from(id),
            name: format!("p{id}"),
            host: host.map(str::to_string),
            branch: None,
            changes: 0,
            terminals: 0,
            status,
            last_line: String::new(),
            note: None,
            key: None,
            urgent_tab: None,
            limit: None,
            link: None,
        }
    }

    #[test]
    fn the_rail_lists_this_computer_first_then_hosts_in_opening_order_and_never_moves_a_waiting_project() {
        let list = ordered(vec![
            project(5, Some("prod"), Status::Idle),
            project(2, Some("dev"), Status::Attention),
            project(4, None, Status::Idle),
            project(1, None, Status::Running),
            project(3, Some("prod"), Status::Idle),
        ]);
        let ids: Vec<gpui::WindowId> = list.iter().map(|p| p.id).collect();
        assert_eq!(ids, [1, 4, 2, 3, 5].map(gpui::WindowId::from));
    }

    #[test]
    fn stepping_wraps_and_the_urgent_step_skips_to_a_project_that_needs_you() {
        let list = ordered(vec![project(1, None, Status::Idle), project(2, None, Status::Limit), project(3, None, Status::Idle)]);
        let id = |n| gpui::WindowId::from(n);
        assert_eq!(step_from(&list, id(3), 1, false), Some(id(1)));
        assert_eq!(step_from(&list, id(1), -1, false), Some(id(3)));
        assert_eq!(step_from(&list, id(3), 1, true), Some(id(2)));
        assert_eq!(step_from(&list, id(2), 1, true), None, "only itself needs you");
    }

    #[test]
    fn go_to_project_offers_the_most_recent_first_then_the_list() {
        let list = ordered(vec![project(1, None, Status::Idle), project(2, None, Status::Idle), project(3, Some("box"), Status::Idle)]);
        let id = |n| gpui::WindowId::from(n);
        assert_eq!(by_recency(&list, &[id(3), id(1)]), vec![2, 0, 1]);
        assert_eq!(by_recency(&list, &[id(9)]), vec![0, 1, 2], "a closed project is skipped");
        assert_eq!(by_recency(&list, &[]), vec![0, 1, 2]);
    }

    /// The Welcome page asks for the last projects while its own window draws: reading that window again panicked at every
    /// start once two projects had been open (an SSH folder and another one), and Codeyard no longer opened.
    #[gpui::test]
    fn the_last_projects_are_read_from_inside_their_own_window(cx: &mut TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        // A second window, so the walk over the windows reads another one as well as skipping its own.
        let (first, _second) = (open_window(cx), open_window(cx));
        let last = r#"[["mess-d","/home/kmadmin/mess"],["messd-03","/home/kmadmin/mess"]]"#;
        first.update(cx, |wb, _, _| wb.persist.state.as_ref().expect("state").set(LAST_KEY, last).expect("saved")).unwrap();
        let keys = first.update(cx, |wb, _, cx| wb.last_projects(cx)).unwrap();
        assert_eq!(keys.len(), 2, "nothing of the saved set is open yet");
    }

    /// The same folder on two SSH hosts (`mess-d` and `messd-03`): while their links are down they are still those projects,
    /// so the set kept for the next start keeps both with their hosts, not one folder of this computer.
    #[gpui::test]
    fn ssh_projects_whose_link_dropped_are_kept_with_their_hosts(cx: &mut TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-lost-link"));
        let (first, second) = (open_window(cx), open_window(cx));
        let projects = [(first, "mess-d"), (second, "messd-03")];
        for (w, alias) in projects {
            let dir = dir.clone();
            w.update(cx, |wb, window, cx| {
                wb.remote.pending_path = Some(dir);
                wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), alias.into(), window, cx);
            })
            .unwrap();
        }
        cx.run_until_parked();
        let saved = |cx: &mut TestAppContext| {
            cx.update(remember_open_projects);
            first.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(LAST_KEY))).unwrap()
        };
        let both = serde_json::to_string(&[(Some("mess-d"), &dir), (Some("messd-03"), &dir)]).unwrap();
        assert_eq!(saved(cx).as_deref(), Some(both.as_str()));
        for (w, alias) in projects {
            w.update(cx, |wb, _, cx| {
                wb.remote.conn = Conn::Failed { alias: alias.into(), message: "Connection lost".into() };
                assert_eq!(wb.workspace_key(cx), Some((Some(alias.to_string()), dir.clone())), "still the project on {alias}");
            })
            .unwrap();
        }
        assert_eq!(saved(cx).as_deref(), Some(both.as_str()), "both stay to be reopened on their hosts");
    }

    /// Connected to an SSH host with a folder open, the person connects to that host again (the rail's *Connect to SSH Host…*)
    /// and picks another folder there: it opens as a project of its own next to the first, which keeps its folder.
    #[gpui::test]
    fn another_folder_on_the_same_host_opens_as_a_project_of_its_own(cx: &mut TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let alias = "codeyard-test-nohost";
        let (one, two) =
            (ui::local_path(&crate::qa_workbench_tests::fresh("rail-same-host-one")), ui::local_path(&crate::qa_workbench_tests::fresh("rail-same-host-two")));
        let first = open_window(cx);
        let path = one.clone();
        first
            .update(cx, |wb, window, cx| {
                wb.remote.pending_path = Some(path);
                wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), alias.into(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let path = two.clone();
        first
            .update(cx, |wb, window, cx| {
                wb.pick_switch(super::projects::SwitchChoice::Connect(alias.into()), window, cx);
                let picker = wb.overlay.as_ref().expect("the folder picker").picker.clone();
                picker.update(cx, |p, cx| p.set_query(path, cx));
                wb.on_folder_event(&crate::picker::PickerEvent::Confirm(crate::picker::Pick::Input), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(first.read_with(cx, |wb, cx| wb.root(cx)).unwrap().as_deref(), Some(one.as_str()), "the first project keeps its folder");
        let windows: Vec<_> = cx.update(|cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
        assert_eq!(windows.len(), 2, "a project of its own");
        let key = windows[1].read_with(cx, |wb, cx| wb.workspace_key(cx)).unwrap();
        assert_eq!(key, Some((Some(alias.to_string()), two)), "that folder on the same host");
    }

    /// An SSH window connected with no folder yet (its folder picker was closed): the rail's *Open Folder…* opens this computer's
    /// folder as a project of its own, never as a folder of that path on the server.
    #[gpui::test]
    fn a_local_folder_from_an_ssh_window_without_a_folder_opens_beside_it(cx: &mut TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-local-beside-ssh"));
        let first = open_window(cx);
        let path = dir.clone();
        first
            .update(cx, |wb, window, cx| {
                wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), "codeyard-test-nohost".into(), window, cx);
                wb.close_overlay(window, cx);
                wb.rail_open_path(&path, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(first.read_with(cx, |wb, cx| wb.root(cx)).unwrap(), None, "the SSH window still has no folder");
        let windows: Vec<_> = cx.update(|cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
        assert_eq!(windows.len(), 2, "a project of its own");
        let (root, remote) = windows[1].read_with(cx, |wb, cx| (wb.root(cx), wb.remote.host.is_remote())).unwrap();
        assert_eq!((root.as_deref(), remote), (Some(dir.as_str()), false));
    }

    /// A project opened through a workspace file is named after its folder in the rail, not after the file.
    #[gpui::test]
    fn a_workspace_file_project_is_named_after_its_folder(cx: &mut TestAppContext) {
        let base = crate::qa_workbench_tests::fresh("rail-workspace-name");
        std::fs::create_dir_all(base.join("api")).unwrap();
        let file = base.join("shop.code-workspace");
        std::fs::write(&file, r#"{ "folders": [ { "path": "api" } ] }"#).unwrap();
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let path = ui::local_path(&file);
        wb.update_in(cx, |wb, window, cx| wb.open_path(&path, window, cx));
        crate::qa_integration_tests::wait_secs(cx, 15, "the workspace file is open", |cx| {
            wb.read_with(cx, |wb, cx| wb.workspace_key(cx).is_some_and(|(_, p)| p.ends_with(".code-workspace")))
        });
        let name = wb.update_in(cx, |wb, window, cx| wb.rail_project(window.window_handle().window_id(), cx).name);
        assert_eq!(name, "api");
    }

    #[gpui::test]
    fn the_shown_project_is_remembered_most_recent_first(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let id = |n| gpui::WindowId::from(n);
            for n in [1, 2, 1, 3] {
                set_shown(id(n), cx);
            }
            assert_eq!(shown_project(cx), Some(id(3)));
            assert_eq!(cx.global::<Shown>().0, vec![id(3), id(1), id(2)]);
        });
    }

    #[test]
    fn the_set_of_open_projects_is_kept_until_this_run_closes_down_to_one() {
        let one = vec![(None, "/a".to_string())];
        let two = vec![(None, "/a".to_string()), (Some("mess-d".to_string()), "/srv/b".to_string())];
        assert_eq!(set_to_keep(&[], true), None, "back to the welcome screen: the set stays to be reopened");
        assert_eq!(set_to_keep(&one, false), None, "a start with one folder keeps the last run's set");
        assert_eq!(set_to_keep(&one, true), Some(String::new()), "closed down to one: the others are not offered again");
        assert_eq!(set_to_keep(&two, false).as_deref(), Some(r#"[[null,"/a"],["mess-d","/srv/b"]]"#));
    }

    #[test]
    fn a_waiting_terminal_outranks_a_running_one() {
        use crate::terminal::{Activity, Finished};
        let term = |unseen, activity| TermSnapshot { exited: false, exit_code: None, launcher: false, unseen, activity, quiet_for: None };
        let (waiting, running) = (term(Some(Finished::Attention), Activity::Idle), term(None, Activity::Running("make".into())));
        assert_eq!(project_status(&[running, waiting], None, false), (Status::Attention, Some(1)));
        assert!(Status::Attention < Status::Running);
    }
}
