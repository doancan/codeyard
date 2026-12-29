use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;

fn setup(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    cx.add_window_view(|_, cx| TerminalView::blank(Arc::new(host::local()), Some("/srv/ödeme".into()), None, cx))
}

fn after(term: &Entity<TerminalView>, cx: &mut VisualTestContext, data: &str) -> String {
    term.update(cx, |t, cx| {
        t.feed(data.as_bytes());
        t.drain_events(cx);
        t.title.to_string()
    })
}

/// The running command has run for longer than `NAMED_AFTER`.
fn wait(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    term.update(cx, |t, _| t.marks.started = t.marks.started.map(|started| started - NAMED_AFTER));
    cx.executor().advance_clock(NAMED_AFTER);
    cx.run_until_parked();
    term.read_with(cx, |t, _| t.title.to_string())
}

fn run(command: &str) -> String {
    format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07")
}

const END: &str = "\x1b]133;D;0\x07";

#[gpui::test]
fn a_terminal_is_named_after_its_folder_and_a_long_command(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    assert_eq!(after(&term, cx, "$ "), "ödeme");
    assert_eq!(after(&term, cx, "\x1b]7;file://box/srv/i%C5%9Fler\x07"), "işler");
    assert_eq!(after(&term, cx, &run("ls")), "işler", "not for a short command");
    assert_eq!(after(&term, cx, END), "işler");
    assert_eq!(wait(&term, cx), "işler", "it ended before");
    after(&term, cx, &run("npm run dev"));
    assert_eq!(wait(&term, cx), "npm run dev");
    assert_eq!(after(&term, cx, END), "işler");
    assert_eq!(term.read_with(cx, |t, _| t.fixed_title()), None, "never saved as a name of its own");
}

#[gpui::test]
fn a_programs_title_goes_with_the_program(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    assert_eq!(after(&term, cx, "\x1b]0;ali@box: ~\x07"), "ali@box: ~", "the shell's own title");
    assert_eq!(after(&term, cx, &run("ls")), "ali@box: ~", "no flicker for a short command");
    after(&term, cx, END);
    after(&term, cx, &run("vim notlar.txt"));
    assert_eq!(after(&term, cx, "\x1b]0;notlar.txt - VIM\x07"), "notlar.txt - VIM");
    // The title, the end and the prompt in one read.
    assert_eq!(after(&term, cx, &format!("\x1b]0;yeni.txt - VIM\x07{END}\x1b]133;A\x07$ ")), "ali@box: ~");
    assert_eq!(after(&term, cx, "\x1b]0;a\u{202e}b\u{200b} İş 👩‍💻\x07"), "ab İş 👩‍💻", "nothing hides or reorders in it");
    let long = "ş".repeat(5000);
    assert!(after(&term, cx, &format!("\x1b]0;{long}\x07")).len() <= MAX_TITLE);
}

/// A title that never ends is cut, and what follows it is shown.
#[gpui::test]
fn an_endless_title_is_cut_and_the_output_goes_on(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let name = after(&term, cx, &format!("\x1b]0;{}\x07ok", "x".repeat(2 << 20)));
    assert_eq!(name.len(), MAX_TITLE);
    assert_eq!(term.read_with(cx, |t, _| t.line_text(0)).as_deref(), Some("ok"));
}

#[gpui::test]
fn an_agent_is_named_with_what_it_does(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    after(&term, cx, &run("claude --continue"));
    assert_eq!(wait(&term, cx), "Claude Code");
    assert_eq!(after(&term, cx, "\x1b]0;✳ Giriş hatası\x07"), "Claude Code: Giriş hatası");
}

#[gpui::test]
fn a_given_name_stays(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    term.update(cx, |t, _| t.set_fixed_title("sunucu".into()));
    after(&term, cx, &run("claude"));
    assert_eq!(wait(&term, cx), "sunucu");
    assert_eq!(after(&term, cx, "\x1b]0;başka\x07"), "sunucu");
}
