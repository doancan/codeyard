//! `codeyard FILE` in the terminals of an SSH folder, over a real `sshd`, agent daemon and command. What the agent does by itself
//! (whom it asks, which editor Git gets, who is refused) is tested in `crates/agent/tests/remote_open.rs`.

use super::reconnect::{keep_through_a_drop, kept_terminal, reload, run_line, shown};
use super::*;
use crate::editor::EditorView;
use crate::terminal::TerminalView;

/// Waits with the clock going, for the window's look at the files that are waited for.
fn until(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, what: &str, mut done: impl FnMut(&mut gpui::VisualTestContext) -> bool) {
    let state = |cx: &mut gpui::VisualTestContext| {
        wb.read_with(cx, |wb, cx| {
            let tabs: Vec<_> = wb.all_editors().iter().map(|e| e.read(cx).path.clone()).collect();
            let text: Vec<_> = wb.all_terminals().iter().map(|t| t.read(cx).scrollback_text()).collect();
            format!("asked {:?}, tabs {tabs:?}, terminals {text:?}", wb.remote.opens.asked_for_test())
        })
    };
    crate::qa_integration_tests::wait_secs_describing(cx, 40, what, state, |cx| {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        done(cx)
    });
}

fn editor(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, path: &str) -> Option<Entity<EditorView>> {
    wb.read_with(cx, |wb, cx| {
        let host = &wb.remote.host;
        wb.all_editors().into_iter().find(|e| e.read(cx).path == path && e.read(cx).uses_host(host))
    })
}

fn opened(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, path: &str) -> Entity<EditorView> {
    until(wb, cx, &format!("{path} in a tab"), |cx| editor(wb, cx, path).is_some());
    editor(wb, cx, path).unwrap()
}

fn close(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, path: &str) {
    wb.update_in(cx, |wb, window, cx| {
        let ix = wb.tabs.editors.iter().position(|e| e.read(cx).path == path).expect("its tab");
        wb.close_editor_at(ix, window, cx);
    });
}

/// Replaces the text and saves it.
fn write(wb: &Entity<Workbench>, ed: &Entity<EditorView>, cx: &mut gpui::VisualTestContext, text: &str) {
    ed.update(cx, |e, cx| e.replace_all_text_for_test(text, cx));
    ed.update_in(cx, |e, _, cx| e.save_now(cx));
    until(wb, cx, "the file saved", |cx| ed.read_with(cx, |e, _| !e.is_dirty()));
}

/// The user types `line` in the terminal.
fn type_line(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext, line: &str) {
    go_to(term, cx);
    term.update(cx, |t, _| t.send(&format!("{line}\n")));
}

/// The user clicks into the terminal.
fn go_to(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext) {
    let term = term.clone();
    cx.update(|window, cx| window.focus(&term.focus_handle(cx)));
}

fn printed(wb: &Entity<Workbench>, term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext, want: &str) {
    until(wb, cx, want, |cx| shown(term, cx).lines().any(|l| l.trim_end().ends_with(want)));
}

/// How many commands wait for a file of this fixture, which they were given by its whole path.
fn waits(sshd: &crate::test_sshd::Sshd) -> usize {
    let out = std::process::Command::new("pgrep").arg("-f").arg(format!("^codeyard --wait {}/", sshd.dir.display())).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count()
}

/// Gives what was begun (a file that is read over SSH) the time to end, for something that must not happen.
fn settle(cx: &mut gpui::VisualTestContext) {
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    }
}

/// A command in `term` asks for `path`. `then` happens before the file is read. The server knows of no such command and says so
/// when it is answered.
fn ask(
    wb: &Entity<Workbench>,
    term: &Entity<TerminalView>,
    cx: &mut gpui::VisualTestContext,
    (open, path): (u64, String),
    then: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>),
) {
    wb.update_in(cx, |wb, window, cx| {
        let (_, pty) = term.read(cx).pty_handle().unwrap();
        wb.on_open_event(host::OpenEvent::Asked { open, pty, file: proto::FileToOpen { path, goto: None, wait: true } }, window, cx);
        then(wb, window, cx);
    });
    cx.run_until_parked();
}

