//! Recorded lines stay on their rows: at another width, behind a full-screen program, in a full history.

use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;

fn setup(cx: &mut TestAppContext, scrollback: usize) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    cx.update(|cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_scrollback = scrollback));
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "rows".into(), cx));
    term.update(cx, |t, _| t.set_size(80, 24));
    (term, cx)
}

/// Command `n` with `rows` rows of output, wider than a narrow terminal.
fn command(n: usize, rows: usize) -> String {
    let output: String = (0..rows).map(|row| format!("out-{n} {row} {}\r\n", "x".repeat(50))).collect();
    format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd-{n}\r\n\x1b]133;C\x07{output}\x1b]133;D;0\x07")
}

/// Every mark is on its prompt, its output below it, its end where the next prompt is.
fn check(t: &TerminalView, commands: std::ops::Range<usize>, at: &str) {
    assert_eq!(t.marks.list.len(), commands.len(), "{at}");
    for (n, mark) in commands.clone().zip(&t.marks.list) {
        let text = |line: i64| t.line_text(line - t.marks.shift).unwrap_or_else(|| format!("line {line} is gone"));
        assert_eq!(text(mark.prompt), format!("$ cmd-{n}"), "{at}");
        let output = mark.output.as_ref().unwrap().0;
        assert!(text(output).starts_with(&format!("out-{n} 0")), "{at}: {n}: {}", text(output));
        let end = mark.end.unwrap().0;
        assert_eq!(text(end), if n + 1 < commands.end { format!("$ cmd-{}", n + 1) } else { String::new() }, "{at}");
        assert!(!mark.unsure, "{at}: {n}");
    }
}

#[gpui::test]
fn marks_stay_on_their_prompts_at_another_size(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 1000);
    term.update(cx, |t, _| {
        (0..6).for_each(|n| t.feed(command(n, 10).as_bytes()));
        check(t, 0..6, "before");
        for (cols, rows) in [(40, 24), (23, 24), (80, 24), (80, 40), (80, 10), (120, 30), (41, 12), (80, 24)] {
            t.set_size(cols, rows);
            check(t, 0..6, &format!("{cols} x {rows}"));
            t.feed(b"\r");
            check(t, 0..6, &format!("{cols} x {rows}, after output"));
        }
        t.feed(command(6, 40).as_bytes());
        check(t, 0..7, "a later command");
        assert_eq!(t.last_output().unwrap().lines().count(), 40);
    });
}

#[gpui::test]
fn a_new_width_leaves_no_trace_in_the_text(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 1000);
    // Output without a line end: the next prompt goes on where a new row began.
    let (first, second) = (format!("{}a\r\n", "p".repeat(30)), "o".repeat(80));
    let bare = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "rows".into(), cx));
    let widths = [37, 113, 80];
    let expected = bare.update(cx, |t, _| {
        t.set_size(80, 24);
        t.feed(format!("{first}{second}s\u{327} $ ").as_bytes());
        widths.map(|cols| {
            t.set_size(cols, 24);
            t.scrollback_text()
        })
    });
    term.update(cx, |t, _| {
        t.feed(format!("\x1b]133;A\x07{first}\x1b]133;C\x07{second}\x1b]133;D;0\x07\x1b]133;A\x07s\u{327} $ \x1b]133;B\x07").as_bytes());
        for (cols, text) in widths.into_iter().zip(expected) {
            t.set_size(cols, 24);
            assert_eq!(t.scrollback_text(), text, "{cols}");
        }
        let grid = t.term.grid();
        let labels =
            grid.iter_from(GridPoint::new(grid.topmost_line(), Column(0))).filter(|c| c.zerowidth().is_some_and(|z| z.iter().any(|z| *z != '\u{327}')));
        assert_eq!(labels.count(), 0);
        t.set_size(200, 24);
        let prompt = t.marks.list.back().unwrap().prompt;
        assert!(t.line_text(prompt - t.marks.shift).unwrap().ends_with('$'), "in the middle of a row");
    });
}

