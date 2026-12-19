//! The tree builder: trees AccessKit accepts, the selection mapping and long lines.

use super::*;

fn snap() -> Snapshot {
    let lines = vec![(0, "fn main() {".to_string()), (12, "    println!(\"hé\");".to_string()), (31, "}".to_string())];
    let runs = runs_for(lines, 3, 0);
    Snapshot {
        generation: 0,
        services: None,
        refactor: None,
        exts: None,
        ext_page: None,
        inspector: None,
        ext_views: Vec::new(),
        geometry: Geometry::default(),
        title: "Codeyard \u{2014} demo".into(),
        layout: String::new(),
        explorers: vec![ExplorerSnap {
            name: "d".into(),
            rows: vec![
                RowSnap {
                    id: row_id("/d/src").0,
                    path: "/d/src".into(),
                    name: "src".into(),
                    depth: 0,
                    is_dir: true,
                    expanded: true,
                    nested: 0,
                    selected: false,
                    frame: None,
                    coverage: None,
                },
                RowSnap {
                    id: row_id("/d/src/main.rs").0,
                    path: "/d/src/main.rs".into(),
                    name: "main.rs".into(),
                    depth: 1,
                    is_dir: false,
                    expanded: false,
                    nested: 0,
                    selected: true,
                    frame: None,
                    coverage: None,
                },
            ],
            rows_total: 2,
            first: 0,
            focused: Some(row_id("/d/src/main.rs").0),
        }],
        tabs: vec![TabSnap { name: "lib.rs".into(), dirty: true }, TabSnap { name: "main.rs".into(), dirty: false }],
        active_tab: Some(1),
        notice: None,
        editor: Some(EditorSnap { name: "main.rs".into(), dirty: false, runs, selection: (3, 7), total_lines: 3, first_line: 0 }),
        find: None,
        completion: None,
        popups: None,
        chrome: Default::default(),
        controls: Vec::new(),
        status_parts: Vec::new(),
        terminal: None,
        scm: None,
        views: Default::default(),
        search_editor: None,
        search_tabs: Vec::new(),
        term_tabs: Vec::new(),
        picker: None,
        status: vec!["Local".into(), "Ln 1, Col 4 (4 selected)".into()],
        dialog: None,
        focus: FocusSnap::Editor,
    }
}

/// AccessKit's own consumer accepts the tree (ids, parent-child, text selection valid).
#[test]
fn tree_is_valid_for_accesskit_consumer() {
    let s = snap();
    let update = s.to_tree();
    // Tree::new panics: no root, missing child node, focus not in the tree, etc.
    let tree = accesskit_consumer::Tree::new(update, true);
    let state = tree.state();
    assert_eq!(state.root().role(), Role::Window);
    assert_eq!(state.focus().unwrap().role(), Role::MultilineTextInput);
    let focus = state.focus().unwrap();
    let sel = focus.text_selection().unwrap();
    assert_eq!(sel.start().to_global_utf16_index(), 3);
    assert_eq!(sel.end().to_global_utf16_index(), 7);
    assert_eq!(sel.text(), "main");
}

#[test]
fn selection_round_trips_through_runs() {
    let s = snap();
    let runs = &s.editor.as_ref().unwrap().runs;
    for ix in [0, 3, 11, 12, 20, 31, 32] {
        let p = position_of(runs, RUN_BASE, ix).unwrap();
        assert_eq!(char_of(runs, p), Some(ix), "ix {ix}");
    }
}

#[test]
fn long_lines_split_and_words_fit_u8() {
    let line = "abc ".repeat(200); // 800 characters
    let runs = runs_for(vec![(0, line)], 2, 0);
    assert!(runs.len() >= 4);
    assert!(runs.iter().all(|r| r.text.chars().count() <= RUN_CHARS + 1));
    assert!(runs.last().unwrap().text.ends_with('\n'));
    assert_eq!(runs.iter().map(|r| r.chars).sum::<usize>(), 801);
}