struct Fixture {
    sshd: crate::test_sshd::Sshd,
    home: std::path::PathBuf,
    dir: std::path::PathBuf,
}

impl Fixture {
    fn start(name: &str) -> Option<Fixture> {
        let sshd = crate::test_sshd::start(name)?;
        let home = crate::qa_workbench_tests::fresh(&format!("{name}-home"));
        let dir = sshd.dir.join("project");
        std::fs::create_dir_all(&dir).unwrap();
        Some(Fixture { sshd, home, dir })
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    /// A terminal in the project's folder, with the keyboard. It ends when it cannot go there, before a command runs elsewhere.
    fn terminal(&self, wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> Entity<TerminalView> {
        let term = kept_terminal(wb, cx);
        run_line(&term, cx, &format!("cd '{}' || exit; echo in-$((40+2))", self.dir.display()), "in-42");
        go_to(&term, cx);
        term
    }

    /// Makes the folder a repository, and `term` a shell where nothing of this computer's Git settings counts.
    fn repository(&self, term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext) {
        let config = self.sshd.dir.join("gitconfig");
        std::fs::write(&config, "[user]\nname = T\nemail = t@example.com\n[commit]\ngpgsign = false\n").unwrap();
        type_line(
            term,
            cx,
            &format!("export GIT_CEILING_DIRECTORIES=\"$PWD/..\" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL='{}'; unset VISUAL EDITOR", config.display()),
        );
        run_line(term, cx, "git init -q && echo a > a.txt && git add a.txt; echo made-$?", "made-0");
    }

    fn last_message(&self) -> String {
        let out = std::process::Command::new("git").args(["log", "-1", "--format=%s"]).current_dir(&self.dir).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

/// From a terminal in a window of its own: the file opens in the project's window at the position, which stays in its folder and
/// trusts nothing new. A picker that is up is not disturbed.
#[gpui::test]
fn a_file_named_in_an_ssh_terminal_opens_in_its_window(cx: &mut gpui::TestAppContext) {
    let Some(f) = Fixture::start("remote-open") else { return };
    let elsewhere = f.sshd.dir.join("başka yer");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("ığ ü.rs"), "one\ntwo\nthree\n").unwrap();
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.active_terminal = 0;
        wb.detach_terminal(window, cx);
    });
    let trusted = |cx: &mut gpui::VisualTestContext| wb.read_with(cx, |wb, cx| [&f.dir, &elsewhere].map(|d| wb.is_trusted_root(&d.to_string_lossy(), cx)));
    cx.update(|_, cx| cx.global_mut::<Settings>().workspace_trust = true);
    assert_eq!(trusted(cx), [false, false]);
    // The user types in the terminal's own window.
    let own_window = wb.read_with(cx, |wb, _| wb.chrome.detached[0].window);
    let front = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            own_window.update(cx, |_, window, cx| {
                window.activate_window();
                window.focus(&term.focus_handle(cx));
            })
        })
        .unwrap();
        cx.run_until_parked();
    };
    // From a script: a shell in the C locale takes no Turkish letters from the keyboard.
    std::fs::write(f.dir.join("ask"), "codeyard '../başka yer/ığ ü.rs:2:3'\n").unwrap();
    let path = elsewhere.join("ığ ü.rs").to_string_lossy().into_owned();
    // This computer has a file of that name too, and it is in front: another file.
    wb.update_in(cx, |wb, window, cx| wb.open_file_on(wb.remote.local_host.clone(), path.clone(), window, cx));
    until(&wb, cx, "the local file", |cx| wb.read_with(cx, |wb, _| wb.tabs.editors.len() == 1));
    wb.update_in(cx, |wb, window, cx| wb.show_input(InputPurpose::FilterLog { path: String::new() }, "Question", "", "", window, cx));
    front(cx);
    type_line(&term, cx, "sh ./ask; echo ended-$?");
    until(&wb, cx, "the request", |cx| wb.read_with(cx, |wb, _| wb.remote.opens.asked_for_test().len() == 1));
    for _ in 0..10 {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    }
    assert!(editor(&wb, cx, &path).is_none() && wb.read_with(cx, |wb, _| wb.overlay.is_some()), "the question first");
    wb.update_in(cx, |wb, window, cx| wb.close_overlay(window, cx));
    front(cx);
    let ed = opened(&wb, cx, &path);
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (2, 3));
    printed(&wb, &term, cx, "ended-0");
    assert_eq!(trusted(cx), [false, false]);
    assert_eq!(wb.read_with(cx, |wb, cx| wb.root(cx)), Some(f.dir.to_string_lossy().into_owned()));

    // A file that does not exist yet is made when it is saved.
    type_line(&term, cx, "codeyard --wait yeni.txt; echo new-$?");
    let ed = opened(&wb, cx, &f.path("yeni.txt"));
    assert!(!f.dir.join("yeni.txt").exists());
    write(&wb, &ed, cx, "içerik\n");
    assert_eq!(std::fs::read_to_string(f.dir.join("yeni.txt")).unwrap(), "içerik\n");
    close(&wb, cx, &f.path("yeni.txt"));
    printed(&wb, &term, cx, "new-0");

    // A save that made the file and got no further: the next one goes on.
    type_line(&term, cx, "codeyard half.txt");
    let ed = opened(&wb, cx, &f.path("half.txt"));
    std::fs::write(f.dir.join("half.txt"), "").unwrap();
    // The folder's watcher tells of that file before the user saves again.
    ed.update(cx, |e, cx| {
        e.replace_all_text_for_test("whole\n", cx);
        e.on_disk_change(proto::ChangeKind::Created, cx);
    });
    settle(cx);
    assert_ne!(ed.read_with(cx, |e, _| e.status_for_test()).as_deref(), Some("conflict"));
    write(&wb, &ed, cx, "whole\n");
    assert_eq!(std::fs::read_to_string(f.dir.join("half.txt")).unwrap(), "whole\n");

    // One that another program makes meanwhile is not overwritten.
    type_line(&term, cx, "codeyard race.txt");
    let ed = opened(&wb, cx, &f.path("race.txt"));
    std::fs::write(f.dir.join("race.txt"), "theirs\n").unwrap();
    ed.update(cx, |e, cx| {
        e.replace_all_text_for_test("mine\n", cx);
        e.save_now(cx);
    });
    until(&wb, cx, "the conflict", |cx| ed.read_with(cx, |e, _| e.status_for_test().as_deref() == Some("conflict")));
    assert_eq!(std::fs::read_to_string(f.dir.join("race.txt")).unwrap(), "theirs\n");

    // Nor one that was deleted and made again, when the user saves before the new text was read.
    let half = f.dir.join("half.txt");
    let ed = editor(&wb, cx, &f.path("half.txt")).unwrap();
    std::fs::write(&half, "made again\n").unwrap();
    ed.update(cx, |e, cx| {
        e.replace_all_text_for_test("mine\n", cx);
        e.on_disk_change(proto::ChangeKind::Removed, cx);
        e.on_disk_change(proto::ChangeKind::Created, cx);
        e.save_now(cx);
    });
    until(&wb, cx, "the second conflict", |cx| ed.read_with(cx, |e, _| e.status_for_test().as_deref() == Some("conflict")));
    assert_eq!(std::fs::read_to_string(&half).unwrap(), "made again\n");
}

