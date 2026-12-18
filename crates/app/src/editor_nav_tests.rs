//! Go to matching tag and open definition to the side, on a real workbench.

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::editor::{EditorEvent, EditorView};
use crate::qa_workbench_tests::{fresh, open, setup};
use crate::workbench::Workbench;

fn editor<'a>(cx: &'a mut TestAppContext, name: &str, file_name: &str, content: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = fresh(name);
    let file = dir.join(file_name);
    std::fs::write(&file, content).unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.focus_active_editor(window, cx));
    (wb, ed, cx)
}

fn go_to_matching_tag(wb: &Entity<Workbench>, ed: &Entity<EditorView>, cx: &mut VisualTestContext, at: usize) -> usize {
    ed.update(cx, |e, cx| e.set_selections_for_test(&[at..at], cx));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Editor: Go to Matching Tag", window, cx));
    cx.run_until_parked();
    ed.read_with(cx, |e, _| e.cursors_for_test())[0]
}

#[gpui::test]
fn the_cursor_jumps_between_the_tags_and_back(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "tag-jump", "index.html", "<div><p>çay</p></div>\r\n<br>\r\n");
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 0), 15);
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 17), 0);
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 6), 11, "inside <p>");
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 13), 5, "inside </p>");
}

#[gpui::test]
fn off_a_tag_nothing_moves_and_the_status_bar_says_so(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "tag-none", "index.html", "<div>çay</div><br>");
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 6), 6);
    assert_eq!(wb.read_with(cx, |wb, _| wb.notice_for_test()), Some((false, "The cursor is not on a tag with a matching tag".to_string())));
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 15), 15, "a void element has no partner");
}

#[gpui::test]
fn other_languages_say_which_files_have_tags(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "tag-rs", "main.rs", "fn main() {}\n");
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 3), 3);
    let notice = wb.read_with(cx, |wb, _| wb.notice_for_test()).expect("a notice");
    assert!(notice.1.starts_with("Matching tags are found in"), "{notice:?}");
}

#[gpui::test]
fn jsx_and_vue_files_have_matching_tags_too(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "tag-tsx", "app.tsx", "const a = <A>{n < 3 ? 1 : 2}</A>;\n");
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 10), 28);
    let (wb, ed, cx) = editor(cx, "tag-vue", "App.vue", "<template><b>x</b></template>\n");
    assert_eq!(go_to_matching_tag(&wb, &ed, cx, 0), 18);
}

fn side_event(path: &std::path::Path) -> EditorEvent {
    EditorEvent::OpenLocationToSide { path: path.to_string_lossy().into_owned(), line: 1, col: 2 }
}

#[gpui::test]
fn a_definition_opens_in_a_new_group_to_the_side(cx: &mut TestAppContext) {
    let dir = fresh("side-def");
    let (a, b) = (dir.join("a.rs"), dir.join("b.rs"));
    std::fs::write(&a, "fn a() {}\n").unwrap();
    std::fs::write(&b, "line0\nline1 text\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &a, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.focus_active_editor(window, cx));
    let b = crate::ui::canonical_for_test(b);
    ed.update(cx, |_, cx| cx.emit(side_event(&b)));
    cx.run_until_parked();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.groups(cx)), (s(&["a.rs"]), Some(s(&["b.rs"])), false), "a stays, b opens on the right with the focus");
    let shown = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    assert_eq!(shown.read_with(cx, |e, _| e.cursor_position()), (2, 3), "at the definition");
}

#[gpui::test]
fn a_definition_in_the_same_file_shows_it_to_the_side(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "side-same", "a.rs", "fn a() {}\nfn b() {}\n");
    let path = std::path::PathBuf::from(ed.read_with(cx, |e, _| e.path.clone()));
    ed.update(cx, |_, cx| cx.emit(side_event(&path)));
    cx.run_until_parked();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.groups(cx)), (s(&["a.rs"]), Some(s(&["a.rs"])), false));
}

#[gpui::test]
fn a_group_to_the_right_is_reused(cx: &mut TestAppContext) {
    let dir = fresh("side-reuse");
    let (a, b, c) = (dir.join("a.rs"), dir.join("b.rs"), dir.join("c.rs"));
    for f in [&a, &b, &c] {
        std::fs::write(f, "x\n").unwrap();
    }
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &a, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.focus_active_editor(window, cx));
    ed.update(cx, |_, cx| cx.emit(side_event(&crate::ui::canonical_for_test(b))));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-1");
    ed.update(cx, |_, cx| cx.emit(side_event(&crate::ui::canonical_for_test(c))));
    cx.run_until_parked();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.groups(cx)), (s(&["a.rs"]), Some(s(&["b.rs", "c.rs"])), false), "no third group");
}