#[test]
fn tabs_are_a_tab_list_with_the_front_tab_selected() {
    let tree = accesskit_consumer::Tree::new(snap().to_tree(), true);
    let state = tree.state();
    let list = state.root().children().find(|n| n.role() == Role::TabList).unwrap();
    assert_eq!(list.role(), Role::TabList);
    let tabs: Vec<_> = list.children().collect();
    assert_eq!(tabs.len(), 2);
    assert!(tabs.iter().all(|t| t.role() == Role::Tab));
    assert_eq!(tabs[0].label().as_deref(), Some("lib.rs (modified)"));
    assert_eq!(tabs.iter().map(|t| t.is_selected()).collect::<Vec<_>>(), [Some(false), Some(true)]);
}

#[test]
fn notices_are_live_regions_and_errors_interrupt() {
    let mut s = snap();
    assert!(s.to_tree().nodes.iter().all(|(id, _)| *id != NOTICE));
    s.notice = Some(NoticeSnap { text: "Saved".into(), error: false });
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let n = tree.state().root().children().last().unwrap();
    assert_eq!((n.role(), n.live(), n.label().as_deref()), (Role::Status, Live::Polite, Some("Saved")));
    s.notice = Some(NoticeSnap { text: "Could not save".into(), error: true });
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let n = tree.state().root().children().last().unwrap();
    assert_eq!((n.role(), n.live()), (Role::Alert, Live::Assertive));
}

fn list(rows: &[&str], selected: usize) -> ListSnap {
    ListSnap { rows: rows.iter().map(|r| (r.to_string(), None)).collect(), rows_total: rows.len(), selected: Some(selected), ..Default::default() }
}

#[test]
fn picker_is_a_combo_box_whose_active_descendant_is_the_selected_row() {
    let mut s = snap();
    s.picker = Some(PickerSnap {
        label: "Type a command".into(),
        message: None,
        query: ">sav".into(),
        list: list(&["File: Save", "File: Save As…"], 1),
        headings: Vec::new(),
        checked: None,
        empty: None,
        bounds: None,
        input: None,
        apply: None,
    });
    s.focus = FocusSnap::Picker;
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let state = tree.state();
    // The focus lands on the selected option through the combo box's active descendant.
    let focus = state.focus().unwrap();
    assert_eq!((focus.role(), focus.label().as_deref(), focus.is_selected()), (Role::ListBoxOption, Some("File: Save As…"), Some(true)));
    let dialog = state.root().children().find(|n| n.role() == Role::Dialog).unwrap();
    let input = dialog.children().next().unwrap();
    assert_eq!((input.role(), input.value().as_deref()), (Role::EditableComboBox, Some(">sav")));

    s.picker.as_mut().unwrap().checked = Some(vec![true, false]);
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let state = tree.state();
    assert_eq!(state.focus().unwrap().is_selected(), Some(false));
    let dialog = state.root().children().find(|node| node.role() == Role::Dialog).unwrap();
    let list = dialog.children().find(|node| node.role() == Role::ListBox).unwrap();
    assert!(list.is_multiselectable());
    assert_eq!(list.children().next().unwrap().is_selected(), Some(true));
    assert!(dialog.children().any(|node| node.role() == Role::Button && node.label().as_deref() == Some("Apply")));
}

/// A picker's section headings are labels, and the choices are counted without them ("erp, 1 of 3").
#[test]
fn picker_headings_are_labels_and_not_counted_among_the_choices() {
    let mut s = snap();
    s.picker = Some(PickerSnap {
        label: "Path of the folder".into(),
        message: None,
        query: "/mess-apps/".into(),
        list: list(&["Recent on mess-d", "erp", "In /mess-apps/", "Open “/mess-apps/”", "legacy/"], 1),
        headings: vec![0, 2],
        checked: None,
        empty: None,
        bounds: None,
        input: None,
        apply: None,
    });
    s.focus = FocusSnap::Picker;
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let state = tree.state();
    let dialog = state.root().children().find(|n| n.role() == Role::Dialog).unwrap();
    let list = dialog.children().find(|n| n.role() == Role::ListBox).unwrap();
    let rows: Vec<_> = list.children().map(|n| (n.role(), n.label().unwrap_or_default().to_string(), n.position_in_set(), n.size_of_set())).collect();
    assert_eq!(rows[0], (Role::Label, "Recent on mess-d".to_string(), None, None));
    assert_eq!(rows[1], (Role::ListBoxOption, "erp".to_string(), Some(1), Some(3)));
    assert_eq!(rows[2].0, Role::Label);
    assert_eq!(rows[4], (Role::ListBoxOption, "legacy/".to_string(), Some(3), Some(3)));
}

