//! What the editor tells rust-analyzer so that its hover actions work (the commands it carries out, no Run and Debug lenses
//! next to the gutter marks), and the actions end to end: under a hover, in the picker and from a lens.

use gpui::TestAppContext;
use serde_json::{Value, json};

use crate::qa_integration_tests::wait_ticking;
use crate::qa_lsp_settings_tests::{dir, open_project, write_settings};
use crate::qa_workbench_tests::setup_with_config;
use crate::test_lsp::FakeServer;

const RUN_LENS: &str = "rust-analyzer.lens.run.enable";
const DEBUG_LENS: &str = "rust-analyzer.lens.debug.enable";

/// The server asks for the two lens keys when a file opens (900).
fn lens_question() -> Value {
    json!({ "on_open": [{ "id": 900, "method": "workspace/configuration", "params": { "items": [{ "section": RUN_LENS }, { "section": DEBUG_LENS }] } }] })
}

/// What the editor answered the server about the two lens keys, once it did.
fn lens_answer(cx: &mut TestAppContext, name: &str, server_settings: Value) -> Option<Value> {
    let d = dir(name);
    let fake = FakeServer::new(&d.join("server"), &lens_question())?;
    let (cfg, project) = (d.join("config"), d.join("project"));
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("Cargo.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    write_settings(&cfg, &fake, json!({ "settings": server_settings }), json!({}));
    let (wb, cx) = setup_with_config(cx, &cfg);
    open_project(&wb, cx, &project);
    wait_ticking(cx, "the answer", |_| fake.replies().iter().any(|r| r["id"] == 900));
    fake.replies().into_iter().find(|r| r["id"] == 900).map(|r| r["result"].clone())
}

/// The gutter marks already run and debug what rust-analyzer lists, so the server is told not to send the same as lenses.
#[gpui::test]
fn the_run_and_debug_lenses_are_off_by_default(cx: &mut TestAppContext) {
    let Some(answer) = lens_answer(cx, "hover-lens-default", json!({})) else { return };
    assert_eq!(answer, json!([false, false]));
}

/// A user who wants the lenses says so for the server, and gets them (each key on its own).
#[gpui::test]
fn a_lens_the_user_switched_on_stays_on(cx: &mut TestAppContext) {
    let Some(answer) = lens_answer(cx, "hover-lens-user", json!({ RUN_LENS: true })) else { return };
    assert_eq!(answer, json!([true, false]));
}

// --- The actions under a hover ---

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Entity, VisualTestContext};

use super::tests::{Fixture, LIB, fixture, fixture_with};
use crate::editor::{EditorEvent, EditorView};

/// A real answer of rust-analyzer 0.3.3113 (`testdata/rust-analyzer`), its demo folder replaced by `root`.
fn real(file: &str, root: &std::path::Path) -> Value {
    let text = std::fs::read_to_string(format!("{}/testdata/rust-analyzer/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    serde_json::from_str(&text.replace("/work/demo", &root.to_string_lossy().replace('\\', "/"))).unwrap()
}

fn root_of(name: &str) -> std::path::PathBuf {
    dir(&format!("rust-toolchain-{name}")).join("project")
}

fn editor(f: &mut Fixture) -> Entity<EditorView> {
    f.wb.read_with(f.cx, |wb, _| wb.active_editor_entity()).unwrap()
}

/// The events the editor sends the window, from now on.
fn events(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<String>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(ed, move |_, event: &EditorEvent, _| {
            sink.borrow_mut().push(match event {
                EditorEvent::RunRunnable(r) => format!("run {}", r.label),
                EditorEvent::DebugRunnable(r) => format!("debug {}", r.label),
                EditorEvent::ShowLocations { locs, what } => format!("list {} {what}", locs.len()),
                EditorEvent::OpenLocation { line, col, .. } => format!("open {line}:{col}"),
                _ => return,
            })
        })
        .detach();
    });
    seen
}

