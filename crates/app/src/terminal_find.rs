//! Find in the terminal: a small bar over the top right corner. The text is searched literally in the screen and the
//! scrollback (smart case: a query with capitals matches case); the current match is selected, so ⌘C copies it, and every
//! visible match is tinted. Submodule of `terminal.rs`: reads the view's private fields.

use alacritty_terminal::grid::{Dimensions as _, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use gpui::{Context, Entity, Focusable as _, SharedString, Subscription, Window, div, prelude::*, px};

use super::overlays::tip;
use super::{TermFind, TermFindNext, TermFindPrevious, TerminalView};
use crate::input::{FieldEvent, TextField};
use crate::ui::{self, Palette, c, icon, text};

/// Counting stops here: the label then says "999+".
const MAX_COUNT: usize = 999;
const REFRESH_PAUSE: std::time::Duration = std::time::Duration::from_millis(150);
/// The longest a turn of a search keeps the window waiting, and the pause between two turns.
const TURN: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 0 } else { 4 });
const BETWEEN_TURNS: std::time::Duration = std::time::Duration::from_millis(1);
/// Rows of history up to which a new query is answered at once.
const LONG: usize = 5_000;
/// Batches of rows a step reads at once: the next match is near, nearly always.
const NEAR_BATCHES: usize = 16;

#[path = "terminal_find_scan.rs"]
mod scan;
use scan::{CountScan, Walk};

pub(super) struct FindState {
    field: Entity<TextField>,
    /// `None` while the query is empty (or, defensively, if the escaped query does not compile).
    regex: Option<RegexSearch>,
    query: String,
    current: Option<Match>,
    /// Matches in the whole buffer when the query last changed (capped at `MAX_COUNT + 1`).
    total: usize,
    /// A scan of a long history waits for the typing to pause; typing again drops it.
    pending: Option<gpui::Task<()>>,
    /// The matches of a new query are being counted: `total` says nothing yet.
    counting: bool,
    /// A step that goes far; another one takes its place.
    walking: Option<gpui::Task<()>>,
    refresh_pending: Option<gpui::Task<()>>,
    refresh_dirty: bool,
    generation: u64,
    _sub: Subscription,
}

impl FindState {
    /// The regex for drawing: matches on screen are tinted while the bar is open.
    pub(super) fn regex(&self) -> Option<RegexSearch> {
        self.regex.clone()
    }

    /// The selected match: drawn stronger than the others.
    pub(super) fn current(&self) -> Option<Match> {
        self.current.clone()
    }
}

/// The query is plain text, not a pattern.
fn compile(query: &str) -> Option<RegexSearch> {
    if query.is_empty() {
        return None;
    }
    RegexSearch::new(&regex::escape(query)).ok()
}

/// "3 results", "No results", "999+ results".
fn count_label(total: usize) -> String {
    match total {
        0 => crate::i18n::t("No results").to_string(),
        n if n > MAX_COUNT => crate::i18n::tf("{}+ results", &[&MAX_COUNT]),
        n => crate::i18n::tn("{} result", "{} results", n, &[]),
    }
}

impl TerminalView {
    pub(super) fn find(&mut self, _: &TermFind, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.find {
            Some(f) => f.field.clone(),
            None => {
                let field = cx.new(|cx| TextField::new(crate::i18n::tr("Find"), cx));
                let sub = cx.subscribe_in(&field, window, |this, _, ev: &FieldEvent, window, cx| match ev {
                    FieldEvent::Changed => this.find_query_changed_soon(cx),
                    FieldEvent::Submit => this.find_step(Direction::Left, cx),
                    FieldEvent::Escape => this.close_find(window, cx),
                    FieldEvent::SubmitAtCursor { .. } => {}
                });
                self.find = Some(FindState {
                    field: field.clone(),
                    regex: None,
                    query: String::new(),
                    current: None,
                    total: 0,
                    pending: None,
                    counting: false,
                    walking: None,
                    refresh_pending: None,
                    refresh_dirty: false,
                    generation: 0,
                    _sub: sub,
                });
                field
            }
        };
        // Opening the bar with a selection searches for it.
        if let Some(selected) = self.selection_text().filter(|s| !s.is_empty() && !s.contains('\n')) {
            field.update(cx, |f, cx| f.set_text(&selected, cx));
            self.find_query_changed(cx);
        }
        window.focus(&field.focus_handle(cx));
        cx.notify();
    }

