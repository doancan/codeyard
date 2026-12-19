//! A keystroke never waits (#142): not for a completion provider that does not answer, and not for a reparse of the
//! whole file. Typing stray words between the items of a large Rust file makes tree-sitter recover from the error
//! across all of it, tens of milliseconds per key; that reparse finishes in the background. Nor for a frame drawn for
//! a completion answer that shows nothing.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::{mpsc, oneshot};
use gpui::{Entity, EntityInputHandler, Focusable, TestAppContext, VisualTestContext};

use crate::editor::EditorView;
use crate::editor::ext_lang::{ExtAnswer, ExtAsker, ExtLanguage, ExtQuery, ExtQueryKind, ExtReply};
use crate::ui::ActiveTheme;
use crate::workbench::Workbench;

const BIG_SOURCE: &str = include_str!("../testdata/big.rs");
/// Whole items (nine lines each) of the generated file: enough for the colors of a window and the tail to differ from
/// the middle. Whether a reparse is fast enough for a key is not left to the machine: the tests that depend on it set
/// the budget of a key (`set_syntax_budget_for_test`).
const BIG_LINES: usize = 133 * 9;
const LAST_LINE: u32 = BIG_LINES as u32 - 7;

fn big() -> String {
    BIG_SOURCE.lines().take(BIG_LINES).flat_map(|line| [line, "\n"]).collect()
}

fn file(name: &str, content: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("codeyard-keystroke-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("big.rs");
    std::fs::write(&f, content).unwrap();
    f
}

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    });
    let (wb, cx) = cx.add_window_view(|window, cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx));
    wb.update_in(cx, |wb, window, cx| window.focus(&wb.focus_handle(cx)));
    // A small window: a draw of the whole workbench costs by its size, and no test here is about the layout.
    cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(300.)));
    (wb, cx)
}

fn open(wb: &Entity<Workbench>, path: &std::path::Path, cx: &mut VisualTestContext) -> Entity<EditorView> {
    let p = path.to_string_lossy().into_owned();
    wb.update_in(cx, |wb, window, cx| wb.open_path(&p, window, cx));
    cx.run_until_parked();
    wb.read_with(cx, |wb, _| wb.active_editor_entity()).expect("editor opened")
}

/// Type `ch` the way the platform does, without running anything else: what happens before the key returns.
fn type_char(ed: &Entity<EditorView>, ch: &str, cx: &mut VisualTestContext) {
    ed.update_in(cx, |e, window, cx| e.replace_text_in_range(None, ch, window, cx));
}

#[gpui::test]
fn completion_on_space_requests_only_declared_words(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let asked: Rc<RefCell<Vec<ExtQueryKind>>> = Rc::default();
    let cases = [("SELECT", None), ("transform", None), ("SELECT * FrOm", Some("from")), ("SELECT * FROM t JOIN", Some("join"))];
    for (case, (text, expected)) in cases.into_iter().enumerate() {
        // Named by its number: `*` cannot be in a file name on Windows.
        let path = file(&format!("completion-{case}"), text);
        let ed = open(&wb, &path, cx);
        let log = asked.clone();
        let ask: ExtAsker = Rc::new(move |query, _| {
            log.borrow_mut().push(query.kind);
            None
        });
        ed.update(cx, |editor, cx| {
            editor.set_ext_language(Some(ExtLanguage {
                hover: false,
                completion: Some(Vec::new()),
                completion_words: vec!["from".into(), "join".into()],
                ask,
            }));
            editor.set_cursor_for_test(text.len(), cx);
        });
        type_char(&ed, " ", cx);
        cx.run_until_parked();
        type_char(&ed, " ", cx);
        cx.run_until_parked();
        assert_eq!(
            std::mem::take(&mut *asked.borrow_mut()),
            expected.map(|word| ExtQueryKind::CompletionAfterWord(word.into())).into_iter().collect::<Vec<_>>(),
            "{text}",
        );
    }
}