#[gpui::test]
fn marks_stay_while_a_full_screen_program_is_shown(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 1000);
    term.update(cx, |t, _| {
        (0..6).for_each(|n| t.feed(command(n, 10).as_bytes()));
        t.feed(b"\x1b[?1049h\x1b[Hthe program\x1b[5;7H");
        assert_eq!(t.visible_marks_for_test(), [], "its rows are its own");
        t.set_size(40, 20);
        assert!(t.screen_text().starts_with("the program\n"), "{}", t.screen_text());
        assert_eq!(t.term.grid().cursor.point, GridPoint::new(Line(4), Column(6)));
        t.set_size(60, 30);
        t.feed(b"\x1b[?1049l");
        check(t, 0..6, "after the program");
        assert_eq!((t.term.columns(), t.term.screen_lines()), (60, 30));
    });
}

#[gpui::test]
fn marks_are_followed_through_a_full_history_whatever_the_rows_say(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 100);
    term.update(cx, |t, _| {
        t.feed(command(0, 700).as_bytes());
        assert_eq!(t.marks.list.len(), 0, "it left with its prompt");
        assert_eq!(t.a11y_scroll().1, 100, "the history keeps its limit");
        t.feed(command(1, 10).as_bytes());
        t.feed(command(2, 10).as_bytes());
        // Each looks the same as the one before, and some rows leave.
        (3..9).for_each(|n| t.feed(command(n, 10).as_bytes()));
        check(t, 1..9, "still there");
        t.feed("\r\n".repeat(60).as_bytes());
        let top = t.marks.shift;
        assert!(t.marks.list.iter().all(|m| m.prompt >= top));
        t.marks.list.iter().for_each(|m| assert!(t.line_text(m.prompt - top).unwrap().starts_with("$ cmd-")));
        assert_eq!(t.marks.list.len(), 5, "124 rows hold what came after the third");
    });
}

#[gpui::test]
fn a_prompt_in_a_synchronized_update_is_marked_where_it_lands(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 1000);
    term.update(cx, |t, _| {
        t.feed(b"\x1b[?2026hone\r\ntwo\r\n\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07file\r\n\x1b[?2026l");
        let mark = &t.marks.list[0];
        assert_eq!(t.line_text(mark.prompt).as_deref(), Some("$ ls"));
        assert_eq!(mark.command.as_deref(), Some("ls"));
    });
}

#[gpui::test]
fn a_long_history_takes_the_first_and_the_last_width_of_a_drag(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 10_000);
    let sizes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let drag = |cx: &mut VisualTestContext| {
        sizes.borrow_mut().clear();
        term.update(cx, |t, cx| {
            for step in 0..20 {
                t.fit(60 + step, 20 + step, cx);
                sizes.borrow_mut().push((t.size.cols, t.size.rows));
            }
        });
        let mut widths: Vec<usize> = sizes.borrow().iter().map(|size| size.0).collect();
        widths.dedup();
        widths.len()
    };
    term.update(cx, |t, _| t.feed("short\r\n".repeat(100).as_bytes()));
    assert_eq!(drag(cx), 20, "a short one follows the edge");
    term.update(cx, |t, _| t.feed("long\r\n".repeat(6_000).as_bytes()));
    assert!(drag(cx) < 20, "a long one takes some of them");
    assert_eq!(sizes.borrow().last().unwrap().1, 39, "the height follows at once");
    term.update(cx, |t, _| t.feed(b"\x1b[?1049h"));
    assert!(drag(cx) < 20, "nor below a full-screen program");
    // The panel is drawn again when the time has come.
    term.update(cx, |t, _| assert!(t.rewrap.due.is_some()));
    term.update(cx, |t, cx| {
        t.rewrap.last = Some((std::time::Instant::now(), std::time::Duration::ZERO));
        t.fit(79, 39, cx);
        assert_eq!(t.size.cols, 79);
        assert!(t.rewrap.due.is_none());
    });
}

