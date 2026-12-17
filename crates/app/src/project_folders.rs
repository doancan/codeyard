//! The person's own folders in the projects list, the order of the projects, the folded groups and each project's
//! *Notify When Waiting*: one value for the app, kept in the state store under `projects_folders`. No GPUI here: the rail asks
//! `display_order` for its rows (the one source of the list's order, which Next Project follows too) and saves after each change.
//!
//! A project is known by its key, `(SSH alias, path)`: the alias of the connection whatever its state, so a project keeps its
//! folder while its link is being made or is lost. Members that are not open stay members; they are only not shown.

use serde::{Deserialize, Serialize};

use super::super::rail_notify::Mute;

/// A project: the SSH alias of its connection (`None` on this computer) and its folder.
pub type ProjectKey = (Option<String>, String);

/// The version written; a value of another version is not read.
pub const VERSION: u32 = 1;
/// The longest text `parse` reads; the largest value the model writes stays well below it.
const MAX_BYTES: usize = 4 << 20;
/// The most folders.
pub const MAX_FOLDERS: usize = 64;
/// The most characters of a folder's name.
const MAX_NAME: usize = 64;
/// The most keys kept in all folders together, in the order, and with a mute (each).
const MAX_KEYS: usize = 256;
/// The longest path and alias of a key (bytes); a key past them is not kept.
const MAX_PATH: usize = 1024;
const MAX_ALIAS: usize = 255;
/// The most folded SSH groups.
const MAX_HOSTS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Host(String),
    Project(ProjectKey),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tint {
    #[default]
    Default,
    Accent,
    Blue,
    Green,
    Amber,
    Red,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Folder,
    Code,
    Database,
    Terminal,
    Rocket,
    Book,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decoration {
    pub name: Option<String>,
    pub tint: Tint,
    pub mark: Option<Mark>,
}

/// A field missing from a saved value (written before it existed) is read as its default, never as a broken value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub version: u32,
    /// Shared with Welcome and the SSH picker. The state store owns these pins.
    #[serde(skip)]
    pub pinned: Vec<ProjectKey>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    decorations: Vec<(Target, Decoration)>,
    /// In the order they are shown, above the host groups.
    pub folders: Vec<Folder>,
    /// The order of the projects that are in no folder, within their host group (projects not in it come after, in the
    /// order they were opened).
    pub order: Vec<ProjectKey>,
    /// The host groups folded (`None`: this computer).
    pub folded_hosts: Vec<Option<String>>,
    /// The projects whose *Notify When Waiting* is not Default.
    pub mute: Vec<(ProjectKey, Mute)>,
    /// The order of the host groups once one was moved (`None`: this computer); a group not in it comes after, in the order
    /// its first project was opened. Empty: this computer first, then the hosts as they were opened.
    pub hosts: Vec<Option<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: u64,
    pub name: String,
    pub folded: bool,
    /// In the order they are shown, open or not.
    pub members: Vec<ProjectKey>,
}

/// A row of the list, in order: a folder's header, a host group's header, a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Folder(u64),
    Host(Option<String>),
    Project(ProjectKey),
}

/// Where a row dragged onto another lands: in its place, before it (coming from below) or after it (coming from above), or
/// into it (a folder's header; a host's header, out of the folder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Before,
    After,
    Into,
}

impl Default for Folders {
    fn default() -> Self {
        Self {
            version: VERSION,
            decorations: Vec::new(),
            pinned: Vec::new(),
            folders: Vec::new(),
            order: Vec::new(),
            folded_hosts: Vec::new(),
            mute: Vec::new(),
            hosts: Vec::new(),
        }
    }
}

/// `name` as a folder is called: trimmed, without control characters, at most `MAX_NAME` characters; `None` when nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(MAX_NAME).collect();
    let name = name.trim_end().to_string();
    (!name.is_empty()).then_some(name)
}

/// A key worth keeping: a path of sane length without control characters (a key of a window without a folder has none).
fn sane_key((alias, path): &ProjectKey) -> bool {
    let clean = |s: &str| !s.chars().any(char::is_control);
    !path.is_empty() && path.len() <= MAX_PATH && clean(path) && alias.as_deref().is_none_or(|a| !a.is_empty() && a.len() <= MAX_ALIAS && clean(a))
}

/// The key of `kept` to drop so one more fits within `MAX_KEYS`: the oldest that is not `open`, else the oldest.
fn room(kept: &[ProjectKey], open: &[ProjectKey]) -> Option<ProjectKey> {
    if kept.len() < MAX_KEYS {
        return None;
    }
    kept.iter().find(|k| !open.contains(k)).or(kept.first()).cloned()
}

/// Host groups worth keeping: each once, a sane alias, at most `MAX_HOSTS`.
fn sane_hosts(list: Vec<Option<String>>) -> Vec<Option<String>> {
    let mut hosts: Vec<Option<String>> = Vec::new();
    for h in list {
        if h.as_deref().is_none_or(|a| !a.is_empty() && a.len() <= MAX_ALIAS && !a.chars().any(char::is_control))
            && !hosts.contains(&h)
            && hosts.len() < MAX_HOSTS
        {
            hosts.push(h);
        }
    }
    hosts
}