/// A completion provider that is asked and never answers: typing goes on, each key is drawn, and nothing waits for it.
#[gpui::test]
fn typing_never_waits_for_a_completion_provider_that_never_answers(cx: &mut TestAppContext) {
    let f = file("silent", "fn main() {\n    \n}\n");
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &f, cx);
    // The provider keeps every request open for good.
    type Open = (mpsc::UnboundedSender<(String, ExtAnswer)>, oneshot::Receiver<()>);
    let asked: Rc<RefCell<Vec<(ExtQuery, Open)>>> = Rc::default();
    let log = asked.clone();
    let ask: ExtAsker = Rc::new(move |query: ExtQuery, _: &mut gpui::AsyncApp| {
        let (tx, answers) = mpsc::unbounded();
        let (alive, gone) = oneshot::channel();
        log.borrow_mut().push((query, (tx, gone)));
        Some(ExtReply { answers, _alive: alive })
    });
    ed.update(cx, |e, _| e.set_ext_language(Some(ExtLanguage { hover: false, completion: Some(vec!['.']), completion_words: Vec::new(), ask })));
    ed.update(cx, |e, cx| e.set_cursor_for_test(16, cx));
    cx.run_until_parked();
    let notified = Rc::new(RefCell::new(0usize));
    let count = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&ed, move |_, _| *count.borrow_mut() += 1));

    for (i, ch) in ["a", "b", " ", "c", "."].into_iter().enumerate() {
        let before = *notified.borrow();
        type_char(&ed, ch, cx);
        // The key is in the text and the editor asked to be drawn before anything else ran.
        assert_eq!(ed.read_with(cx, |e, _| e.text()), format!("fn main() {{\n    {}\n}}\n", ["a", "ab", "ab ", "ab c", "ab c."][i]));
        assert!(*notified.borrow() > before, "key {ch:?} did not ask for a frame");
        cx.run_until_parked();
    }
    // A new word, the trigger character and the first word: three requests, all still open, and the list never
    // waited for them.
    assert_eq!(asked.borrow().len(), 3, "a, c and '.' ask");
    assert!(ed.read_with(cx, |e, _| e.completion_sources_for_test()).is_none_or(|l| l.iter().all(|(_, s)| s.is_none())));
}

/// Stray words at the top of a 10 000-line Rust file: tree-sitter reparses the whole file on some of these keys. The
/// key does not wait for that; the tree catches up in the background and ends as a full parse of the text.
#[gpui::test]
fn a_keystroke_never_waits_for_a_reparse_of_the_whole_file(cx: &mut TestAppContext) {
    let f = file("reparse", &big());
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &f, cx);
    ed.update(cx, |e, cx| e.set_cursor_for_test(0, cx));
    // Every key's reparse that takes any time goes to the background, on any machine and build.
    ed.update(cx, |e, _| e.set_syntax_budget_for_test(std::time::Duration::ZERO));
    let mut deferred = 0;
    for ch in "ab ab ab ab ab a".split("").filter(|s| !s.is_empty()) {
        type_char(&ed, ch, cx);
        if ed.read_with(cx, |e, _| e.parsing_syntax_for_test()) {
            deferred += 1;
        }
    }
    assert!(deferred > 0, "every reparse ran on the keystroke");
    cx.run_until_parked();
    assert!(!ed.read_with(cx, |e, _| e.parsing_syntax_for_test()));
    let text = ed.read_with(cx, |e, _| e.buffer_text());
    assert!(text.starts_with("ab ab ab ab ab a/// "));
    let rope = buffer::Rope::from_str(&text);
    let full = syntax::Syntax::new(syntax::language_for_path("big.rs").unwrap(), &rope).unwrap();
    let range = 0..rope.line_to_byte(200);
    assert_eq!(ed.read_with(cx, |e, _| e.highlights_for_test(range.clone())), full.highlights(&rope, range));
}

