//! Stepping through messages and commands. The bytes of the agent are what Claude Code 2.1.358 sent in its classic view, with
//! less text: its cursor rests in the input box, a message is drawn again from the box's upper edge.

use std::sync::Arc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};

use super::*;

fn setup(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "steps".into(), cx));
    cx.simulate_resize(size(px(640.), px(300.)));
    cx.update(|window, cx| term.read(cx).focus_handle.clone().focus(window));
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

fn state(state: &str) -> String {
    format!("\x1b]7501;state={state}:app=claude-code\x07")
}

const EDGE: &str = "--------------------";

/// The input box with `text` in it, one row per line of it; the cursor rests behind the text.
fn input(text: &str) -> String {
    format!("{EDGE}\r\n> {}\r\n{EDGE}\r\n  hints\r\n\x1b[3A\x1b[{}G", text.replace('\n', "\r\n  "), text.lines().last().unwrap_or("").len() + 3)
}

/// The person types `text` and presses Enter; the agent works on it, answers in `rows` rows and is done.
fn message(term: &Entity<TerminalView>, cx: &mut VisualTestContext, text: &str, rows: usize) {
    let up = |text: &str| format!("\x1b[{}A\r\x1b[J", text.lines().count().max(1));
    cx.simulate_keystrokes("h i");
    feed(term, cx, &(up("") + &input(text)));
    cx.simulate_keystrokes("enter");
    let answer: String = (1..=rows).map(|row| format!("{text:.5} answer {row}\r\n")).collect();
    let shown = text.replace('\n', "\r\n  ");
    feed(term, cx, &(state("working") + &up(text) + &format!("> {shown}\r\n\r\n{answer}\r\n") + &input("") + &state("done")));
}

fn agent(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &("\x1b]133;A\x07$ \x1b]133;B\x07claude\r\n\x1b]133;C\x07Welcome\r\n".to_string() + &state("idle") + &input("")));
    (term, cx)
}

fn rows(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Vec<String> {
    term.read_with(cx, |t, _| t.screen_text().lines().map(str::to_string).collect())
}

fn step(term: &Entity<TerminalView>, cx: &mut VisualTestContext, previous: bool) -> Vec<String> {
    term.update(cx, |t, cx| t.step(previous, cx));
    cx.run_until_parked();
    rows(term, cx)
}

fn controls(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<StepControls> {
    term.read_with(cx, |t, _| t.step_controls())
}

#[gpui::test]
fn the_messages_to_an_agent_are_stepped_through(cx: &mut TestAppContext) {
    let (term, cx) = agent(cx);
    message(&term, cx, "first", 40);
    message(&term, cx, "second\nof two lines", 40);
    message(&term, cx, "third", 40);
    let shows = |rows: &[String], text: &str| rows.iter().take(4).any(|row| row == text);
    for text in ["> third", "> second", "> first"] {
        let rows = step(&term, cx, true);
        assert!(shows(&rows, text), "{text}: {rows:?}");
    }
    assert!(step(&term, cx, true)[0].starts_with("$ claude"), "the command is a stop too");
    assert!(!term.read_with(cx, |t, _| t.can_step(true)));
    for text in ["> first", "> second", "> third"] {
        let rows = step(&term, cx, false);
        assert!(shows(&rows, text), "{text}: {rows:?}");
    }
    // They stay on their rows at another width.
    cx.simulate_resize(size(px(300.), px(300.)));
    cx.run_until_parked();
    step(&term, cx, false);
    assert_eq!(term.read_with(cx, |t, _| t.a11y_scroll().0), 0, "after the last one comes the end");
    assert!(!term.read_with(cx, |t, _| t.can_step(false)));
    let rows = step(&term, cx, true);
    assert!(shows(&rows, "> third"), "{rows:?}");
}

/// The command the agent runs in is pinned over the first row (terminal_sticky.rs).
#[gpui::test]
fn a_step_leaves_its_message_and_its_command_uncovered(cx: &mut TestAppContext) {
    let (term, cx) = agent(cx);
    let pinned = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| t.sticky_for_test());
    for above in [1, 2] {
        message(&term, cx, "before", 40);
        cx.simulate_keystrokes("h i enter");
        // The program draws what was sent this many rows above where it was typed.
        feed(&term, cx, &(state("working") + &format!("\x1b[{above}A\r\x1b[J> sent\r\n\r\n") + &"answer\r\n".repeat(40) + &input("") + &state("done")));
        let rows = step(&term, cx, true);
        let at = rows.iter().position(|row| row == "> sent").unwrap_or(usize::MAX);
        assert_eq!(pinned(cx).as_deref(), Some("$ claude"));
        assert!((1..5).contains(&at), "{above} above: row {at} of {rows:?}");
        term.update(cx, |t, cx| t.go_to_end(cx));
    }
    while term.read_with(cx, |t, _| t.can_step(true)) {
        step(&term, cx, true);
    }
    assert_eq!((rows(&term, cx)[0].as_str(), pinned(cx)), ("$ claude", None), "nothing is pinned over the command itself");
}

/// The first row below the command would be the one that the command is pinned over.
#[gpui::test]
fn a_message_right_below_its_command_is_seen_at_its_stop(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, "before\r\n\x1b]133;A\x07$ \x1b]133;B\x07claude\r\n\x1b]133;C\x07");
    term.update(cx, |t, _| {
        let line = t.live_top() + t.term.grid().cursor.point.line.0 as i64;
        t.marks.steps.messages.push_back(line);
    });
    feed(&term, cx, &("> hello\r\n".to_string() + &"answer\r\n".repeat(60)));
    let shown = step(&term, cx, true);
    assert_eq!(shown[..2], ["$ claude", "> hello"]);
    assert_eq!(term.read_with(cx, |t, _| t.sticky_for_test()), None);
}

