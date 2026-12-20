//! The bottom panel's Debug Console: the shown session's output under the console's filter, the filter field and the
//! expression field. The filter only narrows what is drawn (and read out); the output, the expression field, its
//! history and completion are the same with or without it.

use super::*;
use crate::input::{FieldEvent, TextField};

#[cfg(test)]
#[path = "debug_console_filter_ui_tests.rs"]
mod ui_tests;

/// The console's lines as drawn: under the filter, the last ones that match.
pub(in crate::workbench) struct ConsoleShown<'a> {
    pub(in crate::workbench) lines: Vec<&'a (String, String)>,
    /// Lines that match the filter, and every line the console holds.
    pub(in crate::workbench) matched: usize,
    pub(in crate::workbench) total: usize,
    pub(in crate::workbench) filtering: bool,
}

/// Where the console's output stood before the filter narrowed it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workbench) enum ConsoleAnchor {
    /// At the last line (or everything fit).
    Bottom,
    /// Scrolled up: the offset to go back to.
    Offset(gpui::Pixels),
}

impl ConsoleAnchor {
    /// From a scroll offset (negative going down) and the most it can be: within a pixel of the end is the end.
    fn of(offset: gpui::Pixels, most: gpui::Pixels) -> Self {
        if offset <= -most + px(1.) { Self::Bottom } else { Self::Offset(offset) }
    }
}

impl ConsoleShown<'_> {
    /// "3 of 120 lines" while the filter narrows the console.
    pub(in crate::workbench) fn count(&self) -> Option<String> {
        self.filtering.then(|| crate::i18n::tf("{0} of {1} lines", &[&self.matched, &self.total]))
    }
}

impl Workbench {
    /// The filter field, made with the first session (one per window; it filters whichever session is shown).
    pub(in crate::workbench) fn ensure_console_filter(&mut self, cx: &mut Context<Self>) {
        if self.dbg.console_filter.is_some() {
            return;
        }
        let field = cx.new(|cx| TextField::new(crate::i18n::tr("Filter console"), cx));
        self._subs.push(cx.subscribe(&field, |this, field, ev: &FieldEvent, cx| match ev {
            FieldEvent::Changed => {
                let filtering = crate::debug_console_filter::query(field.read(cx).text()).is_some();
                this.keep_console_place(filtering);
                cx.notify();
            }
            FieldEvent::Escape if !field.read(cx).text().is_empty() => field.update(cx, |f, cx| f.set_text("", cx)),
            _ => {}
        }));
        self.dbg.console_filter = Some(field);
    }

    /// The filter narrows and widens the output under the reader: where the unfiltered output stood (at its last line or
    /// scrolled up) is noted when filtering begins, kept while it lasts and restored when the filter is emptied.
    fn keep_console_place(&mut self, filtering: bool) {
        let scroll = &self.dbg.console_scroll;
        match (self.dbg.console_unfiltered_at, filtering) {
            (None, true) => self.dbg.console_unfiltered_at = Some(ConsoleAnchor::of(scroll.offset().y, scroll.max_offset().height)),
            (Some(ConsoleAnchor::Bottom), true) => scroll.scroll_to_bottom(),
            (Some(anchor), false) => {
                match anchor {
                    ConsoleAnchor::Bottom => scroll.scroll_to_bottom(),
                    ConsoleAnchor::Offset(y) => scroll.set_offset(gpui::point(scroll.offset().x, y)),
                }
                self.dbg.console_unfiltered_at = None;
            }
            (Some(ConsoleAnchor::Offset(_)), true) | (None, false) => {}
        }
    }

