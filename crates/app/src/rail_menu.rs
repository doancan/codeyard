//! The projects list from the keyboard and its menus. The list takes the focus as a whole and keeps a cursor on a header or a
//! row: ↑/↓/Home/End move it (the keys of every keyboard list, `ROW_LIST`), Enter does what a click does, ←/→ fold and unfold
//! a group, F2 renames a folder, Alt+↑/↓ move the row or the folder, and Shift+F10 (or the Menu key) opens its menu. Every
//! entry of a menu has a palette command that does the same (ACCESSIBILITY.md); *Go to Project N* counts the projects as
//! the list shows them.

use gpui::{Action, KeyBinding};

use super::project_folders::{Folder, Folders, ProjectKey};
use super::rail_notify::{Mute, NotifyMode};
use super::rail_view::{Drawn, shown_lines};
use super::*;
use crate::menu::MenuItem;

/// The key context of the projects list; it is a `ROW_LIST` too, whose keys it takes.
pub const PROJECT_LIST: &str = "ProjectList";

gpui::actions!(
    workbench,
    [
        ProjectListFold,
        ProjectListUnfold,
        ProjectListRename,
        ProjectListMoveUp,
        ProjectListMoveDown,
        FocusProjectList,
        CompactProjectList,
        DetailedProjectList,
        ToggleProjectIcons,
        CustomizeHost,
        CustomizeProject,
        ReopenClosedProject,
        ToggleProjectPin,
        SearchProjects,
        CloseHostProjects,
        RevealProject,
        CopyProjectPath,
        CloseProject,
        FoldProjectGroup,
        FoldAllProjectGroups,
        UnfoldAllProjectGroups,
        MoveProjectGroupUp,
        MoveProjectGroupDown,
        ProjectNotifications,
    ]
);

/// Show the `index`th project of the list (1 is the first), as the list shows them, folded folders included; past the last
/// one nothing happens. Unbound: `keybindings.jsonc` binds it with `"args": { "index": n }`.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = workbench, no_json)]
pub struct GoToProjectAt {
    pub index: usize,
}

/// The list's own keys (the arrows, Home, End and Enter are `ROW_LIST`'s).
pub fn project_list_keys() -> [KeyBinding; 7] {
    let list = Some(PROJECT_LIST);
    [
        KeyBinding::new("secondary-f", SearchProjects, list),
        KeyBinding::new("secondary-shift-t", ReopenClosedProject, list),
        KeyBinding::new("left", ProjectListFold, list),
        KeyBinding::new("right", ProjectListUnfold, list),
        KeyBinding::new("f2", ProjectListRename, list),
        KeyBinding::new("alt-up", ProjectListMoveUp, list),
        KeyBinding::new("alt-down", ProjectListMoveDown, list),
    ]
}

/// What the cursor (or a menu) is on: a folder's header, a host group's header, a project's row, or the list's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workbench) enum RailItem {
    Folder(u64),
    Host(Option<String>),
    Project(gpui::WindowId),
    Header,
}

impl RailItem {
    /// Its key among the list's controls for assistive technology.
    pub(super) fn control_key(&self) -> String {
        match self {
            Self::Folder(id) => format!("folder-{id}"),
            Self::Host(None) => "host".into(),
            Self::Host(Some(alias)) => format!("host-{alias}"),
            Self::Project(id) => format!("row-{}", id.as_u64()),
            Self::Header => "header".into(),
        }
    }
}

/// The items the keyboard walks: the lines drawn but the hints.
pub(super) fn walk_items(lines: &[Drawn], projects: &[Project]) -> Vec<RailItem> {
    lines
        .iter()
        .filter_map(|line| match line {
            Drawn::Folder(id) => Some(RailItem::Folder(*id)),
            Drawn::Host(host, _) => Some(RailItem::Host(host.clone())),
            Drawn::Row(ix) => Some(RailItem::Project(projects[*ix].id)),
            Drawn::Hint(_) => None,
        })
        .collect()
}

/// What an entry of the list's menus does (to the item the menu was opened on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workbench) enum RailCmd {
    Switch,
    Reveal,
    CopyPath,
    /// Opens the folders to choose from.
    MoveToFolder,
    PutIn(Option<u64>),
    NewFolderWith,
    MoveUp,
    MoveDown,
    /// Opens the three choices.
    NotifyWhenWaiting,
    Mute(Mute),
    Close,
    RenameFolder,
    Fold,
    DeleteFolder,
    OpenFolder,
    /// The folder picker for a connected SSH project or host group, or this project for the list's "+".
    OpenFolderOnHost,
    Terminal,
    Customize,
    CloseHost,
    Pin,
    ReopenClosed,
    Compact,
    Detailed,
    Icons,
    /// A project whose connection was lost connects again to the same folder.
    Reconnect,
    /// Every project of the host group whose connection was lost.
    ReconnectAll,
    ConnectSsh,
    CloneRepo,
    /// Opens the folders opened before that are not open now (`rail_recent`).
    RecentProjects,
    /// The `n`th folder the *Recent Projects ▸* submenu offered when it opened.
    OpenRecent(usize),
    /// The project switcher, with every recent folder.
    AllRecent,
    /// Opens the three modes.
    Notifications,
    Mode(NotifyMode),
    ReopenLast,
    FoldAll,
    UnfoldAll,
}

