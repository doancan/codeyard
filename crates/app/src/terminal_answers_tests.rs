//! What a program is told: in the order it asked, and never for output from before a reconnect.

use super::*;
use gpui::TestAppContext;

fn setup(cx: &mut TestAppContext) -> (gpui::Entity<TerminalView>, &mut gpui::VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, _| t.starting = true);
    cx.run_until_parked();
    (term, cx)
}

fn sent(term: &gpui::Entity<TerminalView>, cx: &mut gpui::VisualTestContext) -> String {
    term.update(cx, |t, cx| {
        t.drain_events(cx);
        String::from_utf8(std::mem::take(&mut t.pending_input)).unwrap()
    })
}

fn ask(term: &gpui::Entity<TerminalView>, cx: &mut gpui::VisualTestContext, data: &[u8]) -> String {
    term.update(cx, |t, _| t.feed(data));
    sent(term, cx)
}

#[gpui::test]
fn questions_are_answered_in_the_order_they_came(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let version = format!("\x1bP>|Codeyard {}\x1b\\", env!("CARGO_PKG_VERSION"));
    assert_eq!(ask(&term, cx, b"\x1b[>q\x1b[5n\x1b[>0q"), format!("{version}\x1b[0n{version}"));
    let (cell_w, cell_h, cols, rows) = term.read_with(cx, |t, _| {
        let size = t.pixel_size();
        (size.cell_width, size.cell_height, size.num_cols, size.num_lines)
    });
    assert!(cell_w > 1 && cell_h > cell_w);
    let want = format!("\x1b[6;{cell_h};{cell_w}t\x1b[4;{};{}t\x1b[8;{rows};{cols}t", cell_h * rows, cell_w * cols);
    assert_eq!(ask(&term, cx, b"\x1b[16t\x1b[14t\x1b[18t"), want, "the sizes agree with each other");
    assert_eq!(ask(&term, cx, b"\x1b[?2026h\x1b[5n\x1b[>q\x1b[?2026l"), format!("\x1b[0n{version}"), "also inside a synchronized update");
}

#[gpui::test]
fn a_program_learns_the_theme_and_hears_when_it_turns(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let set = |cx: &mut gpui::VisualTestContext, palette| {
        cx.update(|_, cx| cx.set_global(crate::ui::ActiveTheme(palette)));
        cx.run_until_parked();
    };
    set(cx, theme::DARK);
    assert_eq!(ask(&term, cx, b"\x1b[?996n\x1b[?2031$p"), "\x1b[?997;1n\x1b[?2031;2$y");
    set(cx, theme::LIGHT);
    assert_eq!(sent(&term, cx), "", "not asked for");
    assert_eq!(ask(&term, cx, b"\x1b[?996n\x1b[?1004;2031h\x1b[?2031$p"), "\x1b[?997;2n\x1b[?2031;1$y");
    set(cx, theme::DARK);
    assert_eq!(sent(&term, cx), "\x1b[?997;1n");
    set(cx, theme::DARK);
    assert_eq!(sent(&term, cx), "", "still dark");
    ask(&term, cx, b"\x1b[?2031l");
    set(cx, theme::LIGHT);
    assert_eq!(sent(&term, cx), "");
}

#[gpui::test]
fn focus_is_told_to_a_program_that_asked(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let focus = |cx: &mut gpui::VisualTestContext, on: bool| {
        term.update_in(cx, |t, window, _| if on { window.focus(&t.focus_handle) } else { window.blur() });
        cx.run_until_parked();
    };
    cx.update(|window, _| window.activate_window());
    focus(cx, true);
    assert_eq!(sent(&term, cx), "", "nobody asked");
    ask(&term, cx, b"\x1b[?1004h");
    focus(cx, false);
    focus(cx, true);
    assert_eq!(sent(&term, cx), "\x1b[O\x1b[I");
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!(sent(&term, cx), "\x1b[O", "another window is in front");
    ask(&term, cx, b"\x1b[?1004l");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(sent(&term, cx), "");
}

#[gpui::test]
fn a_killed_program_leaves_no_reports_for_the_shell(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    ask(&term, cx, b"\x1b]133;A\x07$ \x1b]133;B\x07vim\r\n\x1b]133;C\x07\x1b[?1004;2031h");
    let wishes = |cx: &mut gpui::VisualTestContext| term.read_with(cx, |t, _| (t.told.follows_theme, t.term.mode().contains(TermMode::FOCUS_IN_OUT)));
    assert_eq!(wishes(cx), (true, true));
    ask(&term, cx, b"\x1b]133;D;137\x07");
    assert_eq!(wishes(cx), (false, false));
}

/// What was asked before a reconnect gets no answer after it: the shell would show it as typed. Modes still count.
#[gpui::test]
fn replayed_output_is_never_answered(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    term.update(cx, |t, cx| {
        t.feed_replayed(b"\x1b[c\x1b[6n\x1b[>q\x1b[14t\x1b[?996n\x1b]11;?\x07\x1b[?u\x1b[>5u\x1b[?1004h", std::time::Duration::MAX, cx);
    });
    assert_eq!(sent(&term, cx), "");
    assert_eq!(ask(&term, cx, b"\x1b[?u"), "\x1b[?5u", "what comes now is answered");
    assert!(term.read_with(cx, |t, _| t.term.mode().contains(TermMode::FOCUS_IN_OUT)));
}

/// Nor is what an update asked that was still open then: its end comes in new output.
#[gpui::test]
fn an_update_open_at_the_end_of_replayed_output_is_not_answered(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let old = b"\x1b[?2026hold\x1b[c\x1b[>q";
    term.update(cx, |t, cx| {
        assert_eq!(t.feed_replayed(old, std::time::Duration::MAX, cx), old.len());
        assert!(t.replaying, "the update is still to be applied");
        t.feed_replayed(b"", std::time::Duration::MAX, cx);
        assert!(!t.replaying && t.screen_text().contains("old"));
    });
    assert_eq!(sent(&term, cx), "");
    assert_eq!(ask(&term, cx, b"\x1b[5n\x1b[?2026l"), "\x1b[0n");
}
