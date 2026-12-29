//! Workbench: spatial editor groups, view lifetimes and tab transfers.

use super::*;
use crate::editor_layout::{Direction, GroupId, MAX_GROUPS};

/// Every view in a group shares this lifetime token. Late reads and stale UI
/// actions cannot target a new group that happens to reuse its numeric slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GroupKey {
    pub(super) id: crate::editor_layout::GroupId,
    pub(super) epoch: u64,
}

#[derive(Clone)]
pub(super) struct GroupResize {
    pub(super) split: u8,
    pub(super) axis: crate::editor_layout::Axis,
    /// The split's bounds as last painted: kept current during the drag, so a zoom or a window resize mid-drag does not
    /// make the divider jump away from the pointer.
    pub(super) bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) anchor: GroupKey,
    pub(super) revision: u64,
}

pub(super) struct Group {
    epoch: u64,
    pub(super) editors: Vec<Entity<EditorView>>,
    pub(super) active: Option<usize>,
    pub(super) opening: Option<String>,
    pub(super) open_error: Option<(String, SharedString)>,
    /// Single diff tab (a new diff replaces the previous one); `diff_active`: that tab is in front.
    pub(super) diff: Option<Entity<crate::diff::DiffView>>,
    pub(super) diff_active: bool,
    /// The diff most recently asked for: one that was read for an older request is dropped when it arrives.
    pub(super) diff_request: u64,
    /// Single large-file view (read-only; a separate tab like diff).
    pub(super) large: Option<Entity<crate::large::LargeFileView>>,
    pub(super) large_active: bool,
    /// Welcome or Settings page (single tab, like diff); `page_active`: that tab is in front.
    pub(super) page: Option<Page>,
    pub(super) page_active: bool,
    pub(super) _page_sub: Option<Subscription>,
    /// Search Editor tabs of this group; the one in front is also `page`.
    pub(super) searches: Vec<Entity<crate::search_editor::SearchEditor>>,
    /// Terminals moved into this group (the panel no longer lists them); the one in front is also `page`.
    pub(super) terminals: Vec<Entity<crate::terminal::TerminalView>>,
    /// Match to show in the file opened from a search result: (path, line, column, what to select).
    pub(super) pending_reveal: Option<(String, u32, u32, crate::search::lines::Extent)>,
    /// Tab bar scroll (so the active tab stays visible).
    pub(super) tab_scroll: gpui::ScrollHandle,
}

impl Default for Group {
    fn default() -> Self {
        static NEXT_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            epoch: NEXT_EPOCH.fetch_add(1, Ordering::Relaxed),
            editors: Vec::new(),
            active: None,
            opening: None,
            open_error: None,
            diff: None,
            diff_active: false,
            diff_request: 0,
            large: None,
            large_active: false,
            page: None,
            page_active: false,
            _page_sub: None,
            searches: Vec::new(),
            terminals: Vec::new(),
            pending_reveal: None,
            tab_scroll: gpui::ScrollHandle::new(),
        }
    }
}

impl state_glue::TabsState {
    pub(super) fn group(&self, id: GroupId) -> Option<&Group> {
        if self.layout.focused() == id { Some(&self.current) } else { self.groups.get(&id) }
    }

    pub(super) fn group_mut(&mut self, id: GroupId) -> Option<&mut Group> {
        if self.layout.focused() == id { Some(&mut self.current) } else { self.groups.get_mut(&id) }
    }

    pub(super) fn key(&self, id: GroupId) -> Option<GroupKey> {
        self.group(id).map(|group| GroupKey { id, epoch: group.epoch })
    }

    pub(super) fn current_key(&self) -> GroupKey {
        GroupKey { id: self.layout.focused(), epoch: self.current.epoch }
    }

    pub(super) fn contains_key(&self, key: GroupKey) -> bool {
        self.key(key.id) == Some(key)
    }

    pub(super) fn focus(&mut self, key: GroupKey) -> bool {
        if !self.contains_key(key) {
            return false;
        }
        let old = self.layout.focused();
        if old != key.id {
            // A hidden group taking focus brings the whole grid back.
            self.maximized = None;
            let Some(next) = self.groups.remove(&key.id) else { return false };
            let previous = std::mem::replace(&mut self.current, next);
            self.groups.insert(old, previous);
            self.layout.focus(key.id);
            self.reveal_group.set(Some(key));
        }
        true
    }