impl RailCmd {
    /// The palette command that does the same (to this window's project, or asking which folder or group).
    pub(in crate::workbench) fn palette_action(self, on: &RailItem) -> Box<dyn Action> {
        use RailCmd::*;
        match (self, on) {
            (Switch, _) => Box::new(GoToProject),
            (Reveal, _) => Box::new(RevealProject),
            (CopyPath, _) => Box::new(CopyProjectPath),
            (MoveToFolder | PutIn(_) | NewFolderWith, _) => Box::new(MoveProjectToFolder),
            (MoveUp, RailItem::Folder(_)) => Box::new(MoveProjectFolderUp),
            (MoveDown, RailItem::Folder(_)) => Box::new(MoveProjectFolderDown),
            (MoveUp, RailItem::Host(_)) => Box::new(MoveProjectGroupUp),
            (MoveDown, RailItem::Host(_)) => Box::new(MoveProjectGroupDown),
            (MoveUp, _) => Box::new(MoveProjectUp),
            (MoveDown, _) => Box::new(MoveProjectDown),
            (NotifyWhenWaiting | Mute(_), _) => Box::new(ProjectNotifyWhenWaiting),
            (Customize, RailItem::Host(_)) => Box::new(CustomizeHost),
            (Customize, _) => Box::new(CustomizeProject),
            (Terminal, _) => Box::new(NewTerminal),
            (Pin, _) => Box::new(ToggleProjectPin),
            (Compact, _) => Box::new(CompactProjectList),
            (Detailed, _) => Box::new(DetailedProjectList),
            (Icons, _) => Box::new(ToggleProjectIcons),
            (ReopenClosed, _) => Box::new(ReopenClosedProject),
            (CloseHost, _) => Box::new(CloseHostProjects),
            (Close, _) => Box::new(CloseProject),
            (RenameFolder, _) => Box::new(RenameProjectFolder),
            (Fold, _) => Box::new(FoldProjectGroup),
            (DeleteFolder, _) => Box::new(DeleteProjectFolder),
            (OpenFolder, _) => Box::new(super::super::OpenFolder),
            (OpenFolderOnHost, _) => Box::new(super::super::OpenFolderOnHost),
            (Reconnect | ReconnectAll, _) => Box::new(super::super::ReconnectHost),
            (ConnectSsh, _) => Box::new(super::super::ConnectToSshHost),
            (CloneRepo, _) => Box::new(CloneRepository),
            (RecentProjects | OpenRecent(_) | AllRecent, _) => Box::new(super::super::SwitchProject),
            (Notifications | Mode(_), _) => Box::new(ProjectNotifications),
            (ReopenLast, _) => Box::new(ReopenLastProjects),
            (FoldAll, _) => Box::new(FoldAllProjectGroups),
            (UnfoldAll, _) => Box::new(UnfoldAllProjectGroups),
        }
    }
}

fn submenu(label: &str) -> MenuItem {
    MenuItem { submenu: true, ..MenuItem::new(label) }
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") { t("Reveal in Finder") } else { t("Reveal in File Manager") }
}

/// "Open Folder on <host>…".
pub(super) fn on_host_label(host: &str) -> String {
    tf("Open Folder on {}…", &[&host])
}

/// A project's menu. A window without a folder has nothing to move, copy or reveal; an SSH project nothing to reveal here, and
/// while it is connected, another folder of its host to open.
pub(in crate::workbench) fn project_menu(project: &Project, folders: &Folders) -> Vec<(MenuItem, RailCmd)> {
    let keyed = project.key.is_some();
    let on_host = project.host.as_deref().filter(|_| project.link.is_none());
    let lost = matches!(project.link, Some(Link::Lost(_)));
    vec![(MenuItem::new(t("Switch to Project")), RailCmd::Switch)]
        .into_iter()
        .chain(lost.then(|| (MenuItem::new(t("Reconnect")), RailCmd::Reconnect)))
        .chain((keyed && project.link.is_none()).then(|| (MenuItem::new(t("New Terminal")), RailCmd::Terminal)))
        .chain(on_host.map(|host| (MenuItem::new(&on_host_label(host)), RailCmd::OpenFolderOnHost)))
        .chain([
            (MenuItem::new(reveal_label()).enabled(keyed && project.host.is_none()).separator(), RailCmd::Reveal),
            (MenuItem::new(t("Copy Path")).enabled(keyed), RailCmd::CopyPath),
            (MenuItem::new(if folders.is_pinned(project.key.as_ref()) { t("Unpin") } else { t("Pin to the top") }).enabled(keyed), RailCmd::Pin),
            (MenuItem::new(t("Customize")).enabled(keyed), RailCmd::Customize),
            (submenu(t("Move to Group")).enabled(keyed).separator(), RailCmd::MoveToFolder),
            (MenuItem::new(t("Move Up")).enabled(keyed), RailCmd::MoveUp),
            (MenuItem::new(t("Move Down")).enabled(keyed), RailCmd::MoveDown),
            (submenu(t("Notify When Waiting")).enabled(keyed).separator(), RailCmd::NotifyWhenWaiting),
            (MenuItem::new(t("Close Project")).separator(), RailCmd::Close),
        ])
        .collect()
}

/// *Move to Folder ▸*: the folders (the project's own checked), a new one, back to its host's group.
pub(in crate::workbench) fn folder_choices(project: &Project, folders: &Folders) -> Vec<(MenuItem, RailCmd)> {
    let here = project.key.as_ref().and_then(|k| folders.folder_of(k));
    let mut out: Vec<(MenuItem, RailCmd)> =
        folders.folders.iter().map(|f| (MenuItem::new(&f.name).checked(here == Some(f.id)), RailCmd::PutIn(Some(f.id)))).collect();
    let new = MenuItem::new(t("New Group…"));
    out.push((if out.is_empty() { new } else { new.separator() }, RailCmd::NewFolderWith));
    out.push((MenuItem::new(t("Remove from Group")).enabled(here.is_some()), RailCmd::PutIn(None)));
    out
}

/// *Notify When Waiting ▸*.
pub(in crate::workbench) fn mute_choices(now: Mute) -> Vec<(MenuItem, RailCmd)> {
    [(Mute::Default, t("Default")), (Mute::On, t("On")), (Mute::Off, t("Off"))]
        .into_iter()
        .map(|(mute, label)| (MenuItem::new(label).checked(mute == now), RailCmd::Mute(mute)))
        .collect()
}