/// A fixture whose server answers every hover with `hover` (a function of the folder).
fn hover_fixture<'a>(cx: &'a mut TestAppContext, name: &str, hover: impl Fn(&std::path::Path) -> Value) -> Option<Fixture<'a>> {
    let scenario = json!({
        "capabilities": { "hoverProvider": true },
        "responses": { "textDocument/hover": { "result": hover(&root_of(name)) } },
    });
    fixture(cx, name, scenario, json!({}))
}

fn show_hover(f: &mut Fixture, ed: &Entity<EditorView>) {
    let ix = LIB.find("adds_up").unwrap();
    ed.update(f.cx, |e, cx| e.hover_at_for_test(ix, cx));
    f.cx.run_until_parked();
    f.cx.executor().advance_clock(Duration::from_millis(500));
    wait_ticking(f.cx, "the hover", |cx| ed.read_with(cx, |e, _| e.hover_text().is_some()));
}

/// The lines of the hover as the accessibility tree has them: (text, whether a click does something).
fn hover_lines(f: &mut Fixture, ed: &Entity<EditorView>) -> Vec<(String, bool)> {
    ed.read_with(f.cx, |e, _| e.a11y_popups(1.).hover.map(|h| h.lines.into_iter().map(|l| (l.text, l.opens)).collect()).unwrap_or_default())
}

fn click(f: &mut Fixture, ed: &Entity<EditorView>, text: &str) {
    let i = hover_lines(f, ed).iter().position(|(t, opens)| *opens && t == text).unwrap_or_else(|| panic!("no action {text:?}"));
    ed.update(f.cx, |e, cx| e.a11y_open_hover_line(i, text, cx));
    f.cx.run_until_parked();
}

/// The hover of a test shows the server's *Run Test* and *Debug* under its text. Run types the command Cargo is given into
/// the task terminal, as the gutter mark and the list do; the hover closes.
#[cfg(unix)]
#[gpui::test]
fn a_hover_shows_run_and_debug_and_run_runs_the_test(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-run", |root| real("hover-test.json", root)) else { return };
    let ed = editor(&mut f);
    let seen = events(&ed, f.cx);
    show_hover(&mut f, &ed);
    let lines = hover_lines(&mut f, &ed);
    assert_eq!(&lines[lines.len() - 2..], [("▶︎ Run Test".to_string(), true), ("⚙︎ Debug".to_string(), true)], "{lines:?}");
    assert!(lines[..lines.len() - 2].iter().all(|(_, opens)| !opens), "the server's text is not a link: {lines:?}");

    click(&mut f, &ed, "▶︎ Run Test");
    assert!(hover_lines(&mut f, &ed).is_empty(), "the hover closes");
    assert_eq!(*seen.borrow(), ["run test tests::adds_up"]);
    let (label, command) = f.wb.read_with(f.cx, |wb, _| wb.last_task_for_test()).expect("a test ran");
    assert_eq!(label, "test tests::adds_up");
    assert_eq!(command, "cargo test --package demo --lib -- tests::adds_up --exact --nocapture --include-ignored");
}