#[gpui::test]
fn marks_stay_when_a_full_history_gets_narrow_and_when_the_panel_grows_under_a_program(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 5_000);
    term.update(cx, |t, _| {
        t.set_size(80, 24);
        (0..200).for_each(|n| t.feed(command(n, 40).as_bytes()));
        t.set_size(20, 24);
        assert!(t.marks.list.len() > 20, "those whose rows are still there: {}", t.marks.list.len());
        for mark in &t.marks.list {
            assert!(t.line_text(mark.prompt - t.marks.shift).unwrap().starts_with("$ cmd-"));
        }
        assert!(!t.scrollback_text().chars().any(|ch| ch as u32 >= FIRST_LABEL), "no label is left");
        let kept = t.marks.list.len();
        t.set_size(80, 24);
        t.feed(b"\x1b[?1049h\x1b[Hthe program");
        t.set_size(80, 40);
        t.feed(b"\x1b[?1049l");
        assert_eq!(t.marks.list.len(), kept);
        for mark in &t.marks.list {
            assert!(t.line_text(mark.prompt - t.marks.shift).unwrap().starts_with("$ cmd-"));
        }
    });
}

#[gpui::test]
fn no_letter_is_lost_in_a_full_history(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 300);
    term.update(cx, |t, _| {
        t.feed("fill\r\n".repeat(400).as_bytes());
        for block in 0..40 {
            // Each time the lines begin elsewhere, so the cuts are at other letters.
            let start = "x".repeat(block);
            let text: String = (0..200).map(|line| format!("{start} {line} ağaç dağa çıktı, öğle çağı\r\n")).collect();
            t.feed(text.as_bytes());
            let shown = t.scrollback_text();
            for (shown, printed) in shown.trim_end().lines().rev().zip(text.lines().rev()).take(200) {
                assert_eq!(shown, printed);
            }
        }
    });
}

#[test]
fn many_lost_labels_are_looked_for_in_one_go() {
    const LINES: i32 = 1_000;
    const COLUMNS: usize = 100;
    // The first 500 left at the top, and those that stayed are far below it; every third of them is in the middle of a row.
    let place = |at: usize| (at as i32, if at.is_multiple_of(3) { 7 } else { 0 });
    let mut read = 0;
    let places = labelled_places(1_000, 0..=LINES - 1, COLUMNS, |line, column| {
        read += 1;
        (line >= 500 && place(line as usize).1 == column).then_some(line as usize)
    });
    for (at, found) in places.into_iter().enumerate() {
        let (line, column) = place(at);
        assert_eq!(found, (at >= 500).then(|| GridPoint::new(Line(line), Column(column))), "{at}");
    }
    assert!(read <= 2 * LINES as usize * COLUMNS, "{read} cells for {LINES} rows");
}

#[gpui::test]
fn a_read_past_the_limit_uses_the_rows_that_left_again(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx, 10_000);
    term.update(cx, |t, _| {
        t.feed("fill\r\n".repeat(12_000).as_bytes());
        // The memory of a row says whether it is still the same one.
        let rows = |t: &TerminalView| {
            let grid = t.term.grid();
            (grid.topmost_line().0..=grid.bottommost_line().0).map(|line| &raw const grid[Line(line)][Column(0)]).collect::<std::collections::HashSet<_>>()
        };
        let mut known = rows(t);
        (0..20).for_each(|_| {
            t.feed("\r\n".repeat(500).as_bytes());
            known.extend(rows(t));
        });
        let before = known.len();
        for _ in 0..20 {
            t.feed("\r\n".repeat(2_000).as_bytes());
            known.extend(rows(t));
        }
        assert_eq!(known.len(), before, "no row was allocated");
    });
}
