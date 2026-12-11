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

fn hinted(disabled: bool) -> ext_ui::Node {
    let hint = |what: &str| Some(format!("{what} {}", if disabled { "is off" } else { "is on" }));
    column([
        ext_ui::Node::new(Element::Button { label: "Run".into(), icon: None, tone: ext_ui::Tone::Accent, disabled, hint: hint("Run"), selected: false })
            .key("run"),
        ext_ui::Node::new(Element::TextInput {
            label: "Host".into(),
            placeholder: "localhost".into(),
            value: String::new(),
            multiline: false,
            disabled,
            hint: hint("Host"),
        })
        .key("host"),
        ext_ui::Node::new(Element::Checkbox { label: "Safe".into(), checked: false, disabled, hint: hint("Safe") }).key("safe"),
        ext_ui::Node::new(Element::Select {
            label: "Region".into(),
            options: vec![ext_ui::Choice { key: "fra".into(), label: "Frankfurt".into() }],
            selected: None,
            disabled,
            hint: hint("Region"),
        })
        .key("region"),
    ])
}

/// Hovering a control shows its hint, and a screen reader hears it as the description: whether or not it is disabled.
#[gpui::test]
fn a_hint_is_the_tooltip_and_the_accessible_description(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-hint", true);
    open(&wb, cx, VIEW);
    for disabled in [false, true] {
        render(&wb, cx, VIEW, &hinted(disabled));
        let state = if disabled { "is off" } else { "is on" };
        let tree = snapshot(&wb, cx).to_tree();
        for (role, label) in [(Role::Button, "Run"), (Role::TextInput, "Host"), (Role::CheckBox, "Safe"), (Role::ComboBox, "Region")] {
            let (_, node) = tree.nodes.iter().find(|(_, n)| n.role() == role && n.label() == Some(label)).unwrap_or_else(|| panic!("{label}"));
            assert_eq!(node.description(), Some(format!("{label} {state}").as_str()), "{label}, disabled: {disabled}");
            assert_eq!(node.is_disabled(), disabled);
        }
        for (control, tip) in
            [("button:run", "tooltip:Run"), ("text-input:host", "tooltip:Host"), ("checkbox:safe", "tooltip:Safe"), ("select:region", "tooltip:Region")]
        {
            let bounds = (0..3)
                .find_map(|tag| cx.debug_bounds(Box::leak(format!("ext-view-{tag}:{control}").into_boxed_str())))
                .unwrap_or_else(|| panic!("{control} is drawn"));
            cx.simulate_mouse_move(gpui::point(gpui::px(0.), gpui::px(0.)), None, gpui::Modifiers::none());
            cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::none());
            cx.executor().advance_clock(Duration::from_millis(800));
            cx.run_until_parked();
            let tip: &'static str = Box::leak(format!("{tip} {state}").into_boxed_str());
            assert!(cx.debug_bounds(tip).is_some(), "hovering {control} shows “{tip}”, disabled: {disabled}");
        }
    }
}

#[gpui::test]
fn a_selected_button_is_exposed_as_selected(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-selected", true);
    open(&wb, cx, VIEW);
    let toggle = |key: &str, selected| {
        ext_ui::Node::new(Element::Button { label: key.into(), icon: None, tone: ext_ui::Tone::Neutral, disabled: false, hint: None, selected }).key(key)
    };
    render(&wb, cx, VIEW, &column([toggle("Wrap", true), toggle("Plain", false)]));
    let tree = snapshot(&wb, cx).to_tree();
    let button = |label| tree.nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some(label)).map(|(_, n)| n.clone()).unwrap();
    assert_eq!(button("Wrap").is_selected(), Some(true));
    assert_ne!(button("Plain").is_selected(), Some(true));
}