/// The pointer goes from the word down onto *Run Test* and clicks it: the hover stays open on the way (it is not text, but
/// it is the hover) and the click runs the test.
#[cfg(unix)]
#[gpui::test]
fn the_mouse_reaches_a_hover_link_and_clicks_it(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-mouse", |root| real("hover-test.json", root)) else { return };
    let ed = editor(&mut f);
    let seen = events(&ed, f.cx);
    let frame = |f: &mut Fixture| {
        f.cx.update(|window, _| window.refresh());
        f.cx.run_until_parked();
    };
    frame(&mut f);
    let word = ed.read_with(f.cx, |e, _| e.point_of_for_test(LIB.find("adds_up").unwrap())).expect("the word is painted");
    f.cx.simulate_mouse_move(word, None, gpui::Modifiers::none());
    f.cx.executor().advance_clock(Duration::from_millis(500));
    wait_ticking(f.cx, "the hover", |cx| ed.read_with(cx, |e, _| e.hover_text().is_some()));
    frame(&mut f);
    let link = ed.read_with(f.cx, |e, _| {
        let lines = e.a11y_popups(1.).hover.map(|h| h.lines).unwrap_or_default();
        lines.into_iter().find(|l| l.text == "▶︎ Run Test").and_then(|l| l.bounds)
    });
    let link = link.expect("the link is painted");
    let at = gpui::point(gpui::px(((link.x0 + link.x1) / 2.) as f32), gpui::px(((link.y0 + link.y1) / 2.) as f32));
    f.cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert!(!hover_lines(&mut f, &ed).is_empty(), "the hover stays open under the pointer");
    f.cx.simulate_click(at, gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert_eq!(*seen.borrow(), ["run test tests::adds_up"]);
}

/// The pointer rests on the end of the word, then glides in small steps down and right to *Debug*, crossing the rest of
/// the word's line (other characters) above the hover on the way: the hover stays and the first click lands.
#[cfg(unix)]
#[gpui::test]
fn a_glide_over_the_rest_of_the_line_keeps_the_hover_for_the_click(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-glide", |root| real("hover-test.json", root)) else { return };
    let ed = editor(&mut f);
    let seen = events(&ed, f.cx);
    f.cx.update(|window, _| window.refresh());
    f.cx.run_until_parked();
    // The last character of the word: the line goes on to its right with `() {`.
    let end = LIB.find("adds_up").unwrap() + "adds_up".len() - 1;
    let start = ed.read_with(f.cx, |e, _| e.point_of_for_test(end)).expect("the word is painted");
    f.cx.simulate_mouse_move(start, None, gpui::Modifiers::none());
    f.cx.executor().advance_clock(Duration::from_millis(500));
    wait_ticking(f.cx, "the hover", |cx| ed.read_with(cx, |e, _| e.hover_text().is_some()));
    f.cx.update(|window, _| window.refresh());
    f.cx.run_until_parked();
    let link = ed.read_with(f.cx, |e, _| {
        let lines = e.a11y_popups(1.).hover.map(|h| h.lines).unwrap_or_default();
        lines.into_iter().find(|l| l.text == "⚙︎ Debug").and_then(|l| l.bounds)
    });
    let link = link.expect("the link is painted");
    let to = gpui::point(gpui::px(((link.x0 + link.x1) / 2.) as f32), gpui::px(((link.y0 + link.y1) / 2.) as f32));
    const STEPS: usize = 24;
    for step in 1..=STEPS {
        let t = step as f32 / STEPS as f32;
        let at = gpui::point(start.x + (to.x - start.x) * t, start.y + (to.y - start.y) * t);
        f.cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        f.cx.run_until_parked();
        assert!(!hover_lines(&mut f, &ed).is_empty(), "the hover stays open at step {step} ({at:?})");
    }
    f.cx.simulate_click(to, gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert_eq!(*seen.borrow(), ["debug test tests::adds_up"]);
}

/// Resting on another character of the word's line, above the hover, asks about that character: the hover is kept only
/// while the pointer passes over the line, not while it rests there.
#[cfg(unix)]
#[gpui::test]
fn resting_on_the_rest_of_the_line_shows_its_own_hover(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-rest", |root| real("hover-test.json", root)) else { return };
    let ed = editor(&mut f);
    f.cx.update(|window, _| window.refresh());
    f.cx.run_until_parked();
    let word = LIB.find("adds_up").unwrap();
    let start = ed.read_with(f.cx, |e, _| e.point_of_for_test(word)).expect("the word is painted");
    f.cx.simulate_mouse_move(start, None, gpui::Modifiers::none());
    f.cx.executor().advance_clock(Duration::from_millis(500));
    wait_ticking(f.cx, "the hover", |cx| ed.read_with(cx, |e, _| e.hover_anchor_for_test() == Some(word)));
    f.cx.update(|window, _| window.refresh());
    f.cx.run_until_parked();
    // The brace after `adds_up()` on the same line, to the right of where the hover opened.
    let brace = word + LIB[word..].find('{').unwrap();
    let at = ed.read_with(f.cx, |e, _| e.point_of_for_test(brace)).expect("the brace is painted");
    f.cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert_eq!(ed.read_with(f.cx, |e, _| e.hover_anchor_for_test()), Some(word), "passing over keeps the hover");
    f.cx.executor().advance_clock(Duration::from_millis(500));
    // The pointer sits on the brace's right half, which the caret side of a click would also pick.
    let on_brace = |a: Option<usize>| a.is_some_and(|a| a == brace || a == brace + 1);
    wait_ticking(f.cx, "the brace's hover", |cx| ed.read_with(cx, |e, _| on_brace(e.hover_anchor_for_test())));
}

/// Debug asks the window to debug the runnable (the build and the session are the list's *Debug*).
#[cfg(unix)]
#[gpui::test]
fn the_debug_action_asks_to_debug_the_runnable(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-debug", |root| real("hover-test.json", root)) else { return };
    let ed = editor(&mut f);
    let seen = events(&ed, f.cx);
    show_hover(&mut f, &ed);
    ed.update(f.cx, |e, cx| {
        let i = e.a11y_popups(1.).hover.unwrap().lines.iter().position(|l| l.text == "⚙︎ Debug").unwrap();
        e.a11y_open_hover_line(i, "⚙︎ Debug", cx);
    });
    assert_eq!(*seen.borrow(), ["debug test tests::adds_up"]);
}

/// Implementations open the list of places, and *Go to* a type opens it; both from the real answers.
#[cfg(unix)]
#[gpui::test]
fn implementations_list_the_places_and_go_to_opens_the_type(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    for (name, field, title, expected) in [("hover-impls", "trait", "1 implementation", "list 1 results"), ("hover-goto", "local", "Go to Square", "open 4:11")]
    {
        let Some(mut f) = hover_fixture(cx, name, |root| real("hover-navigation.json", root)[field].clone()) else { return };
        let ed = editor(&mut f);
        let seen = events(&ed, f.cx);
        show_hover(&mut f, &ed);
        click(&mut f, &ed, title);
        assert_eq!(*seen.borrow(), [expected], "{name}");
    }
}

/// A hover without actions (a function that is no test) is just its text; one whose actions are of a kind the editor does
/// not know shows no link for them.
#[cfg(unix)]
#[gpui::test]
fn a_hover_without_known_actions_has_no_links(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-plain", |root| real("hover-add.json", root)) else { return };
    let ed = editor(&mut f);
    show_hover(&mut f, &ed);
    assert!(hover_lines(&mut f, &ed).iter().all(|(_, opens)| !opens));
}

/// A *Run Test* lens the user switched on runs through the same path as the hover action (the lens's command is the
/// editor's to carry out, not a request for the server).
#[cfg(unix)]
#[gpui::test]
fn a_run_lens_runs_on_the_client(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let name = "hover-lens";
    let scenario = json!({
        "capabilities": { "codeLensProvider": {} },
        "responses": { "textDocument/codeLens": { "result": real("code-lens-with-commands.json", &root_of(name))["with_commands"] } },
    });
    // The lenses are at lines 10 to 25 of the demo library, so the file has that many.
    let Some(mut f) = fixture_with(cx, name, scenario, json!({}), &"// a line\n".repeat(30)) else { return };
    let ed = editor(&mut f);
    ed.update(f.cx, |e, cx| e.schedule_lsp_extras(0, cx));
    wait_ticking(f.cx, "the lenses", |cx| ed.read_with(cx, |e, _| !e.lens_and_semantic_for_test().0.is_empty()));
    let seen = events(&ed, f.cx);
    ed.update(f.cx, |e, cx| e.set_cursor_line_col_for_test(14, 8, cx));
    f.run("Editor: Run Code Lens on This Line");
    f.cx.run_until_parked();
    assert_eq!(*seen.borrow(), ["run test tests::adds_up"]);
    assert!(f.fake.received("workspace/executeCommand").is_empty(), "nothing was sent to the server");
    let (_, command) = f.wb.read_with(f.cx, |wb, _| wb.last_task_for_test()).expect("a test ran");
    assert!(command.starts_with("cargo test --package demo --lib"), "{command}");
}

// --- *Rust: Hover Actions…* ---

/// The labels of the open picker, once it is there.
fn picker_labels(f: &mut Fixture) -> Vec<String> {
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some());
    f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).unwrap()
}