#[test]
fn find_bar_has_fields_live_status_and_option_states() {
    let mut s = snap();
    s.find = Some(FindSnap {
        query: "main".into(),
        replacement: Some("start".into()),
        status: Some("1 of 1".into()),
        controls: vec![("Match case (⌥C)".into(), Some(true)), ("Next match (↵)".into(), None)],
        frames: Vec::new(),
    });
    s.focus = FocusSnap::Find(1);
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let state = tree.state();
    let focus = state.focus().unwrap();
    assert_eq!((focus.role(), focus.value().as_deref()), (Role::TextInput, Some("start")));
    let bar = state.root().children().find(|n| n.role() == Role::Group).unwrap();
    let kids: Vec<_> = bar.children().collect();
    assert_eq!(kids.iter().map(|k| k.role()).collect::<Vec<_>>(), [Role::SearchInput, Role::TextInput, Role::Status, Role::CheckBox, Role::Button]);
    assert_eq!((kids[2].live(), kids[2].label().as_deref()), (Live::Polite, Some("1 of 1")));
    assert_eq!(kids[3].toggled(), Some(Toggled::True));
}

#[test]
fn selected_suggestion_is_the_editors_active_descendant() {
    let mut s = snap();
    s.completion = Some(list(&["println!", "print!"], 0));
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let focus = tree.state().focus().unwrap();
    assert_eq!((focus.role(), focus.label().as_deref()), (Role::ListBoxOption, Some("println!")));
    assert_eq!(focus.parent().unwrap().role(), Role::ListBox);
}

#[test]
fn terminal_rows_are_text_with_the_cursor_as_caret() {
    let mut s = snap();
    let rows = ["$ ls".to_string(), "a  b".to_string(), "$ ".to_string()];
    s.terminal = Some(TerminalSnap {
        label: "Terminal 1 of 1".into(),
        runs: runs_for(vec![(0, rows[0].clone()), (5, rows[1].clone()), (10, rows[2].clone())], 3, 0),
        cursor: Some(12),
        scroll: (0, 0),
        hint: Some("Quick fixes are available for the last command: Terminal: Show Quick Fixes".into()),
    });
    s.focus = FocusSnap::Terminal;
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let focus = tree.state().focus().unwrap();
    assert_eq!(focus.role(), Role::Terminal);
    assert!(focus.is_read_only());
    let sel = focus.text_selection().unwrap();
    assert!(sel.is_degenerate());
    assert_eq!(sel.start().to_global_utf16_index(), 12);
    assert_eq!(focus.description().as_deref(), Some("Quick fixes are available for the last command: Terminal: Show Quick Fixes"), "the light bulb is said");
}

#[test]
fn every_folder_of_the_workspace_has_its_own_tree() {
    let mut s = snap();
    let row = RowSnap {
        id: row_id("/e/x.rs").0,
        path: "/e/x.rs".into(),
        name: "x.rs".into(),
        depth: 0,
        is_dir: false,
        expanded: false,
        nested: 0,
        selected: true,
        frame: None,
        coverage: None,
    };
    s.explorers.push(ExplorerSnap { name: "e".into(), focused: Some(row.id), rows: vec![row], rows_total: 1, first: 0 });
    s.focus = FocusSnap::Explorer(1);
    let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
    let state = tree.state();
    let trees: Vec<_> = state.root().children().filter(|n| n.role() == Role::Tree).collect();
    assert_eq!(trees.len(), 2);
    assert_eq!(trees[1].label().as_deref(), Some("Explorer: e"));
    assert_eq!(state.focus().unwrap().label().as_deref(), Some("x.rs"));
}

