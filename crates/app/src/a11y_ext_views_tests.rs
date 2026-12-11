use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::ext_views_tests::{column, open, render, setup, text};

const VIEW: &str = "you.probe.board";

fn snapshot(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Snapshot {
    wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx))
}

fn dispatch(wb: &Entity<Workbench>, cx: &mut VisualTestContext, snap: &Snapshot, node: NodeId, action: Action, data: Option<ActionData>) {
    let req = ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node: node, data };
    wb.update_in(cx, |wb, window, cx| wb.a11y_action_for_test(&req, snap, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn extension_text_set_value_preserves_caret_and_debounces(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-set-value", true);
    open(&wb, cx, VIEW);
    let view = |disabled| {
        column([
            ext_ui::Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: "SELECT 1".into(), disabled }).key("sql"),
            ext_ui::Node::new(Element::TextInput {
                label: "Host name".into(),
                placeholder: String::new(),
                value: "localhost".into(),
                multiline: false,
                disabled: false,
                hint: None,
            })
            .key("host"),
        ])
    };
    render(&wb, cx, VIEW, &view(false));
    let initial = snapshot(&wb, cx);
    let tree = initial.to_tree();
    let (sql, sql_node) = tree.nodes.iter().find(|(_, n)| n.role() == Role::MultilineTextInput && n.label() == Some("SQL statement")).unwrap();
    let (host, host_node) = tree.nodes.iter().find(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Host name")).unwrap();
    assert_eq!(sql_node.value(), Some("SELECT 1"));
    assert_eq!(host_node.value(), Some("localhost"));
    assert!(sql_node.supports_action(Action::SetValue) && host_node.supports_action(Action::SetValue));

    dispatch(&wb, cx, &initial, *sql, Action::Focus, None);
    cx.simulate_keystrokes("home right");
    dispatch(&wb, cx, &initial, *sql, Action::SetValue, Some(ActionData::Value("SELECT 2".into())));
    dispatch(&wb, cx, &initial, *sql, Action::SetValue, Some(ActionData::Value("éSELECT 3\r\n\tWHERE true".into())));
    cx.simulate_keystrokes("x");
    dispatch(&wb, cx, &initial, *host, Action::SetValue, Some(ActionData::Value("remote\nname".into())));

    let edited = "éxSELECT 3\n\tWHERE true";
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(VIEW, &["sql"])).as_deref(), Some(edited));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(VIEW, &["host"])).as_deref(), Some("remote name"));
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).is_empty());
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    let mut events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    events.sort();
    let expected = |path: &str, text: &str| serde_json::json!({"change":{"path":[path],"value":{"text":text}}}).to_string();
    assert_eq!(events, [expected("host", "remote name"), expected("sql", edited)]);

    render(&wb, cx, VIEW, &view(true));
    let disabled = snapshot(&wb, cx);
    let tree = disabled.to_tree();
    let sql_node = tree.nodes.iter().find(|(id, _)| id == sql).map(|(_, n)| n).unwrap();
    assert!(sql_node.is_disabled());
    assert!(!sql_node.supports_action(Action::Focus) && !sql_node.supports_action(Action::SetValue));
    assert_eq!(sql_node.value(), Some(edited));
    dispatch(&wb, cx, &initial, *sql, Action::SetValue, Some(ActionData::Value("stale value".into())));
    dispatch(&wb, cx, &disabled, *sql, Action::SetValue, Some(ActionData::Value("disabled value".into())));
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(VIEW, &["sql"])).as_deref(), Some(edited));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).len(), 2);
}

#[gpui::test]
fn accessible_table_row_click_toggles_many_and_replaces_one(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-row-selection", true);
    open(&wb, cx, VIEW);
    let table = |key, selection, rows: [(&str, &str); 2]| {
        ext_ui::Node::new(Element::Table { label: format!("{key} table"), columns: vec!["Item".into()], selection, row_actions: Vec::new() })
            .key(key)
            .children(rows.map(|(key, label)| ext_ui::Node::new(Element::Row { gap: ext_ui::Space(0), pad: ext_ui::Space(0) }).key(key).child(text(label))))
    };
    let many = table("many", ext_ui::Selection::Many, [("a", "Many A"), ("b", "Many B")]);
    let one = table("one", ext_ui::Selection::One, [("a", "One A"), ("b", "One B")]);
    render(&wb, cx, VIEW, &column([many, one]));

    let initial = snapshot(&wb, cx);
    let tree = initial.to_tree();
    for (label, expected) in [("many table", true), ("one table", false)] {
        let (_, table) = tree.nodes.iter().find(|(_, node)| node.role() == Role::Table && node.label() == Some(label)).unwrap();
        assert_eq!(table.is_multiselectable(), expected);
    }
    let find = |label| {
        let (id, node) = tree.nodes.iter().find(|(_, node)| node.role() == Role::Row && node.label() == Some(label)).unwrap();
        assert!(node.supports_action(Action::Click));
        *id
    };
    let many_a = find("Many A");
    let many_b = find("Many B");
    let one_a = find("One A");
    let one_b = find("One B");
    dispatch(&wb, cx, &initial, many_a, Action::Focus, None);
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).is_empty());
    for id in [many_a, many_b, many_a, one_a, one_b, one_b] {
        dispatch(&wb, cx, &initial, id, Action::Click, None);
    }
    assert_eq!(
        wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()),
        [
            r#"{"select":{"path":["many"],"rows":["a"]}}"#,
            r#"{"select":{"path":["many"],"rows":["a","b"]}}"#,
            r#"{"select":{"path":["many"],"rows":["b"]}}"#,
            r#"{"select":{"path":["one"],"rows":["a"]}}"#,
            r#"{"select":{"path":["one"],"rows":["b"]}}"#,
        ]
    );
    let tree = snapshot(&wb, cx).to_tree();
    for (id, expected) in [(many_a, false), (many_b, true), (one_a, false), (one_b, true)] {
        let (_, row) = tree.nodes.iter().find(|(key, _)| *key == id).unwrap();
        assert_eq!(row.is_selected(), Some(expected));
    }
}