/// The command lists the actions under the hover at the cursor, whether or not a hover is showing; Enter on a row does what
/// the link does.
#[cfg(unix)]
#[gpui::test]
fn the_palette_lists_the_actions_at_the_cursor_and_runs_the_one_chosen(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-picker", |root| real("hover-test.json", root)) else { return };
    f.run("Rust: Hover Actions…");
    assert_eq!(picker_labels(&mut f), ["▶︎ Run Test", "⚙︎ Debug"]);
    let hover = f.wait_received("textDocument/hover");
    assert_eq!(hover.len(), 1, "one request for the cursor");
    f.cx.simulate_keystrokes("enter");
    f.cx.run_until_parked();
    let (label, command) = f.wb.read_with(f.cx, |wb, _| wb.last_task_for_test()).expect("a test ran");
    assert_eq!((label.as_str(), command.starts_with("cargo test --package demo --lib")), ("test tests::adds_up", true));
}

/// Places the server names open the list or the file, as from the link.
#[cfg(unix)]
#[gpui::test]
fn the_palette_opens_the_places_a_hover_action_names(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = hover_fixture(cx, "hover-picker-places", |root| real("hover-navigation.json", root)["trait"].clone()) else { return };
    f.run("Rust: Hover Actions…");
    assert_eq!(picker_labels(&mut f), ["1 implementation"]);
    f.cx.simulate_keystrokes("enter");
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the places", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some_and(|l| l.len() == 1));
    assert!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_details(cx)).unwrap()[0].contains("lib.rs"));
}