    pub(super) fn split(&mut self, direction: Direction) -> Result<GroupKey, crate::editor_layout::Error> {
        let old = self.layout.focused();
        let new = self.layout.split(old, direction)?;
        self.revision = self.revision.wrapping_add(1);
        self.maximized = None;
        let previous = std::mem::take(&mut self.current);
        self.groups.insert(old, previous);
        self.reveal_group.set(Some(self.current_key()));
        Ok(self.current_key_with_id(new))
    }

    /// The group shown alone, while it is still the focused group of a grid of more than one.
    pub(super) fn maximized(&self) -> Option<GroupId> {
        self.maximized.filter(|key| self.contains_key(*key) && key.id == self.layout.focused() && self.layout.groups().len() > 1).map(|key| key.id)
    }

    /// Shows the focused group alone, or the whole grid again; a single group has nothing to hide.
    pub(super) fn toggle_maximized(&mut self) -> bool {
        if self.maximized().is_some() {
            self.maximized = None;
        } else if self.layout.groups().len() > 1 {
            self.maximized = Some(self.current_key());
            self.resizing = None;
        } else {
            return false;
        }
        self.reveal_group.set(Some(self.current_key()));
        true
    }

    fn current_key_with_id(&self, id: GroupId) -> GroupKey {
        GroupKey { id, epoch: self.current.epoch }
    }

    pub(super) fn remove_empty(&mut self, key: GroupKey) -> bool {
        if !self.contains_key(key) || !self.group(key.id).is_some_and(Group::is_empty) {
            return false;
        }
        let was_current = key.id == self.layout.focused();
        if !self.layout.remove(key.id) {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.maximized = None;
        if was_current {
            self.current = self.groups.remove(&self.layout.focused()).expect("layout group has state");
        } else {
            self.groups.remove(&key.id);
        }
        self.reveal_group.set(Some(self.current_key()));
        true
    }
}

impl Group {
    /// Once a tab takes the foreground, a previous read may no longer cover it, even if it finishes later.
    pub(super) fn dismiss_file_open(&mut self) {
        self.opening = None;
        self.open_error = None;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.editors.is_empty()
            && self.diff.is_none()
            && self.large.is_none()
            && self.page.is_none()
            && self.opening.is_none()
            && self.searches.is_empty()
            && self.terminals.is_empty()
    }
}

impl Workbench {
    pub(super) fn focused_slot(&self) -> usize {
        usize::from(self.tabs.layout.focused())
    }

    pub(super) fn sync_slots(&self, cx: &mut App) {
        let ids = self.tabs.layout.groups();
        let host = self.chrome.editor_host;
        for ed in self.all_editors() {
            let slots: Vec<usize> = ids.iter().copied().filter(|id| self.tabs.group(*id).is_some_and(|g| g.editors.contains(&ed))).map(usize::from).collect();
            ed.update(cx, |e, cx| {
                for slot in 0..MAX_GROUPS {
                    if slots.contains(&slot) {
                        e.open_slot(slot, cx);
                    } else {
                        e.close_slot(slot);
                    }
                }
                let focused = self.focused_slot();
                if let Some(home) = slots.iter().copied().find(|slot| *slot == focused).or_else(|| slots.first().copied()) {
                    e.set_home(home);
                }
                // While its own window is in use, calls from outside go to that window's view.
                if let Some(slot) = host.filter(|s| e.has_slot(*s)) {
                    e.set_home(slot);
                }
            });
        }
    }

    pub(super) fn refresh_active_flags(&self, cx: &mut App) {
        let front: Vec<_> = self
            .tabs
            .layout
            .groups()
            .into_iter()
            .filter_map(|id| {
                let group = self.tabs.group(id)?;
                if group.diff_active || group.large_active || group.page_active {
                    return None;
                }
                group.active.and_then(|ix| group.editors.get(ix)).cloned()
            })
            .chain(self.window_editors())
            .collect();
        for ed in self.all_editors() {
            ed.update(cx, |e, _| e.set_active(front.contains(&ed)));
        }
    }

