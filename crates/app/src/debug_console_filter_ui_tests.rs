//! The Debug Console's filter: it narrows the lines shown, says how many match, and leaves the expression field, its
//! history and completion alone.

use accesskit::{Node, NodeId, Role};
use gpui::{Entity, VisualTestContext, px, size};

use super::*;
use crate::qa_workbench_tests::setup;

fn console(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> (Vec<String>, Option<String>) {
    let nodes: Vec<(NodeId, Node)> = wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx)).to_tree().nodes;
    let log = nodes.iter().find(|(_, n)| n.role() == Role::Log).map(|(_, n)| n.clone()).expect("the console's log is in the tree");
    let lines = log.value().unwrap_or_default().lines().map(str::to_string).collect();
    (lines, log.description().map(str::to_string))
}

fn filter_field(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<crate::input::TextField> {
    wb.read_with(cx, |wb, _| wb.dbg.console_filter.clone()).expect("the console has a filter field")
}

fn set_filter(wb: &Entity<Workbench>, text: &str, cx: &mut VisualTestContext) {
    let field = filter_field(wb, cx);
    field.update(cx, |f, cx| f.set_text(text, cx));
    cx.run_until_parked();
}

fn run(wb: &Entity<Workbench>, command: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

fn session_with_lines(cx: &mut gpui::TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    cx.simulate_resize(size(px(1280.), px(800.)));
    wb.update(cx, |wb, cx| {
        wb.push_paused_session_for_test("fixture", cx);
        for (category, line) in [("stdout", "connected to İSTANBUL"), ("stderr", "warning: slow disk"), ("stdout", "istanbul again"), ("console", "Ankara")] {
            wb.push_console_line_for_test(category, line);
        }
        wb.chrome.panel_open = true;
        wb.chrome.bottom = Bottom::Debug;
        cx.notify();
    });
    cx.run_until_parked();
    (wb, cx)
}

/// Text in the filter shows only the lines holding it (case and Turkish dotted/dotless i ignored), with a count;
/// emptying it shows every line again.
#[gpui::test]
fn the_console_filter_narrows_the_lines_and_counts_them(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = session_with_lines(cx);
    assert_eq!(console(&wb, cx), (vec!["connected to İSTANBUL".into(), "warning: slow disk".into(), "istanbul again".into(), "Ankara".into()], None));
    set_filter(&wb, "Istanbul", cx);
    assert_eq!(console(&wb, cx), (vec!["connected to İSTANBUL".into(), "istanbul again".into()], Some("2 of 4 lines".into())));
    set_filter(&wb, "nothing like this", cx);
    assert_eq!(console(&wb, cx), (Vec::new(), Some("0 of 4 lines".into())));
    set_filter(&wb, "  ", cx);
    assert_eq!(console(&wb, cx).0.len(), 4, "blank text filters nothing");
}

/// Escape in the filter empties it.
#[gpui::test]
fn escape_in_the_console_filter_clears_it(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = session_with_lines(cx);
    set_filter(&wb, "ankara", cx);
    assert_eq!(console(&wb, cx).0, ["Ankara"]);
    let field = filter_field(&wb, cx);
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "");
    assert_eq!(console(&wb, cx).0.len(), 4);
}

/// The filter is not the expression field: ↑ / ↓ still bring back earlier inputs, and the filter keeps its text.
#[gpui::test]
fn the_console_filter_leaves_the_input_history_alone(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = session_with_lines(cx);
    set_filter(&wb, "disk", cx);
    wb.update(cx, |wb, cx| {
        wb.dbg.history = vec!["1 + 1".into(), "point.x".into()];
        wb.console_history(true, cx);
    });
    assert_eq!(wb.read_with(cx, |wb, cx| wb.console_input_for_test(cx)), "point.x");
    wb.update(cx, |wb, cx| wb.console_history(true, cx));
    assert_eq!(wb.read_with(cx, |wb, cx| wb.console_input_for_test(cx)), "1 + 1");
    assert_eq!(filter_field(&wb, cx).read_with(cx, |f, _| f.text().to_string()), "disk");
    assert_eq!(console(&wb, cx).0, ["warning: slow disk"]);
}

/// From the expression field: ↑ brings back the last input while the filter holds text, and Cmd/Ctrl+F moves to the
/// filter. "Debug: Filter Console" does the same from anywhere.
#[gpui::test]
fn the_console_keys_reach_the_history_and_the_filter(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = session_with_lines(cx);
    set_filter(&wb, "disk", cx);
    let input = wb.read_with(cx, |wb, _| wb.dbg.cur().map(|d| d.input.clone())).expect("a session");
    wb.update(cx, |wb, _| wb.dbg.history = vec!["1 + 1".into(), "point.x".into()]);
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(input.read(cx), cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.console_input_for_test(cx)), "point.x");
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    let field = filter_field(&wb, cx);
    assert!(cx.update(|window, cx| gpui::Focusable::focus_handle(field.read(cx), cx).is_focused(window)), "the filter has the keyboard");
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "disk");

    // From elsewhere in the window, with the panel closed.
    wb.update_in(cx, |wb, window, cx| {
        wb.chrome.panel_open = false;
        window.focus(&gpui::Focusable::focus_handle(wb, cx));
        cx.notify();
    });
    run(&wb, "Debug: Filter Console", cx);
    assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_open && wb.chrome.bottom == Bottom::Debug), "the console is shown");
    assert!(cx.update(|window, cx| gpui::Focusable::focus_handle(field.read(cx), cx).is_focused(window)));
}

