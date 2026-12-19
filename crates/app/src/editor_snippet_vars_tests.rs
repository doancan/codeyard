//! Snippet variables in a real editor: a prefix expanded with Tab and *Insert Snippet…* over a selection read the file's
//! name, its comment marker, the selection and the clipboard as they were before the snippet went in.

use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::snippets::{Snippet, TEST_LOCK, set_user};
use crate::workbench::Workbench;

/// A workbench with `src/şablon.rs` open, reading `text`.
fn open_file<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = crate::qa_workbench_tests::project(name);
    let file = dir.join("src/şablon.rs");
    std::fs::write(&file, text).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    crate::qa_workbench_tests::open_in(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    (wb, ed, cx)
}

fn user_snippet(prefix: &str, body: &str) -> Snippet {
    Snippet { lang: "rust".into(), prefix: prefix.into(), body: body.into(), description: String::new(), user: true, origin: None }
}

#[gpui::test]
fn a_prefix_expands_with_the_files_name_and_comment_marker_and_the_default_for_no_selection(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_user(vec![user_snippet("hdr", "${LINE_COMMENT} ${TM_FILENAME_BASE} ${1:${TM_SELECTED_TEXT:boş}} $HOME$0")]);
    let (_wb, ed, cx) = open_file(cx, "snippet-vars-prefix", "");
    cx.simulate_input("hdr");
    cx.simulate_keystrokes("tab");
    set_user(Vec::new());
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "// şablon boş $HOME", "an unknown `$NAME` stays as written");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![10..13], "the first stop holds the default");
}

#[gpui::test]
fn insert_snippet_wraps_the_selection_as_text_and_reads_the_clipboard(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-vars-selection", "x = a$1}b;\n");
    cx.write_to_clipboard(ClipboardItem::new_string("pano".into()));
    ed.update(cx, |e, cx| e.set_selections_for_test(&[4..9], cx));
    ed.update(cx, |e, cx| e.insert_snippet("f(${TM_SELECTED_TEXT}, \"$CLIPBOARD\")$0", cx));
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "x = f(a$1}b, \"pano\");\n", "the selection is not read as snippet syntax");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![20..20], "the caret ends at $0");
    ed.update_in(cx, |e, window, cx| e.undo_edit(window, cx));
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "x = a$1}b;\n", "one undo step");
}