    /// Whether `ed` is also shown outside the focused group: in another group or in a window of its own.
    pub(super) fn also_in_other(&self, ed: &Entity<EditorView>) -> bool {
        self.tabs.groups.values().any(|g| g.editors.contains(ed)) || self.in_editor_window(ed)
    }

    pub(super) fn ensure_group(&mut self, key: GroupKey) -> bool {
        self.tabs.focus(key)
    }

    pub(super) fn focus_group_key(&mut self, key: GroupKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_in_main_window(window, cx, move |this, window, cx| this.focus_group_key(key, window, cx)) {
            return;
        }
        if !self.ensure_group(key) {
            return;
        }
        self.sync_slots(cx);
        self.refresh_active_flags(cx);
        if self.tabs.open_error.is_some() {
            window.focus(&self.focus_handle);
        } else if self.tabs.diff_active {
            if let Some(view) = &self.tabs.diff {
                window.focus(&view.focus_handle(cx));
            }
        } else if self.tabs.large_active {
            if let Some(view) = &self.tabs.large {
                window.focus(&view.focus_handle(cx));
            }
        } else if !self.tabs.page_active {
            if let Some(ed) = self.tab_editor() {
                window.focus(&ed.focus_handle(cx));
            } else {
                window.focus(&self.focus_handle);
            }
        } else {
            let handle = match &self.tabs.page {
                Some(Page::Settings(view)) => view.focus_handle(cx),
                Some(Page::Markdown(view)) => view.focus_handle(cx),
                Some(Page::Shortcuts(view)) => view.focus_handle(cx),
                Some(Page::LanguageServices(view)) => view.focus_handle(cx),
                Some(Page::Merge(view)) => view.focus_handle(cx),
                Some(Page::Compare(view)) => view.focus_handle(cx),
                Some(Page::Changes(view)) => view.focus_handle(cx),
                Some(Page::Search(view)) => view.focus_handle(cx),
                Some(Page::Refactor(view)) => view.focus_handle(cx),
                Some(Page::Terminal(view)) => view.focus_handle(cx),
                _ => self.focus_handle.clone(),
            };
            window.focus(&handle);
        }
        self.persist_session(cx);
        cx.notify();
    }

    fn focus_direction(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.tabs.layout.neighbor(direction).and_then(|id| self.tabs.key(id)) {
            self.focus_group_key(key, window, cx);
        }
    }

