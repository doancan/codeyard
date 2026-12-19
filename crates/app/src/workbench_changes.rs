//! Workbench: Source Control: Open All Changes, the page of every changed file's blocks (`diff::changes`). It opens
//! in the editor area like Compare Folders; a stage or unstage on it refreshes Source Control, and a file's "Open Diff"
//! opens the single-file diff.

use gpui::{AppContext as _, Context, Focusable as _, Window};

use super::super::{Notice, NoticeSource, Page, Workbench};
use crate::diff::changes::{ChangesEvent, ChangesView, list};
use crate::diff_stage::DiffEvent;

gpui::actions!(workbench, [OpenAllChanges]);

impl Workbench {
    /// Open the page (replacing the previous one, so it is read again) for the repository Source Control shows.
    pub fn open_all_changes(&mut self, _: &OpenAllChanges, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = self.git_status() else {
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Open a folder that is a Git repository first.").into()));
            cx.notify();
            return;
        };
        let (host, root, files) = (self.remote.host.clone(), status.root.clone(), list::listed(&status));
        let view = cx.new(|cx| ChangesView::new(host, root, files, cx));
        self.tabs._page_sub = Some(cx.subscribe_in(&view, window, |this, _, event: &ChangesEvent, window, cx| match event {
            ChangesEvent::OpenDiff { path, staged } => this.open_diff(path.clone(), *staged, window, cx),
            ChangesEvent::Reload => this.open_all_changes(&OpenAllChanges, window, cx),
        }));
        // A stage or unstage on the page: Source Control shows the new state.
        cx.subscribe(&view, |this, _, _: &DiffEvent, cx| this.refresh_git(0, cx)).detach();
        window.focus(&view.focus_handle(cx));
        self.tabs.page = Some(Page::Changes(view));
        self.reveal_editor_area(window, cx);
        self.tabs.page_active = true;
        self.tabs.diff_active = false;
        self.tabs.large_active = false;
        cx.notify();
    }

    #[cfg(test)]
    pub fn changes_view_for_test(&self) -> Option<gpui::Entity<ChangesView>> {
        match &self.tabs.page {
            Some(Page::Changes(view)) => Some(view.clone()),
            _ => None,
        }
    }
}