#[gpui::test]
fn no_step_leads_to_an_erased_row(cx: &mut TestAppContext) {
    for (erase, left) in [("\x1b[2J\x1b[H", 1), ("\x1b[?2026h\x1b[2J\x1b[H\x1b[?2026l", 1), ("\x1bc", 0)] {
        let (term, cx) = agent(cx);
        message(&term, cx, "first", 40);
        message(&term, cx, "second", 2);
        let count = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| t.marks.steps.messages.len());
        assert_eq!(count(cx), 2);
        feed(&term, cx, erase);
        assert_eq!(count(cx), left, "{erase:?}");
        if left == 1 {
            let rows = step(&term, cx, true);
            assert!(rows.iter().take(4).any(|row| row == "> first"), "{erase:?}: {rows:?}");
        }
        // The next one is known again.
        step(&term, cx, false);
        feed(&term, cx, &input(""));
        message(&term, cx, "third", 40);
        let rows = step(&term, cx, true);
        assert!(rows.iter().take(4).any(|row| row == "> third"), "{erase:?}: {rows:?}");
    }
    // Before anything has left the screen a reset takes everything along too.
    let (term, cx) = setup(cx);
    feed(&term, cx, "\x1b]133;A\x07$ \x1b]133;B\x07reset\r\n\x1b]133;C\x07\x1bc");
    assert_eq!(term.read_with(cx, |t, _| (t.visible_marks_for_test(), t.can_step(true))), (Vec::new(), false));
}

#[gpui::test]
fn only_what_was_sent_is_a_message(cx: &mut TestAppContext) {
    let (term, cx) = agent(cx);
    let count = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| t.marks.steps.messages.len());
    feed(&term, cx, &(state("working") + &state("done")));
    assert_eq!(count(cx), 0, "it woke up by itself");
    cx.simulate_keystrokes("a escape");
    feed(&term, cx, &(state("working") + &state("done")));
    assert_eq!(count(cx), 0, "nothing was sent");
    message(&term, cx, "one", 3);
    assert_eq!(count(cx), 1);
    // A question is answered with Enter, and the work goes on.
    cx.simulate_keystrokes("enter");
    feed(&term, cx, &(state("working") + &state("blocked")));
    let asked = count(cx);
    cx.simulate_keystrokes("enter");
    feed(&term, cx, &state("working"));
    assert_eq!(count(cx), asked);
    // The shell again: a command is no message.
    feed(&term, cx, &(state("clear") + "\x1b]133;D;0\x07\r\n\x1b]133;A\x07$ \x1b]133;B\x07"));
    cx.simulate_keystrokes("c enter");
    feed(&term, cx, &("claude hi\r\n\x1b]133;C\x07".to_string() + &state("working")));
    assert_eq!(count(cx), asked);
}