    pub(super) fn find_next(&mut self, _: &TermFindNext, _: &mut Window, cx: &mut Context<Self>) {
        // F3 is the program's key while nothing is looked for.
        if self.find.is_none() {
            return cx.propagate();
        }
        // Newer output is further down: "next" walks toward the bottom, like a terminal's history read top to bottom.
        self.find_step(Direction::Right, cx);
    }

    pub(super) fn find_previous(&mut self, _: &TermFindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        // F3 is the program's key while nothing is looked for.
        if self.find.is_none() {
            return cx.propagate();
        }
        self.find_step(Direction::Left, cx);
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.term.selection = None;
            window.focus(&self.focus_handle);
            cx.notify();
        }
    }

    /// Keep a surviving selected result at its new grid position after output; recount
    /// later without selecting another result or moving the user's scroll position.
    pub(super) fn forget_find_match(&mut self) {
        if let Some(find) = &mut self.find {
            if find.current.is_some() {
                find.current = self.term.selection.as_ref().and_then(|s| s.to_range(&self.term)).and_then(|range| {
                    self.term
                        .regex_search_right(find.regex.as_mut()?, range.start, range.end)
                        .filter(|found| *found.start() == range.start && *found.end() == range.end)
                });
            }
            find.generation = find.generation.wrapping_add(1);
            find.refresh_pending = None;
            find.refresh_dirty = find.regex.is_some();
        }
    }

    /// Schedule once per quiet output burst. Parsing only invalidates this work;
    /// it never scans the scrollback for every PTY chunk.
    pub(super) fn refresh_find_soon(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        if !find.refresh_dirty || find.pending.is_some() {
            return;
        }
        find.refresh_dirty = false;
        let Some(regex) = find.regex.clone() else { return };
        let generation = find.generation;
        let mut scan = CountScan::new(&self.term, regex, &find.query);
        find.refresh_pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_PAUSE).await;
            // One batch first: most recounts end with it.
            let mut turn = std::time::Duration::ZERO;
            loop {
                let done = this
                    .update(cx, |this, cx| {
                        let Some(find) = &mut this.find else { return true };
                        if find.generation != generation {
                            return true;
                        }
                        if in_turn(turn, || scan.advance(&this.term).then_some(())).is_some() {
                            find.total = scan.total;
                            find.refresh_pending = None;
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
                turn = TURN;
                cx.background_executor().timer(BETWEEN_TURNS).await;
            }
        }));
    }

    /// The find field has focus: keys typed there are not for the shell.
    pub(super) fn find_has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.as_ref().is_some_and(|f| f.field.focus_handle(cx).is_focused(window))
    }

    /// A query typed: a short buffer is searched at once, a long one (a scan reads every line of it) when the typing pauses.
    fn find_query_changed_soon(&mut self, cx: &mut Context<Self>) {
        const PAUSE: std::time::Duration = std::time::Duration::from_millis(150);
        if let Some(find) = &mut self.find {
            find.generation = find.generation.wrapping_add(1);
            find.refresh_pending = None;
            find.refresh_dirty = false;
        }
        if cfg!(test) || self.term.grid().history_size() < LONG {
            if let Some(find) = &mut self.find {
                find.pending = None;
            }
            return self.find_query_changed(cx);
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |this, cx| this.find_query_changed(cx)).ok();
        });
        if let Some(find) = &mut self.find {
            find.pending = Some(task);
        }
    }

    /// New query: count the matches and jump to the one nearest the bottom (the latest output).
    fn find_query_changed(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let query = find.field.read(cx).text().to_string();
        find.regex = compile(&query);
        find.query = query;
        find.generation = find.generation.wrapping_add(1);
        find.refresh_pending = None;
        find.refresh_dirty = false;
        find.current = None;
        find.total = 0;
        find.counting = false;
        find.pending = None;
        self.term.selection = None;
        self.count_matches(cx);
        self.find_step(Direction::Left, cx);
    }

    /// Rows that have left the screen upward: a place in the grid moves by as many.
    fn rows_above(&self) -> i64 {
        self.history() + self.marks.shift
    }

    /// Counts the matches of a new query: at once in a short history, in turns in a long one.
    fn count_matches(&mut self, cx: &mut Context<Self>) {
        let long = self.term.grid().history_size() >= LONG;
        let Some(find) = &mut self.find else { return };
        let Some(regex) = find.regex.clone() else { return };
        let mut scan = CountScan::new(&self.term, regex, &find.query);
        if !long {
            while !scan.advance(&self.term) {}
            find.total = scan.total;
            return;
        }
        find.counting = true;
        let mut seen = (self.rows_above(), self.term.columns());
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BETWEEN_TURNS).await;
                let done = this.update(cx, |this, cx| {
                    let now = (this.rows_above(), this.term.columns());
                    let Some(find) = &mut this.find else { return true };
                    if now.1 != seen.1 || now.0 < seen.0 {
                        // Wrapped again, or the history was erased: every place is another one.
                        scan = CountScan::new(&this.term, scan.regex.clone(), &find.query);
                    } else {
                        scan.follow(&this.term, (now.0 - seen.0) as i32);
                    }
                    seen = now;
                    let done = in_turn(TURN, || scan.advance(&this.term).then_some(())).is_some();
                    if done {
                        find.total = scan.total;
                        find.counting = false;
                        find.pending = None;
                        cx.notify();
                    }
                    done
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        });
        if let Some(find) = &mut self.find {
            find.pending = Some(task);
        }
    }

    /// Where a step in `direction` begins: after the current match, or at the end of the text.
    fn walk(&self, direction: Direction) -> Option<Walk> {
        let find = self.find.as_ref()?;
        let (top, bottom) = buffer_bounds(&self.term);
        let from = match (&find.current, direction) {
            (Some(m), Direction::Right) => step(&self.term, *m.end(), true),
            (Some(m), Direction::Left) => step(&self.term, *m.start(), false),
            (None, Direction::Right) => top,
            (None, Direction::Left) => bottom,
        };
        Some(Walk::new(&self.term, find.regex.clone()?, &find.query, direction, from))
    }

    /// Select the next match in `direction`, starting after the current one (or at the bottom of the buffer), wrapping around.
    /// A match far away is found in turns.
    fn find_step(&mut self, direction: Direction, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(find) = &mut self.find {
            find.walking = None;
        }
        let Some(mut walk) = self.walk(direction) else { return };
        if let Some(found) = (0..NEAR_BATCHES).find_map(|_| walk.advance(&self.term)) {
            return self.select_match(found);
        }
        let mut seen = (self.rows_above(), self.term.columns());
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BETWEEN_TURNS).await;
                let done = this.update(cx, |this, cx| {
                    let now = (this.rows_above(), this.term.columns());
                    if now.1 != seen.1 || now.0 < seen.0 {
                        let Some(again) = this.walk(direction) else { return true };
                        walk = again;
                    } else {
                        walk.follow(&this.term, (now.0 - seen.0) as i32);
                    }
                    seen = now;
                    let found = in_turn(TURN, || walk.advance(&this.term));
                    let done = found.is_some();
                    if let Some(found) = found {
                        this.select_match(found);
                        if let Some(find) = &mut this.find {
                            find.walking = None;
                        }
                        cx.notify();
                    }
                    done
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        });
        if let Some(find) = &mut self.find {
            find.walking = Some(task);
        }
    }

    fn select_match(&mut self, found: Option<Match>) {
        let Some(find) = &mut self.find else { return };
        find.current = found;
        self.term.selection = find.current.as_ref().map(|m| {
            let mut selection = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
            selection.update(*m.end(), Side::Right);
            selection
        });
        if let Some(m) = &find.current {
            self.term.scroll_to_point(*m.start());
        }
    }

    pub(super) fn find_bar(&self, p: &Palette, focused: bool, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let find = self.find.as_ref()?;
        let has_query = find.regex.is_some();
        let counted = has_query && !find.counting;
        let label: SharedString = if counted { count_label(find.total).into() } else { SharedString::default() };
        let none = counted && find.total == 0;
        let button = |id: &'static str, glyph: &'static str, tip: SharedString| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .size(px(22.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius::SM))
                .cursor_pointer()
                .hover(|d| d.bg(c(p.surface_hover)))
                .active(|d| d.bg(c(p.surface_active)))
                .child(icon(glyph, 14., p.text_muted))
                .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
        };
        Some(
            div().absolute().top(px(theme::SPACE[2])).left(px(theme::SPACE[2])).right(px(theme::SPACE[2])).flex().justify_end().child(
                div()
                    .id("term-find-bar")
                    .debug_selector(|| "term-find-bar".into())
                    .w(px(320.))
                    .max_w_full()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[2]))
                    .p(px(theme::SPACE[2]))
                    .bg(c(p.surface_raised))
                    .border_1()
                    .border_color(c(p.border))
                    .rounded(px(theme::radius::MD))
                    .shadow_md()
                    .font_family(ui::UI_FONT)
                    .text_size(px(text::XS.0))
                    .child({
                        let handle = find.field.focus_handle(cx);
                        let press = handle.clone();
                        ui::input_box("term-find-box", p, p.bg, focused)
                            .flex_1()
                            .min_w_0()
                            .when(none, |d| d.border_color(c(p.danger)))
                            .child(div().flex_1().min_w_0().child(find.field.clone()))
                            .relative()
                            .child(crate::a11y_controls::control(
                                crate::a11y_controls::Control::new(
                                    crate::i18n::t("Find in Terminal"),
                                    "field",
                                    accesskit::Role::SearchInput,
                                    crate::i18n::t("Find"),
                                )
                                .value(find.field.read(cx).text().to_string())
                                .focus(handle)
                                .on_entity(cx.entity().downgrade(), move |_: &mut Self, w, _| w.focus(&press)),
                            ))
                    })
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(64.))
                            .text_color(c(if none { p.danger } else { p.text_muted }))
                            .relative()
                            .child(crate::a11y_controls::said(crate::i18n::t("Find in Terminal"), "count", accesskit::Role::Status, label.to_string()))
                            .child(label),
                    )
                    .child(crate::a11y_controls::press_on(
                        button("term-find-prev", "arrow-up", tip(crate::i18n::t("Previous Match"), &TermFindPrevious, cx)),
                        crate::a11y_controls::Control::button(crate::i18n::t("Find in Terminal"), "prev", crate::i18n::t("Previous Match"), |_, _| {}),
                        cx,
                        |this, _, cx| this.find_step(Direction::Left, cx),
                    ))
                    .child(crate::a11y_controls::press_on(
                        button("term-find-next", "arrow-down", tip(crate::i18n::t("Next Match"), &TermFindNext, cx)),
                        crate::a11y_controls::Control::button(crate::i18n::t("Find in Terminal"), "next", crate::i18n::t("Next Match"), |_, _| {}),
                        cx,
                        |this, _, cx| this.find_step(Direction::Right, cx),
                    ))
                    .child(crate::a11y_controls::press_on(
                        button("term-find-close", "x", format!("{} (Esc)", crate::i18n::t("Close")).into()),
                        crate::a11y_controls::Control::button(crate::i18n::t("Find in Terminal"), "close", crate::i18n::t("Close"), |_, _| {}),
                        cx,
                        |this, window, cx| this.close_find(window, cx),
                    )),
            ),
        )
    }

    #[cfg(test)]
    pub fn find_for_test(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) -> (usize, Option<String>) {
        self.find(&TermFind, window, cx);
        if let Some(f) = &self.find {
            f.field.update(cx, |f, cx| f.set_text(query, cx));
        }
        self.find_query_changed(cx);
        (self.find.as_ref().map_or(0, |f| f.total), self.selection_text())
    }

    /// (find bar has focus, match count).
    #[cfg(test)]
    pub fn find_state_for_test(&self, window: &Window, cx: &gpui::App) -> (bool, usize) {
        (self.find_has_focus(window, cx), self.find.as_ref().map_or(0, |f| f.total))
    }

    #[cfg(test)]
    pub fn find_step_for_test(&mut self, down: bool, cx: &mut Context<Self>) -> Option<String> {
        self.find_step(if down { Direction::Right } else { Direction::Left }, cx);
        self.selection_text()
    }

    /// Scroll the view through the history (keys bound in `main.rs`).
    pub(super) fn scroll_by(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        self.term.scroll_display(scroll);
        cx.notify();
    }
}

