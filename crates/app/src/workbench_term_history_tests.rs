use super::*;
use crate::picker::Pick;

/// A workbench with an in-memory state store, workspace 7, and a terminal at its prompt that records what is typed.
fn setup(cx: &mut gpui::TestAppContext) -> (Entity<Workbench>, Entity<TerminalView>, &mut gpui::VisualTestContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let term = cx.new(TerminalView::input_probe);
    wb.update_in(cx, |wb, window, cx| {
        wb.persist.workspace_id = Some(7);
        wb.terminals.push(term.clone());
        wb.chrome.panel_open = true;
        wb.select_terminal(wb.terminals.len() - 1, window, cx);
    });
    term.update(cx, |t, _| t.feed_for_test(b"\x1b]133;A\x07$ \x1b]133;B\x07"));
    (wb, term, cx)
}

fn saved(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> Option<String> {
    wb.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(&history_key(7))))
}

fn confirm(wb: &Entity<Workbench>, index: usize, cx: &mut gpui::VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.on_terminal_pick_event(&PickerEvent::Confirm(Pick::Item { source: 0, index }), window, cx));
}

#[gpui::test]
fn recent_commands_are_saved_per_workspace_and_merged_with_other_windows(cx: &mut gpui::TestAppContext) {
    let (wb, _, cx) = setup(cx);
    wb.update_in(cx, |wb, _, cx| {
        wb.terminal_recorded(Entry::Command("cargo test".into()), cx);
        wb.terminal_recorded(Entry::Dir("/home/ayşe/proje".into()), cx);
    });
    let json = saved(&wb, cx).expect("saved in the state store");
    let back = RecentHistory::from_json(&json);
    assert_eq!((back.commands(), back.dirs()), (&["cargo test".to_string()][..], &["/home/ayşe/proje".to_string()][..]));
    // Another window of the workspace saved a command meanwhile: it is kept.
    wb.update_in(cx, |wb, _, cx| {
        let mut other = back.clone();
        other.record(Entry::Command("git status".into()));
        wb.persist.state.as_ref().unwrap().set(&history_key(7), &other.to_json()).unwrap();
        wb.terminal_recorded(Entry::Command("ls -la".into()), cx);
        assert_eq!(wb.recent_history(cx).commands(), ["ls -la", "git status", "cargo test"]);
    });
}

#[gpui::test]
fn with_persist_off_the_lists_last_for_the_session_and_clearing_removes_both(cx: &mut gpui::TestAppContext) {
    let (wb, _, cx) = setup(cx);
    wb.update_in(cx, |wb, _, cx| wb.terminal_recorded(Entry::Command("kept".into()), cx));
    cx.update(|_, cx| cx.global_mut::<Settings>().terminal_history_persist = false);
    wb.update_in(cx, |wb, _, cx| {
        wb.terminal_recorded(Entry::Command("session only".into()), cx);
        assert_eq!(wb.recent_history(cx).commands(), ["session only"], "the saved lists are not read either");
    });
    assert!(!saved(&wb, cx).unwrap().contains("session only"), "nothing new is saved");
    wb.update_in(cx, |wb, _, cx| {
        wb.clear_saved_terminal_history(cx);
        assert!(wb.recent_history(cx).commands().is_empty());
    });
    assert_eq!(saved(&wb, cx), None, "the saved lists are removed");
}

#[gpui::test]
fn a_recent_command_or_folder_is_typed_and_not_run(cx: &mut gpui::TestAppContext) {
    let (wb, term, cx) = setup(cx);
    wb.update_in(cx, |wb, _, cx| {
        wb.terminal_recorded(Entry::Command("echo 'İş'".into()), cx);
        wb.terminal_recorded(Entry::Dir("/tmp/my dir".into()), cx);
    });
    wb.update_in(cx, |wb, window, cx| wb.pick_recent_command(&RunRecentCommand, window, cx));
    assert!(wb.read_with(cx, |wb, _| matches!(wb.overlay.as_ref().map(|o| &o.kind), Some(OverlayKind::TerminalPick(TerminalPick::Commands(..))))));
    confirm(&wb, 0, cx);
    assert_eq!(term.read_with(cx, |t, _| String::from_utf8_lossy(t.recorded_input()).into_owned()), "echo 'İş'", "typed without Enter");
    assert!(wb.read_with(cx, |wb, _| wb.overlay.is_none()));
    wb.update_in(cx, |wb, window, cx| wb.pick_recent_directory(&GoToRecentDirectory, window, cx));
    confirm(&wb, 0, cx);
    // A terminal that does not name its shell runs the platform's: PowerShell on Windows.
    let cd = if cfg!(windows) { "Set-Location -LiteralPath '/tmp/my dir'" } else { "cd '/tmp/my dir'" };
    let typed = term.read_with(cx, |t, _| String::from_utf8_lossy(t.recorded_input()).into_owned());
    assert!(typed.ends_with(cd), "{typed}");
}

#[gpui::test]
fn nothing_is_offered_away_from_the_prompt_or_before_anything_was_recorded(cx: &mut gpui::TestAppContext) {
    let (wb, term, cx) = setup(cx);
    wb.update_in(cx, |wb, window, cx| wb.pick_recent_command(&RunRecentCommand, window, cx));
    assert!(wb.read_with(cx, |wb, _| wb.overlay.is_none()), "an empty list says so in a notice instead");
    wb.update_in(cx, |wb, _, cx| wb.terminal_recorded(Entry::Command("ls".into()), cx));
    term.update(cx, |t, _| t.feed_for_test(b"ls\r\n\x1b]133;C\x07"));
    wb.update_in(cx, |wb, window, cx| wb.pick_recent_command(&RunRecentCommand, window, cx));
    assert!(wb.read_with(cx, |wb, _| wb.overlay.is_none()), "a running program would read the text");
    assert!(term.read_with(cx, |t, _| t.recorded_input().is_empty()));
}