/// Without a debug session there is nothing to filter: the command says how to start one.
#[gpui::test]
fn filter_console_without_a_session_explains(cx: &mut gpui::TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    run(&wb, "Debug: Filter Console", cx);
    assert_eq!(wb.read_with(cx, |wb, _| wb.notice_for_test()).unwrap_or_default().1, "No debug session. F5 starts one.");
    assert!(wb.read_with(cx, |wb, _| wb.dbg.console_filter.is_none()));
}

/// Assistive technology reads the filter field inside the console's group and can type into it and focus it.
#[gpui::test]
fn the_console_filter_is_in_the_accessibility_tree(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = session_with_lines(cx);
    let snap = wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx));
    let nodes = snap.to_tree().nodes;
    let (group, _) = nodes.iter().find(|(_, n)| n.role() == Role::Group && n.label() == Some("Debug Console")).cloned().expect("the console group");
    let (filter, node) = nodes.iter().find(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Filter console")).cloned().expect("the filter field");
    assert!(nodes.iter().find(|(id, _)| *id == group).unwrap().1.children().contains(&filter), "the field is in the console's group");
    assert_eq!(nodes.iter().filter(|(_, n)| n.role() == Role::Group && n.label() == Some("Debug Console")).count(), 1, "one Debug Console group");
    assert_eq!(node.value(), Some(""));
    let req = |action, data| accesskit::ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node: filter, data };
    wb.update_in(cx, |wb, window, cx| {
        wb.a11y_action_for_test(&req(accesskit::Action::SetValue, Some(accesskit::ActionData::Value("ankara".into()))), &snap, window, cx)
    });
    cx.run_until_parked();
    assert_eq!(console(&wb, cx), (vec!["Ankara".into()], Some("1 of 4 lines".into())));
    let snap = wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx));
    wb.update_in(cx, |wb, window, cx| wb.a11y_action_for_test(&req(accesskit::Action::Focus, None), &snap, window, cx));
    cx.run_until_parked();
    let field = filter_field(&wb, cx);
    assert!(cx.update(|window, cx| gpui::Focusable::focus_handle(field.read(cx), cx).is_focused(window)));
}

/// A console long enough to scroll, drawn.
fn long_session(cx: &mut gpui::TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (wb, cx) = session_with_lines(cx);
    wb.update(cx, |wb, cx| {
        for n in 0..200 {
            wb.push_console_line_for_test("stdout", &format!("line {n}"));
        }
        cx.notify();
    });
    cx.run_until_parked();
    (wb, cx)
}

/// Draws the window again (a scroll request applies on the next paint) and gives the console's offset and its most.
fn scroll(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> (gpui::Pixels, gpui::Pixels) {
    wb.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    wb.read_with(cx, |wb, _| (wb.dbg.console_scroll.offset().y, wb.dbg.console_scroll.max_offset().height))
}

fn escape_filter(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let field = filter_field(wb, cx);
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "");
}

/// At the last line before filtering, the console is back at the last line once Escape empties the filter.
#[gpui::test]
fn clearing_the_filter_keeps_the_console_at_its_last_line(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = long_session(cx);
    wb.read_with(cx, |wb, _| wb.dbg.console_scroll.scroll_to_bottom());
    let (offset, most) = scroll(&wb, cx);
    assert!(most > px(0.), "the console scrolls");
    assert_eq!(offset, -most, "at the last line before filtering");
    for text in ["line 1", "line 19"] {
        set_filter(&wb, text, cx);
    }
    escape_filter(&wb, cx);
    let (offset, most) = scroll(&wb, cx);
    assert_eq!(offset, -most, "still at the last line");
}

/// Scrolled up before filtering, the console comes back to the same place once the filter is emptied.
#[gpui::test]
fn clearing_the_filter_keeps_a_scrolled_console_where_it_was(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = long_session(cx);
    wb.read_with(cx, |wb, _| wb.dbg.console_scroll.set_offset(gpui::point(px(0.), px(-300.))));
    let (offset, most) = scroll(&wb, cx);
    assert!(most > px(600.), "the console scrolls well past the place");
    assert_eq!(offset, px(-300.));
    set_filter(&wb, "line 7", cx);
    escape_filter(&wb, cx);
    assert_eq!(scroll(&wb, cx).0, px(-300.), "where it was");
}