/// Repeats `batch` until it has a result or `turn` is over; at least once.
fn in_turn<R>(turn: std::time::Duration, mut batch: impl FnMut() -> Option<R>) -> Option<R> {
    let started = std::time::Instant::now();
    loop {
        let result = batch();
        if result.is_some() || started.elapsed() >= turn {
            return result;
        }
    }
}

/// First and last cell of the screen plus scrollback.
fn buffer_bounds<T>(term: &alacritty_terminal::Term<T>) -> (GridPoint, GridPoint) {
    (GridPoint::new(term.topmost_line(), Column(0)), GridPoint::new(term.bottommost_line(), term.last_column()))
}

/// The cell after (or before) `point`, wrapping around the ends of the buffer.
fn step<T>(term: &alacritty_terminal::Term<T>, point: GridPoint, forward: bool) -> GridPoint {
    let (top, bottom) = buffer_bounds(term);
    let last = term.last_column();
    if forward {
        if point.column < last {
            GridPoint::new(point.line, point.column + 1)
        } else if point.line < bottom.line {
            GridPoint::new(point.line + 1, Column(0))
        } else {
            top
        }
    } else if point.column > Column(0) {
        GridPoint::new(point.line, point.column - 1)
    } else if point.line > top.line {
        GridPoint::new(point.line - 1, last)
    } else {
        bottom
    }
}