#[gpui::test]
fn git_commit_in_an_ssh_terminal_waits_for_the_tab(cx: &mut gpui::TestAppContext) {
    let Some(f) = Fixture::start("remote-commit") else { return };
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    f.repository(&term, cx);
    let message = f.path(".git/COMMIT_EDITMSG");
    // Saved and closed.
    type_line(&term, cx, "git commit -q; echo first-$?");
    let ed = opened(&wb, cx, &message);
    write(&wb, &ed, cx, "ilk değişiklik\n");
    assert_eq!(f.last_message(), "", "not before the tab is closed");
    close(&wb, cx, &message);
    printed(&wb, &term, cx, "first-0");
    assert_eq!(f.last_message(), "ilk değişiklik");
    // Closed as it was, in the moment it is there: Git finds no message.
    type_line(&term, cx, "git commit -q --allow-empty; echo second-$?");
    crate::qa_integration_tests::wait_secs(cx, 40, "the message in a tab", |cx| editor(&wb, cx, &message).is_some());
    close(&wb, cx, &message);
    printed(&wb, &term, cx, "second-1");
    // Ctrl+C in the terminal: nobody waits, and the tab is the user's to close.
    type_line(&term, cx, "codeyard --wait a.txt");
    opened(&wb, cx, &f.path("a.txt"));
    until(&wb, cx, "the command waits", |cx| wb.read_with(cx, |wb, _| wb.remote.opens.asked_for_test().len() == 1));
    term.update(cx, |t, _| t.send("\u{3}"));
    until(&wb, cx, "the request taken back", |cx| wb.read_with(cx, |wb, _| wb.remote.opens.asked_for_test().is_empty()));
    assert!(editor(&wb, cx, &f.path("a.txt")).is_some());
    assert_eq!(f.last_message(), "ilk değişiklik");
}

