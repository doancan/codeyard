//! Closing projects: what it asks first, and the welcome screen the last one leaves.
use super::*;

fn is_open(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.windows().iter().any(|h| h.window_id() == w.window_id()))
}

/// Close Project (the row's ×, the menu, ⇧⌘W) asks first while a command or an agent runs in the project, since closing it
/// ends them; Cancel keeps it, Close Project closes it. A project with nothing running closes without a word.
#[gpui::test]
fn closing_a_project_asks_first_while_a_command_runs(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let busy = running_project(cx, "rail-close-busy");
    busy.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "asks before ending the command");
    cx.simulate_prompt_answer(t("Cancel"));
    cx.run_until_parked();
    assert!(is_open(busy, cx), "Cancel keeps the project");
    busy.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer(t("Close Project"));
    cx.run_until_parked();
    assert!(!is_open(busy, cx), "closed once the person said so");
    let left: Vec<_> = cx.update(|cx| cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect());
    assert_eq!(left.len(), 1, "it was the last one: the welcome screen takes its place");
    assert!(left[0].read_with(cx, |wb, cx| !wb.holds_workspace(cx)).unwrap());

    let idle = open_window(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::project("rail-close-idle"));
    idle.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    idle.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "nothing runs: nothing to ask");
    assert!(!is_open(idle, cx));
}

/// A command that is alive but quiet (`sleep`, a REPL waiting for input) is not shown as running, yet closing still ends it,
/// so the question is still asked.
#[gpui::test]
fn closing_asks_while_a_quiet_command_is_alive(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let quiet = running_project(cx, "rail-close-quiet");
    let term = quiet.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, _| t.set_quiet_for_test(std::time::Duration::from_secs(60)));
    let status = quiet.update(cx, |wb, window, cx| {
        let me = window.window_handle().window_id();
        wb.rail_projects(window, cx).into_iter().find(|p| p.id == me).unwrap().status
    });
    assert_eq!(status.unwrap(), Status::Idle, "quiet for a minute: nothing happens");
    quiet.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "it still runs, and closing ends it");
    cx.simulate_prompt_answer(t("Cancel"));
}

/// The question names the project and how many commands or agents end with it.
#[test]
fn the_close_question_says_what_ends() {
    let q = crate::questions::close_project("erp", 2);
    assert_eq!(q.title, tf("Close {}?", &[&"erp"]));
    assert!(q.detail.as_deref().is_some_and(|d| d.contains('2')), "{:?}", q.detail);
    assert_eq!(q.buttons.first().map(String::as_str), Some(t("Close Project")));
}

/// The last project closed leaves the welcome screen, not an ended app; the welcome screen's own window just closes.
#[gpui::test]
fn closing_the_last_project_leaves_the_welcome_screen(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = projects_on(cx, &["last-a", "last-b"]);
    let windows = |cx: &mut TestAppContext| cx.update(|cx| cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect::<Vec<_>>());
    w[0].update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(windows(cx), [w[1]], "another project is open: no welcome screen");
    w[1].update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    let left = windows(cx);
    assert_eq!(left.len(), 1, "one window stays");
    assert_ne!(left[0], w[1], "a new one");
    assert!(left[0].read_with(cx, |wb, cx| !wb.holds_workspace(cx)).unwrap(), "and it is empty");
    left[0].update(cx, |wb, window, cx| wb.reopen_closed_project(&ReopenClosedProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(left[0].read_with(cx, |wb, cx| wb.holds_workspace(cx)).unwrap(), "Reopen Closed Project brings it back");
}

/// The last project with unsaved changes and no hot exit: it asks, Cancel keeps it, a yes leaves the welcome screen.
#[gpui::test]
fn closing_the_last_project_asks_about_unsaved_changes_first(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    cx.update(|cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.hot_exit = false));
    let dir = crate::qa_workbench_tests::project("rail-close-unsaved");
    std::fs::write(dir.join("a.txt"), "old").unwrap();
    let w = open_window(cx);
    w.update(cx, |wb, window, cx| wb.open_path(&ui::local_path(&dir), window, cx)).unwrap();
    cx.run_until_parked();
    w.update(cx, |wb, window, cx| wb.open_location(ui::local_path(&dir.join("a.txt")), 0, 0, window, cx)).unwrap();
    cx.run_until_parked();
    VisualTestContext::from_window(w.into(), cx).simulate_input("new ");
    let question = crate::questions::close_window_unsaved();
    for (button, closes) in [(question.buttons.last().unwrap(), false), (&question.buttons[0], true)] {
        w.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "it asks");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
        assert_eq!(!is_open(w, cx), closes, "{button}");
    }
    let left: Vec<_> = cx.update(|cx| cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect());
    assert!(left.len() == 1 && left[0].read_with(cx, |wb, cx| !wb.holds_workspace(cx)).unwrap(), "the welcome screen");
}