/// The colors of a full parse of the editor's text, compared with the editor's over its first `lines` lines and its
/// last 100.
fn assert_colors_of_a_full_parse(ed: &Entity<EditorView>, lines: usize, cx: &mut VisualTestContext) {
    assert!(!ed.read_with(cx, |e, _| e.parsing_syntax_for_test()));
    let rope = buffer::Rope::from_str(&ed.read_with(cx, |e, _| e.buffer_text()));
    let full = syntax::Syntax::new(syntax::language_for_path("big.rs").unwrap(), &rope).unwrap();
    for range in [0..rope.line_to_byte(lines), rope.line_to_byte(rope.len_lines() - 100)..rope.len_bytes()] {
        assert_eq!(ed.read_with(cx, |e, _| e.highlights_for_test(range.clone())), full.highlights(&rope, range));
    }
}

/// Every way an edit reaches the buffer reaches the tree too: several cursors, paste, undo and redo, replace in
/// files, and edits from a language server, an extension or an agent. Once the background parses settle, the colors
/// are those of a full parse.
#[gpui::test]
fn every_kind_of_edit_reaches_the_syntax_tree(cx: &mut TestAppContext) {
    every_kind_of_edit("every-edit", std::time::Duration::from_secs(3600), cx);
}

/// The same when every reparse goes to the background.
#[gpui::test]
fn every_kind_of_edit_reaches_the_syntax_tree_when_the_reparse_is_deferred(cx: &mut TestAppContext) {
    every_kind_of_edit("every-edit-deferred", std::time::Duration::ZERO, cx);
}

fn every_kind_of_edit(name: &str, budget: std::time::Duration, cx: &mut TestAppContext) {
    let f = file(name, &big());
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &f, cx);
    ed.update(cx, |e, _| e.set_syntax_budget_for_test(budget));
    ed.update_in(cx, |e, window, cx| window.focus(&e.focus_handle(cx)));
    ed.update(cx, |e, cx| e.set_cursor_for_test(0, cx));
    cx.dispatch_action(crate::editor::AddCursorBelow);
    cx.dispatch_action(crate::editor::AddCursorBelow);
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_count()), 3);
    for ch in ["f", "n", " ", "/", "*"] {
        type_char(&ed, ch, cx);
    }
    cx.run_until_parked();
    assert!(ed.read_with(cx, |e, _| e.buffer_text()).starts_with("fn /*/// "));
    assert_colors_of_a_full_parse(&ed, 200, cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("*/ struct P { a: \"ğ\" }\n".into()));
    cx.dispatch_action(crate::editor::Paste);
    cx.run_until_parked();
    assert_colors_of_a_full_parse(&ed, 200, cx);
    cx.dispatch_action(crate::editor::Undo);
    cx.dispatch_action(crate::editor::Undo);
    cx.run_until_parked();
    assert_colors_of_a_full_parse(&ed, 200, cx);
    cx.dispatch_action(crate::editor::Redo);
    cx.run_until_parked();
    assert_colors_of_a_full_parse(&ed, 200, cx);
    // Replace in files, then an extension's (or a language server's, or an agent's) edits in UTF-16 positions.
    ed.update(cx, |e, cx| e.apply_buffer_edits(|_| vec![(40..48, "let x = \"".into()), (400..400, "impl S {}\n".into())], cx));
    let version = ed.read_with(cx, |e, _| e.version());
    let edits = [(((3, 0), (3, 4)), "/* r */".to_string()), (((LAST_LINE, 0), (LAST_LINE, 0)), "fn tail() {}\n".to_string())];
    assert!(ed.update(cx, |e, cx| e.apply_lsp_edits_if_unchanged(version, &edits, cx)));
    cx.run_until_parked();
    assert_colors_of_a_full_parse(&ed, 200, cx);
}

