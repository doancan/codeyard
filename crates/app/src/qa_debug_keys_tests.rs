//! Debug keys from the Debug Console's fields, with the scripted adapter (`dap::tests::write_fake_adapter`): F5 and the
//! step keys are not text, so the expression field and the filter let them through. Skipped without python3.

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::input::TextField;
use crate::qa_debug_jump_tests::{fake_project, log_lines, paused};
use crate::qa_integration_tests::wait_secs;
use crate::qa_workbench_tests::setup;
use crate::workbench::Workbench;

/// Pauses the program, shows the Debug Console and gives `field` (the expression field or the filter) the keyboard;
/// then `keys` there must send `request` to the adapter.
fn key_from_console_field(cx: &mut TestAppContext, name: &str, field: fn(&Workbench) -> Option<Entity<TextField>>, keys: &str, request: &str) {
    if !crate::test_lsp::have_python() {
        return;
    }
    let _en = crate::i18n::LangGuard::set("en");
    let (dir, log) = fake_project(name, "");
    let (wb, cx) = setup(cx);
    paused(&wb, &dir, cx);
    wb.update(cx, |wb, cx| wb.show_debug_console_for_test(cx));
    cx.run_until_parked();
    let field = wb.read_with(cx, |wb, _| field(wb)).expect("the console field");
    focus(&field, cx);
    cx.simulate_keystrokes(keys);
    wait_secs(cx, 10, request, |_| !log_lines(&log, request).is_empty());
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "", "the key typed nothing");
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Debug: Stop", window, cx));
    cx.run_until_parked();
}

fn focus(field: &Entity<TextField>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx)));
    cx.run_until_parked();
    assert!(cx.update(|window, cx| gpui::Focusable::focus_handle(field.read(cx), cx).is_focused(window)));
}

#[gpui::test]
fn f5_continues_from_the_console_expression_field(cx: &mut TestAppContext) {
    key_from_console_field(cx, "dbg-key-input", |wb| wb.console_input_entity_for_test(), "f5", "continue");
}

#[gpui::test]
fn f5_continues_from_the_console_filter(cx: &mut TestAppContext) {
    key_from_console_field(cx, "dbg-key-filter", |wb| wb.console_filter_entity_for_test(), "f5", "continue");
}

#[gpui::test]
fn f10_steps_from_the_console_filter(cx: &mut TestAppContext) {
    key_from_console_field(cx, "dbg-key-step", |wb| wb.console_filter_entity_for_test(), "f10", "next");
}
