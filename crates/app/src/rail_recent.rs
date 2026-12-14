//! The folders opened before, offered where a project is added: the *Recent Projects ▸* submenu of the projects list's "+",
//! and the *Recent on <host>* rows of its *Open Folder on <host>…* picker. Both read the one store of recents (the
//! `workspaces` table, `load_recent`) and open a pick through `open_recent`, as the project switcher does.

use state::RecentWorkspace;

use super::project_folders::ProjectKey;
use super::rail_menu::RailCmd;
use super::*;
use crate::menu::MenuItem;

/// The most folders the submenu offers; *All Recent Projects…* under them opens the switcher with every one.
pub(in crate::workbench) const MAX_RECENT_ROWS: usize = 12;
/// The most folders the picker's *Recent on <host>* lists.
pub(in crate::workbench) const MAX_HOST_RECENTS: usize = 5;
/// A parent folder longer than this keeps its start and its end around an ellipsis.
pub(in crate::workbench) const MAX_PARENT_CHARS: usize = 26;

/// What the submenu is built from.
pub(in crate::workbench) struct Offer<'a> {
    /// Newest first, as `load_recent` reads them.
    pub recent: &'a [RecentWorkspace],
    pub pinned: &'a [ProjectKey],
    /// The folders open in a window now, this one's included: never offered.
    pub open: &'a [ProjectKey],
    /// The SSH hosts a project is connected to now; the others' headings say they are not connected.
    pub live: &'a [String],
    /// Docker targets are offered only while Docker is on (`docker.enabled`), as in the switcher.
    pub docker_enabled: bool,
}

/// A line of the submenu.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workbench) enum RecentLine {
    /// A group's title: this computer (`None`) or an SSH host, connected now or not.
    Heading {
        host: Option<String>,
        connected: bool,
    },
    Folder(RecentWorkspace),
}

fn is_pinned(pinned: &[ProjectKey], r: &RecentWorkspace) -> bool {
    pinned.iter().any(|(host, path)| *host == r.host && *path == r.path)
}

/// The submenu's lines. The folders offered are the pinned ones and then the newest, at most `MAX_RECENT_ROWS`, leaving out
/// those open anywhere; they are grouped this computer first, then one group per SSH host in the order of its newest folder,
/// and inside a group the pinned ones come first (in pin order), then the rest by last opened.
pub(in crate::workbench) fn recent_menu(o: &Offer) -> Vec<RecentLine> {
    let offered = |r: &&RecentWorkspace| {
        !o.open.iter().any(|(host, path)| *host == r.host && *path == r.path) && (o.docker_enabled || !r.host.as_deref().is_some_and(crate::docker::is_target))
    };
    let mut by_age: Vec<&RecentWorkspace> = o.recent.iter().filter(offered).collect();
    by_age.sort_by_key(|r| std::cmp::Reverse(r.last_opened_at));
    let pinned = o.pinned.iter().filter_map(|(host, path)| by_age.iter().find(|r| r.host == *host && r.path == *path).copied());
    let chosen: Vec<&RecentWorkspace> = pinned.chain(by_age.iter().copied().filter(|r| !is_pinned(o.pinned, r))).take(MAX_RECENT_ROWS).collect();

    // Groups: this computer, then the hosts by their newest folder (`chosen` keeps the pinned ones first in each group).
    let mut hosts: Vec<(Option<String>, i64)> = Vec::new();
    for r in &chosen {
        match hosts.iter_mut().find(|(host, _)| *host == r.host) {
            Some((_, newest)) => *newest = (*newest).max(r.last_opened_at),
            None => hosts.push((r.host.clone(), r.last_opened_at)),
        }
    }
    hosts.sort_by_key(|(host, newest)| (host.is_some(), std::cmp::Reverse(*newest)));
    let mut lines = Vec::new();
    for (host, _) in hosts {
        let connected = host.as_ref().is_none_or(|h| o.live.contains(h));
        lines.push(RecentLine::Heading { host: host.clone(), connected });
        lines.extend(chosen.iter().filter(|r| r.host == host).map(|r| RecentLine::Folder((*r).clone())));
    }
    lines
}

/// The name of a group's heading.
fn group_name(host: Option<&str>, connected: bool) -> String {
    match host {
        None => t("This computer").to_string(),
        Some(host) if connected => host.to_string(),
        Some(host) => tf("{} (not connected)", &[&host]),
    }
}

/// The parent folder of `path` as the menu shows it: `local` shortens a folder of this computer (home as ~), and a long one
/// keeps its start and its end around an ellipsis.
pub(in crate::workbench) fn parent_shown(path: &str, local: &dyn Fn(&str) -> String) -> String {
    let parent = match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/".to_string(),
        Some((up, _)) => local(up),
    };
    shorten_middle(&parent, MAX_PARENT_CHARS)
}

