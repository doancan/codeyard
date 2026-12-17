//! Centered editor layout: the width the editor content keeps while a window shows one editor group, and how the
//! choice (shared by all windows) is saved. Pure, so the rules are tested without a window; the workbench only draws the result.

/// Narrowest and widest content column, and the one used when `workbench.editor.centeredLayoutWidth` is not set (logical px).
pub const MIN_WIDTH: f32 = 400.;
pub const MAX_WIDTH: f32 = 3000.;
pub const DEFAULT_WIDTH: f32 = 900.;

/// Key of the state record: the last toggle, shared by all windows.
pub const STATE_KEY: &str = "centered_layout";

pub fn clamp_width(width: f32) -> f32 {
    if width.is_finite() { width.clamp(MIN_WIDTH, MAX_WIDTH) } else { DEFAULT_WIDTH }
}

/// The width of the centered column, or `None` when the editor keeps the whole area: the layout is off, or the window
/// shows more than one editor group (the choice itself is kept for when it shows one again). A column wider than the
/// area is not a case here: the column is drawn with this width as its maximum, so it simply fills a narrower area.
pub fn content_width(enabled: bool, groups: usize, configured: f32) -> Option<f32> {
    (enabled && groups == 1).then(|| clamp_width(configured))
}

/// The choice a window starts with: the last toggle saved, else the setting's value.
pub fn load(saved: Option<&str>, setting: bool) -> bool {
    match saved {
        Some("1") => true,
        Some("0") => false,
        _ => setting,
    }
}

pub fn encode(enabled: bool) -> &'static str {
    if enabled { "1" } else { "0" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_is_clamped_to_the_allowed_range() {
        assert_eq!(clamp_width(100.), MIN_WIDTH);
        assert_eq!(clamp_width(900.), 900.);
        assert_eq!(clamp_width(99_999.), MAX_WIDTH);
        assert_eq!(clamp_width(f32::NAN), DEFAULT_WIDTH);
        assert_eq!(clamp_width(f32::INFINITY), DEFAULT_WIDTH);
    }

    #[test]
    fn one_group_and_the_layout_on_give_the_column_width() {
        assert_eq!(content_width(true, 1, 800.), Some(800.));
        assert_eq!(content_width(true, 1, 10.), Some(MIN_WIDTH));
        assert_eq!(content_width(false, 1, 800.), None);
    }

    #[test]
    fn a_split_turns_the_layout_off_without_losing_the_choice() {
        let enabled = true;
        assert_eq!(content_width(enabled, 2, 800.), None);
        assert_eq!(content_width(enabled, 5, 800.), None);
        assert_eq!(content_width(enabled, 1, 800.), Some(800.), "back to one group: centered again");
        assert_eq!(content_width(true, 0, 800.), None);
    }

    #[test]
    fn the_choice_survives_a_save_and_load() {
        for enabled in [true, false] {
            assert_eq!(load(Some(encode(enabled)), !enabled), enabled);
        }
        assert!(load(None, true) && !load(None, false), "no record: the setting decides");
        assert!(!load(Some("garbage"), false) && load(Some("garbage"), true));
    }
}