pub(in crate::workbench) fn folder_menu(folder: &Folder) -> Vec<(MenuItem, RailCmd)> {
    vec![
        (MenuItem::new(t("Rename…")), RailCmd::RenameFolder),
        (MenuItem::new(t("Move Up")).separator(), RailCmd::MoveUp),
        (MenuItem::new(t("Move Down")), RailCmd::MoveDown),
        (MenuItem::new(if folder.folded { t("Unfold") } else { t("Fold") }).separator(), RailCmd::Fold),
        (MenuItem::new(t("Delete Group")).separator(), RailCmd::DeleteFolder),
    ]
}

/// A host group may have both a connection available to browse and others to reconnect.
pub(in crate::workbench) fn host_menu(host: &Option<String>, folders: &Folders, projects: &[Project]) -> Vec<(MenuItem, RailCmd)> {
    let reconnect = host
        .as_deref()
        .filter(|_| !lost_in_host_group(projects, host).is_empty())
        .map(|h| (MenuItem::new(&tf("Reconnect All on {}", &[&h])), RailCmd::ReconnectAll));
    let open = host
        .as_deref()
        .filter(|h| connected_in_host_group(projects, h).next().is_some())
        .map(|h| (MenuItem::new(&on_host_label(h)), RailCmd::OpenFolderOnHost));
    let terminal = open.as_ref().map(|_| (MenuItem::new(t("New Terminal")), RailCmd::Terminal));
    let close = host.as_deref().map(|h| (MenuItem::new(&tf("Close All Projects on {}…", &[&h])).separator(), RailCmd::CloseHost));
    let fold = MenuItem::new(if folders.host_folded(host) { t("Unfold") } else { t("Fold") });
    let fold = if reconnect.is_some() || open.is_some() { fold.separator() } else { fold };
    reconnect
        .into_iter()
        .chain(open)
        .chain(terminal)
        .chain(host.as_ref().map(|_| (MenuItem::new(t("Customize")), RailCmd::Customize)))
        .chain([(fold, RailCmd::Fold), (MenuItem::new(t("Move Up")).separator(), RailCmd::MoveUp), (MenuItem::new(t("Move Down")), RailCmd::MoveDown)])
        .chain(close)
        .collect()
}

fn connected_in_host_group<'a>(projects: &'a [Project], alias: &'a str) -> impl Iterator<Item = &'a Project> {
    projects.iter().filter(move |p| p.folder.is_none() && p.host.as_deref() == Some(alias) && p.link.is_none())
}

/// The projects of `host`'s group (not those in a group of the person's) whose connection was lost.
pub(super) fn lost_in_host_group(projects: &[Project], host: &Option<String>) -> Vec<gpui::WindowId> {
    projects.iter().filter(|p| p.folder.is_none() && p.host == *host && matches!(p.link, Some(Link::Lost(_)))).map(|p| p.id).collect()
}

/// Where an item is among the ones it moves between (`Move Up` / `Move Down`): at the top, at the bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::workbench) struct Ends {
    pub first: bool,
    pub last: bool,
}

/// `entries` of an item's menu with what would do nothing turned off: *Switch to Project* on the project on screen
/// (`current`), *Move Up* at the top and *Move Down* at the bottom of what it moves between.
pub(in crate::workbench) fn with_place(entries: Vec<(MenuItem, RailCmd)>, current: bool, ends: Ends) -> Vec<(MenuItem, RailCmd)> {
    entries
        .into_iter()
        .map(|(item, cmd)| {
            let off = match cmd {
                RailCmd::Switch => current,
                RailCmd::MoveUp => ends.first,
                RailCmd::MoveDown => ends.last,
                _ => false,
            };
            let enabled = item.enabled && !off;
            (item.enabled(enabled), cmd)
        })
        .collect()
}

/// Where `at` is in `among` (in their order).
fn ends_of<T: PartialEq>(among: &[T], at: &T) -> Ends {
    Ends { first: among.first() == Some(at), last: among.last() == Some(at) }
}

/// The item to jump to for `typed` (folded as `tree::matching` folds names, so the Turkish İ and ı are i), among `names` with
/// the cursor at `from`: the first from the cursor on whose name starts with it. One letter, typed once or again and again,
/// steps to the next name with that letter (wrapping), as Finder does.
pub(super) fn jump_to(names: &[(RailItem, String)], from: usize, typed: &str) -> Option<RailItem> {
    let typed = crate::tree::matching::folded(typed);
    let mut letters = typed.chars();
    let first = letters.next()?;
    let (prefix, step) = if letters.all(|c| c == first) { (first.to_string(), 1) } else { (typed, 0) };
    let n = names.len();
    (0..n).map(|k| &names[(from + k + step) % n]).find(|(_, name)| crate::tree::matching::folded(name).starts_with(&prefix)).map(|(item, _)| item.clone())
}

/// The header's "+": with this window's project on a connected SSH host (`host`), another folder of that host first; then the
/// folders opened before (*Recent Projects ▸*, dimmed when `recents` is false: every one of them is open now).
pub(in crate::workbench) fn plus_menu(host: Option<&str>, recents: bool) -> Vec<(MenuItem, RailCmd)> {
    host.map(|host| (MenuItem::new(&on_host_label(host)), RailCmd::OpenFolderOnHost))
        .into_iter()
        .chain([
            (MenuItem::new(t("Open Folder…")), RailCmd::OpenFolder),
            (submenu(t("Recent Projects")).enabled(recents), RailCmd::RecentProjects),
            (MenuItem::new(t("Connect to SSH Host…")).separator(), RailCmd::ConnectSsh),
            (MenuItem::new(t("Clone Git Repository…")), RailCmd::CloneRepo),
        ])
        .collect()
}

/// The header's "…".
pub(in crate::workbench) fn more_menu(layout: rail_layout::Layout) -> Vec<(MenuItem, RailCmd)> {
    vec![
        (MenuItem::new(t("Detailed View")).checked(layout.detailed()), RailCmd::Detailed),
        (MenuItem::new(t("Compact View")).checked(!layout.icons && !layout.detailed()), RailCmd::Compact),
        (MenuItem::new(t("Icons Only")).checked(layout.icons), RailCmd::Icons),
        (submenu(t("Notifications")).separator(), RailCmd::Notifications),
        (MenuItem::new(t("Reopen Closed Project")).separator(), RailCmd::ReopenClosed),
        (MenuItem::new(t("Reopen Last Projects")), RailCmd::ReopenLast),
        (MenuItem::new(t("Fold All")).separator(), RailCmd::FoldAll),
        (MenuItem::new(t("Unfold All")), RailCmd::UnfoldAll),
    ]
}