    /// "Debug: Filter Console" (Cmd/Ctrl+F in the expression field): the console is shown and its filter takes the keyboard.
    pub(in crate::workbench) fn focus_console_filter(&mut self, _: &FocusConsoleFilter, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dbg.has_sessions() {
            self.notify(NoticeSource::Debug, Notice::Info(crate::i18n::t("No debug session. F5 starts one.").into()));
            cx.notify();
            return;
        }
        self.ensure_console_filter(cx);
        self.chrome.panel_open = true;
        self.chrome.bottom = Bottom::Debug;
        if let Some(field) = &self.dbg.console_filter {
            window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx));
        }
        cx.notify();
    }

    /// `d`'s output (and the line still being written) under the filter: at most the last `cap` matching lines.
    pub(in crate::workbench) fn console_shown<'a>(&self, d: &'a DebugState, cap: usize, cx: &gpui::App) -> ConsoleShown<'a> {
        let query = self.dbg.console_filter.as_ref().and_then(|f| crate::debug_console_filter::query(f.read(cx).text()));
        let mut lines: Vec<&(String, String)> = match &query {
            Some(q) => {
                let mut matches = d.filter_matches.borrow_mut();
                let found = matches.update(q, &d.console, |(_, line)| line.as_str(), d.pushed);
                let first = d.pushed - d.console.len() as u64;
                let partial = d.partial.iter().filter(|(_, line)| crate::debug_console_filter::admits(line, q));
                found.iter().map(|n| &d.console[(n - first) as usize]).chain(partial).collect()
            }
            None => {
                // Only the shown end is collected: the console keeps thousands of lines.
                let all = d.console.len() + usize::from(d.partial.is_some());
                d.console.iter().chain(d.partial.iter()).skip(all.saturating_sub(cap)).collect()
            }
        };
        let matched = if query.is_some() { lines.len() } else { d.console.len() + usize::from(d.partial.is_some()) };
        lines.drain(..lines.len().saturating_sub(cap));
        ConsoleShown { lines, matched, total: d.console.len() + usize::from(d.partial.is_some()), filtering: query.is_some() }
    }

    /// The row above the output: the filter field and, while it narrows the console, how many lines match.
    fn console_filter_row(&self, shown: &ConsoleShown, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = self.dbg.console_filter.clone()?;
        let row = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[2]))
            .px(px(theme::SPACE[3]))
            .py(px(theme::SPACE[1]))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(120.))
                    .max_w(px(320.))
                    .px(px(theme::SPACE[2]))
                    .py(px(theme::SPACE[1]))
                    .rounded(px(theme::radius::SM))
                    .border_1()
                    .border_color(c(p.border_input))
                    .bg(c(p.bg))
                    .child(super::super::a11y::part_frame(super::super::a11y::Part::ConsoleFilter, cx))
                    .child(field),
            )
            .children(shown.count().map(|count| div().flex_none().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(count)));
        Some(row.into_any_element())
    }

    /// The bottom panel's Debug Console: the focused session's output and an expression field.
    pub(in crate::workbench) fn debug_view(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = self.dbg.cur() else {
            return div()
                .px(px(theme::SPACE[6]))
                .py(px(theme::SPACE[3]))
                .text_color(c(p.text_muted))
                .child(crate::i18n::t("No debug session. F5 starts one."))
                .into_any_element();
        };
        let shown = self.console_shown(d, CONSOLE_SHOWN, cx);
        let none_match = (shown.filtering && shown.matched == 0)
            .then(|| div().px(px(theme::SPACE[4])).text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(crate::i18n::t("No lines match the filter.")));
        let lines: Vec<AnyElement> = shown
            .lines
            .iter()
            .map(|(cat, line)| {
                let color = match cat.as_str() {
                    "stderr" => p.danger,
                    "console" => p.text_muted,
                    "input" => p.accent,
                    _ => p.text,
                };
                div().px(px(theme::SPACE[4])).font_family(ui::MONO_FONT).text_size(px(text::XS.0)).text_color(c(color)).child(line.clone()).into_any_element()
            })
            .collect();
        let filter_row = self.console_filter_row(&shown, p, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .child(super::super::a11y::part_frame(super::super::a11y::Part::Console, cx))
            .children(filter_row)
            .child(
                div()
                    .id("dbg-console-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.dbg.console_scroll)
                    .relative()
                    .child(super::super::a11y::part_frame(super::super::a11y::Part::ConsoleLog, cx))
                    .children(none_match)
                    .children(lines),
            )
            .child(
                div()
                    .h(px(26.))
                    .flex_none()
                    .px(px(theme::SPACE[4]))
                    .border_t_1()
                    .border_color(c(p.border))
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[2]))
                    .key_context("DebugRepl")
                    .on_action(cx.listener(|this, _: &ConsoleHistoryPrev, _, cx| this.console_history(true, cx)))
                    .on_action(cx.listener(|this, _: &ConsoleHistoryNext, _, cx| this.console_history(false, cx)))
                    .on_action(cx.listener(|this, _: &ConsoleComplete, _, cx| this.console_complete(cx)))
                    .relative()
                    .child(super::super::a11y::part_frame(super::super::a11y::Part::ConsoleInput, cx))
                    .child(icon("chevron-right", 12., p.accent))
                    .child(d.input.clone()),
            )
            .into_any_element()
    }
}