    pub(super) fn focus_left_group(&mut self, _: &FocusLeftGroup, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Left, window, cx);
    }
    pub(super) fn focus_right_group(&mut self, _: &FocusRightGroup, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Right, window, cx);
    }
    pub(super) fn focus_up_group(&mut self, _: &FocusUpGroup, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Up, window, cx);
    }
    pub(super) fn focus_down_group(&mut self, _: &FocusDownGroup, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Down, window, cx);
    }

    pub(super) fn drop_tab(
        &mut self,
        ed: Entity<EditorView>,
        from: GroupKey,
        to: GroupKey,
        before: Option<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tabs.contains_key(from) || !self.tabs.contains_key(to) || Some(&ed) == before.as_ref() {
            return;
        }
        if let Some(before) = &before
            && !self.tabs.group(to.id).is_some_and(|g| g.editors.contains(before))
        {
            return;
        }
        let source = self.tabs.group_mut(from.id).expect("validated group");
        let Some(index) = source.editors.iter().position(|e| *e == ed) else { return };
        source.editors.remove(index);
        source.active = match source.active {
            _ if source.editors.is_empty() => None,
            Some(active) if active > index => Some(active - 1),
            Some(active) => Some(active.min(source.editors.len() - 1)),
            None => None,
        };
        let target = self.tabs.group_mut(to.id).expect("validated group");
        if let Some(index) = target.editors.iter().position(|e| *e == ed) {
            target.editors.remove(index);
        }
        let index = before.and_then(|b| target.editors.iter().position(|e| *e == b)).unwrap_or(target.editors.len());
        target.editors.insert(index, ed);
        target.active = Some(index);
        if from != to {
            self.tabs.remove_empty(from);
        }
        if self.tabs.focus(to) {
            self.activate(index, window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    fn split_direction(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tab_editor().cloned();
        let key = match self.tabs.split(direction) {
            Ok(key) => key,
            Err(_) => return self.notify_group_limit(cx),
        };
        if let Some(ed) = active {
            self.tabs.editors.push(ed);
            self.activate(0, window, cx);
        } else {
            self.focus_group_key(key, window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// "View: Reset Editor Group Sizes": the groups of each row get the same width, those of each column the same height.
    pub(super) fn reset_group_sizes(&mut self, _: &ResetEditorGroupSizes, _: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.layout.groups().len() < 2 {
            return;
        }
        self.tabs.layout.even_sizes();
        self.tabs.maximized = None;
        self.persist_session(cx);
        cx.notify();
    }

    /// "View: Toggle Maximize Editor Group": the focused group alone over the editor area, or the grid again.
    pub(super) fn toggle_maximize_group(&mut self, _: &ToggleMaximizeEditorGroup, _: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.toggle_maximized() {
            cx.notify();
        }
    }

    pub(super) fn split_editor(&mut self, _: &SplitEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.split_direction(Direction::Right, window, cx);
    }

    pub(super) fn open_editor_beside(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.tabs.split(Direction::Right) {
            Ok(key) => {
                self.focus_group_key(key, window, cx);
                self.open_file(path, window, cx);
            }
            Err(_) => self.notify_group_limit(cx),
        }
    }

    /// Go to definition to the side: the location opens in the group to the right of the focused one (made if there is none).
    pub(super) fn open_location_to_side(&mut self, path: String, line: u32, col: u32, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.tabs.layout.neighbor(Direction::Right).and_then(|id| self.tabs.key(id));
        match existing.map_or_else(|| self.tabs.split(Direction::Right), Ok) {
            Ok(key) => {
                self.focus_group_key(key, window, cx);
                self.open_location(path, line, col, window, cx);
            }
            Err(_) => self.notify_group_limit(cx),
        }
    }

    fn notify_group_limit(&mut self, cx: &mut Context<Self>) {
        self.notify(NoticeSource::App, Notice::Info(crate::i18n::tf("A window supports up to {} editor groups.", &[&MAX_GROUPS.to_string()]).into()));
        cx.notify();
    }

    pub(super) fn split_editor_left(&mut self, _: &SplitEditorLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.split_direction(Direction::Left, window, cx);
    }
    pub(super) fn split_editor_up(&mut self, _: &SplitEditorUp, window: &mut Window, cx: &mut Context<Self>) {
        self.split_direction(Direction::Up, window, cx);
    }
    pub(super) fn split_editor_down(&mut self, _: &SplitEditorDown, window: &mut Window, cx: &mut Context<Self>) {
        self.split_direction(Direction::Down, window, cx);
    }

    pub(super) fn close_empty_editor_group(&mut self, _: &CloseEmptyEditorGroup, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.tabs.current_key();
        if self.tabs.editors.is_empty() && self.tabs.diff.is_none() && self.tabs.large.is_none() && self.tabs.page.is_none() {
            self.tabs.dismiss_file_open();
        }
        self.remove_empty_group(key, window, cx);
    }

    pub(super) fn remove_empty_group(&mut self, key: GroupKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tabs.remove_empty(key) {
            return false;
        }
        self.focus_group_key(self.tabs.current_key(), window, cx);
        true
    }

    pub(super) fn move_editor_to_other_group(&mut self, _: &MoveEditorToOtherGroup, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.tabs.current_key();
        let ed = self.tab_editor().cloned();
        let was_single = self.tabs.layout.groups().len() == 1;
        let target = self
            .tabs
            .layout
            .neighbor(Direction::Right)
            .or_else(|| self.tabs.layout.groups().into_iter().find(|id| *id != from.id))
            .and_then(|id| self.tabs.key(id));
        let target = match target.or_else(|| self.tabs.split(Direction::Right).ok()) {
            Some(target) => target,
            None => return,
        };
        if let Some(ed) = ed.filter(|_| !was_single || self.tabs.group(from.id).is_some_and(|g| g.editors.len() > 1)) {
            self.drop_tab(ed, from, target, None, window, cx);
        } else {
            self.focus_group_key(target, window, cx);
        }
    }
}
