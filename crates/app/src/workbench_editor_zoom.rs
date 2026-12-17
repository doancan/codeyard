//! Workbench: "View: Editor Font Zoom In / Out / Reset". They change this window's editor text size only (editor_zoom.rs).

use super::*;

gpui::actions!(workbench, [EditorFontZoomIn, EditorFontZoomOut, EditorFontZoomReset]);

impl Workbench {
    pub(super) fn editor_font_zoom_in(&mut self, _: &EditorFontZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        editor_zoom::change(window, cx, |z, size| z.step(size, 1));
    }

    pub(super) fn editor_font_zoom_out(&mut self, _: &EditorFontZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        editor_zoom::change(window, cx, |z, size| z.step(size, -1));
    }

    pub(super) fn editor_font_zoom_reset(&mut self, _: &EditorFontZoomReset, window: &mut Window, cx: &mut Context<Self>) {
        editor_zoom::change(window, cx, |z, size| z.reset(size));
    }
}

#[cfg(test)]
#[path = "workbench_editor_zoom_tests.rs"]
mod tests;