/// Matches inside the visible rows (for tinting): `offset` is the display offset, `rows` the screen height.
pub(super) fn visible_matches<T>(term: &alacritty_terminal::Term<T>, regex: &mut RegexSearch, offset: i32, rows: usize) -> Vec<Match> {
    let first = Line(-offset);
    let last = Line(-offset + rows as i32 - 1).min(term.bottommost_line());
    if last < first {
        return Vec::new();
    }
    let (start, end) = (GridPoint::new(first, Column(0)), GridPoint::new(last, term.last_column()));
    // A non-empty literal consumes at least one visible cell, so this is bounded
    // by the viewport. An arbitrary match cap leaves the lower rows unhighlighted.
    RegexIter::new(start, end, Direction::Right, term, regex).collect()
}

#[cfg(test)]
#[path = "terminal_find_tests.rs"]
mod live_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_literal_text() {
        assert!(compile("").is_none());
        // Characters that mean something in a regex are searched as they are.
        for q in ["a.b", "(x)", "[1]", "*", "c++", "$HOME", r"C:\Users"] {
            assert!(compile(q).is_some(), "{q}");
        }
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!(count_label(0), "No results");
        assert_eq!(count_label(1), "1 result");
        assert_eq!(count_label(7), "7 results");
        assert_eq!(count_label(MAX_COUNT + 1), "999+ results");
    }
}
