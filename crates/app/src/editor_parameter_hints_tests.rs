//! Trigger Parameter Hints against the scriptable fake server: the signature comes back by hand after the caret moved,
//! and the status bar says why when there is none.

use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::*;
use crate::qa_integration_tests::{notice, setup_with, wait_ticking};
use crate::qa_lsp_settings_tests::{dir, open_project};
use crate::settings::Settings;
use crate::test_lsp::FakeServer;
use crate::workbench::Workbench;

const SOURCE: &str = "fn toplam(a: i32, b: i32) -> i32 { a + b }\nfn main() { toplam(1, 2); }\n";

fn signature() -> Value {
    json!({ "signatures": [{ "label": "fn toplam(a: i32, b: i32) -> i32", "parameters": [{ "label": "a: i32" }, { "label": "b: i32" }] }],
            "activeSignature": 0, "activeParameter": 1 })
}

/// A project whose `src/lib.rs` reads `SOURCE`, served by a fake server with `capabilities` that answers signature help
/// with `answer`.
fn project<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    capabilities: Value,
    answer: Value,
) -> Option<(&'a mut VisualTestContext, Entity<Workbench>, Entity<EditorView>, FakeServer)> {
    let d = dir(&format!("parameter-hints-{name}"));
    let root = d.join("project");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), SOURCE).unwrap();
    let fake =
        FakeServer::new(&d.join("server"), &json!({ "capabilities": capabilities, "responses": { "textDocument/signatureHelp": { "result": answer } } }))?;
    let settings = Settings { lsp_enabled: true, lsp_servers: vec![("rust".into(), Some(fake.command().into()))], ..Settings::default() };
    let (wb, cx) = setup_with(cx, settings);
    open_project(&wb, cx, &root);
    wait_ticking(cx, "the editor", |cx| wb.read_with(cx, |wb, _| wb.active_editor_entity().is_some()));
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wait_ticking(cx, "the server", |cx| ed.read_with(cx, |e, _| e.lsp_client().is_some()));
    // The caret inside the call's second argument, reached by moving (not typing): no hint opens by itself.
    let at = SOURCE.find("(1, 2)").unwrap() + "(1, ".len();
    ed.update(cx, |e, cx| e.set_cursor_for_test(SOURCE[..at].chars().count(), cx));
    Some((cx, wb, ed, fake))
}

fn trigger(ed: &Entity<EditorView>, cx: &mut VisualTestContext) {
    ed.update_in(cx, |e, window, cx| e.trigger_parameter_hints(&TriggerParameterHints, window, cx));
}

fn with_hints() -> Value {
    json!({ "textDocumentSync": { "openClose": true, "change": 1 }, "signatureHelpProvider": { "triggerCharacters": ["(", ","] } })
}

#[gpui::test]
fn the_signature_of_the_call_around_the_caret_comes_back_by_hand(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some((cx, _, ed, fake)) = project(cx, "shown", with_hints(), signature()) else { return };
    assert_eq!(ed.read_with(cx, |e, _| e.signature_text()), None);
    trigger(&ed, cx);
    wait_ticking(cx, "the hint", |cx| ed.read_with(cx, |e, _| e.signature_text()).is_some());
    assert_eq!(ed.read_with(cx, |e, _| e.signature_text()).as_deref(), Some("fn toplam(a: i32, [b: i32]) -> i32"));
    let asked = fake.received("textDocument/signatureHelp").pop().unwrap();
    assert_eq!(asked["params"]["position"], json!({ "line": 1, "character": 22 }));
}

#[gpui::test]
fn outside_a_call_the_status_bar_says_there_is_no_hint(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some((cx, wb, ed, _)) = project(cx, "none", with_hints(), Value::Null) else { return };
    trigger(&ed, cx);
    wait_ticking(cx, "the notice", |cx| notice(&wb, cx) == "No parameter hints here");
    assert_eq!(ed.read_with(cx, |e, _| e.signature_text()), None);
}

#[gpui::test]
fn a_server_without_signature_help_is_not_asked(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let capabilities = json!({ "textDocumentSync": { "openClose": true, "change": 1 } });
    let Some((cx, wb, ed, fake)) = project(cx, "unsupported", capabilities, signature()) else { return };
    trigger(&ed, cx);
    wait_ticking(cx, "the notice", |cx| notice(&wb, cx) == "No parameter hints here");
    assert!(fake.received("textDocument/signatureHelp").is_empty());
}
