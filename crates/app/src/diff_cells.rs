//! The cells a diff row is drawn from (line numbers, the `+` / `-` column, the code with its colors and changed words),
//! the inline row they make up and the "N unchanged lines" row. Static: they read a `DiffModel` and draw, so the single
//! file's diff and the page of all changes draw the same rows.

use std::ops::Range;

use gpui::{HighlightStyle, SharedString, StyledText, div, prelude::*, px};

use crate::diff::colors::{self, Runs};
use crate::diff::model::{DiffModel, expand_tabs};
use crate::git;
use crate::ui::{self, c, ca, icon, text};

/// Height of a change's Stage / Unstage button drawn over its first line.
const CHANGE_BUTTON_H: f32 = 18.;

/// Sizes and colors one frame's rows share.
#[derive(Clone, Copy)]
pub(crate) struct RowStyle {
    pub(crate) p: ui::Palette,
    pub(crate) line_h: f32,
    pub(crate) num_w: f32,
    pub(crate) font_size: f32,
    /// The view has the keyboard: the change under F7 is marked.
    pub(crate) focused: bool,
    pub(crate) h_scroll: f32,
}

/// A diff line for the tree: whether it was added or removed, its number and its text.
pub(crate) fn line_heard(sign: &str, line: Option<usize>, text: Option<&String>) -> String {
    let what = match sign {
        "+" => crate::i18n::t("Added"),
        "-" => crate::i18n::t("Removed"),
        _ => crate::i18n::t("Unchanged"),
    };
    let line = line.map(|n| crate::i18n::tf("line {}", &[&(n + 1)])).unwrap_or_default();
    format!("{what}, {line}: {}", text.map(String::as_str).unwrap_or_default())
}

/// Code cell: syntax colors from `runs`, and changed characters on a darker shade of `tint`.
pub(crate) fn code_cell(text: Option<&String>, runs: Option<&Runs>, marks: Option<&Vec<Range<usize>>>, tint: u32, p: &ui::Palette) -> Option<StyledText> {
    let text = expand_tabs(text?);
    let segments = colors::segments(text.len(), runs.map_or(&[][..], Vec::as_slice), marks.map_or(&[][..], Vec::as_slice));
    let styled = segments.into_iter().filter(|s| s.role.is_some() || s.marked).map(|s| {
        let style = HighlightStyle {
            color: s.role.map(|r| c(crate::editor::role_color(Some(r), p)).into()),
            background_color: s.marked.then(|| ca(tint, 0.4).into()),
            ..Default::default()
        };
        (s.range, style)
    });
    Some(StyledText::new(text).with_highlights(styled))
}

/// The code column of a row: clipped, and moved by the shared horizontal scroll.
pub(crate) fn code_column(text: Option<StyledText>, color: u32, h_scroll: f32) -> gpui::Div {
    div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_color(c(color)).child(div().relative().left(px(-h_scroll)).children(text))
}

/// A line number; on a changed line the gutter takes a stronger shade of the change's color.
pub(crate) fn num_cell(n: Option<usize>, tint: Option<u32>, st: RowStyle) -> gpui::Div {
    div()
        .w(px(st.num_w))
        .h_full()
        .flex_none()
        .flex()
        .justify_end()
        .pr(px(theme::SPACE[4]))
        .text_color(c(st.p.line_number))
        .when_some(tint.filter(|_| n.is_some()), |d, t| d.bg(ca(t, 0.14)).text_color(c(ui::mix(st.p.line_number, t, 0.55))))
        .children(n.map(|n| (n + 1).to_string()))
}

/// The `+` / `-` column.
pub(crate) fn sign_cell(sign: &'static str, tint: Option<u32>, st: RowStyle) -> gpui::Div {
    div().w(px(st.font_size)).flex_none().flex().justify_center().text_color(c(tint.unwrap_or(st.p.text_muted))).child(sign)
}

