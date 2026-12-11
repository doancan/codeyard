//! Extension tables as desktop tables: copying the selected rows as text, Cmd/Ctrl+A, Shift+click and the row actions'
//! menu (a right click, Shift+F10).

use ext_ui::{Choice, Element, IconName, Node, Selection, Space, Tone};
use gpui::{ClipboardItem, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

use super::table_tsv;
use crate::ext_views_tests::{EDITOR, button, column, open, render, setup, text};
use crate::workbench::Workbench;

fn row(key: &str, cells: impl IntoIterator<Item = Node>) -> Node {
    Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key(key).children(cells)
}

fn grid(selection: Selection, actions: &[(&str, &str)], rows: impl IntoIterator<Item = Node>) -> Node {
    let row_actions = actions.iter().map(|(key, label)| Choice { key: (*key).into(), label: (*label).into() }).collect();
    Node::new(Element::Table { label: "Results".into(), columns: vec!["Id".into(), "Name".into()], selection, row_actions }).key("grid").children(rows)
}

/// Rows keyed by their id, in this order: `9` before `10`, so key order and display order differ.
fn people() -> Vec<Node> {
    [("9", "alpha"), ("10", "beta"), ("11", "gamma"), ("12", "delta")].map(|(id, name)| row(id, [text(id), text(name)])).into()
}

fn events(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |wb, _| wb.ext_view_events_for_test())
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// The centre of the first cell of row `ix` of the table drawn at slot `r.0`.
fn row_at(cx: &mut VisualTestContext, ix: usize) -> gpui::Point<gpui::Pixels> {
    cx.debug_bounds(Box::leak(format!("ext-view-0:r.0:cell:{ix}:0").into_boxed_str())).expect("row is drawn").center()
}

fn secondary() -> Modifiers {
    Modifiers { platform: cfg!(target_os = "macos"), control: !cfg!(target_os = "macos"), ..Default::default() }
}

fn right_click(cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn focused(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<String> {
    wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window))
}

#[test]
fn table_tsv_quotes_tabs_newlines_and_quotes() {
    let columns = ["Tab".to_string(), "Line".into(), "Quote".into()];
    assert_eq!(table_tsv(&columns, &[vec!["a\tb".into(), "x\ny".into(), "say \"hi\"".into()]]), "Tab\tLine\tQuote\n\"a\tb\"\t\"x\ny\"\t\"say \"\"hi\"\"\"");
    // Plain cells are copied as they are, a carriage return is quoted too, and a long value is not cut.
    let long = "x".repeat(10_000);
    assert_eq!(
        table_tsv(&["A".into(), "B".into()], &[vec!["NULL".into(), "a\r".into()], vec![long.clone(), String::new()]]),
        format!("A\tB\nNULL\t\"a\r\"\n{long}\t")
    );
}

#[gpui::test]
fn cmd_c_copies_selected_rows_with_a_header(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-copy", true);
    open(&wb, cx, EDITOR);
    let mut rows = people();
    // A cell that is an icon and texts copies the texts alone, concatenated.
    rows[3] = row(
        "12",
        [text("12"), row("name", [Node::new(Element::Icon { icon: IconName("key".into()), tone: Tone::Muted, label: None }), text("delta"), text("(pk)")])],
    );
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[], rows), button("after", "Next")]));

    // Nothing selected: Cmd+C leaves the clipboard alone.
    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx).as_deref(), Some("before"));

    let second = row_at(cx, 1);
    cx.simulate_click(second, Modifiers::none());
    let fourth = row_at(cx, 3);
    cx.simulate_click(fourth, secondary());
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"select":{"path":["grid"],"rows":["10","12"]}}"#));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx).as_deref(), Some("Id\tName\n10\tbeta\n12\tdelta(pk)"), "rows in the order the table shows them");

    // Not while another control has the keyboard.
    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(&wb, cx).as_deref(), Some("after"));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx).as_deref(), Some("before"));
}

#[gpui::test]
fn a_single_select_table_copies_its_one_selected_row(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-copy-one", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([grid(Selection::One, &[], people())]));
    let third = row_at(cx, 2);
    cx.simulate_click(third, Modifiers::none());
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx).as_deref(), Some("Id\tName\n11\tgamma"));
}

#[gpui::test]
fn cmd_a_selects_every_row_and_sends_one_select_event(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-select-all", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[], people())]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(events(&wb, cx), [r#"{"select":{"path":["grid"],"rows":["10","11","12","9"]}}"#]);
    // Everything is already selected: no second event.
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(events(&wb, cx).len(), 1);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx).as_deref(), Some("Id\tName\n9\talpha\n10\tbeta\n11\tgamma\n12\tdelta"));

    // A single-select table does not take Cmd+A.
    render(&wb, cx, EDITOR, &column([grid(Selection::One, &[], people())]));
    let before = events(&wb, cx).len();
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(events(&wb, cx).len(), before);
}

