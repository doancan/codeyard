//! Window groups: the projects one window's list shows. A window that starts a set of its own (a fresh start, *New Window*,
//! the Dock's *Open Folder…*, *Connect in New Window*) is a group by itself; a project opened from inside a window (the list's
//! *+*, a recent, a folder of the same host, a project switch) joins that window's group and takes its place. Each list shows
//! only its own group; within a group one window is on screen at a time, and a window only ever steps back for one of its own
//! group. App-wide things (the Dock's count, the banners, the person's folders and mutes) stay app-wide.

use std::collections::HashMap;

use gpui::{App, WindowId};

/// The group each window joined (a window that never joined one is a group by itself: `group_of`).
#[derive(Default)]
struct Groups {
    of: HashMap<WindowId, u64>,
}
impl gpui::Global for Groups {}

/// A window by itself is its own group, numbered from its id above this (a group is always some window's).
const OWN: u64 = 1 << 63;

/// The group of window `id`.
pub(crate) fn group_of(id: WindowId, cx: &App) -> u64 {
    cx.try_global::<Groups>().and_then(|g| g.of.get(&id).copied()).unwrap_or(OWN | id.as_u64())
}

/// Window `id` is one of `group` from now on.
pub(crate) fn join(id: WindowId, group: u64, cx: &mut App) {
    cx.default_global::<Groups>().of.insert(id, group);
}

/// Window `id` joins the group of window `opener`.
pub(crate) fn join_window(id: WindowId, opener: WindowId, cx: &mut App) {
    let group = group_of(opener, cx);
    join(id, group, cx);
}

/// Forget the groups of the windows that are not `open` any more.
pub(crate) fn forget_closed(open: &[WindowId], cx: &mut App) {
    if let Some(groups) = cx.try_global::<Groups>()
        && groups.of.keys().any(|id| !open.contains(id))
    {
        cx.global_mut::<Groups>().of.retain(|id, _| open.contains(id));
    }
}

/// Whether windows `a` and `b` are of one group.
pub(crate) fn same_group(a: WindowId, b: WindowId, cx: &App) -> bool {
    group_of(a, cx) == group_of(b, cx)
}

/// `ids` (windows in any order) split by group, each group in the order its first window comes in `ids`, and the windows of
/// a group in their order in `ids`.
pub(crate) fn split_by_group(ids: &[WindowId], cx: &App) -> Vec<Vec<WindowId>> {
    let mut order: Vec<u64> = Vec::new();
    let mut out: Vec<Vec<WindowId>> = Vec::new();
    for id in ids {
        let g = group_of(*id, cx);
        match order.iter().position(|o| *o == g) {
            Some(at) => out[at].push(*id),
            None => {
                order.push(g);
                out.push(vec![*id]);
            }
        }
    }
    out
}

/// A project: its SSH alias (`None` on this computer) and its folder or workspace file.
pub(crate) type Key = (Option<String>, String);

/// The projects open when Codeyard last quit: each set (window group) in the order its windows were opened, and the project
/// that was on screen. Kept under `projects_last` as `{"groups": [[[host, path], …], …], "front": [host, path]}`; versions up
/// to 0.15.0 kept one plain list (`[[host, path], …]`), read as one set with no front.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct LastProjects {
    pub groups: Vec<Vec<Key>>,
    #[serde(default)]
    pub front: Option<Key>,
}

impl LastProjects {
    /// What was saved, in either form; anything else is nothing.
    pub(crate) fn parse(saved: &str) -> Self {
        if let Ok(last) = serde_json::from_str::<LastProjects>(saved) {
            return last;
        }
        match serde_json::from_str::<Vec<Key>>(saved) {
            Ok(list) if !list.is_empty() => LastProjects { groups: vec![list], front: None },
            _ => LastProjects::default(),
        }
    }

    /// Every project, set after set.
    pub(crate) fn all(&self) -> impl Iterator<Item = &Key> {
        self.groups.iter().flatten()
    }

    /// Without the projects `open` (and sets left empty); the front only while it is not open either. At most `max` projects.
    pub(crate) fn without(self, open: &[Key], max: usize) -> Self {
        let mut left = max;
        let groups = self
            .groups
            .into_iter()
            .map(|g| {
                let g: Vec<Key> = g.into_iter().filter(|k| !open.contains(k)).take(left).collect();
                left -= g.len();
                g
            })
            .filter(|g| !g.is_empty())
            .collect::<Vec<_>>();
        let front = self.front.filter(|f| groups.iter().flatten().any(|k| k == f));
        LastProjects { groups, front }
    }

