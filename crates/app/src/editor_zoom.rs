//! Editor font zoom: a per-window size offset on top of `editor.fontSize`, changed by "View: Editor Font Zoom In / Out /
//! Reset" and by Cmd/Ctrl + mouse wheel (`editor.mouseWheelZoom`). It moves only the text editors' size; the interface
//! scale (`ui.scale`) and the terminal are not touched, and nothing is saved: a new window or a restart starts at the
//! configured size. The rules are pure (`Zoom`); the global keeps one `Zoom` per window.

use std::collections::HashMap;

use gpui::{App, Global, Window, WindowId};

use crate::settings::Settings;

/// The range `editor.fontSize` accepts; zooming stays inside it.
pub const MIN_FONT_SIZE: f32 = 6.;
pub const MAX_FONT_SIZE: f32 = 48.;
/// One zoom step in px.
const STEP: f32 = 1.;
/// Wheel travel that makes one step: one line of a mouse wheel, a short trackpad swipe.
pub const WHEEL_PX_PER_STEP: f32 = 30.;
/// A single wheel event moves at most this many steps, so a flick does not jump across the range.
const MAX_STEPS_PER_EVENT: f32 = 3.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zoom {
    /// Added to the configured size, in px (kept so that the sum stays inside the range).
    offset: f32,
    /// Wheel travel not yet worth a step.
    wheel: f32,
}

impl Zoom {
    /// The editor font size: the configured one plus the offset, inside the range.
    pub fn font_size(self, configured: f32) -> f32 {
        (configured + self.offset).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    }

    /// The line height that goes with the zoomed size: the configured one scaled by the same ratio (whole px), so zoomed
    /// text keeps its line spacing. Unzoomed, the configured value is used as it is.
    pub fn line_height(self, configured_size: f32, configured_line: f32) -> f32 {
        if self.offset == 0. {
            return configured_line;
        }
        (configured_line * self.font_size(configured_size) / configured_size).round().max(1.)
    }

    /// One step larger (`direction` > 0) or smaller. Whether the size changed (it does not at the end of the range).
    pub fn step(&mut self, configured: f32, direction: i32) -> bool {
        let before = self.font_size(configured);
        let after = (before + STEP * direction.signum() as f32).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.offset = after - configured;
        after != before
    }

    /// Back to the configured size. Whether the size changed.
    pub fn reset(&mut self, configured: f32) -> bool {
        let before = self.font_size(configured);
        *self = Zoom::default();
        before != self.font_size(configured)
    }

    /// A wheel event of `delta` px (positive: up, zoom in). Whether the size changed.
    pub fn wheel(&mut self, configured: f32, delta: f32) -> bool {
        if delta == 0. || !delta.is_finite() {
            return false;
        }
        if self.wheel * delta < 0. {
            self.wheel = 0.;
        }
        self.wheel += delta;
        let steps = (self.wheel / WHEEL_PX_PER_STEP).trunc().clamp(-MAX_STEPS_PER_EVENT, MAX_STEPS_PER_EVENT);
        self.wheel -= (self.wheel / WHEEL_PX_PER_STEP).trunc() * WHEEL_PX_PER_STEP;
        let mut changed = false;
        for _ in 0..steps.abs() as usize {
            changed |= self.step(configured, steps as i32);
        }
        changed
    }
}

/// The zoom of each window that has one.
#[derive(Default)]
pub struct EditorZoom {
    windows: HashMap<WindowId, Zoom>,
}

impl Global for EditorZoom {}

/// The font size and line height the editors of `window` draw with.
pub fn metrics(window: &Window, cx: &App) -> (f32, f32) {
    let s = cx.global::<Settings>();
    let zoom = cx.try_global::<EditorZoom>().and_then(|z| z.windows.get(&window.window_handle().window_id())).copied().unwrap_or_default();
    (zoom.font_size(s.editor_font_size), zoom.line_height(s.editor_font_size, s.editor_line_height))
}

/// Change this window's zoom with `f` (given the configured size) and redraw it when the size changed.
pub fn change(window: &mut Window, cx: &mut App, f: impl FnOnce(&mut Zoom, f32) -> bool) {
    let configured = cx.global::<Settings>().editor_font_size;
    let id = window.window_handle().window_id();
    let zoom = cx.default_global::<EditorZoom>().windows.entry(id).or_default();
    let changed = f(zoom, configured);
    if *zoom == Zoom::default() {
        cx.global_mut::<EditorZoom>().windows.remove(&id);
    }
    if changed {
        window.refresh();
    }
}

/// Keep only the zoom of these windows (the others are closed).
pub fn retain(cx: &mut App, open: &[WindowId]) {
    if let Some(z) = cx.try_global::<EditorZoom>().is_some().then(|| cx.global_mut::<EditorZoom>()) {
        z.windows.retain(|id, _| open.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_move_one_px_and_stop_at_the_range() {
        let mut z = Zoom::default();
        assert!(z.step(12., 1) && z.font_size(12.) == 13.);
        assert!(z.step(12., -1) && z.step(12., -1) && z.font_size(12.) == 11.);
        for _ in 0..100 {
            z.step(12., 1);
        }
        assert_eq!(z.font_size(12.), MAX_FONT_SIZE);
        assert!(!z.step(12., 1), "no change at the top");
        assert!(z.step(12., -1) && z.font_size(12.) == MAX_FONT_SIZE - 1., "back down at once, no hidden overshoot");
        for _ in 0..100 {
            z.step(12., -1);
        }
        assert_eq!(z.font_size(12.), MIN_FONT_SIZE);
        assert!(!z.step(12., -1));
    }

    #[test]
    fn reset_returns_to_the_configured_size() {
        let mut z = Zoom::default();
        assert!(!z.reset(14.), "nothing to reset");
        z.step(14., 1);
        z.step(14., 1);
        assert!(z.reset(14.) && z.font_size(14.) == 14. && z == Zoom::default());
    }

    #[test]
    fn a_changed_setting_keeps_the_offset_inside_the_range() {
        let mut z = Zoom::default();
        z.step(12., 1);
        assert_eq!(z.font_size(47.5), MAX_FONT_SIZE);
        assert_eq!(z.font_size(6.), 7.);
    }

    #[test]
    fn line_height_follows_the_zoomed_size_and_is_untouched_without_zoom() {
        let mut z = Zoom::default();
        assert_eq!(z.line_height(12., 18.5), 18.5);
        for _ in 0..4 {
            z.step(12., 1);
        }
        assert_eq!(z.line_height(12., 18.), 24., "16/12 of 18");
        for _ in 0..40 {
            z.step(12., -1);
        }
        assert_eq!(z.line_height(12., 18.), 9., "6/12 of 18");
    }

    #[test]
    fn wheel_travel_adds_up_to_steps_and_a_reversal_starts_over() {
        let mut z = Zoom::default();
        assert!(!z.wheel(12., 10.) && z.font_size(12.) == 12., "a nudge is not a step");
        assert!(!z.wheel(12., 10.));
        assert!(z.wheel(12., 10.) && z.font_size(12.) == 13., "30 px in total: one step");
        z.wheel(12., 20.);
        z.wheel(12., -20.);
        assert_eq!(z.font_size(12.), 13.);
        assert!(z.wheel(12., -10.) && z.font_size(12.) == 12., "the reversal drops the 20 px up: 30 px down make a step");
        assert!(z.wheel(12., 1000.) && z.font_size(12.) == 15., "a flick is capped at three steps");
        assert!(!z.wheel(12., 0.) && !z.wheel(12., f32::NAN));
    }
}