#[gpui::test]
fn shift_click_extends_the_selection(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-shift-click", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[], people())]));
    let shift = Modifiers { shift: true, ..Default::default() };
    let second = row_at(cx, 1);
    cx.simulate_click(second, Modifiers::none());
    let fourth = row_at(cx, 3);
    cx.simulate_click(fourth, shift);
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"select":{"path":["grid"],"rows":["10","11","12"]}}"#));
    // The anchor stays on the row clicked plainly.
    let first = row_at(cx, 0);
    cx.simulate_click(first, shift);
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"select":{"path":["grid"],"rows":["10","9"]}}"#));
    assert_eq!(events(&wb, cx).len(), 3, "one select event per click");
    // Cmd+click still toggles one row.
    cx.simulate_click(fourth, secondary());
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"select":{"path":["grid"],"rows":["10","12","9"]}}"#));
}

#[gpui::test]
fn right_click_selects_the_row_and_shows_its_actions_then_sends_row_action(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-row-actions", true);
    open(&wb, cx, EDITOR);
    let rows = ["5", "7", "9"].map(|id| row(id, [text(id), text("x")]));
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[("inspect", "Inspect"), ("drop", "Drop Rows")], rows)]));
    let first = row_at(cx, 0);
    cx.simulate_click(first, Modifiers::none());

    // A row outside the selection becomes the selection.
    let second = row_at(cx, 1);
    right_click(cx, second);
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"select":{"path":["grid"],"rows":["7"]}}"#));
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), Some(vec!["Inspect".to_string(), "Drop Rows".to_string()]));
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Inspect", cx));
    cx.run_until_parked();
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"row-action":{"path":["grid"],"action":"inspect","rows":["7"]}}"#));
    assert_eq!(focused(&wb, cx).as_deref(), Some("grid"), "the keyboard is back on the table");

    // A row inside the selection keeps it: the action is for every selected row.
    let third = row_at(cx, 2);
    cx.simulate_click(third, secondary());
    let before = events(&wb, cx).len();
    right_click(cx, third);
    assert_eq!(events(&wb, cx).len(), before, "the selection is kept");
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Drop Rows", cx));
    cx.run_until_parked();
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"row-action":{"path":["grid"],"action":"drop","rows":["7","9"]}}"#));

    // From the keyboard: Shift+F10 opens the same menu for the keyboard row.
    cx.simulate_keystrokes("up up shift-f10");
    let first_row = cx.debug_bounds("ext-view-0:r.0:row0").expect("first row is drawn");
    let at = wb.read_with(cx, |wb, _| wb.menu_position_for_test()).expect("menu is open");
    assert!((at.y - first_row.bottom()).abs() <= gpui::px(2.) && first_row.left() <= at.x && at.x <= first_row.right(), "{at:?} is under {first_row:?}");
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), Some(vec!["Inspect".to_string(), "Drop Rows".to_string()]));
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"select":{"path":["grid"],"rows":["5"]}}"#));
    cx.simulate_keystrokes("down enter");
    assert_eq!(events(&wb, cx).last().map(String::as_str), Some(r#"{"row-action":{"path":["grid"],"action":"inspect","rows":["5"]}}"#));
    assert_eq!(focused(&wb, cx).as_deref(), Some("grid"));
}

#[gpui::test]
fn a_table_without_row_actions_has_no_menu(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-no-row-actions", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[], people())]));
    let second = row_at(cx, 1);
    right_click(cx, second);
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), None);
    assert!(events(&wb, cx).is_empty(), "a right click neither selects nor acts");
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("shift-f10");
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), None);
}

/// The Shift+click anchor is forgotten when its row or its table leaves the tree, and a select's remembered bounds when
/// the select does, so neither grows with every re-keyed table.
#[gpui::test]
fn anchors_and_select_bounds_go_with_their_elements(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "table-kept", true);
    open(&wb, cx, EDITOR);
    let select = Node::new(Element::Select {
        label: "Mode".into(),
        options: vec![Choice { key: "a".into(), label: "A".into() }],
        selected: Some("a".into()),
        disabled: false,
        hint: None,
    })
    .key("mode");
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[], people()), select]));
    let second = row_at(cx, 1);
    cx.simulate_click(second, Modifiers::none());
    let kept = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_kept_for_test(EDITOR));
    assert_eq!(kept(cx), (vec!["grid".to_string()], vec!["mode".to_string()]));
    // The anchor row ("10") is gone: the anchor goes; the select is gone: its bounds go.
    let rest: Vec<Node> = people().into_iter().filter(|r| r.key.as_ref().map(|k| k.as_str()) != Some("10")).collect();
    render(&wb, cx, EDITOR, &column([grid(Selection::Many, &[], rest)]));
    assert_eq!(kept(cx), (Vec::new(), Vec::new()));
    // A plain click anchors again; the table leaving takes its anchor along.
    let first = row_at(cx, 0);
    cx.simulate_click(first, Modifiers::none());
    assert_eq!(kept(cx).0, ["grid"]);
    render(&wb, cx, EDITOR, &column([text("empty")]));
    assert_eq!(kept(cx).0, Vec::<String>::new());
}