/// Reload Window takes the tabs away and brings them back, which is not the user closing them; a file outside the folder, whose
/// tab is not kept, is opened again. A tab closed while the connection is down ends the wait once it is back.
#[gpui::test]
fn a_wait_goes_on_through_a_reload_and_a_dropped_connection(cx: &mut gpui::TestAppContext) {
    let Some(mut f) = Fixture::start("remote-wait") else { return };
    let outside = f.sshd.dir.join("outside.txt");
    std::fs::write(&outside, "outside\n").unwrap();
    std::fs::write(f.dir.join("in.txt"), "in\n").unwrap();
    let outside = outside.to_string_lossy().into_owned();
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    let inside = f.path("in.txt");
    type_line(&term, cx, &format!("(codeyard --wait {inside}; echo in-$?) & (codeyard --wait {outside}; echo out-$?) & wait"));
    until(&wb, cx, "both requests", |cx| wb.read_with(cx, |wb, _| wb.remote.opens.asked_for_test().len() == 2));
    go_to(&term, cx);
    opened(&wb, cx, &inside);
    opened(&wb, cx, &outside);

    let before = wb.read_with(cx, |wb, _| wb.remote.host.clone());
    reload(&wb, cx);
    opened(&wb, cx, &inside);
    opened(&wb, cx, &outside);
    // The moment of a reload between the old tabs and the saved ones.
    wb.update_in(cx, |wb, window, cx| {
        wb.replace_root(wb.root(cx).unwrap(), cx);
        wb.step_opens(window, cx);
        let asked = wb.remote.opens.asked_for_test();
        assert!(asked.len() == 2 && !asked.iter().any(|a| a.contains("Over")), "{asked:?}");
    });
    opened(&wb, cx, &inside);
    opened(&wb, cx, &outside);
    // A window without a folder keeps its tabs through a reload, on the connection of before.
    let ed = editor(&wb, cx, &inside).unwrap();
    ed.update(cx, |e, cx| {
        e.move_to_host(before);
        e.replace_all_text_for_test("typed meanwhile\n", cx);
    });
    wb.update_in(cx, |wb, window, cx| wb.listen_opens(true, window, cx));
    assert_eq!(opened(&wb, cx, &inside), ed);
    write(&wb, &ed, cx, "saved after it\n");
    assert_eq!(std::fs::read_to_string(&inside).unwrap(), "saved after it\n");
    // Text that is carried along is there before the user can type: what they type while others still wait for their turn stays.
    ed.update(cx, |e, cx| e.replace_all_text_for_test("carried\n", cx));
    wb.update_in(cx, |wb, window, cx| {
        wb.reopen_asked(cx);
        let connected = std::mem::replace(&mut wb.remote.conn, crate::workbench::Conn::Reconnecting { alias: String::new(), attempt: 1 });
        wb.step_opens(window, cx);
        ed.update(cx, |e, cx| e.replace_all_text_for_test("typed since\n", cx));
        wb.remote.conn = connected;
        wb.step_opens(window, cx);
    });
    opened(&wb, cx, &outside);
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "typed since\n");
    // Another folder: what was not saved comes along, and no other tab pushes the file out.
    let ed = editor(&wb, cx, &inside).unwrap();
    ed.update(cx, |e, cx| e.replace_all_text_for_test("half a message\n", cx));
    let deeper = f.dir.join("deeper");
    std::fs::create_dir_all(&deeper).unwrap();
    wb.update(cx, |wb, cx| wb.replace_root(deeper.to_string_lossy().into_owned(), cx));
    opened(&wb, cx, &outside);
    until(&wb, cx, "the unsaved text", |cx| editor(&wb, cx, &inside).is_some_and(|e| e.read_with(cx, |e, _| e.is_dirty() && e.text() == "half a message\n")));
    let ed = editor(&wb, cx, &inside).unwrap();
    write(&wb, &ed, cx, "in\n");
    cx.update(|_, cx| {
        let settings = cx.global_mut::<Settings>();
        (settings.editor_limit_enabled, settings.editor_limit) = (true, 1);
    });
    for name in ["x.txt", "y.txt"] {
        std::fs::write(f.dir.join(name), "").unwrap();
        wb.update_in(cx, |wb, window, cx| wb.open_file_on(wb.remote.host.clone(), f.path(name), window, cx));
        opened(&wb, cx, &f.path(name));
    }
    assert!(editor(&wb, cx, &f.path("x.txt")).is_none(), "the limit is on");
    let term = wb.read_with(cx, |wb, _| wb.terminals[0].clone());
    for _ in 0..10 {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    }
    assert_eq!(waits(&f.sshd), 2, "{}", shown(&term, cx));
    close(&wb, cx, &outside);
    printed(&wb, &term, cx, "out-0");

    // Not through the clock from here: the window would never come to rest among so many attempts.
    keep_through_a_drop(&wb, cx, crate::terminal_session::MAX_SESSION_MINUTES);
    let status = wb.read_with(cx, |wb, _| wb.remote.host.status_events());
    let late = f.path("late.txt");
    std::fs::write(&late, "late\n").unwrap();
    f.sshd.stop_server();
    let dropped = status.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    assert!(matches!(dropped, host::ConnStatus::Reconnecting { .. }), "{dropped:?}");
    close(&wb, cx, &inside);
    wb.update_in(cx, |wb, window, cx| {
        wb.step_opens(window, cx);
        assert_eq!(wb.remote.opens.asked_for_test(), [format!("{inside} Over(Closed)")]);
        // Asked for just before the drop: reading it fails with the connection, which says nothing about the file.
        let file = proto::FileToOpen { path: late.clone(), goto: None, wait: true };
        let (_, pty) = term.read(cx).pty_handle().unwrap();
        window.focus(&term.focus_handle(cx));
        wb.on_open_event(host::OpenEvent::Asked { open: 1, pty, file }, window, cx);
        assert!(wb.remote.opens.asked_for_test()[1].contains("Opening"));
    });
    assert_eq!(waits(&f.sshd), 1, "it cannot know yet");
    f.sshd.restart_server();
    opened(&wb, cx, &late);
    printed(&wb, &term, cx, "in-0");
    until(&wb, cx, "nothing left", |cx| wb.read_with(cx, |wb, _| wb.remote.opens.asked_for_test().is_empty()));
    // The window goes before the server: it would keep the test waiting with a day of attempts.
    drop((ed, term));
    quit_over_ssh(wb, cx);
}