/// Nothing at the cursor to offer (no actions, or no answer) says so and opens nothing.
#[cfg(unix)]
#[gpui::test]
fn the_palette_says_when_there_is_nothing_to_show(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    for (name, hover) in [("hover-picker-none", json!(null)), ("hover-picker-plain", json!("plain"))] {
        let reply = hover.clone();
        let Some(mut f) = hover_fixture(cx, name, move |_| reply.clone()) else { return };
        f.run("Rust: Hover Actions…");
        f.wait_notice("Nothing to show for the item at the cursor");
        assert!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).is_none(), "{name}");
    }
    // A hover with text and no actions is the same.
    let Some(mut f) = hover_fixture(cx, "hover-picker-text", |root| real("hover-add.json", root)) else { return };
    f.run("Rust: Hover Actions…");
    f.wait_notice("Nothing to show for the item at the cursor");
}

/// In a file that is not Rust the command says so, as its neighbours do.
#[gpui::test]
fn the_palette_command_wants_a_rust_file(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = fixture(cx, "hover-picker-nofile", json!({}), json!({})) else { return };
    let other = crate::ui::local_path(&f.root.join("notes.txt"));
    std::fs::write(&other, "x").unwrap();
    f.wb.update_in(f.cx, |wb, window, cx| wb.open_file_in_root(other.clone(), window, cx));
    let wb = f.wb.clone();
    wait_ticking(f.cx, "notes.txt", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).as_deref() == Some(other.as_str()));
    f.run("Rust: Hover Actions…");
    f.wait_notice("Open a Rust file first");
}