/// A tree that lands while keys are coming draws no frame of its own: the next key's frame shows it. Once typing
/// pauses it asks for a frame, only if something on screen changed color and no frame has drawn it yet.
#[gpui::test]
fn a_tree_that_lands_while_typing_waits_for_a_pause_to_draw(cx: &mut TestAppContext) {
    let f = file("landing", &big());
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &f, cx);
    ed.update(cx, |e, cx| e.set_cursor_for_test(0, cx));
    // Every key's reparse that takes any time goes to the background, on any machine and build.
    ed.update(cx, |e, _| e.set_syntax_budget_for_test(std::time::Duration::ZERO));
    cx.run_until_parked();
    // (a parse runs in the background, a frame drew the current tree's colors, a frame waits for a pause in typing)
    // Other things may draw a frame meanwhile (a file watcher, the cursor); only the frames the tree asks for count.
    let state =
        |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| (e.parsing_syntax_for_test(), e.syntax_shown_for_test(), e.syntax_repaint_waiting_for_test()));
    let repaints = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.syntax_repaints_for_test());
    let quiet = EditorView::SYNTAX_QUIET_FOR_TEST;

    // `f` before the first item: the reparse goes to the background and lands with the same colors on screen.
    type_char(&ed, "f", cx);
    assert_eq!(state(cx), (true, true, false), "the key's frame is drawn with the old tree");
    cx.run_until_parked();
    assert_eq!((state(cx).0, state(cx).2), (false, false), "a tree with the same colors on screen waits to draw them");

    // `fn`: the item after it is colored otherwise; the frame waits for typing to pause, and a frame drawn meanwhile
    // (here a refresh; mostly the next key) shows the new colors, so none is asked for.
    type_char(&ed, "n", cx);
    cx.run_until_parked();
    assert_eq!((state(cx).0, state(cx).2), (false, true), "new colors wait for a pause");
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(state(cx), (false, true, true));
    cx.executor().advance_clock(quiet);
    cx.run_until_parked();
    assert_eq!((state(cx), repaints(cx)), ((false, true, false), 0), "new colors drawn twice");

    // `fn `: the pause draws the new colors, not before it, unless something else drew them first.
    type_char(&ed, " ", cx);
    cx.run_until_parked();
    assert_eq!((state(cx).0, state(cx).2), (false, true));
    cx.executor().advance_clock(quiet - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!((state(cx).2, repaints(cx)), (true, 0), "drawn before typing paused");
    let drawn_by_something_else = state(cx).1;
    cx.executor().advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(state(cx), (false, true, false), "the new colors were never drawn");
    assert_eq!(repaints(cx), usize::from(!drawn_by_something_else));
    assert_colors_of_a_full_parse(&ed, 200, cx);
}

fn item(label: &str) -> crate::lsp::CompletionItem {
    crate::lsp::CompletionItem {
        label: label.into(),
        detail: None,
        kind: 6,
        filter: label.into(),
        sort: label.into(),
        insert: label.into(),
        cursor: None,
        stops: Vec::new(),
        range: None,
        extra: Vec::new(),
        doc: None,
        resolve: None,
        source: None,
    }
}

/// A completion answer none of whose items matches the word typed so far changes nothing on screen, so it asks for no
/// frame: in a large file a frame takes the UI thread for a long while, and a key that comes meanwhile waits for it
/// (`typing.keystroke_frame_completion_ms`). An answer that matches opens the list.
#[gpui::test]
fn a_completion_answer_that_shows_nothing_draws_no_frame(cx: &mut TestAppContext) {
    let f = file("unmatched", "fn main() {\n    \n}\n");
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &f, cx);
    let asked: Rc<RefCell<Vec<mpsc::UnboundedSender<(String, ExtAnswer)>>>> = Rc::default();
    let log = asked.clone();
    let ask: ExtAsker = Rc::new(move |_: ExtQuery, _: &mut gpui::AsyncApp| {
        let (tx, answers) = mpsc::unbounded();
        let (alive, _) = oneshot::channel();
        log.borrow_mut().push(tx);
        Some(ExtReply { answers, _alive: alive })
    });
    ed.update(cx, |e, _| e.set_ext_language(Some(ExtLanguage { hover: false, completion: Some(Vec::new()), completion_words: Vec::new(), ask })));
    ed.update(cx, |e, cx| e.set_cursor_for_test(16, cx));
    cx.run_until_parked();
    let notified = Rc::new(RefCell::new(0usize));
    let count = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&ed, move |_, _| *count.borrow_mut() += 1));
    let answer = |n: usize, labels: &[&str], cx: &mut VisualTestContext| {
        *notified.borrow_mut() = 0;
        let items = labels.iter().map(|l| item(l)).collect();
        asked.borrow()[n].unbounded_send(("you.ext".into(), ExtAnswer::Completion { items, incomplete: false })).unwrap();
        cx.run_until_parked();
        *notified.borrow()
    };

    type_char(&ed, "a", cx);
    cx.run_until_parked();
    assert_eq!(asked.borrow().len(), 1);
    assert_eq!(answer(0, &["perf_item_0", "perf_item_1"], cx), 0, "an answer that shows nothing drew a frame");
    assert!(ed.read_with(cx, |e, _| e.completion_sources_for_test()).is_none());

    type_char(&ed, " ", cx);
    type_char(&ed, "p", cx);
    cx.run_until_parked();
    assert_eq!(asked.borrow().len(), 2);
    assert!(answer(1, &["perf_item_0", "other"], cx) > 0, "the list opened without a frame");
    assert_eq!(ed.read_with(cx, |e, _| e.completion_sources_for_test()), Some(vec![("perf_item_0".to_string(), Some("you.ext".to_string()))]));
}

