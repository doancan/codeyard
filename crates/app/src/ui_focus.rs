//! Focus rings and hover fills that stay readable in every theme. The maths is pure (colours in, colour out) so the tests can run it over all themes.

use gpui::{App, InteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px};

use crate::ui::{self, c, ensure_contrast, mix};
use theme::Palette;

/// WCAG contrast a focus ring needs against what it is drawn on (UI component).
pub const RING_CONTRAST: f64 = 3.;
/// WCAG AA contrast of a label.
pub const LABEL_CONTRAST: f64 = 4.5;
/// How far a hovered fill moves toward white (dark fills) or black (light fills).
const HOVER_SHIFT: f32 = 0.12;
/// How far a pressed fill moves away from its label.
const PRESSED_SHIFT: f32 = 0.18;
/// Width of the ring and of the gap between it and the control.
pub(crate) const RING_W: f32 = 2.;
/// How much bigger than its control a focus slot is on every side; a caller that must keep the control where it was pulls the slot back
/// with a negative margin of this size.
pub const SLOT_INSET: f32 = RING_W * 2.;

/// The theme's focus ring moved toward the text colour until it reads at `RING_CONTRAST` against every one of `backgrounds`.
pub fn ring_on(p: &Palette, backgrounds: &[u32]) -> u32 {
    ensure_contrast(p.focus_ring, p.text, backgrounds, RING_CONTRAST)
}

/// Ring of the selected row of a list: it sits on the focused selection fill, the plain selection and the list behind them.
pub fn selected_row_ring(p: &Palette) -> u32 {
    ring_on(p, &[ui::focused_selection(p), p.surface_active, p.surface])
}

/// The fill of a hovered control: `fill` moved by `HOVER_SHIFT` away from its `label` (darker under a light label, lighter under a dark one), so the
/// label only gains contrast. An explicit colour (not an opacity) keeps that under our control.
pub fn hover_fill(fill: u32, label: u32) -> u32 {
    mix(fill, if ui::luminance_is_light(label) { 0x000000 } else { 0xffffff }, HOVER_SHIFT)
}

/// `label` moved toward the most readable of black and white until it reads at `LABEL_CONTRAST` on every fill the control shows.
pub fn label_on(label: u32, fills: &[u32]) -> u32 {
    ensure_contrast(label, ui::readable_on(fills[0]), fills, LABEL_CONTRAST)
}

/// The colours of a filled button: the hover fill and the one label colour that reads on both fills.
pub fn filled_button(fill: u32, label: u32) -> (u32, u32) {
    let label = label_on(label, &[fill]);
    let hover = hover_fill(fill, label);
    (hover, label_on(label, &[fill, hover]))
}

/// A filled button that also shows a pressed fill: `(hover, pressed, label)`. Both fills move away from the label and the label reads on all three.
pub fn filled_button_states(fill: u32, label: u32) -> (u32, u32, u32) {
    let label = label_on(label, &[fill]);
    let hover = hover_fill(fill, label);
    let pressed = mix(fill, if ui::luminance_is_light(label) { 0x000000 } else { 0xffffff }, PRESSED_SHIFT);
    (hover, pressed, label_on(label, &[fill, hover, pressed]))
}

/// The slot every focusable control sits in: room for a 2 px ring with a 2 px gap, a transparent border while unfocused (no layout shift) and the
/// `ring` colour only while the keyboard has the focus (never after a click). The caller adds the radius, the id and `track_focus`; the control
/// goes inside as the child.
pub fn focus_slot(ring: u32, cx: &App) -> gpui::Div {
    div().p(px(RING_W)).border(px(RING_W)).border_color(gpui::transparent_black()).when(ui::keyboard_focus(cx), |d| d.focus(|s| s.border_color(c(ring))))
}

/// The ring colour for a control that sits on the list or panel surface or on its hovered and current rows.
pub fn list_ring(p: &Palette) -> u32 {
    ring_on(p, &[p.surface, p.surface_hover, p.surface_active])
}

