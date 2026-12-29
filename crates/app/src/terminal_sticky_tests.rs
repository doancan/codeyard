//! The pinned command: shown for the right command and only when that is sure, and never in the way of the program, the
//! selection or the find bar.

use std::sync::Arc;

use gpui::{Bounds, Entity, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px, size};

use super::*;

fn setup(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "sticky".into(), cx));
    cx.simulate_resize(size(px(640.), px(300.)));
    cx.run_until_parked();
    (term, cx)
}

fn feed(term: &Entity<TerminalView>, cx: &mut VisualTestContext, data: &str) {
    term.update(cx, |t, cx| {
        t.feed(data.as_bytes());
        cx.notify();
    });
    cx.run_until_parked();
}

fn rows(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> usize {
    term.read_with(cx, |t, _| t.term.screen_lines())
}

/// The prompt, and `command` typed and started.
fn typed(command: &str) -> String {
    format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07")
}

fn ended(code: i32) -> String {
    format!("\x1b]133;D;{code}\x07")
}

fn lines(name: &str, n: usize) -> String {
    (1..=n).map(|i| format!("{name} {i}\r\n")).collect()
}

fn scroll(term: &Entity<TerminalView>, cx: &mut VisualTestContext, up: i32) {
    term.update(cx, |t, cx| {
        t.scroll_for_test(up);
        cx.notify();
    });
    cx.run_until_parked();
}

/// Where the pinned row is drawn.
fn drawn(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    // The workbench forgets the last frame's controls when it draws; here the terminal is alone in the window.
    cx.update(|window, cx| {
        crate::a11y_controls::Controls::clear(cx, window.window_handle().window_id());
        window.refresh();
    });
    cx.run_until_parked();
    cx.update(|window, cx| sticky_bounds_for_test(term, window, cx))
}

/// What is pinned, checked against what is drawn.
fn pinned(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<String> {
    let row = term.read_with(cx, |t, _| t.sticky_for_test());
    assert_eq!(drawn(term, cx).is_some(), row.is_some(), "drawn as computed: {row:?}");
    row
}

fn top_row(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    term.read_with(cx, |t, _| t.screen_text().lines().next().unwrap_or_default().to_string())
}

#[gpui::test]
fn a_running_command_is_pinned_once_its_prompt_is_above_the_view(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &typed("cargo build"));
    feed(&term, cx, &lines("unit", 3));
    assert_eq!(pinned(&term, cx), None, "the prompt is on the screen");
    feed(&term, cx, &lines("more", rows));
    assert_eq!(pinned(&term, cx).as_deref(), Some("$ cargo build"));
}

#[gpui::test]
fn the_command_whose_output_is_at_the_top_is_the_one_pinned(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &(typed("first") + &lines("a", rows * 2) + &ended(0)));
    feed(&term, cx, &(typed("second") + &lines("b", rows * 2) + &ended(1) + &typed("true") + &ended(0) + "\x1b]133;A\x07$ "));
    assert_eq!(pinned(&term, cx).as_deref(), Some("$ second"), "a finished command too");
    // To where the last line of `first` is the first row: one row is all that is left, and it is not covered.
    term.update(cx, |t, _| {
        while !t.screen_text().starts_with(&format!("a {}\n", rows * 2)) {
            t.scroll_for_test(1)
        }
    });
    scroll(&term, cx, 0);
    assert_eq!(pinned(&term, cx), None);
    scroll(&term, cx, 1);
    assert_eq!(pinned(&term, cx).as_deref(), Some("$ first"));
    scroll(&term, cx, 1000);
    assert_eq!(pinned(&term, cx), None, "its own row is there");
}

#[gpui::test]
fn a_click_scrolls_to_the_prompt_and_a_drag_selects(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &(typed("seq") + &lines("n", rows * 3)));
    let at = drawn(&term, cx).unwrap().center();
    // From the pinned row down: the terminal's own selection.
    let to = term.read_with(cx, |t, _| t.cell_center(2, 8));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert!(term.read_with(cx, |t, _| t.selected_text()).is_some_and(|s| s.lines().count() == 3));
    // Within it as well.
    let from = term.read_with(cx, |t, _| t.cell_center(0, 0));
    let to = term.read_with(cx, |t, _| t.cell_center(0, 3));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(term.read_with(cx, |t, _| t.a11y_scroll().0), 0, "a selection does not scroll");
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(top_row(&term, cx), "$ seq");
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()), None);
    assert_eq!(pinned(&term, cx), None);
}