/// Move the item at `from` by `delta` places within `list`, stopping at either end.
fn shift<T>(list: &mut Vec<T>, from: usize, delta: isize) -> bool {
    let to = (from as isize + delta).clamp(0, list.len() as isize - 1) as usize;
    if to == from {
        return false;
    }
    let item = list.remove(from);
    list.insert(to, item);
    true
}

impl Folders {
    pub fn project_label(&self, key: &ProjectKey) -> Option<&str> {
        self.decorations.iter().find_map(|(target, style)| match target {
            Target::Project(k) if k == key => style.name.as_deref(),
            _ => None,
        })
    }

    pub fn decoration(&self, target: &Target) -> Decoration {
        self.decorations.iter().find(|(k, _)| k == target).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    pub fn decorate(&mut self, target: Target, mut style: Decoration) {
        let valid = match &target {
            Target::Host(alias) => !alias.is_empty() && alias.len() <= MAX_ALIAS && !alias.chars().any(char::is_control),
            Target::Project(key) => sane_key(key),
        };
        if !valid {
            return;
        }
        style.name = style.name.as_deref().and_then(clean_name);
        self.decorations.retain(|(k, _)| k != &target);
        if style != Decoration::default() {
            if self.decorations.len() >= MAX_KEYS {
                self.decorations.remove(0);
            }
            self.decorations.push((target, style));
        }
    }

    pub fn is_pinned(&self, key: Option<&ProjectKey>) -> bool {
        key.is_some_and(|key| self.pinned.contains(key))
    }

    /// A new folder at the end, named `name` (`clean_name`); its id.
    pub fn create(&mut self, name: &str) -> u64 {
        let id = self.folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let name = clean_name(name).unwrap_or_else(|| id.to_string());
        self.folders.push(Folder { id, name, folded: false, members: Vec::new() });
        id
    }

    pub fn folder(&self, id: u64) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    fn folder_mut(&mut self, id: u64) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.id == id)
    }

    /// A name that cleans to nothing leaves the folder as it was.
    pub fn rename(&mut self, id: u64, name: &str) {
        if let (Some(name), Some(folder)) = (clean_name(name), self.folder_mut(id)) {
            folder.name = name;
        }
    }

    /// The folder goes; its members return to their host groups (nothing else is lost). It and its place, for `restore`.
    pub fn delete(&mut self, id: u64) -> Option<(usize, Folder)> {
        let at = self.folders.iter().position(|f| f.id == id)?;
        Some((at, self.folders.remove(at)))
    }

    /// A deleted folder back at its place `at`, without the members put in another folder since (and under a new id if a
    /// new folder took its id); its id.
    pub fn restore(&mut self, at: usize, mut folder: Folder) -> u64 {
        if self.folder(folder.id).is_some() {
            folder.id = self.folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        }
        folder.members.retain(|k| self.folder_of(k).is_none());
        let id = folder.id;
        self.folders.insert(at.min(self.folders.len()), folder);
        id
    }

    pub fn move_folder(&mut self, id: u64, delta: isize) -> bool {
        self.folders.iter().position(|f| f.id == id).is_some_and(|at| shift(&mut self.folders, at, delta))
    }

    pub fn toggle_folder(&mut self, id: u64) {
        if let Some(folder) = self.folder_mut(id) {
            folder.folded = !folder.folded;
        }
    }

    pub fn host_folded(&self, host: &Option<String>) -> bool {
        self.folded_hosts.contains(host)
    }

    pub fn toggle_host(&mut self, host: Option<String>) {
        match self.folded_hosts.iter().position(|h| *h == host) {
            Some(at) => drop(self.folded_hosts.remove(at)),
            None => self.folded_hosts.push(host),
        }
    }

    /// The folder `key` is in.
    pub fn folder_of(&self, key: &ProjectKey) -> Option<u64> {
        self.folders.iter().find(|f| f.members.contains(key)).map(|f| f.id)
    }

    /// Put `key` at the end of folder `to`, or back in its host group (`None`). At the limit a member that is not `open` (else
    /// the oldest) makes room, so the newest is the one kept.
    pub fn put(&mut self, key: ProjectKey, to: Option<u64>, open: &[ProjectKey]) {
        if !sane_key(&key) {
            return;
        }
        for folder in &mut self.folders {
            folder.members.retain(|k| *k != key);
        }
        self.order.retain(|k| *k != key);
        if to.is_some_and(|id| self.folder(id).is_some()) {
            let members: Vec<ProjectKey> = self.folders.iter().flat_map(|f| f.members.iter().cloned()).collect();
            if let Some(gone) = room(&members, open) {
                for folder in &mut self.folders {
                    folder.members.retain(|k| *k != gone);
                }
            }
        }
        if let Some(folder) = to.and_then(|id| self.folder_mut(id)) {
            folder.members.push(key);
        }
    }

    /// Move `key` by `delta` places in the list it is kept in (its folder's members, or the order of its host group), closed
    /// projects counted; `move_shown` moves it by places on screen.
    pub fn move_project(&mut self, key: &ProjectKey, delta: isize) -> bool {
        let list = match self.folders.iter_mut().find(|f| f.members.contains(key)) {
            Some(folder) => &mut folder.members,
            None => &mut self.order,
        };
        list.iter().position(|k| k == key).is_some_and(|at| shift(list, at, delta))
    }

    /// Move `key` `step` places among the projects shown next to it (`open`: the keys of the open projects, in the order they
    /// were opened), past closed members it would otherwise seem to stop at.
    pub fn move_shown(&mut self, key: &ProjectKey, step: isize, open: &[ProjectKey]) -> bool {
        let folder = self.folder_of(key);
        let siblings = self.siblings(key, open);
        let Some(at) = siblings.iter().position(|k| k == key) else { return false };
        let Some(target) = at.checked_add_signed(step).and_then(|t| siblings.get(t)) else { return false };
        let list = match folder {
            Some(_) => self.folders.iter().find(|f| f.members.contains(key)).map(|f| &f.members),
            None => {
                // The group's projects shown in the open order are kept in the order from now on, after the ones already in it
                // (which is where they show); stale keys of closed projects make room if the order is full.
                let missing: Vec<ProjectKey> = siblings.iter().filter(|k| !self.order.contains(k)).cloned().collect();
                while self.order.len() + missing.len() > MAX_KEYS {
                    let Some(stale) = self.order.iter().position(|k| !open.contains(k)) else { return false };
                    self.order.remove(stale);
                }
                self.order.extend(missing);
                Some(&self.order)
            }
        };
        let Some(list) = list else { return false };
        let (Some(from), Some(to)) = (list.iter().position(|k| k == key), list.iter().position(|k| k == target)) else { return false };
        self.move_project(key, to as isize - from as isize)
    }

    /// The open projects shown next to `key`: its folder's, or its host's group's.
    fn siblings(&self, key: &ProjectKey, open: &[ProjectKey]) -> Vec<ProjectKey> {
        match self.folder_of(key).and_then(|id| self.folder(id)) {
            Some(f) => f.members.iter().filter(|k| open.contains(k)).cloned().collect(),
            None => self.ungrouped(open).into_iter().filter(|k| k.0 == key.0).collect(),
        }
    }

    /// Where `row` dropped on `target` lands, `None` where it may not: a project on another (its place, in that one's folder or
    /// group, never in another host's group), on a folder's header (into it) or on its own host's header (out of its folder); a
    /// folder on another folder (its place). Before or after by where they are shown (`open`).
    pub fn drop_spot(&self, row: &Row, target: &Row, open: &[ProjectKey]) -> Option<Spot> {
        let rows = self.display_order(open);
        let place = |from: &Row| {
            let (at, to) = (rows.iter().position(|r| r == from)?, rows.iter().position(|r| r == target)?);
            (at != to).then_some(if at < to { Spot::After } else { Spot::Before })
        };
        match (row, target) {
            (Row::Project(key), Row::Folder(id)) => (self.folder(*id).is_some() && self.folder_of(key) != Some(*id)).then_some(Spot::Into),
            (Row::Project(key), Row::Host(host)) => (self.folder_of(key).is_some() && key.0 == *host).then_some(Spot::Into),
            (Row::Project(key), Row::Project(on)) if self.folder_of(on).is_some() || on.0 == key.0 => place(row),
            (Row::Folder(_), Row::Folder(_)) => place(row),
            _ => None,
        }
    }

    /// Recheck the live group on release. A project row has two edges, while headers use their default spot.
    pub fn drop_at(&mut self, row: &Row, target: &Row, open: &[ProjectKey], edge: Option<Spot>) -> bool {
        let Some(spot) = self.drop_spot(row, target, open) else { return false };
        match (row, target) {
            (Row::Project(key), Row::Folder(id)) => self.put(key.clone(), Some(*id), open),
            (Row::Project(key), Row::Host(_)) => self.put(key.clone(), None, open),
            (Row::Project(key), Row::Project(on)) => {
                let to = self.folder_of(on);
                let moved = to != self.folder_of(key);
                if moved {
                    self.put(key.clone(), to, open);
                }
                // Remove the source from the index calculation before inserting on the chosen edge.
                let spot = edge.unwrap_or(spot);
                let siblings = self.siblings(key, open);
                let (Some(at), Some(on_at)) = (siblings.iter().position(|k| k == key), siblings.iter().position(|k| k == on)) else { return moved };
                let to = if at < on_at { on_at - 1 } else { on_at } + usize::from(spot == Spot::After);
                return self.move_shown(key, to as isize - at as isize, open) || moved;
            }
            (Row::Folder(id), Row::Folder(on)) => {
                let at = |id: u64| self.folders.iter().position(|f| f.id == id);
                let (Some(from), Some(to)) = (at(*id), at(*on)) else { return false };
                return self.move_folder(*id, to as isize - from as isize);
            }
            _ => return false,
        }
        true
    }

    /// The open projects in no folder, each once, in the order they were opened.
    fn ungrouped(&self, open: &[ProjectKey]) -> Vec<ProjectKey> {
        let mut out: Vec<ProjectKey> = Vec::new();
        for key in open {
            if self.folder_of(key).is_none() && !out.contains(key) {
                out.push(key.clone());
            }
        }
        let rank = |k: &ProjectKey| self.order.iter().position(|o| o == k).unwrap_or(usize::MAX);
        out.sort_by_key(|k| rank(k));
        out
    }

    /// The list's rows: every folder in its order (with its open members, folded or not: the view hides what is folded), then
    /// this computer's group and each SSH host's, in the order their first project was opened, each with its projects in no
    /// folder. A host group without such a project has no row. `open`: the keys of the open projects, in the order they were
    /// opened.
    pub fn display_order(&self, open: &[ProjectKey]) -> Vec<Row> {
        let mut rows = Vec::new();
        for folder in &self.folders {
            rows.push(Row::Folder(folder.id));
            let mut shown: Vec<&ProjectKey> = Vec::new();
            for key in folder.members.iter().filter(|k| open.contains(k)) {
                if !shown.contains(&key) {
                    shown.push(key);
                    rows.push(Row::Project(key.clone()));
                }
            }
        }
        let ungrouped = self.ungrouped(open);
        let mut hosts: Vec<Option<String>> = Vec::new();
        if ungrouped.iter().any(|k| k.0.is_none()) {
            hosts.push(None);
        }
        for key in open.iter().filter(|k| ungrouped.contains(k)) {
            if !hosts.contains(&key.0) {
                hosts.push(key.0.clone());
            }
        }
        let rank = |h: &Option<String>| self.hosts.iter().position(|o| o == h).unwrap_or(usize::MAX);
        hosts.sort_by_key(|h| rank(h));
        for host in hosts {
            rows.push(Row::Host(host.clone()));
            rows.extend(ungrouped.iter().filter(|k| k.0 == host).map(|k| Row::Project(k.clone())));
        }
        if !self.pinned.is_empty() {
            for group in rows.split_mut(|row| !matches!(row, Row::Project(_))) {
                group.sort_by_key(|row| !matches!(row, Row::Project(k) if self.is_pinned(Some(k))));
            }
        }
        rows
    }

    /// The host groups shown for `open`, in their order.
    fn shown_hosts(&self, open: &[ProjectKey]) -> Vec<Option<String>> {
        self.display_order(open).into_iter().filter_map(|r| if let Row::Host(h) = r { Some(h) } else { None }).collect()
    }

    /// Move host group `host` by `delta` places among the groups shown for `open`. From the first move on the order of the
    /// groups shown is kept (a group opened later comes after them).
    pub fn move_host(&mut self, host: &Option<String>, delta: isize, open: &[ProjectKey]) -> bool {
        let mut shown = self.shown_hosts(open);
        let Some(at) = shown.iter().position(|h| h == host) else { return false };
        if !shift(&mut shown, at, delta) {
            return false;
        }
        // The groups not shown now keep their place after the ones shown.
        let rest: Vec<Option<String>> = self.hosts.iter().filter(|h| !shown.contains(h)).cloned().collect();
        self.hosts = shown.into_iter().chain(rest).take(MAX_HOSTS).collect();
        true
    }

    /// Fold (or unfold) every folder and every host group shown for `open`.
    pub fn fold_all(&mut self, fold: bool, open: &[ProjectKey]) {
        for folder in &mut self.folders {
            folder.folded = fold;
        }
        if !fold {
            self.folded_hosts.clear();
            return;
        }
        // The groups not shown now keep their fold.
        for host in self.shown_hosts(open) {
            if !self.folded_hosts.contains(&host) && self.folded_hosts.len() < MAX_HOSTS {
                self.folded_hosts.push(host);
            }
        }
    }

    /// The project's own say over its banners (*Notify When Waiting*).
    pub fn mute_of(&self, key: &ProjectKey) -> Mute {
        self.mute.iter().find(|(k, _)| k == key).map_or(Mute::Default, |(_, m)| *m)
    }

    /// At the limit a project that is not `open` (else the oldest) loses its mute, so the newest is the one kept.
    pub fn set_mute(&mut self, key: ProjectKey, mute: Mute, open: &[ProjectKey]) {
        self.mute.retain(|(k, _)| *k != key);
        if mute != Mute::Default && sane_key(&key) {
            let keys: Vec<ProjectKey> = self.mute.iter().map(|(k, _)| k.clone()).collect();
            if let Some(gone) = room(&keys, open) {
                self.mute.retain(|(k, _)| *k != gone);
            }
            self.mute.push((key, mute));
        }
    }

    /// The value to keep, within the limits `parse` reads.
    pub fn to_json(&self) -> Option<String> {
        let mut kept = self.clone();
        kept.sanitize();
        serde_json::to_string(&kept).ok()
    }

    /// A saved value, made safe to use: oversized text, broken JSON or another version gives nothing; past the limits it is cut,
    /// and a hand-edited file's duplicates and broken names are dropped.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_BYTES {
            return None;
        }
        let mut folders: Self = serde_json::from_str(text).ok()?;
        if folders.version != VERSION {
            return None;
        }
        folders.sanitize();
        Some(folders)
    }

    /// The value of `projects_folded` (the folded host groups) before folders came.
    pub fn migrate_folded(old: &str) -> Self {
        let mut folders = Self { folded_hosts: serde_json::from_str(old).unwrap_or_default(), ..Self::default() };
        folders.sanitize();
        folders
    }

    fn sanitize(&mut self) {
        self.version = VERSION;
        for (target, style) in std::mem::take(&mut self.decorations).into_iter().take(MAX_KEYS) {
            self.decorate(target, style);
        }
        let mut ids = Vec::new();
        let mut seen: Vec<ProjectKey> = Vec::new();
        self.folders.retain_mut(|f| {
            if ids.contains(&f.id) {
                return false;
            }
            let Some(name) = clean_name(&f.name) else { return false };
            f.name = name;
            ids.push(f.id);
            f.members.retain(|k| {
                let keep = sane_key(k) && !seen.contains(k) && seen.len() < MAX_KEYS;
                if keep {
                    seen.push(k.clone());
                }
                keep
            });
            true
        });
        self.folders.truncate(MAX_FOLDERS);
        let mut order: Vec<ProjectKey> = Vec::new();
        for k in self.order.drain(..) {
            if sane_key(&k) && !seen.contains(&k) && !order.contains(&k) && order.len() < MAX_KEYS {
                order.push(k);
            }
        }
        self.order = order;
        let mut mute: Vec<(ProjectKey, Mute)> = Vec::new();
        for (k, m) in self.mute.drain(..) {
            if m != Mute::Default && sane_key(&k) && !mute.iter().any(|(o, _)| *o == k) && mute.len() < MAX_KEYS {
                mute.push((k, m));
            }
        }
        self.mute = mute;
        self.folded_hosts = sane_hosts(std::mem::take(&mut self.folded_hosts));
        self.hosts = sane_hosts(std::mem::take(&mut self.hosts));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(host: Option<&str>, path: &str) -> ProjectKey {
        (host.map(str::to_string), path.to_string())
    }

    fn projects(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .map(|r| match r {
                Row::Folder(_) => "F",
                Row::Host(None) => "H:local",
                Row::Host(Some(_)) => "H:ssh",
                Row::Project((_, p)) => p.as_str(),
            })
            .collect()
    }

    #[test]
    fn folders_render_above_host_groups_in_saved_order() {
        let mut f = Folders::default();
        let (work, play) = (f.create("Work"), f.create("Play"));
        f.put(key(Some("box"), "/srv/api"), Some(work), &[]);
        f.put(key(None, "/a"), Some(play), &[]);
        let open = [key(None, "/a"), key(None, "/b"), key(Some("box"), "/srv/api"), key(Some("box"), "/srv/web")];
        assert_eq!(projects(&f.display_order(&open)), ["F", "/srv/api", "F", "/a", "H:local", "/b", "H:ssh", "/srv/web"]);
        assert!(f.move_folder(play, -1));
        assert!(!f.move_folder(play, -1), "already first");
        assert_eq!(f.display_order(&open)[0], Row::Folder(play));
        // A folder of members from two hosts; a host whose every project is in a folder has no group row.
        f.put(key(Some("box"), "/srv/web"), Some(work), &[]);
        assert_eq!(projects(&f.display_order(&open)), ["F", "/a", "F", "/srv/api", "/srv/web", "H:local", "/b"]);
        // The saved order survives a round trip.
        let back = Folders::parse(&f.to_json().unwrap()).unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn deleting_a_folder_returns_members_to_their_host() {
        let mut f = Folders::default();
        let id = f.create("Work");
        f.put(key(Some("box"), "/srv/api"), Some(id), &[]);
        f.put(key(None, "/a"), Some(id), &[]);
        f.delete(id);
        let open = [key(None, "/a"), key(Some("box"), "/srv/api")];
        assert_eq!(
            f.display_order(&open),
            vec![Row::Host(None), Row::Project(key(None, "/a")), Row::Host(Some("box".into())), Row::Project(key(Some("box"), "/srv/api"))]
        );
        assert_eq!(f.folder_of(&key(None, "/a")), None);
    }

    #[test]
    fn closed_members_stay_members_and_an_empty_folder_keeps_its_row() {
        let mut f = Folders::default();
        let id = f.create("Work");
        f.put(key(None, "/closed"), Some(id), &[]);
        let open = [key(None, "/a")];
        assert_eq!(f.display_order(&open), vec![Row::Folder(id), Row::Host(None), Row::Project(key(None, "/a"))]);
        assert_eq!(f.folder_of(&key(None, "/closed")), Some(id), "a closed member is still one");
        // Folded, its open members are still rows (the view hides them; Next Project and Go to Project N count them).
        f.put(key(None, "/a"), Some(id), &[]);
        f.toggle_folder(id);
        assert!(f.folder(id).unwrap().folded);
        assert_eq!(f.display_order(&open), vec![Row::Folder(id), Row::Project(key(None, "/a"))]);
    }

    #[test]
    fn moves_step_over_closed_members_and_keep_the_host_order() {
        let mut f = Folders::default();
        let id = f.create("Work");
        for p in ["/a", "/closed", "/b"] {
            f.put(key(None, p), Some(id), &[]);
        }
        let open = [key(None, "/a"), key(None, "/b"), key(None, "/x"), key(None, "/y"), key(None, "/z")];
        assert!(f.move_shown(&key(None, "/b"), -1, &open), "one place up on screen, past the closed member");
        assert_eq!(f.folder(id).unwrap().members[0], key(None, "/b"));
        assert!(!f.move_shown(&key(None, "/b"), -1, &open), "already first");
        // In a host group: the order is kept from the first move on.
        assert!(f.move_shown(&key(None, "/z"), -2, &open));
        assert_eq!(projects(&f.display_order(&open))[3..], ["H:local", "/z", "/x", "/y"]);
        assert!(f.move_shown(&key(None, "/x"), 1, &open));
        assert_eq!(projects(&f.display_order(&open))[4..], ["/z", "/y", "/x"]);
        // A project opened later comes at the end of its group.
        let later = [&open[..], &[key(None, "/new")]].concat();
        assert_eq!(projects(&f.display_order(&later)).last(), Some(&"/new"));
        assert!(!f.move_shown(&key(None, "/x"), 1, &open), "already last");
    }

    /// Host groups move up and down among the groups shown; nothing saved keeps today's order (this computer first, then the
    /// hosts as they were opened), a host opened later comes last, and Fold All folds every folder and every group shown.
    #[test]
    fn host_groups_move_and_fold_all_folds_every_group() {
        let mut f = Folders::default();
        let open = [key(Some("box"), "/srv/api"), key(None, "/a"), key(Some("pi"), "/home")];
        let hosts = |f: &Folders, open: &[ProjectKey]| {
            f.display_order(open).into_iter().filter_map(|r| if let Row::Host(h) = r { Some(h) } else { None }).collect::<Vec<_>>()
        };
        let (local, bx, pi) = (None, Some("box".to_string()), Some("pi".to_string()));
        assert_eq!(hosts(&f, &open), [local.clone(), bx.clone(), pi.clone()], "as today");
        assert!(f.move_host(&pi, -1, &open));
        assert_eq!(hosts(&f, &open), [local.clone(), pi.clone(), bx.clone()]);
        assert!(f.move_host(&local, 1, &open));
        assert!(!f.move_host(&bx, 1, &open), "already last");
        assert_eq!(hosts(&f, &open), [pi.clone(), local.clone(), bx.clone()]);
        let later = [&open[..], &[key(Some("new"), "/x")]].concat();
        assert_eq!(hosts(&f, &later).last(), Some(&Some("new".to_string())), "a host opened later comes last");
        let back = Folders::parse(&f.to_json().unwrap()).unwrap();
        assert_eq!(hosts(&back, &open), [pi.clone(), local.clone(), bx.clone()], "kept");
        let id = f.create("Work");
        f.toggle_host(Some("closed".into()));
        f.fold_all(true, &open);
        assert!(f.host_folded(&Some("closed".into())), "a folded group that is not shown stays folded");
        assert!(f.folder(id).unwrap().folded && [&local, &bx, &pi].iter().all(|h| f.host_folded(h)));
        f.fold_all(false, &open);
        assert!(!f.folder(id).unwrap().folded && [&local, &bx, &pi].iter().all(|h| !f.host_folded(h)));
    }

    #[test]
    fn the_old_folded_value_migrates() {
        let f = Folders::migrate_folded(r#"[null,"mess-d","mess-d"]"#);
        assert_eq!(f.folded_hosts, vec![None, Some("mess-d".to_string())]);
        assert!(f.folders.is_empty() && f.order.is_empty());
        assert!(f.host_folded(&None) && !f.host_folded(&Some("other".into())));
        assert_eq!(Folders::migrate_folded("not json"), Folders::default(), "a damaged old value folds nothing");
    }

    #[test]
    fn oversized_or_damaged_state_is_rejected() {
        assert_eq!(Folders::parse("{"), None, "broken JSON");
        assert_eq!(Folders::parse(r#"{"version":99,"folders":[],"order":[],"folded_hosts":[],"mute":[]}"#), None, "another version");
        let padded = format!(r#"{{"version":1,"folders":[],"order":[],"folded_hosts":[],"mute":[]}}{}"#, " ".repeat(MAX_BYTES));
        assert_eq!(Folders::parse(&padded), None, "oversized");
        // A hand-edited value: duplicate ids, a key in two folders, control characters and empty names are dropped.
        let edited = r#"{"version":1,"folders":[
            {"id":1,"name":"  Work\u0007 ","folded":false,"members":[[null,"/a"],[null,""],[null,"/a"]]},
            {"id":1,"name":"Again","folded":false,"members":[]},
            {"id":2,"name":"   ","folded":false,"members":[]},
            {"id":3,"name":"Play","folded":true,"members":[[null,"/a"],["box","/b"]]}],
            "order":[[null,"/a"],[null,"/c"],[null,"/c"]],"folded_hosts":[null,null],"mute":[[[null,"/c"],"Off"],[[null,"/d"],"Default"]]}"#;
        let f = Folders::parse(edited).expect("read, made safe");
        assert_eq!(f.folders.iter().map(|f| (f.id, f.name.as_str())).collect::<Vec<_>>(), [(1, "Work"), (3, "Play")]);
        assert_eq!(f.folders[0].members, [key(None, "/a")]);
        assert_eq!(f.folders[1].members, [key(Some("box"), "/b")], "a key is in one folder at most");
        assert_eq!(f.order, [key(None, "/c")]);
        assert_eq!(f.folded_hosts, [None]);
        assert_eq!(f.mute, [(key(None, "/c"), Mute::Off)]);
    }

    /// The largest value the model writes is read back whole, so a full store is never thrown away at the next start.
    #[test]
    fn the_largest_state_round_trips() {
        let mut f = Folders::default();
        let long = |n: usize| format!("/{}{n:06}", "\"\\".repeat((MAX_PATH - 8) / 2));
        for n in 0..MAX_FOLDERS + 3 {
            let id = f.create(&"\"".repeat(MAX_NAME + 9));
            for m in 0..10 {
                f.put((Some("a".repeat(MAX_ALIAS)), long(n * 10 + m)), Some(id), &[]);
            }
        }
        for n in 0..MAX_KEYS + 5 {
            let k = (Some("a".repeat(MAX_ALIAS)), long(10_000 + n));
            f.order.push(k.clone());
            f.set_mute(k, Mute::On, &[]);
        }
        for n in 0..MAX_HOSTS + 3 {
            let host = Some(format!("{n:03}{}", "\"".repeat(MAX_ALIAS - 3)));
            f.hosts.push(host.clone());
            f.folded_hosts.push(host);
        }
        let text = f.to_json().unwrap();
        assert!(text.len() <= MAX_BYTES, "{} bytes", text.len());
        let back = Folders::parse(&text).expect("read back");
        assert_eq!(back.folders.len(), MAX_FOLDERS);
        assert_eq!((back.order.len(), back.mute.len()), (MAX_KEYS, MAX_KEYS));
        assert_eq!((back.hosts.len(), back.folded_hosts.len()), (MAX_HOSTS, MAX_HOSTS));
        assert_eq!(Folders::parse(&back.to_json().unwrap()), Some(back));
    }

    /// A value written before a field existed (a later version adds one) is read with that field empty, never thrown away
    /// with the person's folders.
    #[test]
    fn a_value_missing_a_field_still_parses_and_keeps_its_folders() {
        let old = r#"{"version":1,"folders":[{"id":4,"name":"Work","members":[[null,"/a"]]}]}"#;
        let f = Folders::parse(old).expect("read");
        assert_eq!((f.folders[0].id, f.folders[0].name.as_str(), f.folders[0].folded), (4, "Work", false));
        assert_eq!(f.folders[0].members, [key(None, "/a")]);
        assert!(f.order.is_empty() && f.mute.is_empty() && f.folded_hosts.is_empty());
    }

    /// At the limit, the newest mute and the newest member survive a save: a key that is not open makes room, else the oldest.
    #[test]
    fn at_the_limit_the_newest_mute_and_membership_survive_a_save() {
        let mut f = Folders::default();
        let id = f.create("Work");
        let k = |n: usize| key(None, &format!("/p{n}"));
        for n in 0..MAX_KEYS {
            f.put(k(n), Some(id), &[]);
            f.set_mute(k(n), Mute::Off, &[]);
        }
        let open = [k(0), k(2)];
        f.put(k(9999), Some(id), &open);
        f.set_mute(k(9999), Mute::On, &open);
        let back = Folders::parse(&f.to_json().unwrap()).unwrap();
        assert_eq!(back.folder_of(&k(9999)), Some(id));
        assert_eq!(back.mute_of(&k(9999)), Mute::On);
        assert_eq!((back.folder_of(&k(0)), back.mute_of(&k(0))), (Some(id), Mute::Off), "an open project keeps its place");
        assert_eq!((back.folder_of(&k(1)), back.mute_of(&k(1))), (None, Mute::Default), "the oldest closed one made room");
        // Every key open: the oldest goes.
        let all: Vec<ProjectKey> = (0..MAX_KEYS).map(k).chain([k(9999)]).collect();
        f.set_mute(k(7777), Mute::On, &all);
        assert_eq!(Folders::parse(&f.to_json().unwrap()).unwrap().mute_of(&k(7777)), Mute::On);
    }

    #[test]
    fn a_mute_is_kept_per_project_and_default_is_not_written() {
        let mut f = Folders::default();
        let k = key(Some("box"), "/srv/api");
        assert_eq!(f.mute_of(&k), Mute::Default);
        f.set_mute(k.clone(), Mute::Off, &[]);
        f.set_mute(k.clone(), Mute::On, &[]);
        assert_eq!(f.mute_of(&k), Mute::On);
        f.set_mute(k.clone(), Mute::Default, &[]);
        assert!(f.mute.is_empty());
    }

    /// A project dropped on another takes its place: after it coming from above, before it coming from below, within its group
    /// or into another folder or back into its host's group; on a folder's header it goes into that folder, on its host's
    /// header out of its folder. Never into another host's group, and a folder dropped on a folder takes its place.
    #[test]
    fn drops_take_the_targets_place_and_never_cross_hosts() {
        let mut f = Folders::default();
        let (work, play) = (f.create("Work"), f.create("Play"));
        let (a, b, c, s) = (key(None, "/a"), key(None, "/b"), key(None, "/c"), key(Some("box"), "/srv"));
        let open = [a.clone(), b.clone(), c.clone(), s.clone()];
        let p = |k: &ProjectKey| Row::Project(k.clone());
        assert_eq!(f.drop_spot(&p(&c), &p(&a), &open), Some(Spot::Before), "from below: before it");
        assert_eq!(f.drop_spot(&p(&a), &p(&c), &open), Some(Spot::After), "from above: after it");
        assert_eq!(f.drop_spot(&p(&a), &p(&a), &open), None, "not on itself");
        assert_eq!(f.drop_spot(&p(&a), &p(&s), &open), None, "not into another host's group");
        assert_eq!(f.drop_spot(&p(&a), &Row::Host(Some("box".into())), &open), None);
        assert_eq!(f.drop_spot(&p(&a), &Row::Host(None), &open), None, "already in its host's group");
        assert!(f.drop_at(&p(&c), &p(&a), &open, None));
        assert_eq!(projects(&f.display_order(&open)), ["F", "F", "H:local", "/c", "/a", "/b", "H:ssh", "/srv"]);
        assert!(f.drop_at(&p(&c), &p(&b), &open, None));
        assert_eq!(projects(&f.display_order(&open))[3..6], ["/a", "/b", "/c"]);
        // Into a folder by its header, and from another host too (a folder may hold several).
        assert_eq!(f.drop_spot(&p(&b), &Row::Folder(work), &open), Some(Spot::Into));
        assert!(f.drop_at(&p(&b), &Row::Folder(work), &open, None) && f.drop_at(&p(&s), &Row::Folder(work), &open, None));
        assert_eq!(f.folder(work).unwrap().members, [b.clone(), s.clone()]);
        assert_eq!(f.drop_spot(&p(&b), &Row::Folder(work), &open), None, "already in it");
        // Onto a member of another folder: into that folder, in its place.
        assert!(f.drop_at(&p(&a), &p(&s), &open, None));
        assert_eq!(f.folder(work).unwrap().members, [b.clone(), a.clone(), s.clone()]);
        // Out again by its host's header, or onto a project of its own host's group; never another host's.
        assert_eq!(f.drop_spot(&p(&s), &Row::Host(None), &open), None, "this computer's group is not box's");
        assert_eq!(f.drop_spot(&p(&a), &Row::Host(None), &open), Some(Spot::Into));
        assert!(f.drop_at(&p(&a), &Row::Host(None), &open, None));
        assert_eq!(f.folder_of(&a), None);
        assert!(f.drop_at(&p(&b), &p(&a), &open, None), "from a folder above: after it in the host's group");
        assert_eq!(projects(&f.display_order(&open))[1..], ["/srv", "F", "H:local", "/c", "/a", "/b"], "back at the end of its group");
        assert_eq!(f.drop_spot(&p(&s), &p(&a), &open), None);
        // Folders reorder among themselves; a folder never goes into a group or onto a project.
        assert_eq!(f.drop_spot(&Row::Folder(play), &Row::Folder(work), &open), Some(Spot::Before));
        assert!(f.drop_at(&Row::Folder(play), &Row::Folder(work), &open, None));
        assert_eq!(f.folders.iter().map(|f| f.id).collect::<Vec<_>>(), [play, work]);
        assert_eq!(f.drop_spot(&Row::Folder(play), &p(&a), &open), None);
        assert_eq!(f.drop_spot(&Row::Folder(play), &Row::Host(None), &open), None);
        assert!(!f.drop_at(&p(&s), &p(&a), &open, None), "a refused drop changes nothing");
    }

    #[test]
    fn names_are_trimmed_and_capped() {
        assert_eq!(clean_name("  Work \n"), Some("Work".into()));
        assert_eq!(clean_name(" \t "), None);
        assert_eq!(clean_name(&"x".repeat(100)).map(|n| n.chars().count()), Some(MAX_NAME));
        let mut f = Folders::default();
        let id = f.create("Work");
        f.rename(id, "   ");
        assert_eq!(f.folder(id).unwrap().name, "Work", "an empty name keeps the old one");
        f.rename(id, "Clients");
        assert_eq!(f.folder(id).unwrap().name, "Clients");
    }
}