/// *Notifications ▸*: `terminal.systemNotifications`.
pub(in crate::workbench) fn mode_choices(now: NotifyMode) -> Vec<(MenuItem, RailCmd)> {
    mode_labels().into_iter().map(|(mode, label)| (MenuItem::new(label).checked(mode == now), RailCmd::Mode(mode))).collect()
}

fn mode_labels() -> [(NotifyMode, &'static str); 3] {
    [
        (NotifyMode::Off, t("Off")),
        (NotifyMode::WhenInactive, t("While Codeyard Is in the Background")),
        (NotifyMode::Always, t("Whenever a Project Is out of Sight")),
    ]
}

/// Letters typed further apart than this start a new name.
const JUMP_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);

/// Where a cursor move goes.
#[derive(Clone, Copy)]
enum Step {
    By(isize),
    First,
    Last,
}

impl Workbench {
    /// The list's focus handle, made the first time it is asked for.
    pub(super) fn rail_focus(&mut self, cx: &mut App) -> gpui::FocusHandle {
        self.chrome.rail.focus.get_or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    /// The projects, the items the keyboard walks now, and the cursor's place among them: the item it names, else this project.
    fn rail_walk(&self, window: &Window, cx: &mut App) -> (Vec<Project>, Vec<RailItem>, Option<usize>) {
        let projects = self.rail_projects(window, cx);
        let me = window.window_handle().window_id();
        let folders = self.rail_folders_shown(&projects, window, cx);
        let items = walk_items(&shown_lines(&projects, &folders, me), &projects);
        let named = self.chrome.rail.cursor.as_ref().and_then(|c| items.iter().position(|i| i == c));
        let at = named.or_else(|| items.iter().position(|i| *i == RailItem::Project(me))).or((!items.is_empty()).then_some(0));
        (projects, items, at)
    }

    /// The item under the cursor, kept on it.
    fn rail_cursor(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<(Vec<Project>, RailItem)> {
        let (projects, items, at) = self.rail_walk(window, cx);
        let item = items.into_iter().nth(at?)?;
        self.chrome.rail.cursor = Some(item.clone());
        Some((projects, item))
    }

    fn rail_cursor_step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let (_, items, at) = self.rail_walk(window, cx);
        let Some(at) = at else { return };
        let to = match step {
            Step::By(d) => at.saturating_add_signed(d).min(items.len() - 1),
            Step::First => 0,
            Step::Last => items.len() - 1,
        };
        self.chrome.rail.cursor = items.into_iter().nth(to);
        self.rail_scroll_to_cursor(window, cx);
        cx.notify();
    }

    /// Bring the cursor's item into view: its place among the list's children (one per line drawn, the hints included).
    pub(super) fn rail_scroll_to_cursor(&self, window: &Window, cx: &mut App) {
        let Some(cursor) = self.chrome.rail.cursor.clone() else { return };
        let projects = self.rail_projects(window, cx);
        let me = window.window_handle().window_id();
        let folders = self.rail_folders_shown(&projects, window, cx);
        let lines = shown_lines(&projects, &folders, me);
        let at = lines.iter().position(|line| match (line, &cursor) {
            (Drawn::Folder(id), RailItem::Folder(c)) => id == c,
            (Drawn::Host(host, _), RailItem::Host(c)) => host == c,
            (Drawn::Row(ix), RailItem::Project(c)) => projects[*ix].id == *c,
            _ => false,
        });
        if let Some(at) = at {
            self.chrome.rail.scroll.scroll_to_item(at);
        }
    }

    /// Enter: what a click on the item does (a header folds, a row shows its project).
    fn rail_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.rail_cursor(window, cx).map(|(_, item)| item) {
            Some(RailItem::Project(id)) => self.switch_to_project(id, window, cx),
            Some(RailItem::Folder(id)) => self.edit_folders(cx, |f| f.toggle_folder(id)),
            Some(RailItem::Host(host)) => self.edit_folders(cx, |f| f.toggle_host(host)),
            Some(RailItem::Header) | None => {}
        }
    }

    /// ←/→: fold or unfold the group under the cursor; ← on a row goes to its group's header.
    fn rail_fold(&mut self, fold: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (_, items, at) = self.rail_walk(window, cx);
        let Some(at) = at else { return };
        match items[at].clone() {
            RailItem::Folder(id) => self.edit_folders(cx, |f| {
                if f.folder(id).is_some_and(|folder| folder.folded != fold) {
                    f.toggle_folder(id);
                }
            }),
            RailItem::Host(host) => self.edit_folders(cx, |f| {
                if f.host_folded(&host) != fold {
                    f.toggle_host(host);
                }
            }),
            RailItem::Project(_) if fold => {
                self.chrome.rail.cursor = items[..at].iter().rev().find(|i| !matches!(i, RailItem::Project(_))).cloned().or(Some(items[at].clone()));
                cx.notify();
            }
            RailItem::Project(_) | RailItem::Header => {}
        }
    }