#[gpui::test]
fn repeated_commands_are_told_apart_also_once_the_scrollback_is_full(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_scrollback = 200));
    term.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    for round in 0..12 {
        // All in one read, as fast output arrives: the lines that leave the history in between are counted too.
        feed(&term, cx, &(typed("ls") + &lines(&format!("round-{round}-file"), rows * 2) + &ended(0)));
        assert_eq!(pinned(&term, cx).as_deref(), Some("$ ls"), "round {round}");
    }
    assert_eq!(term.read_with(cx, |t, _| t.a11y_scroll().1), 200, "full");
    for round in (9..12).rev() {
        let at = drawn(&term, cx).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        let shown = term.read_with(cx, |t, _| t.screen_text());
        assert!(shown.starts_with(&format!("$ ls\nround-{round}-file 1\n")), "round {round}: {shown}");
        scroll(&term, cx, 2);
    }
}

#[gpui::test]
fn a_command_that_scrolled_out_of_the_history_is_not_pinned_and_the_next_one_is(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_scrollback = 100));
    term.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    feed(&term, cx, &typed("yes"));
    // The same text in the output is not the command.
    feed(&term, cx, &lines("y", 500));
    assert_eq!(pinned(&term, cx), None);
    feed(&term, cx, &ended(130));
    feed(&term, cx, &(typed("one") + &lines("x", rows) + &ended(0)));
    // The first one after a loss may be unsure; from then on they are followed again.
    feed(&term, cx, &(typed("two") + &lines("z", rows * 2)));
    assert_eq!(pinned(&term, cx).as_deref(), Some("$ two"));
    let at = drawn(&term, cx).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(top_row(&term, cx), "$ two");
}

#[gpui::test]
fn a_change_of_width_hides_the_commands_from_before(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &(typed("make") + &lines("cc", rows * 2)));
    assert!(pinned(&term, cx).is_some());
    cx.simulate_resize(size(px(640.), px(260.)));
    cx.run_until_parked();
    assert!(pinned(&term, cx).is_some(), "the height moves no line");
    cx.simulate_resize(size(px(500.), px(260.)));
    cx.run_until_parked();
    assert_eq!(pinned(&term, cx), None);
    feed(&term, cx, &(ended(0) + &typed("make again") + &lines("cc", rows * 2)));
    assert_eq!(pinned(&term, cx).as_deref(), Some("$ make again"));
}

/// Every row of the output says whose it is, also a row that is the rest of a wrapped line: wherever the view stands, the pinned
/// command is the one whose output is on the first row, or there is none. Returns how often one was pinned.
fn check_everywhere(term: &Entity<TerminalView>, cx: &mut VisualTestContext, when: &str) -> usize {
    let history = term.read_with(cx, |t, _| t.term.grid().history_size());
    scroll(term, cx, -(history as i32));
    let mut shown = 0;
    for up in 0..=history {
        if let Some(command) = pinned(term, cx) {
            let top = top_row(term, cx);
            let whose = command.trim_end().chars().last().unwrap();
            assert!(!top.is_empty() && top.trim_end().chars().all(|c| c == whose), "{when}, {up} rows up: “{command}” over “{top}”");
            shown += 1;
        }
        scroll(term, cx, 1);
    }
    scroll(term, cx, -(history as i32));
    shown
}

