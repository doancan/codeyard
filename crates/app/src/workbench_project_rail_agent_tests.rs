//! What the list says of a project whose coding agent waits.
use super::*;

/// An agent looked at and left without an answer keeps its project waiting; that says nothing again, but a call from another of
/// the project's terminals does.
#[gpui::test]
fn an_agent_left_without_an_answer_keeps_its_project_waiting(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    // Without shells: the first prompt of one ends what the agent said.
    let [term, another] = second
        .update(cx, |wb, window, cx| {
            ["claude", "codex"].map(|name| {
                let term = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), name.into(), cx));
                wb.adopt_terminal(&term, window, cx);
                wb.terminals.push(term.clone());
                term
            })
        })
        .unwrap();
    cx.update(|cx| set_shown(first.window_id(), cx));
    first.update(cx, |wb, window, cx| wb.rail_review(window, cx)).unwrap();
    let id = second.window_id();
    let status = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        first.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == id)).unwrap().expect("read").status
    };
    let said = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        let notice = first.update(cx, |wb, _, _| wb.notice_text().inspect(|_| wb.clear_notice_for_test())).unwrap();
        notice.is_some_and(|notice| notice.contains("needs you"))
    };
    let print = |term: &Entity<TerminalView>, cx: &mut TestAppContext, output: &[u8]| term.update(cx, |t, cx| t.feed_and_report_for_test(output, cx));
    print(&term, cx, b"\x1b]7501;state=blocked:kind=permission\x1b\\");
    assert!(said(cx));
    term.update(cx, |t, _| t.mark_seen());
    first.update(cx, |wb, window, cx| wb.rail_review(window, cx)).unwrap();
    assert_eq!(status(cx), Status::Attention);
    assert!(!said(cx), "nothing new");
    print(&another, cx, b"\x1b]9;Codex asks\x07");
    assert!(said(cx), "another one calls");
    another.update(cx, |t, _| t.mark_seen());
    print(&term, cx, b"\x1b]7501;state=working\x1b\\");
    assert_eq!(status(cx), Status::Running, "answered");
}