/// The terminals are kept for the next start, so Git is still there; its editor must fail, or it would commit what it finds.
#[gpui::test]
fn quitting_the_app_fails_a_commit_that_waits(cx: &mut gpui::TestAppContext) {
    let Some(f) = Fixture::start("remote-quit") else { return };
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    f.repository(&term, cx);
    type_line(&term, cx, "git commit -q; echo $? > status");
    let ed = opened(&wb, cx, &f.path(".git/COMMIT_EDITMSG"));
    write(&wb, &ed, cx, "not finished\n");
    drop((ed, term));
    quit_over_ssh(wb, cx);
    crate::qa_integration_tests::wait_secs(cx, 30, "git to end", |_| std::fs::read_to_string(f.dir.join("status")).is_ok_and(|s| s.ends_with('\n')));
    assert_eq!(std::fs::read_to_string(f.dir.join("status")).unwrap(), "1\n");
    assert_eq!(f.last_message(), "");
}

/// A file opens for the terminal the user is in. A program in another terminal, or in a loop, gets neither the keyboard nor
/// a pile of tabs.
#[gpui::test]
fn a_file_waits_until_the_user_goes_to_its_terminal(cx: &mut gpui::TestAppContext) {
    let Some(f) = Fixture::start("remote-gate") else { return };
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    for name in ["mine.txt", "theirs.txt"] {
        std::fs::write(f.dir.join(name), "").unwrap();
    }
    wb.update_in(cx, |wb, window, cx| wb.open_file_on(wb.remote.host.clone(), f.path("mine.txt"), window, cx));
    let mine = opened(&wb, cx, &f.path("mine.txt"));
    let typing_in_mine = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| mine.focus_handle(cx).contains_focused(window, cx));
    let notices = |cx: &mut gpui::VisualTestContext, words: &str| {
        wb.read_with(cx, |wb, _| wb.notice_history_with_detail()).iter().filter(|(_, text, _)| text.contains(words)).count()
    };
    assert!(typing_in_mine(cx));
    // The line runs while the user is in the editor.
    term.update(cx, |t, _| t.send("codeyard theirs.txt; echo theirs-$?\n"));
    until(&wb, cx, "the message", |cx| notices(cx, "wants to open theirs.txt") == 1);
    for _ in 0..10 {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    }
    assert!(typing_in_mine(cx) && editor(&wb, cx, &f.path("theirs.txt")).is_none());
    assert_eq!(notices(cx, "wants to open"), 1, "said once");
    let flagged = |cx: &mut gpui::VisualTestContext| term.read_with(cx, |t, _| t.unseen_finish()) == Some(crate::terminal::Finished::Attention);
    assert!(flagged(cx), "the terminal and its project show that they wait");
    go_to(&term, cx);
    let theirs = opened(&wb, cx, &f.path("theirs.txt"));
    assert!(cx.update(|window, cx| theirs.focus_handle(cx).contains_focused(window, cx)));
    printed(&wb, &term, cx, "theirs-0");
    assert!(!flagged(cx));

    // The user leaves for another window, and the command goes on to its next file: it opens in its own window, behind that one.
    std::fs::write(f.dir.join("behind.txt"), "").unwrap();
    let other = gpui::AnyWindowHandle::from(cx.add_window(|_, _| gpui::Empty));
    go_to(&term, cx);
    ask(&wb, &term, cx, (1, f.path("theirs.txt")), |_, _, cx| cx.defer(move |cx| other.update(cx, |_, window, _| window.activate_window()).unwrap()));
    ask(&wb, &term, cx, (2, f.path("behind.txt")), |_, _, _| ());
    opened(&wb, cx, &f.path("behind.txt"));
    assert!(cx.update(|_, cx| cx.active_window()) == Some(other), "it stays in front");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();

    type_line(&term, cx, "n=0; for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14; do codeyard loop$i.txt 2>/dev/null || n=$((n+1)); done; echo refused-$n");
    let refused =
        |cx: &mut gpui::VisualTestContext| shown(&term, cx).lines().find_map(|l| l.strip_prefix("refused-").and_then(|n| n.trim_end().parse::<usize>().ok()));
    until(&wb, cx, "the loop's end", |cx| {
        go_to(&term, cx);
        refused(cx).is_some()
    });
    let refused = refused(cx).unwrap();
    let loop_tabs = wb.read_with(cx, |wb, cx| wb.all_editors().iter().filter(|e| e.read(cx).path.contains("loop")).count());
    assert!(refused > 0 && notices(cx, "asks for many files") > 0);
    assert_eq!(loop_tabs + refused, 14, "the command fails for each file that is not opened");
    drop((term, mine, theirs));
    quit_over_ssh(wb, cx);
}