/// Marks from before a change of width sit on other rows after it (they are wrapped again), also once the width is back.
#[gpui::test]
fn after_a_resize_no_command_is_pinned_over_the_output_of_another(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let run = |name: char| typed(&format!("run {name}")) + &format!("{}\r\n", name.to_string().repeat(70)).repeat(20) + &ended(0);
    let mut names = 'a'..='z';
    feed(&term, cx, &names.by_ref().take(6).map(run).collect::<String>());
    assert!(check_everywhere(&term, cx, "at first") > 0);
    for (width, height) in [(320., 300.), (640., 300.), (640., 120.), (640., 420.), (320., 160.), (900., 300.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        check_everywhere(&term, cx, &format!("{width} x {height}"));
        feed(&term, cx, &names.by_ref().take(3).map(run).collect::<String>());
        assert!(check_everywhere(&term, cx, &format!("{width} x {height}, with new commands")) > 0);
    }
}

#[gpui::test]
fn a_clear_hides_the_command_whose_output_it_erased(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    for clear in ["\x1b[H\x1b[2J", "\x1b[?2026h\x1b[H\x1b[2J\x1b[?2026l"] {
        feed(&term, cx, &(typed("dev") + &lines("log", rows * 2)));
        assert!(pinned(&term, cx).is_some());
        feed(&term, cx, clear);
        assert_eq!(pinned(&term, cx), None, "{clear:?}");
        feed(&term, cx, &(lines("log", rows * 2) + &ended(0)));
        assert_eq!(pinned(&term, cx), None, "its output is not whole any more: {clear:?}");
    }
    // The shell's own (Ctrl+L): the prompt is drawn again at the top.
    feed(&term, cx, &(typed("cat") + &lines("text", rows * 2) + &ended(0)));
    assert!(pinned(&term, cx).is_some());
    feed(&term, cx, "\x1b]133;A\x07$ \x1b]133;B\x07\x1b[H\x1b[J\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_eq!(pinned(&term, cx), None);
    // *Terminal: Clear*.
    feed(&term, cx, &(typed("cat") + &lines("text", rows * 2)));
    assert!(pinned(&term, cx).is_some());
    term.update(cx, |t, cx| t.clear_all(cx));
    cx.run_until_parked();
    assert_eq!(pinned(&term, cx), None);
}

#[gpui::test]
fn a_full_screen_program_or_one_that_reads_the_mouse_keeps_its_first_row(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &(typed("agent") + &lines("text", rows * 2)));
    for (on, off) in [("\x1b[?1049h", "\x1b[?1049l"), ("\x1b[?1000h\x1b[?1006h", "\x1b[?1000l\x1b[?1006l")] {
        assert!(pinned(&term, cx).is_some());
        feed(&term, cx, on);
        assert_eq!(pinned(&term, cx), None, "{on:?}");
        feed(&term, cx, off);
    }
    assert!(pinned(&term, cx).is_some());
}

#[gpui::test]
fn without_sure_marks_nothing_is_pinned(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &("$ ls\r\n".to_string() + &lines("file", rows * 2)));
    assert_eq!(pinned(&term, cx), None, "no shell integration");
    let long = "word ".repeat(40);
    feed(&term, cx, &(typed(long.trim_end()) + &lines("out", rows * 2)));
    assert_eq!(pinned(&term, cx), None, "a command of several rows");
    feed(&term, cx, &(ended(0) + "\x1b]133;A\x07$ \x1b]133;B\x07for i in 1; do\r\n> done\r\n\x1b]133;C\x07" + &lines("out", rows * 2)));
    assert_eq!(pinned(&term, cx), None, "a command of several lines");
    // Output lost while no window was attached may have held the end of this command and the start of others.
    feed(&term, cx, &(ended(0) + &typed("tail") + &lines("out", rows * 2)));
    assert!(pinned(&term, cx).is_some());
    term.update(cx, |t, cx| {
        t.lose_output_for_test(64);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(pinned(&term, cx), None);
}

#[gpui::test]
fn the_row_must_still_say_what_the_mark_says(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &typed("vite"));
    // The program goes back up and writes over the command.
    feed(&term, cx, &("\x1b[HVITE ready\x1b[K\r\n".to_string() + &lines("hmr", rows * 2)));
    assert_eq!(pinned(&term, cx), None);
}

#[gpui::test]
fn the_find_bar_is_not_covered(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &(typed("grep") + &lines("hit", rows * 2)));
    assert!(drawn(&term, cx).is_some());
    term.update_in(cx, |t, window, cx| t.find(&TermFind, window, cx));
    cx.run_until_parked();
    let bar = cx.debug_bounds("term-find-bar").expect("the find bar");
    assert!(drawn(&term, cx).is_none());
    cx.simulate_click(point(bar.left() + px(20.), bar.center().y), Modifiers::none());
    assert_eq!(term.read_with(cx, |t, _| t.a11y_scroll().0), 0, "a click in the bar is the bar's");
}

#[gpui::test]
fn the_setting_turns_it_off(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = rows(&term, cx);
    feed(&term, cx, &(typed("ls") + &lines("file", rows * 2)));
    assert!(drawn(&term, cx).is_some());
    let parsed = crate::settings::parse(r#"{ "terminal.stickyScroll.enabled": false }"#).0;
    assert!(!parsed.terminal_sticky_scroll && crate::settings::Settings::default().terminal_sticky_scroll);
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_sticky_scroll = false));
    term.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(&term, cx).is_none());
}

/// A few rows are all the output has.
#[gpui::test]
fn a_very_low_terminal_pins_nothing(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    cx.simulate_resize(size(px(640.), px(60.)));
    cx.run_until_parked();
    assert!(rows(&term, cx) < MIN_ROWS);
    feed(&term, cx, &(typed("ls") + &lines("file", 20)));
    assert_eq!(pinned(&term, cx), None);
}