#[test]
fn the_range_centres_on_the_focus_while_it_is_on_screen() {
    assert_eq!(window_start(10_000, 1_000, Some(5_000), Some((4_990, 5_010))), 4_500);
    assert_eq!(window_start(10_000, 1_000, Some(5_000), Some((100, 120))), 0, "scrolled away: the visible rows");
    assert_eq!(window_start(10_000, 1_000, Some(5_000), Some((8_000, 8_020))), 7_510);
    assert_eq!(window_start(10_000, 1_000, Some(9_990), None), 9_000, "clamped at the end");
    assert_eq!(window_start(50, 1_000, Some(40), None), 0, "everything fits");
}

/// Hebrew after Latin, as the platform draws it ("ab " then the Hebrew letters leftwards from the line's end): the
/// line is cut into a left-to-right run and a right-to-left run, the line break (drawn at the right end, not after the
/// last letter read) is a run of its own, and AccessKit's range bounds land on each letter where it is drawn.
#[test]
fn right_to_left_text_reports_where_each_character_is_drawn() {
    use crate::painted::TextLine;
    let p = |cells: &[(f32, f32)]| cells.iter().map(|&(a, b)| (gpui::px(a), gpui::px(b))).collect();
    let painted = [TextLine {
        start: 0,
        cells: p(&[(0., 7.), (7., 14.), (14., 21.), (28., 35.), (21., 28.)]),
        end: gpui::px(35.),
        top: gpui::px(0.),
        bottom: gpui::px(10.),
        line_break: gpui::px(4.),
    }];
    let runs = runs_painted(vec![(0, "ab אב".into()), (6, "x".into())], 2, 0, &painted, 2.);
    let texts: Vec<(&str, Option<bool>)> = runs.iter().map(|r| (r.text.as_str(), r.frame.as_ref().map(|f| f.rtl))).collect();
    assert_eq!(texts, vec![("ab ", Some(false)), ("אב", Some(true)), ("\n", Some(false)), ("x", None)]);
    let bounds = |selection: (usize, usize)| {
        let mut s = snap();
        s.editor = Some(EditorSnap { name: "he.txt".into(), dirty: false, runs: runs.clone(), selection, total_lines: 2, first_line: 0 });
        let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
        let editor = tree.state().focus().unwrap();
        editor.text_selection().unwrap().bounding_boxes().into_iter().map(|r| (r.x0, r.x1)).collect::<Vec<_>>()
    };
    // At 200%: א is drawn at 28–35, ב at 21–28 (logical pixels).
    assert_eq!(bounds((3, 4)), vec![(56., 70.)]);
    assert_eq!(bounds((4, 5)), vec![(42., 56.)]);
    assert_eq!(bounds((3, 5)), vec![(42., 70.)]);
    assert_eq!(bounds((1, 4)), vec![(14., 42.), (56., 70.)]);
    assert_eq!(bounds((5, 6)), vec![(70., 78.)], "the line break, right of the line");
}

/// A file row's description says its coverage, after its nested files, and why a stale value may be wrong.
#[test]
fn a_file_row_says_its_coverage() {
    let _en = crate::i18n::LangGuard::set("en");
    let described = |s: &Snapshot| {
        let tree = accesskit_consumer::Tree::new(s.to_tree(), true);
        let state = tree.state();
        state.focus().unwrap().description()
    };
    let mut s = snap();
    s.focus = FocusSnap::Explorer(0);
    assert_eq!(described(&s), None, "no coverage, no nested files");
    s.explorers[0].rows[1].coverage = Some(crate::tree::CoverageMark { percent: 87, stale: false });
    assert_eq!(described(&s).as_deref(), Some("87% covered"));
    s.explorers[0].rows[1].nested = 2;
    assert_eq!(described(&s).as_deref(), Some("2 nested files, 87% covered"));
    s.explorers[0].rows[1].coverage = Some(crate::tree::CoverageMark { percent: 0, stale: true });
    assert_eq!(described(&s).as_deref(), Some("2 nested files, 0% covered. The file changed after the coverage report was written."));
}
