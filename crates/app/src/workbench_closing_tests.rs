use std::sync::Arc;

use gpui::{AppContext as _, BorrowAppContext as _, Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_workbench_tests::{fresh, open, setup};

/// A window with a terminal whose shell integration said that `command` runs. No shell is started.
fn window_running<'a>(name: &str, command: &str, cx: &'a mut TestAppContext) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let dir = fresh(name);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    wb.update(cx, |wb, cx| {
        let term = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        term.update(cx, |t, _| t.feed_for_test(format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07").as_bytes()));
        wb.terminals.push(term);
    });
    (wb, cx)
}

fn asks(cx: &mut VisualTestContext, question: crate::question::Question) {
    cx.run_until_parked();
    let (title, detail) = cx.pending_prompt().expect("a question");
    assert_eq!((title, Some(detail)), (question.title, question.detail));
}

#[gpui::test]
fn closing_an_agents_terminal_asks_by_default(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = window_running("agent-close", "claude", cx);
    let close = |cx: &mut VisualTestContext| wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Terminal: Kill All Terminals", window, cx));
    close(cx);
    asks(cx, crate::questions::close_agents(1));
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminal_count()), 1);
    close(cx);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Close");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminal_count()), 0);
}

#[gpui::test]
fn another_program_or_the_setting_never_does_not_ask(cx: &mut TestAppContext) {
    let (wb, cx) = window_running("agent-close-other", "make", cx);
    let leave = |cx: &mut VisualTestContext| wb.update_in(cx, |wb, window, cx| wb.ask_before_ending_agents(Leaving::Window, window, cx));
    assert!(!leave(cx), "a build asks only with \"running\"");
    let (wb, cx) = window_running("agent-close-never", "codex", cx);
    cx.update(|_, cx| cx.update_global::<Settings, _>(|s, _| s.terminal_confirm_close = "never".into()));
    assert!(!wb.update_in(cx, |wb, window, cx| wb.ask_before_ending_agents(Leaving::Window, window, cx)));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Terminal: Kill All Terminals", window, cx));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminal_count()), 0);
}

#[gpui::test]
fn closing_the_window_or_quitting_asks_and_a_no_keeps_both(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = window_running("agent-window", "claude", cx);
    assert!(!wb.update_in(cx, |wb, window, cx| wb.may_close_window(window, cx)), "held");
    asks(cx, crate::questions::close_window_with_agents(1));
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    wb.update_in(cx, |wb, window, cx| wb.confirm_quit(window, cx));
    // An output-only terminal is on no daemon: it ends with the app.
    asks(cx, crate::questions::quit_with_agents(1, None));
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminal_count()), 1);
}