/// The focus ring for a control that cannot sit in a `focus_slot` (a full-width row, a list, a tab whose callers chain their own handlers): a
/// transparent 2 px border that is always there (no layout shift) and takes the list ring colour only while the keyboard has the focus.
/// The ring is drawn on the control's own edge, so the control keeps its fill inside it.
pub fn focus_edge<E: gpui::Styled + gpui::InteractiveElement>(el: E, p: &Palette, keyboard: bool) -> E {
    let ring = list_ring(p);
    let el = el.border(px(RING_W)).border_color(gpui::transparent_black());
    if keyboard { el.focus(|s| s.border_color(c(ring))) } else { el }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palettes() -> Vec<(String, Palette)> {
        let themes = theme::themes::builtin();
        assert!(themes.len() >= 19, "{} themes", themes.len());
        themes.into_iter().map(|t| (t.name, t.palette)).collect()
    }

    fn report(rows: Vec<String>) {
        assert!(rows.is_empty(), "failing:\n{}", rows.join("\n"));
    }

    /// The fills a coloured status button or dialog button can have in a theme.
    fn fills(p: &Palette) -> [u32; 4] {
        [p.accent, p.success, p.danger, ui::tinted_bg(p.surface, p.warning, 0.20, p.warning)]
    }

    #[test]
    fn the_ring_of_a_status_button_reads_on_the_bar() {
        let mut bad = Vec::new();
        for (name, p) in palettes() {
            // The 2 px gap between the ring and the button shows the bar, so the bar is what the ring is measured against.
            let ring = ring_on(&p, &[p.surface]);
            let r = theme::themes::contrast(ring, p.surface);
            if r < RING_CONTRAST {
                bad.push(format!("{name}: ring {ring:06x} on the bar = {r:.2}"));
            }
        }
        report(bad);
    }

    #[test]
    fn a_hovered_fill_keeps_its_label_readable() {
        let mut bad = Vec::new();
        for (name, p) in palettes() {
            for fill in fills(&p) {
                let (hover, label) = filled_button(fill, p.on_accent);
                assert_ne!(hover, fill, "{name}: hover must differ from the fill");
                for back in [fill, hover] {
                    let r = theme::themes::contrast(label, back);
                    if r < LABEL_CONTRAST {
                        bad.push(format!("{name}: label {label:06x} on {back:06x} = {r:.2}"));
                    }
                }
            }
        }
        report(bad);
    }

    #[test]
    fn a_hovered_and_pressed_fill_keeps_its_label_readable() {
        let mut bad = Vec::new();
        for (name, p) in palettes() {
            for fill in fills(&p) {
                let (hover, pressed, label) = filled_button_states(fill, p.on_accent);
                for back in [fill, hover, pressed] {
                    let r = theme::themes::contrast(label, back);
                    if r < LABEL_CONTRAST {
                        bad.push(format!("{name}: label {label:06x} on {back:06x} = {r:.2}"));
                    }
                }
            }
        }
        report(bad);
    }

    #[test]
    fn the_selected_row_fill_keeps_text_and_muted_text_readable() {
        let mut bad = Vec::new();
        for (name, p) in palettes() {
            let fill = ui::focused_selection(&p);
            for (role, fg) in [("text", p.text), ("text_muted", p.text_muted)] {
                let r = theme::themes::contrast(fg, fill);
                if r < LABEL_CONTRAST {
                    bad.push(format!("{name}: {role} on focused selection = {r:.2}"));
                }
            }
        }
        report(bad);
    }

    #[test]
    fn the_list_ring_reads_on_the_list_and_its_hovered_and_current_rows() {
        let mut bad = Vec::new();
        for (name, p) in palettes() {
            let ring = list_ring(&p);
            for back in [p.surface, p.surface_hover, p.surface_active] {
                let r = theme::themes::contrast(ring, back);
                if r < RING_CONTRAST {
                    bad.push(format!("{name}: ring {ring:06x} on {back:06x} = {r:.2}"));
                }
            }
        }
        report(bad);
    }

    #[test]
    fn the_selected_row_ring_reads_on_both_selection_fills() {
        let mut bad = Vec::new();
        for (name, p) in palettes() {
            let ring = ui::selected_row_ring(&p);
            for back in [ui::focused_selection(&p), p.surface_active, p.surface] {
                let r = theme::themes::contrast(ring, back);
                if r < RING_CONTRAST {
                    bad.push(format!("{name}: ring {ring:06x} on {back:06x} = {r:.2}"));
                }
            }
        }
        report(bad);
    }
}