/// `text` in at most `max` characters: its start and end around "…".
fn shorten_middle(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(1);
    let head = keep / 2;
    let tail = keep - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

/// The submenu's entries (a heading per group, a row per folder, *All Recent Projects…* last with `all_keys`) and the folders
/// the rows pick from, in order (`RailCmd::OpenRecent(i)` opens the `i`th). `local` shortens a path of this computer.
pub(in crate::workbench) fn recent_entries(
    lines: &[RecentLine],
    local: &dyn Fn(&str) -> String,
    all_keys: Option<String>,
) -> (Vec<(MenuItem, RailCmd)>, Vec<RecentWorkspace>) {
    let (mut entries, mut picks) = (Vec::new(), Vec::new());
    let mut group = String::new();
    for line in lines {
        match line {
            RecentLine::Heading { host, connected } => {
                group = group_name(host.as_deref(), *connected);
                let heading = MenuItem::heading(&group);
                // The heading is never chosen; its command is the one the whole submenu has in the palette.
                entries.push((if entries.is_empty() { heading } else { heading.separator() }, RailCmd::AllRecent));
            }
            RecentLine::Folder(r) => {
                let full = if r.host.is_some() { r.path.clone() } else { local(&r.path) };
                // `local` is this computer's home: a folder of a host keeps its path as it is.
                let shorten: &dyn Fn(&str) -> String = if r.host.is_some() { &str::to_string } else { local };
                let item = MenuItem::new(crate::ui::file_name(&r.path)).detail(parent_shown(&r.path, shorten)).description(format!("{full} · {group}"));
                entries.push((item, RailCmd::OpenRecent(picks.len())));
                picks.push(r.clone());
            }
        }
    }
    entries.push((MenuItem::new(t("All Recent Projects…")).shortcut(all_keys).separator(), RailCmd::AllRecent));
    (entries, picks)
}

/// The picker's *Recent on `alias`*: that host's folders, the ones not open newest first and then the open ones (`true`: open in
/// a window now, picking it shows that project), at most `limit`.
pub(in crate::workbench) fn host_recents(recent: &[RecentWorkspace], open: &[ProjectKey], alias: &str, limit: usize) -> Vec<(RecentWorkspace, bool)> {
    let mut mine: Vec<(RecentWorkspace, bool)> = recent
        .iter()
        .filter(|r| r.host.as_deref() == Some(alias))
        .map(|r| (r.clone(), open.iter().any(|(host, path)| *host == r.host && *path == r.path)))
        .collect();
    mine.sort_by_key(|(r, open)| (*open, std::cmp::Reverse(r.last_opened_at)));
    mine.truncate(limit);
    mine
}

impl Workbench {
    /// The *Recent Projects ▸* submenu's lines now. The recents are read again from the store first: a folder opened in another
    /// window since this one read them is known, and left out while it is open.
    pub(in crate::workbench) fn recent_lines(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<RecentLine> {
        self.read_recent_again();
        let projects = self.all_projects(window, cx);
        let open: Vec<ProjectKey> = projects.iter().filter_map(|p| p.key.clone()).collect();
        let live: Vec<String> = projects.iter().filter(|p| p.link.is_none()).filter_map(|p| p.host.clone()).collect();
        recent_menu(&Offer {
            recent: &self.persist.recent,
            pinned: &self.persist.pinned,
            open: &open,
            live: &live,
            docker_enabled: cx.global::<crate::settings::Settings>().docker_enabled,
        })
    }

    /// The recents as the store has them now (one store for every window: another one may have opened a folder since). Unlike
    /// `reload_recent` it leaves the Dock menu alone: that is rebuilt when a folder is opened, not each time a menu here opens.
    fn read_recent_again(&mut self) {
        if let Some(store) = &self.persist.state {
            (self.persist.recent, self.persist.pinned) = super::super::projects::load_recent(store);
        }
    }

    /// The picker's *Recent on `alias`*: that host's recent folders, whether each is open in a window now.
    pub(in crate::workbench) fn host_recent_folders(&mut self, alias: &str, window: &Window, cx: &mut Context<Self>) -> Vec<(RecentWorkspace, bool)> {
        self.read_recent_again();
        let open: Vec<ProjectKey> = self.all_projects(window, cx).into_iter().filter_map(|p| p.key).collect();
        host_recents(&self.persist.recent, &open, alias, MAX_HOST_RECENTS)
    }

    /// The submenu's entries and the folders its rows pick from.
    pub(in crate::workbench) fn recent_submenu(&mut self, window: &Window, cx: &mut Context<Self>) -> (Vec<(MenuItem, RailCmd)>, Vec<RecentWorkspace>) {
        let lines = self.recent_lines(window, cx);
        let keys = crate::commands::Command::action("", super::super::SwitchProject).shortcut(cx);
        recent_entries(&lines, &|path: &str| super::super::tilde(path), keys)
    }
}

#[cfg(test)]
#[path = "rail_recent_tests.rs"]
mod tests;