/// Reading a file can take long, and images share one view: neither gives a file the keyboard after the user has left.
#[gpui::test]
fn a_file_does_not_follow_the_user_who_left(cx: &mut gpui::TestAppContext) {
    let Some(f) = Fixture::start("remote-left") else { return };
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    std::fs::write(f.dir.join("mine.txt"), "").unwrap();
    wb.update_in(cx, |wb, window, cx| wb.open_file_on(wb.remote.host.clone(), f.path("mine.txt"), window, cx));
    let mine = opened(&wb, cx, &f.path("mine.txt"));
    let typing_in_mine = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| mine.focus_handle(cx).contains_focused(window, cx));

    let flagged = |cx: &mut gpui::VisualTestContext| term.read_with(cx, |t, _| t.unseen_finish()) == Some(crate::terminal::Finished::Attention);
    let mine_handle = cx.update(|_, cx| mine.focus_handle(cx));
    for name in ["late.txt", "ended.txt", "second.txt", "other.txt", "clicked.txt"] {
        std::fs::write(f.dir.join(name), "").unwrap();
    }
    let there = |cx: &mut gpui::VisualTestContext, name: &str| editor(&wb, cx, &f.path(name)).is_some();

    // The user goes on to another file while this one is still being read.
    go_to(&term, cx);
    ask(&wb, &term, cx, (1, f.path("late.txt")), |_, window, _| window.focus(&mine_handle));
    until(&wb, cx, "the file waits again", |cx| flagged(cx));
    assert!(typing_in_mine(cx) && !there(cx, "late.txt"));
    go_to(&term, cx);
    opened(&wb, cx, &f.path("late.txt"));

    // Its folder comes again while the user types elsewhere: the tab is back, behind theirs, once no question is up.
    close(&wb, cx, &f.path("late.txt"));
    type_line(&term, cx, "codeyard --wait late.txt; echo late-$?");
    opened(&wb, cx, &f.path("late.txt"));
    until(&wb, cx, "it is waited for", |cx| wb.read_with(cx, |wb, _| wb.remote.opens.asked_for_test().iter().any(|a| a.ends_with("Shown"))));
    wb.update_in(cx, |wb, window, cx| {
        wb.reopen_asked(cx);
        let tab = |wb: &Workbench, cx: &App, name: &str| wb.tabs.editors.iter().position(|e| e.read(cx).path == f.path(name)).unwrap();
        wb.close_editor_at(tab(wb, cx, "late.txt"), window, cx);
        wb.activate(tab(wb, cx, "mine.txt"), window, cx);
        wb.step_opens(window, cx);
        assert!(wb.remote.opens.asked_for_test()[0].contains("Opening"));
        wb.show_input(InputPurpose::FilterLog { path: String::new() }, "Question", "", "", window, cx);
    });
    settle(cx);
    assert!(!there(cx, "late.txt") && wb.read_with(cx, |wb, _| wb.overlay.is_some()));
    wb.update_in(cx, |wb, window, cx| {
        wb.close_overlay(window, cx);
        window.focus(&mine_handle);
    });
    opened(&wb, cx, &f.path("late.txt"));
    // Nor does it take the place of a file the user has just clicked.
    wb.update_in(cx, |wb, window, cx| {
        wb.reopen_asked(cx);
        let late = wb.tabs.editors.iter().position(|e| e.read(cx).path == f.path("late.txt")).unwrap();
        wb.close_editor_at(late, window, cx);
        wb.open_file_on(wb.remote.host.clone(), f.path("clicked.txt"), window, cx);
        wb.step_opens(window, cx);
        window.focus(&mine_handle);
    });
    opened(&wb, cx, &f.path("clicked.txt"));
    opened(&wb, cx, &f.path("late.txt"));
    close(&wb, cx, &f.path("clicked.txt"));
    wb.update_in(cx, |wb, window, cx| {
        let mine = wb.tabs.editors.iter().position(|e| e.read(cx).path == f.path("mine.txt")).unwrap();
        wb.activate(mine, window, cx);
    });
    assert!(typing_in_mine(cx) && wb.read_with(cx, |wb, cx| wb.active_editor().unwrap().read(cx).path == f.path("mine.txt")));
    assert!(!shown(&term, cx).contains("late-0"), "it still waits");
    close(&wb, cx, &f.path("late.txt"));
    printed(&wb, &term, cx, "late-0");

    // The command ends while its file is being read.
    go_to(&term, cx);
    ask(&wb, &term, cx, (2, f.path("ended.txt")), |wb, window, cx| wb.on_open_event(host::OpenEvent::Ended { open: 2 }, window, cx));
    settle(cx);
    assert!(!there(cx, "ended.txt"));

    // The user opens another file while this one is being read: that one stays in front.
    go_to(&term, cx);
    ask(&wb, &term, cx, (3, f.path("second.txt")), |wb, window, cx| wb.open_file_on(wb.remote.host.clone(), f.path("other.txt"), window, cx));
    opened(&wb, cx, &f.path("other.txt"));
    settle(cx);
    assert!(flagged(cx) && !there(cx, "second.txt"));

    // A question that is drawn in the window, as on Linux, keeps the keyboard: the command's next file waits.
    go_to(&term, cx);
    ask(&wb, &term, cx, (4, f.path("other.txt")), |_, _, _| ());
    cx.update(|window, cx| {
        cx.set_prompt_builder(gpui::fallback_prompt_renderer);
        crate::question::Question::new(gpui::PromptLevel::Warning, "Delete?").cancel("Cancel").button("Delete").ask(window, cx).detach();
    });
    let keyboard = cx.update(|window, cx| window.focused(cx));
    ask(&wb, &term, cx, (5, f.path("ended.txt")), |_, _, _| ());
    settle(cx);
    assert!(!there(cx, "ended.txt") && cx.update(|window, cx| window.focused(cx)) == keyboard);

    drop((term, mine));
    quit_over_ssh(wb, cx);
}

