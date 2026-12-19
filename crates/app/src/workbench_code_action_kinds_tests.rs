//! Organize Imports, Source Action… and Refactor… against the scriptable fake server: what is asked for, what is applied
//! or listed, and what is said when the server has nothing.

use std::path::Path;

use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::*;
use crate::editor::EditorView;
use crate::qa_integration_tests::{notice, setup_with, wait_ticking};
use crate::qa_lsp_settings_tests::{dir, open_project};
use crate::settings::Settings;
use crate::test_lsp::FakeServer;

/// Imports out of order, with a Turkish name so the edit crosses non-ASCII text.
const UNSORTED: &str = "use çay::b;\nuse a::c;\n\npub fn f() {}\n";
const SORTED: &str = "use a::c;\nuse çay::b;\n\npub fn f() {}\n";

fn range(from: (u32, u32), to: (u32, u32)) -> Value {
    json!({ "start": { "line": from.0, "character": from.1 }, "end": { "line": to.0, "character": to.1 } })
}

/// The server answers every code action request with `actions`.
fn server(d: &Path, actions: Value) -> Option<FakeServer> {
    let capabilities = json!({ "textDocumentSync": { "openClose": true, "change": 1 }, "codeActionProvider": true });
    FakeServer::new(&d.join("server"), &json!({ "capabilities": capabilities, "responses": { "textDocument/codeAction": { "result": actions } } }))
}

struct Project<'a> {
    cx: &'a mut VisualTestContext,
    wb: Entity<Workbench>,
    ed: Entity<EditorView>,
    fake: FakeServer,
}

/// A project whose `src/lib.rs` reads `UNSORTED`; `actions(uri)` is what the server offers for it.
fn project<'a>(cx: &'a mut TestAppContext, name: &str, actions: impl FnOnce(&str) -> Value) -> Option<Project<'a>> {
    let d = dir(&format!("action-kinds-{name}"));
    let root = d.join("project");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let file = root.join("src/lib.rs");
    std::fs::write(&file, UNSORTED).unwrap();
    let uri = crate::lsp::path_to_uri(&crate::ui::local_path(&file));
    let fake = server(&d, actions(&uri))?;
    let settings = Settings { lsp_enabled: true, lsp_servers: vec![("rust".into(), Some(fake.command().into()))], ..Settings::default() };
    let (wb, cx) = setup_with(cx, settings);
    open_project(&wb, cx, &root);
    wait_ticking(cx, "the editor", |cx| wb.read_with(cx, |wb, _| wb.active_editor_entity().is_some()));
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wait_ticking(cx, "the server", |cx| ed.read_with(cx, |e, _| e.lsp_client().is_some()));
    Some(Project { cx, wb, ed, fake })
}

impl Project<'_> {
    fn run(&mut self, kind: ActionKind) {
        self.wb.update_in(self.cx, |wb, window, cx| wb.code_actions_of_kind(kind, window, cx));
    }

    /// The `context` and `range` of the last code action request, once it has arrived.
    fn asked(&mut self) -> (Value, Value) {
        let fake = &self.fake;
        wait_ticking(self.cx, "the request", |_| !fake.received("textDocument/codeAction").is_empty());
        let last = self.fake.received("textDocument/codeAction").pop().unwrap();
        (last["params"]["context"].clone(), last["params"]["range"].clone())
    }

    fn text(&mut self) -> String {
        self.ed.read_with(self.cx, |e, _| e.text())
    }
}

fn organize(uri: &str) -> Value {
    json!({ "title": "Organize imports", "kind": "source.organizeImports",
            "edit": { "changes": { uri: [{ "range": range((0, 0), (2, 0)), "newText": "use a::c;\nuse çay::b;\n" }] } } })
}

#[gpui::test]
fn organize_imports_asks_for_the_whole_file_and_applies_the_clean_up_as_one_undo(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut p) = project(cx, "organize", |uri| json!([{ "title": "Add missing semicolon", "kind": "quickfix" }, organize(uri)])) else { return };
    p.run(ActionKind::OrganizeImports);
    let (context, range_asked) = p.asked();
    assert_eq!(context["only"], json!(["source.organizeImports"]));
    assert_eq!(context["triggerKind"], json!(1), "asked for by the user");
    assert_eq!(range_asked, range((0, 0), (4, 0)), "the whole file, not the caret");
    let ed = p.ed.clone();
    wait_ticking(p.cx, "the clean-up", |cx| ed.read_with(cx, |e, _| e.text()) == SORTED);
    p.ed.update_in(p.cx, |e, window, cx| e.undo_edit(window, cx));
    assert_eq!(p.text(), UNSORTED, "one undo takes it back");
}