    /// Each set with its front project first (the one that was on screen in it: the set's window shows it).
    pub(crate) fn fronts_first(mut self) -> Self {
        if let Some(front) = &self.front {
            for g in &mut self.groups {
                if let Some(at) = g.iter().position(|k| k == front) {
                    let k = g.remove(at);
                    g.insert(0, k);
                }
            }
        }
        self
    }
}

/// What to write for the projects open now (`None`: leave what is there). Nothing open (all closed, back to the welcome screen)
/// leaves the last set to be reopened. One project alone replaces a saved set only once `may_shrink` (this run already wrote,
/// or what is saved is one project or none): a folder opened from the welcome screen before reopening the rest does not wipe out the last run's
/// set. Any other count is kept as it is, one project too, so a start brings back whatever was open.
pub(crate) fn set_to_keep(last: &LastProjects, may_shrink: bool) -> Option<String> {
    match last.all().count() {
        0 => None,
        1 if !may_shrink => None,
        _ => serde_json::to_string(last).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(host: Option<&str>, path: &str) -> Key {
        (host.map(str::to_string), path.to_string())
    }

    /// Two sets and the front round-trip; the old plain list reads as one set; anything else is nothing.
    #[test]
    fn the_last_projects_keep_their_sets_and_read_the_old_list_as_one() {
        let last = LastProjects { groups: vec![vec![key(None, "/a"), key(Some("box"), "/b")], vec![key(None, "/c")]], front: Some(key(None, "/c")) };
        let saved = set_to_keep(&last, true).unwrap();
        assert_eq!(LastProjects::parse(&saved), last);
        let old = serde_json::to_string(&[key(Some("mess-d"), "/mess"), key(None, "/x")]).unwrap();
        assert_eq!(LastProjects::parse(&old), LastProjects { groups: vec![vec![key(Some("mess-d"), "/mess"), key(None, "/x")]], front: None });
        assert_eq!(LastProjects::parse(""), LastProjects::default());
        assert_eq!(LastProjects::parse("{oops"), LastProjects::default());
    }

    #[test]
    fn one_project_is_kept_once_this_run_may_shrink_the_set() {
        let one = LastProjects { groups: vec![vec![key(None, "/a")]], front: Some(key(None, "/a")) };
        assert_eq!(set_to_keep(&LastProjects::default(), true), None, "nothing open leaves the set");
        assert_eq!(set_to_keep(&one, false), None, "one folder opened from the welcome screen keeps the last run's set");
        assert!(set_to_keep(&one, true).is_some(), "else one project is kept too");
    }

    #[test]
    fn the_projects_open_are_left_out_and_each_sets_front_comes_first() {
        let last = LastProjects { groups: vec![vec![key(None, "/a"), key(None, "/b")], vec![key(None, "/c"), key(None, "/d")]], front: Some(key(None, "/d")) };
        let left = last.clone().without(&[key(None, "/a"), key(None, "/b")], 32);
        assert_eq!(left.groups, vec![vec![key(None, "/c"), key(None, "/d")]]);
        assert_eq!(left.clone().fronts_first().groups, vec![vec![key(None, "/d"), key(None, "/c")]]);
        assert_eq!(last.clone().without(&[key(None, "/d")], 32).front, None, "an open front is no front");
        assert_eq!(last.without(&[], 3).all().count(), 3, "at most the limit");
    }

    #[gpui::test]
    fn a_window_is_its_own_group_until_it_joins_one(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (a, b, c) = (WindowId::from(1), WindowId::from(2), WindowId::from(3));
            assert!(!same_group(a, b, cx), "two windows that never joined a group");
            join_window(b, a, cx);
            assert!(same_group(a, b, cx), "b joined a");
            join(c, group_of(WindowId::from(9), cx), cx);
            assert!(!same_group(a, c, cx), "c joined another window's group");
            assert_eq!(split_by_group(&[c, a, b], cx), vec![vec![c], vec![a, b]]);
        });
    }
}