#[gpui::test]
fn the_controls_count_new_lines_and_leave_the_keyboard_and_the_text_alone(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let command = |name: &str| format!("\x1b]133;A\x07$ \x1b]133;B\x07{name}\r\n\x1b]133;C\x07{}\x1b]133;D;0\x07", format!("{name}\r\n").repeat(40));
    feed(&term, cx, &(command("one") + &command("two")));
    assert_eq!(controls(&term, cx), None, "nothing in the way at the end");
    step(&term, cx, true);
    assert_eq!((controls(&term, cx), term.read_with(cx, |t, _| t.new_lines())), (Some(StepControls::Scrolled), 0));
    feed(&term, cx, &"new\r\n".repeat(7));
    assert_eq!(term.read_with(cx, |t, _| t.new_lines()), 7);
    // Clicks: the selection and the focus are the terminal's.
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        let at = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "terminal-step-up");
    assert_eq!(rows(&term, cx)[0], "$ one");
    click(cx, "terminal-step-down");
    assert_eq!(rows(&term, cx)[0], "$ two");
    click(cx, "terminal-to-end");
    assert_eq!((term.read_with(cx, |t, _| t.a11y_scroll().0), controls(&term, cx)), (0, None));
    assert_eq!(term.read_with(cx, |t, _| (t.selected_text(), t.new_lines())), (None, 0));
    assert!(cx.update(|window, cx| term.read(cx).focus_handle.is_focused(window)));
}

#[gpui::test]
fn at_the_end_one_control_shows_under_the_pointer_where_nothing_is_written(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &("\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07".to_string() + &"file\r\n".repeat(40)));
    cx.simulate_mouse_move(point(px(100.), px(100.)), None, Modifiers::none());
    assert_eq!(controls(&term, cx), Some(StepControls::AtEnd));
    let over = cx.debug_bounds("terminal-step-up").unwrap().center();
    cx.simulate_mouse_move(over, None, Modifiers::none());
    assert_eq!(controls(&term, cx), Some(StepControls::AtEnd), "it stays under the pointer");
    let columns = term.read_with(cx, |t, _| t.term.columns());
    feed(&term, cx, &format!("{}\r\n", "x".repeat(columns)));
    assert_eq!(controls(&term, cx), None, "never over text");
    feed(&term, cx, "\r\n\r\n\r\n");
    assert_eq!(controls(&term, cx), Some(StepControls::AtEnd));
    cx.simulate_keystrokes("a");
    assert_eq!(controls(&term, cx), None, "typing");
    cx.simulate_mouse_move(point(px(101.), px(100.)), None, Modifiers::none());
    feed(&term, cx, "\x1b[?1000h");
    assert_eq!(controls(&term, cx), None, "the program reads the mouse");
}