#[gpui::test]
fn without_a_clean_up_the_file_stays_and_the_status_bar_says_so(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut p) = project(cx, "organize-none", |_| json!([{ "title": "Extract function", "kind": "refactor.extract" }])) else { return };
    p.run(ActionKind::OrganizeImports);
    p.asked();
    let wb = p.wb.clone();
    wait_ticking(p.cx, "the notice", |cx| notice(&wb, cx) == "No import changes for this file");
    assert_eq!(p.text(), UNSORTED);
    assert!(p.wb.read_with(p.cx, |wb, cx| wb.overlay_labels(cx)).is_none(), "the refactoring is not offered instead");
}

#[gpui::test]
fn refactor_lists_only_refactorings_for_the_selection(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut p) = project(
        cx,
        "refactor",
        |uri| json!([organize(uri), { "title": "Extract into function", "kind": "refactor.extract.function" }, { "title": "Inline", "kind": "refactor.inline" }]),
    ) else {
        return;
    };
    p.ed.update(p.cx, |e, cx| e.set_selections_for_test(&[4..10], cx));
    p.run(ActionKind::Refactor);
    let (context, range_asked) = p.asked();
    assert_eq!(context["only"], json!(["refactor"]));
    assert_eq!(range_asked, range((0, 4), (0, 10)), "the selection");
    let wb = p.wb.clone();
    wait_ticking(p.cx, "the list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some());
    assert_eq!(p.wb.read_with(p.cx, |wb, cx| wb.overlay_labels(cx)), Some(vec!["Extract into function".to_string(), "Inline".to_string()]));
    assert_eq!(p.text(), UNSORTED, "nothing runs before a choice");
}

#[gpui::test]
fn source_action_lists_the_file_wide_actions_even_a_lone_one(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut p) = project(cx, "source", |uri| json!([organize(uri)])) else { return };
    p.run(ActionKind::Source);
    let (context, _) = p.asked();
    assert_eq!(context["only"], json!(["source"]));
    let wb = p.wb.clone();
    wait_ticking(p.cx, "the list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some());
    assert_eq!(p.wb.read_with(p.cx, |wb, cx| wb.overlay_labels(cx)), Some(vec!["Organize imports".to_string()]));
    assert_eq!(p.text(), UNSORTED);
}

/// The editor's context menu offers Organize Imports next to Refactor… and Source Action…, with its key, and choosing it
/// there applies the server's clean-up.
#[gpui::test]
fn organize_imports_is_in_the_editor_context_menu_with_its_key(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(p) = project(cx, "organize-menu", |uri| json!([organize(uri)])) else { return };
    p.wb.update_in(p.cx, |wb, window, cx| wb.open_editor_menu_for_test(window, cx));
    let items = p.wb.read_with(p.cx, |wb, cx| wb.menu.as_ref().expect("the menu opens").menu.read(cx).items().to_vec());
    let at = items.iter().position(|i| i.label == "Source Action…").expect("Source Action… is in the menu");
    assert_eq!(items[at - 1].label.as_ref(), "Refactor…");
    let organize_item = &items[at + 1];
    assert_eq!(organize_item.label.as_ref(), "Organize Imports", "right after Source Action…");
    assert!(!organize_item.separator, "in the same group");
    let key: &str = organize_item.shortcut.as_ref().map(|k| k.as_ref()).expect("its key is shown like the others'");
    if cfg!(target_os = "macos") {
        assert_eq!(key, "⌥⇧O", "in the order macOS menus use");
    }
    p.wb.update(p.cx, |wb, cx| wb.select_menu_for_test("Organize Imports", cx));
    let ed = p.ed.clone();
    wait_ticking(p.cx, "the clean-up", |cx| ed.read_with(cx, |e, _| e.text()) == SORTED);
}