/// Images share one view. One that takes the place of another is not the user closing that one, who may have left by then.
#[gpui::test]
fn an_image_that_replaces_another_was_not_closed_by_the_user(cx: &mut gpui::TestAppContext) {
    let Some(f) = Fixture::start("remote-images") else { return };
    let (wb, cx) = ssh_window(cx, &f.home, &f.dir.to_string_lossy());
    let term = f.terminal(&wb, cx);
    for name in ["mine.txt", "text.txt", "next.txt"] {
        std::fs::write(f.dir.join(name), "").unwrap();
    }
    wb.update_in(cx, |wb, window, cx| wb.open_file_on(wb.remote.host.clone(), f.path("mine.txt"), window, cx));
    let mine = opened(&wb, cx, &f.path("mine.txt"));
    let mine_handle = cx.update(|_, cx| mine.focus_handle(cx));
    let shows = |cx: &mut gpui::VisualTestContext, name: &str| wb.read_with(cx, |wb, cx| wb.shows_file_of_host(&f.path(name), cx));
    go_to(&term, cx);
    ask(&wb, &term, cx, (4, f.path("1.png")), |_, _, _| ());
    std::thread::sleep(std::time::Duration::from_millis(500));
    ask(&wb, &term, cx, (5, f.path("2.png")), |_, _, _| ());
    assert!(shows(cx, "2.png"), "within two seconds");
    std::thread::sleep(std::time::Duration::from_millis(1600));
    ask(&wb, &term, cx, (6, f.path("3.png")), |_, window, _| window.focus(&mine_handle));
    assert!(cx.update(|window, cx| mine_handle.contains_focused(window, cx)) && !shows(cx, "3.png"));

    // A file of text that the user closes is, also when an image is waited for.
    type_line(&term, cx, "codeyard --wait 4.png & codeyard --wait text.txt");
    until(&wb, cx, "both", |cx| {
        go_to(&term, cx);
        shows(cx, "4.png") && editor(&wb, cx, &f.path("text.txt")).is_some()
    });
    std::thread::sleep(std::time::Duration::from_millis(2100));
    close(&wb, cx, &f.path("text.txt"));
    wb.update_in(cx, |wb, window, cx| {
        window.focus(&mine_handle);
        wb.step_opens(window, cx);
    });
    ask(&wb, &term, cx, (7, f.path("next.txt")), |_, _, _| ());
    opened(&wb, cx, &f.path("next.txt"));
    drop((term, mine));
    quit_over_ssh(wb, cx);
}