#[gpui::test]
fn a_full_screen_program_gets_the_end_key_only_if_it_has_one(cx: &mut TestAppContext) {
    let (term, cx) = agent(cx);
    // What is sent is held back until a shell has started.
    let sent = |cx: &mut VisualTestContext| {
        term.update(cx, |t, _| {
            t.starting = true;
            String::from_utf8(std::mem::take(&mut t.pending_input)).unwrap()
        })
    };
    let wheel = |cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollWheelEvent { position: point(px(50.), px(50.)), delta: gpui::ScrollDelta::Lines(point(0., 3.)), ..Default::default() });
        cx.run_until_parked();
    };
    feed(&term, cx, "\x1b[?1049h\x1b[?1000h\x1b[?1006h");
    assert_eq!(controls(&term, cx), None);
    assert!(step(&term, cx, true).iter().all(String::is_empty), "no history to step through");
    wheel(cx);
    assert_eq!(controls(&term, cx), Some(StepControls::ProgramEnd));
    sent(cx);
    let at = cx.debug_bounds("terminal-to-end").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(sent(cx), "\x1b[1;5F", "the key, and no click");
    assert_eq!(controls(&term, cx), None);
    cx.dispatch_action(TermScrollToBottom);
    assert_eq!(sent(cx), "\x1b[1;5F");
    // Another program: Ctrl+End could mean anything.
    feed(&term, cx, &("\x1b[?1049l".to_string() + &state("clear") + "\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07vim\r\n\x1b]133;C\x07\x1b[?1049h"));
    wheel(cx);
    assert_eq!(controls(&term, cx), None);
    sent(cx);
    cx.dispatch_action(TermScrollToBottom);
    assert_eq!(sent(cx), "");
}

#[gpui::test]
fn a_long_link_gives_way_to_the_controls(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    cx.simulate_resize(size(px(300.), px(300.)));
    let link = format!("\x1b]8;;https://example.com/{}\x07here\x1b]8;;\x07\r\n", "long/".repeat(40));
    feed(&term, cx, &("\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07".to_string() + &link.repeat(60)));
    step(&term, cx, true);
    cx.simulate_mouse_move(point(px(PAD_X + 4.), px(PAD_Y + 60.)), None, Modifiers::none());
    cx.run_until_parked();
    let (link, steps) = (cx.debug_bounds("terminal-link").unwrap(), cx.debug_bounds("terminal-steps").unwrap());
    assert!(link.size.width > px(100.) && link.right() < steps.left(), "{link:?} {steps:?}");
    assert!(steps.right() < px(300.), "{steps:?}");
}

#[gpui::test]
fn a_tooltip_names_the_shortcut_of_its_command(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx);
    let tip = |cx: &mut VisualTestContext| cx.update(|_, cx| overlays::tip("Up", &TermPrevCommand, cx).to_string());
    cx.update(|_, cx| cx.clear_key_bindings());
    assert_eq!(tip(cx), "Up", "no key, no brackets");
    cx.update(|_, cx| cx.bind_keys([gpui::KeyBinding::new("alt-up", TermPrevCommand, Some("Terminal"))]));
    let keys = crate::commands::format_keystroke(&gpui::Keystroke::parse("alt-up").unwrap());
    assert_eq!(tip(cx), format!("Up ({keys})"));
}

#[gpui::test]
fn the_tooltip_of_a_step_leaves_the_buttons_free(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (term, cx) = setup(cx);
    cx.update(|_, cx| cx.clear_key_bindings());
    feed(&term, cx, &("\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07".to_string() + &"file\r\n".repeat(40)));
    step(&term, cx, true);
    for (button, tip) in [("terminal-step-up", "tooltip:Go to Previous Command or Message"), ("terminal-to-end", "tooltip:Scroll to Bottom")] {
        let at = cx.debug_bounds(button).unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        let (tip, group) = (cx.debug_bounds(tip).expect(tip), cx.debug_bounds("terminal-steps").unwrap());
        assert!(tip.bottom() <= group.top() && tip.right() <= px(640.), "{tip:?} {group:?}");
    }
}

#[gpui::test]
fn a_very_narrow_terminal_keeps_the_way_to_the_bottom(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    cx.simulate_resize(size(px(110.), px(300.)));
    feed(&term, cx, &("\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07".to_string() + &"file\r\n".repeat(40)));
    step(&term, cx, true);
    feed(&term, cx, &"new\r\n".repeat(1234));
    let end = cx.debug_bounds("terminal-to-end").unwrap();
    assert!(end.left() >= px(0.) && end.right() <= px(110.), "{end:?}");
    assert!(cx.debug_bounds("terminal-step-up").is_none());
}