#[gpui::test]
fn positioned_extension_completion_replaces_only_the_current_quoted_sql_token(cx: &mut TestAppContext) {
    let before = "SELECT '😀', o.";
    let suffix = "_tail\" FROM orders AS o;";
    let f = file("ranged-completion", &format!("{before}\"t{suffix}"));
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &f, cx);
    let asked: Rc<RefCell<Vec<mpsc::UnboundedSender<(String, ExtAnswer)>>>> = Rc::default();
    let log = asked.clone();
    let ask: ExtAsker = Rc::new(move |_: ExtQuery, _: &mut gpui::AsyncApp| {
        let (tx, answers) = mpsc::unbounded();
        let (alive, _) = oneshot::channel();
        log.borrow_mut().push(tx);
        Some(ExtReply { answers, _alive: alive })
    });
    ed.update(cx, |e, cx| {
        e.set_ext_language(Some(ExtLanguage { hover: false, completion: Some(vec!['.', '"']), completion_words: Vec::new(), ask }));
        e.set_cursor_for_test(before.chars().count() + 2, cx);
    });
    let suggestions = |cx: &mut VisualTestContext| {
        ed.read_with(cx, |e, _| e.completion_sources_for_test()).unwrap_or_default().into_iter().filter(|(_, source)| source.is_some()).count()
    };
    let answer = |request: usize, prefix_len: u32, cx: &mut VisualTestContext| {
        let start = u32::try_from(before.encode_utf16().count()).unwrap();
        let end = start + 1 + prefix_len + u32::try_from("_tail\"".len()).unwrap();
        let mut completion = item("total");
        completion.insert = "\"total\"".into();
        completion.range = Some(((0, start), (0, end)));
        asked.borrow()[request].unbounded_send(("you.sql".into(), ExtAnswer::Completion { items: vec![completion], incomplete: true })).unwrap();
        cx.run_until_parked();
    };

    type_char(&ed, "o", cx);
    cx.run_until_parked();
    type_char(&ed, "t", cx);
    cx.run_until_parked();
    assert_eq!(asked.borrow().len(), 1);
    answer(0, 2, cx);
    assert_eq!(asked.borrow().len(), 2, "an out-of-date ranged reply requests fresh positions");
    assert_eq!(suggestions(cx), 0);
    answer(1, 3, cx);
    assert_eq!(suggestions(cx), 1);

    type_char(&ed, "a", cx);
    assert_eq!(suggestions(cx), 0, "typing must immediately withdraw the old replacement range");
    cx.run_until_parked();
    assert_eq!(asked.borrow().len(), 3);
    answer(2, 4, cx);
    answer(2, 4, cx);
    assert_eq!(suggestions(cx), 1, "a provider refresh replaces its visible batch");
    cx.simulate_keystrokes("tab");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "SELECT '😀', o.\"total\" FROM orders AS o;");
}
