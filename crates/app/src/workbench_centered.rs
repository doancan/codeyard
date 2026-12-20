//! Workbench: the centered editor layout. "View: Toggle Centered Layout" flips this window's choice and saves it as the last
//! one, which every window starts with; the editor is drawn at `centered_layout::content_width` while the window shows one editor group.

use super::*;

gpui::actions!(workbench, [ToggleCenteredLayout]);

impl Workbench {
    pub(super) fn toggle_centered_layout(&mut self, _: &ToggleCenteredLayout, _: &mut Window, cx: &mut Context<Self>) {
        self.chrome.centered_layout = !self.chrome.centered_layout;
        if let Some(state) = &self.persist.state {
            if let Err(e) = state.set(centered_layout::STATE_KEY, centered_layout::encode(self.chrome.centered_layout)) {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Layout, &e);
            }
        }
        cx.notify();
    }

    /// The width of the centered column now, `None` while the editor keeps the whole area.
    pub(super) fn centered_width(&self, cx: &App) -> Option<f32> {
        centered_layout::content_width(self.chrome.centered_layout, self.tabs.layout.groups().len(), cx.global::<Settings>().centered_layout_width)
    }
}

#[cfg(test)]
#[path = "workbench_centered_tests.rs"]
mod tests;