#[gpui::test]
fn a_table_row_with_row_actions_opens_them_from_the_tree(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-row-actions", true);
    open(&wb, cx, VIEW);
    let table = |actions: Vec<ext_ui::Choice>| {
        ext_ui::Node::new(Element::Table { label: "Results".into(), columns: vec!["Item".into()], selection: ext_ui::Selection::Many, row_actions: actions })
            .key("grid")
            .children(
                ["a", "b"]
                    .map(|key| ext_ui::Node::new(Element::Row { gap: ext_ui::Space(0), pad: ext_ui::Space(0) }).key(key).child(text(&format!("Row {key}")))),
            )
    };
    render(&wb, cx, VIEW, &column([table(vec![ext_ui::Choice { key: "inspect".into(), label: "Inspect".into() }])]));
    let snap = snapshot(&wb, cx);
    let tree = snap.to_tree();
    let (row_b, row) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Row && n.label() == Some("Row b")).unwrap();
    assert!(row.supports_action(Action::ShowContextMenu));
    let (more, button) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Button && n.label() == Some("More Actions…") && n.description() == Some("Row b"))
        .expect("each row has a More Actions… button");
    assert_eq!(button.has_popup(), Some(accesskit::HasPopup::Menu));
    assert!(row.children().contains(more));

    dispatch(&wb, cx, &snap, *more, Action::Click, None);
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), Some(vec!["Inspect".to_string()]));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()), [r#"{"select":{"path":["grid"],"rows":["b"]}}"#]);
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Inspect", cx));
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    dispatch(&wb, cx, &snap, *row_b, Action::ShowContextMenu, None);
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), Some(vec!["Inspect".to_string()]));
    wb.update_in(cx, |wb, window, cx| wb.close_menu_for_test(window, cx));

    // Without row actions: neither the action nor the button.
    render(&wb, cx, VIEW, &column([table(Vec::new())]));
    let tree = snapshot(&wb, cx).to_tree();
    assert!(!tree.nodes.iter().any(|(_, n)| n.label() == Some("More Actions…")));
    assert!(tree.nodes.iter().filter(|(_, n)| n.role() == Role::Row).all(|(_, n)| !n.supports_action(Action::ShowContextMenu)));
}

#[gpui::test]
fn a_table_exposes_its_column_headers_and_counts(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-table-headers", true);
    open(&wb, cx, VIEW);
    let table = ext_ui::Node::new(Element::Table {
        label: "Results".into(),
        columns: vec!["Name".into(), "Size".into()],
        selection: ext_ui::Selection::Many,
        row_actions: vec![ext_ui::Choice { key: "inspect".into(), label: "Inspect".into() }],
    })
    .key("grid")
    .children(["a", "b", "c"].map(|key| {
        ext_ui::Node::new(Element::Row { gap: ext_ui::Space(0), pad: ext_ui::Space(0) })
            .key(key)
            .child(text(&format!("name {key}")))
            .child(text(&format!("size {key}")))
    }));
    render(&wb, cx, VIEW, &column([table]));
    let tree = snapshot(&wb, cx).to_tree();
    let (_, grid) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Table).unwrap();
    assert_eq!((grid.row_count(), grid.column_count()), (Some(4), Some(2)));
    let headers: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::ColumnHeader).collect();
    assert_eq!(headers.iter().map(|(_, n)| (n.label(), n.column_index())).collect::<Vec<_>>(), [(Some("Name"), Some(0)), (Some("Size"), Some(1))]);
    let cell = |label| tree.nodes.iter().find(|(_, n)| n.role() == Role::Cell && n.label() == Some(label)).map(|(_, n)| n.clone()).unwrap();
    for (label, row, column) in [("name a", 1, 0), ("size b", 2, 1), ("size c", 3, 1)] {
        let c = cell(label);
        assert_eq!((c.row_index(), c.column_index()), (Some(row), Some(column)), "{label}");
    }
    // The row-actions button is no column.
    let (_, more) = tree.nodes.iter().find(|(_, n)| n.label() == Some("More Actions…")).unwrap();
    assert_eq!(more.column_index(), None);
}

#[gpui::test]
fn a_success_text_is_announced_politely(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "a11y-ext-success-live", true);
    open(&wb, cx, VIEW);
    let toned = |s: &str, tone| ext_ui::Node::new(Element::Text { text: s.into(), tone });
    let banner = |s: &str, tone| ext_ui::Node::new(Element::Banner { text: s.into(), tone });
    render(
        &wb,
        cx,
        VIEW,
        &column([
            toned("Saved 3 changes", ext_ui::Tone::Success),
            toned("Plain note", ext_ui::Tone::Neutral),
            banner("Could not save", ext_ui::Tone::Danger),
            banner("Careful", ext_ui::Tone::Warning),
        ]),
    );
    let tree = snapshot(&wb, cx).to_tree();
    let live = |label| tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).map(|(_, n)| n.live()).unwrap();
    assert_eq!(live("Saved 3 changes"), Some(accesskit::Live::Polite));
    assert_eq!(live("Plain note"), None);
    assert_eq!(live("Could not save"), Some(accesskit::Live::Assertive));
    assert_eq!(live("Careful"), Some(accesskit::Live::Assertive));
}