/// Inline row `ix` of `model` (`syn`: the syntax colors of the left and right lines): both line numbers, the sign and
/// the code, on the change's tint (stronger when `picked`). `surface` and `key` name its line in the tree.
pub(crate) fn inline_line(model: &DiffModel, syn: (&[Runs], &[Runs]), ix: usize, picked: bool, (surface, key): (&str, String), st: RowStyle) -> gpui::Div {
    let p = st.p;
    let (old_n, new_n, text, sign, tint) = match model.inline_rows[ix] {
        git::InlineRow::Same(a, b) => (Some(a), Some(b), model.right.get(b), " ", None),
        git::InlineRow::Removed(a) => (Some(a), None, model.left.get(a), "-", Some(p.danger)),
        git::InlineRow::Added(b) => (None, Some(b), model.right.get(b), "+", Some(p.success)),
    };
    let heard = crate::a11y_controls::said(surface, key, accesskit::Role::ListItem, line_heard(sign, old_n.or(new_n), text));
    let code = match model.inline_rows[ix] {
        git::InlineRow::Removed(a) => code_cell(text, syn.0.get(a), model.left_marks.get(&a), p.danger, &p),
        git::InlineRow::Added(b) => code_cell(text, syn.1.get(b), model.right_marks.get(&b), p.success, &p),
        git::InlineRow::Same(_, b) => code_cell(text, syn.1.get(b), None, p.text, &p),
    };
    div()
        .w_full()
        .h(px(st.line_h))
        .flex()
        .overflow_hidden()
        .relative()
        .child(heard)
        .when_some(tint, |d, t| d.bg(ca(t, if picked { 0.3 } else { 0.16 })))
        .child(num_cell(old_n, tint, st))
        .child(num_cell(new_n, tint, st))
        .child(sign_cell(sign, tint, st))
        .child(code_column(code, p.text, st.h_scroll))
}

/// "N unchanged lines" with the scope the change below it sits in (`mono`: the code font). The caller makes it open
/// the fold.
pub(crate) fn fold_line(id: SharedString, len: usize, scope: Option<&str>, mono: SharedString, line_h: f32, p: ui::Palette) -> gpui::Stateful<gpui::Div> {
    let label = crate::i18n::tn("{} unchanged line", "{} unchanged lines", len, &[]);
    let scope: Option<String> = scope.map(|s| s.chars().take(120).collect());
    div()
        .id(id)
        .w_full()
        .h(px(line_h))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(theme::SPACE[3]))
        .bg(ca(p.accent, 0.07))
        .border_y_1()
        .border_color(ca(p.border, 0.6))
        .font_family(ui::UI_FONT)
        .text_size(px(text::XS.0))
        .text_color(c(p.text_muted))
        .cursor_pointer()
        .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
        .px(px(theme::SPACE[4]))
        .child(icon("chevrons-up-down", 12., p.text_muted))
        .child(div().flex_none().child(label))
        .children(scope.map(|s| div().min_w_0().truncate().font_family(mono).text_color(ca(p.text_muted, 0.85)).child(format!("· {s}"))))
}

/// A change's Stage / Unstage button, drawn at the right end of its first line. The caller adds its control and click.
pub(crate) fn change_button(id: SharedString, glyph: &'static str, label: &'static str, st: RowStyle) -> gpui::Stateful<gpui::Div> {
    let p = st.p;
    div()
        .id(id)
        .absolute()
        .top(px(((st.line_h - CHANGE_BUTTON_H) / 2.).max(0.)))
        .right(px(theme::SPACE[4]))
        .h(px(CHANGE_BUTTON_H))
        .flex()
        .items_center()
        .gap(px(theme::SPACE[2]))
        .px(px(theme::SPACE[3]))
        .rounded(px(theme::radius::MD))
        .bg(c(p.surface_raised))
        .border_1()
        .border_color(c(p.border))
        .shadow_sm()
        .font_family(ui::UI_FONT)
        .text_size(px(text::XS.0))
        .text_color(c(p.text))
        .cursor_pointer()
        .hover(|d| d.bg(c(p.surface_hover)).border_color(c(p.accent)))
        .child(icon(glyph, 12., p.accent))
        .child(label)
}