    /// F2: rename the folder under the cursor in its header.
    fn rail_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, RailItem::Folder(id))) = self.rail_cursor(window, cx) {
            self.start_folder_rename(id, window, cx);
        }
    }

    /// Alt+↑/↓ (and the menus' Move Up/Down): the row, folder or host group `item` one place up or down.
    fn rail_move(&mut self, item: &RailItem, projects: &[Project], step: isize, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            RailItem::Project(id) => match projects.iter().find(|p| p.id == *id).and_then(|p| p.key.clone()) {
                Some(key) => self.move_key_by(&key, step, window, cx),
                None => drop(self.key_or_notice(cx)),
            },
            RailItem::Folder(id) => drop(self.edit_folders(cx, |f| f.move_folder(*id, step))),
            RailItem::Host(host) => self.move_host_by(host, step, window, cx),
            RailItem::Header => {}
        }
    }

    /// Host group `host` `step` places among the groups shown.
    pub(in crate::workbench) fn move_host_by(&mut self, host: &Option<String>, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_keys(window, cx);
        self.edit_folders(cx, |f| f.move_host(host, step, &open));
    }

    fn rail_move_cursor(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((projects, item)) = self.rail_cursor(window, cx) {
            self.rail_move(&item, &projects, step, window, cx);
            self.rail_scroll_to_cursor(window, cx);
        }
    }

    /// Whether the list itself has the keyboard (not the field of a folder being renamed in it).
    pub(super) fn rail_has_keys(&self, window: &Window) -> bool {
        self.chrome.rail.focus.as_ref().is_some_and(|f| f.is_focused(window))
    }

    /// A handler of the list's key `A` that runs `f` only while the list itself has the keyboard; otherwise the key goes on
    /// (to the rename field it came from, then further up).
    fn on_list_key<A: Action>(
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &A, window, cx| {
            if this.rail_has_keys(window) {
                // A bound key is an action, not a key event: say the keyboard is in use here (the ring shows).
                ui::set_keyboard_focus(true, cx);
                f(this, window, cx);
            } else {
                cx.propagate();
            }
        })
    }

    /// Note what has the keyboard while the list does not. Called as the list is drawn, which every change of focus does, so it
    /// is right however the list takes the keyboard next (a press, a command, Tab).
    pub(super) fn rail_note_keys(&mut self, window: &Window, cx: &mut Context<Self>) {
        let list = self.rail_focus(cx);
        if !list.contains_focused(window, cx) {
            self.chrome.rail.keys_from = window.focused(cx).map(|f| f.downgrade());
        }
    }

    /// This window steps behind another project: the keyboard goes from the list (a press on a row takes it) back to what had
    /// it, so coming back to the project is coming back to its terminal or editor, not to a list that takes what is typed.
    pub(crate) fn rail_give_back_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rail_has_keys(window) {
            return;
        }
        let terminal = || self.terminals.get(self.active_terminal).filter(|t| self.terminal_on_screen(t)).map(|t| t.focus_handle(cx));
        // Only what is still drawn: a terminal in a panel closed since is alive, and typing in it would go nowhere.
        let back = self.chrome.rail.keys_from.as_ref().and_then(gpui::WeakFocusHandle::upgrade);
        let back = back.filter(|f| self.focus_handle.contains(f, window));
        let back = back.or_else(terminal).or_else(|| self.active_editor().map(|ed| ed.focus_handle(cx)));
        window.focus(&back.unwrap_or_else(|| self.focus_handle.clone()));
        cx.notify();
    }

    /// Whether the list draws its focus ring on the cursor's item: while it has the keyboard and the keyboard was used last (a
    /// click hides it, as `:focus-visible` does).
    pub(super) fn rail_ring_shown(&self, window: &Window, cx: &App) -> bool {
        ui::keyboard_focus(cx) && self.rail_has_keys(window)
    }

    /// A letter typed in the list: the cursor goes to the first item whose name starts with what was typed in the last second.
    fn rail_type(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if !self.rail_has_keys(window) || mods.control || mods.alt || mods.platform || mods.function {
            return;
        }
        let Some(letter) = event.keystroke.key_char.clone().filter(|c| !c.is_empty() && !c.chars().any(char::is_control)) else { return };
        let now = cx.background_executor().now();
        let typed = match self.chrome.rail.typed.take() {
            Some((typed, at)) if now.duration_since(at) < JUMP_PAUSE => typed + &letter,
            // A space starts nothing: it is the list's own key.
            _ if letter == " " => return,
            _ => letter,
        };
        cx.stop_propagation();
        let (projects, items, at) = self.rail_walk(window, cx);
        let folders = self.rail_folders_shown(&projects, window, cx);
        let names: Vec<(RailItem, String)> = items
            .into_iter()
            .map(|item| {
                let name = match &item {
                    RailItem::Project(id) => projects.iter().find(|p| p.id == *id).map(|p| p.name.clone()).unwrap_or_default(),
                    RailItem::Folder(id) => folders.folder(*id).map(|f| f.name.clone()).unwrap_or_default(),
                    RailItem::Host(host) => host.clone().unwrap_or_else(|| t("This computer").to_string()),
                    RailItem::Header => String::new(),
                };
                (item, name)
            })
            .collect();
        if let Some(item) = jump_to(&names, at.unwrap_or(0), &typed) {
            self.chrome.rail.cursor = Some(item);
            self.rail_scroll_to_cursor(window, cx);
        }
        self.chrome.rail.typed = Some((typed, now));
        cx.notify();
    }

    /// `list` (the list's lines) as a keyboard list: it takes the focus, scrolls with the cursor and runs the keys.
    pub(super) fn rail_keys(&mut self, list: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        list.track_focus(&self.rail_focus(cx))
            .on_key_down(cx.listener(Self::rail_type))
            // A click hides the ring (the workbench says the pointer is in use): draw the list without it.
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| cx.notify()))
            .track_scroll(&self.chrome.rail.scroll)
            .key_context(format!("{ROW_LIST} {PROJECT_LIST}").as_str())
            .on_action(Self::on_list_key::<RowPrevious>(cx, |this, window, cx| this.rail_cursor_step(Step::By(-1), window, cx)))
            .on_action(Self::on_list_key::<RowNext>(cx, |this, window, cx| this.rail_cursor_step(Step::By(1), window, cx)))
            .on_action(Self::on_list_key::<RowFirst>(cx, |this, window, cx| this.rail_cursor_step(Step::First, window, cx)))
            .on_action(Self::on_list_key::<RowLast>(cx, |this, window, cx| this.rail_cursor_step(Step::Last, window, cx)))
            .on_action(Self::on_list_key::<RowActivate>(cx, |this, window, cx| this.rail_activate(window, cx)))
            .on_action(Self::on_list_key::<ProjectListFold>(cx, |this, window, cx| this.rail_fold(true, window, cx)))
            .on_action(Self::on_list_key::<ProjectListUnfold>(cx, |this, window, cx| this.rail_fold(false, window, cx)))
            .on_action(Self::on_list_key::<ProjectListRename>(cx, |this, window, cx| this.rail_rename(window, cx)))
            .on_action(Self::on_list_key::<ProjectListMoveUp>(cx, |this, window, cx| this.rail_move_cursor(-1, window, cx)))
            .on_action(Self::on_list_key::<ProjectListMoveDown>(cx, |this, window, cx| this.rail_move_cursor(1, window, cx)))
            .on_action(Self::on_list_key::<crate::menu::ShowContextMenu>(cx, |this, window, cx| {
                if let Some((_, item)) = this.rail_cursor(window, cx) {
                    this.open_rail_menu(item, None, window, cx);
                }
            }))
    }

    /// The menu of `item` at `at`, else under the item as last drawn (else in the middle of the window).
    pub(super) fn open_rail_menu(&mut self, item: RailItem, at: Option<gpui::Point<gpui::Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let at = at.or_else(|| crate::a11y_controls::bounds_of(cx, window, "Projects", &item.control_key()).map(|b| b.bottom_left())).unwrap_or_else(|| {
            let size = window.viewport_size();
            gpui::point(size.width / 2., size.height / 2.)
        });
        let projects = self.rail_projects(window, cx);
        let folders = cx.global::<ProjectsOpen>().folders.clone();
        let me = window.window_handle().window_id();
        let entries = match &item {
            RailItem::Project(id) => projects.iter().find(|p| p.id == *id).map(|p| {
                // It moves among the projects of its group of the person's, else of its host's group.
                let among: Vec<gpui::WindowId> =
                    projects.iter().filter(|q| q.folder == p.folder && (p.folder.is_some() || q.host == p.host)).map(|q| q.id).collect();
                with_place(project_menu(p, &folders), p.id == me, ends_of(&among, &p.id))
            }),
            RailItem::Folder(id) => folders.folder(*id).map(|f| {
                let among: Vec<u64> = self.rail_folders_shown(&projects, window, cx).folders.iter().map(|f| f.id).collect();
                with_place(folder_menu(f), false, ends_of(&among, id))
            }),
            RailItem::Host(host) => {
                let among: Vec<Option<String>> =
                    self.rail_groups(window, cx).into_iter().filter_map(|(item, _)| if let RailItem::Host(h) = item { Some(h) } else { None }).collect();
                Some(with_place(host_menu(host, &folders, &projects), false, ends_of(&among, host)))
            }
            RailItem::Header => None,
        };
        if let Some(entries) = entries {
            self.show_rail_menu(entries, item, at, window, cx);
        }
    }

    pub(super) fn show_rail_menu(
        &mut self,
        entries: Vec<(MenuItem, RailCmd)>,
        on: RailItem,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (items, commands): (Vec<MenuItem>, Vec<MenuCmd>) = entries.into_iter().map(|(item, cmd)| (item, MenuCmd::Rail(cmd))).unzip();
        self.chrome.rail.menu_on = Some((on, at));
        let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
        self.show_menu(items, commands, Vec::new(), target, at, window, cx);
    }

    /// An entry of a list's menu was chosen: it acts on the item the menu was opened on, as the list shows it now (a project
    /// closed meanwhile is not acted on).
    pub(in crate::workbench) fn run_rail_menu(&mut self, cmd: RailCmd, window: &mut Window, cx: &mut Context<Self>) {
        let Some((on, at)) = self.chrome.rail.menu_on.clone() else { return };
        let projects = self.rail_projects(window, cx);
        let folders = cx.global::<ProjectsOpen>().folders.clone();
        let project = match &on {
            RailItem::Project(id) => projects.iter().find(|p| p.id == *id).cloned(),
            _ => None,
        };
        if matches!(on, RailItem::Project(_)) && project.is_none() {
            return;
        }
        let key: Option<ProjectKey> = project.as_ref().and_then(|p| p.key.clone());
        match cmd {
            RailCmd::Switch => {
                if let Some(p) = project {
                    self.switch_to_project(p.id, window, cx);
                }
            }
            RailCmd::Reveal => {
                if let Some((None, path)) = key {
                    cx.reveal_path(std::path::Path::new(&path));
                }
            }
            RailCmd::CopyPath => {
                if let Some((_, path)) = key {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(path));
                }
            }
            RailCmd::MoveToFolder => {
                if let Some(p) = &project {
                    self.show_rail_menu(folder_choices(p, &folders), on, at, window, cx);
                }
            }
            RailCmd::PutIn(to) => {
                if let Some(key) = key {
                    self.put_key(key, to, window, cx);
                }
            }
            RailCmd::NewFolderWith => self.ask_folder_name(None, key, window, cx),
            RailCmd::MoveUp => self.rail_move(&on, &projects, -1, window, cx),
            RailCmd::MoveDown => self.rail_move(&on, &projects, 1, window, cx),
            RailCmd::NotifyWhenWaiting => {
                if let Some(p) = &project {
                    self.show_rail_menu(mute_choices(p.mute), on, at, window, cx);
                }
            }
            RailCmd::Mute(mute) => {
                if let Some(key) = key {
                    self.mute_key(key, mute, window, cx);
                }
            }
            RailCmd::Close => {
                if let Some(p) = project {
                    self.rail_close(p.id, window, cx);
                }
            }
            RailCmd::RenameFolder => {
                if let RailItem::Folder(id) = on {
                    self.start_folder_rename(id, window, cx);
                }
            }
            RailCmd::Fold => match on {
                RailItem::Folder(id) => self.edit_folders(cx, |f| f.toggle_folder(id)),
                RailItem::Host(host) => self.edit_folders(cx, |f| f.toggle_host(host)),
                _ => {}
            },
            RailCmd::DeleteFolder => {
                if let RailItem::Folder(id) = on {
                    self.delete_group(id, cx);
                }
            }
            RailCmd::OpenFolder => self.rail_open_folder(window, cx),
            RailCmd::Reconnect => {
                if let Some(p) = project {
                    self.rail_reconnect(&[p.id], window, cx);
                }
            }
            RailCmd::ReconnectAll => {
                if let RailItem::Host(host) = &on {
                    self.rail_reconnect(&lost_in_host_group(&projects, host), window, cx);
                }
            }
            RailCmd::OpenFolderOnHost | RailCmd::Terminal => self.rail_host_action(&on, &projects, cmd, window, cx),
            RailCmd::Customize => {
                let target = match on {
                    RailItem::Host(Some(alias)) => Some(project_folders::Target::Host(alias)),
                    RailItem::Project(_) => key.map(project_folders::Target::Project),
                    _ => None,
                };
                if let Some(target) = target {
                    self.choose_appearance(target, window, cx);
                }
            }
            RailCmd::Pin => {
                if let Some(key) = key {
                    self.rail_pin(key, cx);
                }
            }
            RailCmd::Compact => self.compact_project_list(&CompactProjectList, window, cx),
            RailCmd::Detailed => self.detailed_project_list(&DetailedProjectList, window, cx),
            RailCmd::Icons => self.toggle_project_icons(&ToggleProjectIcons, window, cx),
            RailCmd::ReopenClosed => self.reopen_closed_project(&ReopenClosedProject, window, cx),
            RailCmd::CloseHost => {
                if let RailItem::Host(Some(alias)) = on {
                    self.confirm_host_close(alias, window, cx);
                }
            }
            // The palette's own commands: the same thing, by the same path.
            RailCmd::ConnectSsh | RailCmd::CloneRepo | RailCmd::ReopenLast | RailCmd::FoldAll | RailCmd::UnfoldAll => {
                window.dispatch_action(cmd.palette_action(&on), cx)
            }
            RailCmd::Notifications => {
                let now = cx.global::<crate::settings::Settings>().terminal_system_notifications;
                self.show_rail_menu(mode_choices(now), on, at, window, cx);
            }
            RailCmd::RecentProjects => {
                let (entries, offered) = self.recent_submenu(window, cx);
                self.show_rail_menu(entries, on, at, window, cx);
                self.chrome.rail.recent_offered = offered;
            }
            RailCmd::OpenRecent(i) => {
                if let Some(recent) = self.chrome.rail.recent_offered.get(i).cloned() {
                    self.open_recent(recent, window, cx);
                }
            }
            RailCmd::AllRecent => self.show_project_switcher(window, cx),
            RailCmd::Mode(mode) => self.write_setting("terminal.systemNotifications", serde_json::Value::from(mode.as_str()), window, cx),
        }
    }

    /// Run in the chosen project, or a live project of the chosen host, preferring the current window. Recheck the
    /// connection on activation since a project may have closed or disconnected while the menu was up.
    pub(super) fn rail_host_action(&mut self, on: &RailItem, projects: &[Project], cmd: RailCmd, window: &mut Window, cx: &mut Context<Self>) {
        let me = window.window_handle().window_id();
        let run = move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| match cmd {
            RailCmd::Terminal => wb.open_terminal(window, cx),
            _ => wb.open_folder_on_host(&OpenFolderOnHost, window, cx),
        };
        let target = match on {
            RailItem::Host(Some(alias)) => connected_in_host_group(projects, alias).min_by_key(|p| p.id != me),
            RailItem::Project(id) => projects.iter().find(|p| p.id == *id && p.link.is_none()),
            RailItem::Header => return self.open_folder_on_host(&OpenFolderOnHost, window, cx),
            _ => None,
        };
        let Some(Project { id, host: alias, .. }) = target else { return };
        if *id == me {
            return run(self, window, cx);
        }
        let (id, alias) = (*id, alias.clone());
        self.switch_to_project(id, window, cx);
        cx.defer(move |cx| {
            if let Some(handle) = Self::rail_handle(id, cx) {
                handle
                    .update(cx, |wb, window, cx| {
                        if alias.as_deref().map_or_else(|| matches!(wb.remote.conn, Conn::Local), |h| wb.connected_to(h)) {
                            run(wb, window, cx);
                        }
                    })
                    .ok();
            }
        });
    }

    pub(in crate::workbench) fn close_host_projects(&mut self, _: &CloseHostProjects, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(alias) = self.conn_alias() {
            self.confirm_host_close(alias, window, cx);
        } else {
            self.notify(NoticeSource::App, Notice::Info(t("This project is not on a connected SSH host.").into()));
            cx.notify();
        }
    }

    fn confirm_host_close(&mut self, alias: String, window: &mut Window, cx: &mut Context<Self>) {
        let mut ids: Vec<_> = self.rail_projects(window, cx).into_iter().filter(|p| p.host.as_ref() == Some(&alias)).map(|p| p.id).collect();
        if ids.is_empty() {
            return;
        }
        ids.sort_by_key(|id| *id == window.window_handle().window_id());
        let answer = crate::question::Question::new(gpui::PromptLevel::Warning, tf("Close all projects on {}?", &[&alias]))
            .detail(tf("Projects in this list, including custom groups: {}", &[&ids.len()]))
            .button(t("Close"))
            .cancel(t("Cancel"))
            .ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let current = this.rail_projects(window, cx);
                for id in ids {
                    if current.iter().any(|p| p.id == id && p.host.as_ref() == Some(&alias)) {
                        this.rail_close(id, window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Projects `ids` whose connection was lost connect again, each to its own folder (no folder picker), where they are.
    fn rail_reconnect(&mut self, ids: &[gpui::WindowId], window: &mut Window, cx: &mut Context<Self>) {
        let me = window.window_handle().window_id();
        if ids.contains(&me) {
            self.reconnect_lost(window, cx);
        }
        for id in ids.iter().copied().filter(|id| *id != me) {
            cx.defer(move |cx| {
                if let Some(handle) = Self::rail_handle(id, cx) {
                    handle.update(cx, |wb, window, cx| wb.reconnect_lost(window, cx)).ok();
                }
            });
        }
    }

    fn fold_all_groups(&mut self, fold: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_keys(window, cx);
        self.edit_folders(cx, |f| f.fold_all(fold, &open));
    }

    /// "Projects: Go to Project N" (`workbench.goToProjectAt`, unbound).
    pub(in crate::workbench) fn go_to_project_at(&mut self, action: &GoToProjectAt, window: &mut Window, cx: &mut Context<Self>) {
        let projects = self.rail_projects(window, cx);
        if let Some(project) = action.index.checked_sub(1).and_then(|i| projects.get(i)) {
            self.switch_to_project(project.id, window, cx);
        }
    }

    /// "Projects: Focus Project List": the list (opened if it was closed) takes the keyboard, on this project.
    pub(in crate::workbench) fn focus_project_list(&mut self, _: &FocusProjectList, window: &mut Window, cx: &mut Context<Self>) {
        if !Self::projects_open(cx) {
            self.flip_projects(cx);
        }
        self.chrome.rail.cursor = Some(RailItem::Project(window.window_handle().window_id()));
        // A command to use the list from the keyboard: its ring shows where the cursor is.
        ui::set_keyboard_focus(true, cx);
        let focus = self.rail_focus(cx);
        window.focus(&focus);
        cx.notify();
    }

    /// "Projects: Reveal Project in Finder".
    pub(in crate::workbench) fn reveal_project(&mut self, _: &RevealProject, _: &mut Window, cx: &mut Context<Self>) {
        match self.key_or_notice(cx) {
            Some((None, path)) => cx.reveal_path(std::path::Path::new(&path)),
            Some(_) => {
                self.notify(NoticeSource::App, Notice::Info(t("An SSH project has no folder on this computer to reveal.").into()));
                cx.notify();
            }
            None => {}
        }
    }

    /// "Projects: Copy Project Path".
    pub(in crate::workbench) fn copy_project_path(&mut self, _: &CopyProjectPath, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, path)) = self.key_or_notice(cx) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path));
        }
    }

    /// "Projects: Close Project": this project, as closing its window does.
    pub(in crate::workbench) fn close_project(&mut self, _: &CloseProject, window: &mut Window, cx: &mut Context<Self>) {
        self.rail_close(window.window_handle().window_id(), window, cx);
    }

    /// The groups shown (the folders, then the host groups), each with its name.
    fn rail_groups(&self, window: &Window, cx: &mut App) -> Vec<(RailItem, String)> {
        let projects = self.rail_projects(window, cx);
        let folders = &self.rail_folders_shown(&projects, window, cx);
        super::arrange(&projects, folders)
            .into_iter()
            .filter_map(|line| match line {
                Line::Folder(id) => folders.folder(id).map(|f| (RailItem::Folder(id), f.name.clone())),
                Line::Host(host) => {
                    let name = host.clone().unwrap_or_else(|| t("This computer").to_string());
                    Some((RailItem::Host(host), name))
                }
                Line::Project(_) => None,
            })
            .collect()
    }

    /// "Projects: Fold or Unfold Group…".
    pub(in crate::workbench) fn fold_project_group(&mut self, _: &FoldProjectGroup, window: &mut Window, cx: &mut Context<Self>) {
        let groups = self.rail_groups(window, cx);
        let folders = cx.global::<ProjectsOpen>().folders.clone();
        let (mut items, mut picks) = (Vec::new(), Vec::new());
        for (item, name) in groups {
            let (folded, pick) = match item {
                RailItem::Folder(id) => (folders.folder(id).is_some_and(|f| f.folded), FolderPick::FoldFolder(id)),
                RailItem::Host(host) => (folders.host_folded(&host), FolderPick::FoldHost(host)),
                _ => continue,
            };
            items.push(PickItem { label: name.into(), detail: Some(if folded { t("folded") } else { t("unfolded") }.into()), keys: None });
            picks.push(pick);
        }
        self.show_folder_picker(items, picks, t("Fold or unfold which group?"), window, cx);
    }

    pub(in crate::workbench) fn fold_all_project_groups(&mut self, _: &FoldAllProjectGroups, window: &mut Window, cx: &mut Context<Self>) {
        self.fold_all_groups(true, window, cx);
    }

    pub(in crate::workbench) fn unfold_all_project_groups(&mut self, _: &UnfoldAllProjectGroups, window: &mut Window, cx: &mut Context<Self>) {
        self.fold_all_groups(false, window, cx);
    }

    /// A picker of the host groups shown, each row doing `make(host)`.
    fn pick_host(&mut self, make: fn(Option<String>) -> FolderPick, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (items, picks) = self
            .rail_groups(window, cx)
            .into_iter()
            .filter_map(|(item, name)| match item {
                RailItem::Host(host) => Some((PickItem { label: name.into(), detail: None, keys: None }, make(host))),
                _ => None,
            })
            .unzip();
        self.show_folder_picker(items, picks, placeholder, window, cx);
    }

    pub(in crate::workbench) fn move_project_group_up(&mut self, _: &MoveProjectGroupUp, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_host(FolderPick::HostUp, t("Move which host group up?"), window, cx);
    }

    pub(in crate::workbench) fn move_project_group_down(&mut self, _: &MoveProjectGroupDown, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_host(FolderPick::HostDown, t("Move which host group down?"), window, cx);
    }

    /// "Projects: Notifications…": `terminal.systemNotifications`.
    pub(in crate::workbench) fn project_notifications(&mut self, _: &ProjectNotifications, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.global::<crate::settings::Settings>().terminal_system_notifications;
        let (items, picks) = mode_labels()
            .into_iter()
            .map(|(mode, label)| {
                let detail = (mode == now).then(|| t("current").into());
                (PickItem { label: label.into(), detail, keys: None }, FolderPick::Mode(mode))
            })
            .unzip();
        self.show_folder_picker(items, picks, t("Banners of the system for the projects"), window, cx);
    }
}
