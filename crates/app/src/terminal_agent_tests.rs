use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;

type Said = Rc<RefCell<Vec<String>>>;

/// A terminal and the notices it causes.
fn setup(cx: &mut TestAppContext) -> (Entity<TerminalView>, Said, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    let said = Said::default();
    let sink = said.clone();
    cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| match event {
            TerminalEvent::Attention(message) => sink.borrow_mut().push(message.clone().unwrap_or_default()),
            TerminalEvent::AgentTurnComplete => sink.borrow_mut().push("turn".into()),
            _ => {}
        })
        .detach()
    });
    (term, said, cx)
}

fn feed(term: &Entity<TerminalView>, cx: &mut VisualTestContext, data: &str) {
    term.update(cx, |t, cx| {
        t.feed(data.as_bytes());
        t.drain_events(cx);
    });
    cx.run_until_parked();
}

/// The time between two notices goes by.
fn pause(term: &Entity<TerminalView>, cx: &mut VisualTestContext) {
    later(term, cx);
    cx.executor().advance_clock(NOTICE_EVERY);
    cx.run_until_parked();
}

/// The time of the last notice is long ago.
fn later(term: &Entity<TerminalView>, cx: &mut VisualTestContext) {
    term.update(cx, |t, _| t.status_told = None);
}

#[gpui::test]
fn a_reported_state_shows_and_says_once_that_it_waits(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (term, said, cx) = setup(cx);
    let state = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| (t.agent_state(), t.unseen_finish()));
    feed(&term, cx, "\x1b]7501;state=working:app=claude-code\x1b\\");
    assert_eq!(state(cx), (Some(AgentState::Working), None));
    feed(&term, cx, "\x1b]7501;state=blocked:kind=permission\x1b\\");
    assert_eq!(state(cx), (Some(AgentState::Waiting(Need::Permission)), Some(Finished::Attention)));
    feed(&term, cx, "\x07\x1b]9;Claude needs your permission\x07");
    assert_eq!(said.take(), ["Waiting for your permission"], "its bell and notification say the same");
    feed(&term, cx, "\x1b]7501;state=working\x1b\\");
    assert_eq!(state(cx), (Some(AgentState::Working), None), "answered");
    later(&term, cx);
    feed(&term, cx, "\x1b]7501;state=done\x1b\\\x1b]777;notify;Codeyard;agent-turn-complete\x07");
    assert_eq!(said.take(), ["turn"], "the hook of the guide says it too");
    assert_eq!(state(cx).0, Some(AgentState::Done));
}

#[gpui::test]
fn a_program_that_floods_states_causes_one_notice(cx: &mut TestAppContext) {
    let (term, said, cx) = setup(cx);
    for _ in 0..5 {
        feed(&term, cx, "\x1b]7501;state=blocked\x1b\\");
        feed(&term, cx, "\x1b]7501;state=working\x1b\\");
        feed(&term, cx, "\x1b]7501;state=error\x1b\\");
    }
    assert_eq!(said.borrow().len(), 1);
    pause(&term, cx);
    assert_eq!(said.borrow().len(), 2, "and the last one after a while");
    pause(&term, cx);
    assert_eq!(said.borrow().len(), 2);
}

/// Soon after a notice the next one waits, and says what holds by then.
#[gpui::test]
fn a_state_soon_after_a_notice_is_told_a_little_later(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (term, said, cx) = setup(cx);
    let unseen = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| t.unseen_finish());
    let (blocked, working, done) = ("\x1b]7501;state=blocked:kind=permission\x1b\\", "\x1b]7501;state=working\x1b\\", "\x1b]7501;state=done\x1b\\");
    feed(&term, cx, blocked);
    assert_eq!(said.take(), ["Waiting for your permission"]);
    feed(&term, cx, working);
    feed(&term, cx, blocked);
    assert_eq!((said.take(), unseen(cx)), (vec![], Some(Finished::Attention)), "flagged at once");
    pause(&term, cx);
    assert_eq!(said.take(), ["Waiting for your permission"]);
    feed(&term, cx, working);
    feed(&term, cx, done);
    assert_eq!((said.take(), unseen(cx)), (vec![], Some(Finished::AgentTurn)));
    pause(&term, cx);
    assert_eq!(said.take(), ["turn"]);
    // Answered or looked at before its time: nothing left to say.
    feed(&term, cx, working);
    feed(&term, cx, blocked);
    feed(&term, cx, working);
    pause(&term, cx);
    feed(&term, cx, blocked);
    assert_eq!(said.take(), ["Waiting for your permission"]);
    feed(&term, cx, working);
    feed(&term, cx, blocked);
    term.update(cx, |t, _| t.mark_seen());
    pause(&term, cx);
    assert_eq!(said.take(), Vec::<String>::new());
}

/// The flag is not the notice's: with `terminal.notifications` off a finished agent is still marked.
#[gpui::test]
fn without_notices_a_finished_agent_is_still_flagged(cx: &mut TestAppContext) {
    let (term, said, cx) = setup(cx);
    cx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().terminal_notifications = false);
    feed(&term, cx, "\x1b]7501;state=working\x1b\\\x1b]7501;state=done\x1b\\");
    assert_eq!(term.read_with(cx, |t, _| t.unseen_finish()), Some(Finished::AgentTurn));
    assert!(said.borrow().is_empty());
}

#[gpui::test]
fn a_killed_program_no_longer_works(cx: &mut TestAppContext) {
    let (term, _, cx) = setup(cx);
    feed(&term, cx, "\x1b]133;A\x07$ \x1b]133;B\x07claude\r\n\x1b]133;C\x07\x1b]7501;state=working\x1b\\");
    feed(&term, cx, "\x1b]133;D;137\x07\x1b]133;A\x07$ ");
    assert_eq!(term.read_with(cx, |t, _| t.agent_state()), None);
    feed(&term, cx, "\x1b]7501;state=working\x1b\\\x1bc");
    assert_eq!(term.read_with(cx, |t, _| t.agent_state()), None, "a reset forgets it");
}

/// The question whether the terminal understands is answered; what is replayed after a reconnect sets the state but tells no one.
#[gpui::test]
fn the_question_is_answered_and_a_replay_is_quiet(cx: &mut TestAppContext) {
    let (term, said, cx) = setup(cx);
    term.update(cx, |t, cx| {
        t.starting = true;
        t.feed_replayed(b"\x1b]7501;?\x07\x1b]7501;state=blocked\x1b\\", std::time::Duration::MAX, cx);
        assert!(t.pending_input.is_empty());
    });
    cx.run_until_parked();
    assert!(said.borrow().is_empty());
    assert_eq!(term.read_with(cx, |t, _| t.agent_state()), Some(AgentState::Waiting(Need::Unsaid)));
    feed(&term, cx, "\x1b]7501;?\x07");
    assert_eq!(term.update(cx, |t, _| std::mem::take(&mut t.pending_input)), SUPPORTED.as_bytes());
}
