//! A connection that drops while the window takes its terminals back or gives them new shells: no shell is replaced without
//! proof that it is gone, and no view is lost. On a server made of channels, so the connection drops exactly there.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use super::*;
use crate::terminal::{Launch, TerminalView};

const FIRST_PTY: u32 = 2;
const NEW_SHELL: &str = "The session on the server had ended: this is a new shell";

/// The shells that run in the window's session, and how many were ever started.
#[derive(Default)]
struct Server {
    running: Mutex<Vec<u32>>,
    started: Mutex<Vec<Sender<host::PtyEvent>>>,
    /// The session of the first shells is over.
    lost: AtomicBool,
}

/// One connection to a [`Server`].
struct Link {
    server: Arc<Server>,
    session: String,
    local: Arc<dyn Host>,
    info: proto::HostInfo,
    /// Killed while the connection was down.
    unheard: Mutex<Vec<u32>>,
    /// The server says that the first shell ended meanwhile.
    ended_unseen: std::sync::atomic::AtomicBool,
    /// How many more times taking a shell back gets no answer, on a connection that is up.
    silent: AtomicUsize,
    down: AtomicBool,
    /// The server starts no shell.
    refuses: AtomicBool,
    /// The next start of a shell is cut off, and the connection is back before the window hears of either.
    blinks: AtomicBool,
    status: Sender<host::ConnStatus>,
    events: Mutex<Option<Receiver<host::ConnStatus>>>,
}

impl Link {
    fn new(server: &Arc<Server>, session: &str) -> Arc<Self> {
        let (status, events) = channel();
        Arc::new(Self {
            server: server.clone(),
            session: session.into(),
            local: Arc::new(host::local()),
            info: proto::HostInfo { resumed: true, ..host::local().info().clone() },
            unheard: Mutex::default(),
            ended_unseen: Default::default(),
            silent: AtomicUsize::new(0),
            down: AtomicBool::new(false),
            refuses: AtomicBool::new(false),
            blinks: AtomicBool::new(false),
            status,
            events: Mutex::new(Some(events)),
        })
    }

    fn dropped() -> host::HostError {
        host::HostError::Disconnected("the network went away".into())
    }

    fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// The connection is back; without `resumed` the server had ended the session and every shell in it.
    fn comes_back(&self, resumed: bool) {
        if !resumed {
            self.server.running.lock().unwrap().clear();
            self.server.lost.store(true, Ordering::SeqCst);
        }
        for pty in std::mem::take(&mut *self.unheard.lock().unwrap()) {
            self.pty_kill(pty);
        }
        self.status.send(host::ConnStatus::Connected { resumed }).unwrap();
    }

    fn is_down(&self) -> bool {
        self.down.load(Ordering::SeqCst)
    }
}

impl Host for Link {
    fn info(&self) -> &proto::HostInfo {
        &self.info
    }
    fn label(&self) -> String {
        "ssh://link".into()
    }
    fn is_remote(&self) -> bool {
        true
    }
    fn session(&self) -> Option<String> {
        Some(self.session.clone())
    }
    fn pty_ended_unseen(&self, pty: u32) -> bool {
        pty == FIRST_PTY && self.ended_unseen.load(Ordering::SeqCst)
    }
    fn retire(&self) -> Vec<u32> {
        self.set_down(true);
        // Its terminals' events end with it.
        self.server.started.lock().unwrap().iter_mut().for_each(|events| *events = channel().0);
        std::mem::take(&mut *self.unheard.lock().unwrap())
    }
    fn call(&self, req: proto::Request) -> host::Result<proto::Response> {
        match req {
            proto::Request::PtyList => Ok(proto::Response::PtyList(self.server.running.lock().unwrap().clone())),
            req => self.local.call(req),
        }
    }
    fn search(&self, q: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.local.search(q)
    }
    fn hash_tree(&self, r: &str, i: Vec<String>, g: bool, l: u32, o: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.local.hash_tree(r, i, g, l, o)
    }
    fn cancel(&self, id: u32) {
        self.local.cancel(id)
    }
    fn pty_spawn(&self, _: u16, _: u16, _: Option<String>, _: Option<String>) -> host::Result<host::Pty> {
        if self.blinks.swap(false, Ordering::SeqCst) {
            self.comes_back(true);
            return Err(Self::dropped());
        }
        if self.is_down() {
            return Err(Self::dropped());
        }
        let mut started = self.server.started.lock().unwrap();
        if self.refuses.load(Ordering::SeqCst) {
            return Err(host::HostError::Op(proto::Error::Other("no more terminals".into())));
        }
        let (tx, events) = channel();
        let id = FIRST_PTY + started.len() as u32;
        started.push(tx);
        self.server.running.lock().unwrap().push(id);
        Ok(host::Pty { id, events })
    }
    fn pty_spawn_ex(&self, spec: host::PtySpec) -> host::Result<host::Pty> {
        self.pty_spawn(spec.cols, spec.rows, spec.cwd, spec.shell)
    }
    fn pty_token(&self, pty: u32) -> host::Result<(String, String)> {
        if self.is_down() { Err(Self::dropped()) } else { Ok(("a".repeat(32), format!("{pty:032x}"))) }
    }
    fn pty_adopt(&self, pty: u32, _: String, _: String) -> host::Result<host::TakenBack> {
        if self.is_down() {
            return Err(Self::dropped());
        }
        if self.silent.load(Ordering::SeqCst) > 0 {
            self.silent.fetch_sub(1, Ordering::SeqCst);
            return Err(host::HostError::Op(proto::Error::Other("the agent did not answer".into())));
        }
        if !self.server.running.lock().unwrap().contains(&pty) {
            return Err(host::HostError::Op(proto::Error::NotFound("terminal".into())));
        }
        let (tx, events) = channel();
        self.server.started.lock().unwrap()[(pty - FIRST_PTY) as usize] = tx;
        Ok(host::TakenBack { pty: host::Pty { id: pty, events }, dropped: 0, from: 0, replayed: 0 })
    }
    fn pty_remains(&self, _: u32) -> Option<Vec<host::PtyEvent>> {
        (!self.server.lost.load(Ordering::SeqCst)).then(Vec::new)
    }
    fn pty_input(&self, _: u32, _: Vec<u8>) {}
    fn pty_resize(&self, _: u32, _: u16, _: u16) {}
    fn pty_kill(&self, pty: u32) {
        if self.is_down() {
            return self.unheard.lock().unwrap().push(pty);
        }
        self.server.running.lock().unwrap().retain(|p| *p != pty);
    }
    fn watch(&self, _: Vec<String>) {}
    fn fs_events(&self) -> Receiver<host::FsChanges> {
        channel().1
    }
    fn status_events(&self) -> Receiver<host::ConnStatus> {
        self.events.lock().unwrap().take().unwrap_or_else(|| channel().1)
    }
    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> host::Result<host::Proc> {
        self.local.proc_spawn(program, args, cwd)
    }
    fn proc_input(&self, _: u32, _: Vec<u8>) {}
    fn proc_kill(&self, _: u32) {}
}

fn attach(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, link: &Arc<Link>, folder: &str) {
    wb.update_in(cx, |wb, window, cx| {
        wb.remote.pending_path = Some(folder.into());
        wb.attach_host(link.clone(), "mess-d".into(), window, cx);
    });
}

fn attached(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    wait_ticking(cx, "the terminals placed", |cx| {
        cx.run_until_parked();
        wb.read_with(cx, |wb, _| wb.persist.pending_restore.is_none() && !wb.persist.term_restoring && !wb.terminals.is_empty())
    });
}

struct Fixture {
    server: Arc<Server>,
    link: Arc<Link>,
    term: Entity<TerminalView>,
    folder: String,
}

/// A window on a server with one terminal that shows "kept text".
fn fixture<'a>(cx: &'a mut gpui::TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut gpui::VisualTestContext, Fixture) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    restore_on(cx);
    let server = Arc::new(Server::default());
    let link = Link::new(&server, &host::random_token());
    let folder = ui::local_path(&crate::qa_workbench_tests::fresh(name));
    attach(&wb, cx, &link, &folder);
    cx.run_until_parked();
    wb.update_in(cx, |wb, window, cx| wb.new_terminal_launch(None, Launch::default(), window, cx));
    let term = wb.read_with(cx, |wb, _| wb.terminals[0].clone());
    wait_ticking(cx, "its token", |cx| term.read_with(cx, |t, _| t.token().is_some_and(|t| t.pty == FIRST_PTY)));
    server.started.lock().unwrap()[0].send(host::PtyEvent::Output(b"kept text\r\n".to_vec())).unwrap();
    shows(&term, cx, "kept text");
    (wb, cx, Fixture { server, link, term, folder })
}

impl Fixture {
    fn next_link(&self) -> Arc<Link> {
        Link::new(&self.server, &self.link.session)
    }

    fn started(&self) -> usize {
        self.server.started.lock().unwrap().len()
    }

    /// The same view, in its place.
    fn in_place(&self, wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.clone()), std::slice::from_ref(&self.term));
        shows(&self.term, cx, "kept text");
    }

    /// Output of shell `pty` reaches the view.
    fn hears(&self, cx: &mut gpui::VisualTestContext, pty: u32) {
        wait_ticking(cx, "its shell", |cx| self.term.read_with(cx, |t, _| t.pty_handle().is_some_and(|(_, id)| id == pty)));
        let text = format!("from-{pty}");
        self.server.started.lock().unwrap()[(pty - FIRST_PTY) as usize].send(host::PtyEvent::Output(text.clone().into_bytes())).unwrap();
        shows(&self.term, cx, &text);
    }

    fn waits(&self, cx: &mut gpui::VisualTestContext) {
        cx.run_until_parked();
        assert!(self.term.read_with(cx, |t, _| t.waits_for_its_shell() && !t.launch_failed() && !t.has_exited()));
    }

    /// The session ended and the connection drops again before the new shell is started.
    fn drops_during_the_restart(&self, cx: &mut gpui::VisualTestContext) {
        self.link.set_down(true);
        self.link.comes_back(false);
        wait_ticking(cx, "the start that fails", |cx| self.term.read_with(cx, |t, _| t.token().is_some_and(SavedPty::is_unstarted) && t.waits_for_its_shell()));
        self.waits(cx);
        assert_eq!(self.started(), 1);
    }

    fn has_one_new_shell(&self, cx: &mut gpui::VisualTestContext) {
        self.hears(cx, FIRST_PTY + 1);
        assert_eq!(self.term.read_with(cx, |t, _| t.scrollback_text()).matches(NEW_SHELL).count(), 1);
        assert_eq!(self.started(), 2);
    }
}

fn shows(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext, want: &str) {
    wait_ticking(cx, want, |cx| term.read_with(cx, |t, _| t.scrollback_text() + &t.screen_text()).contains(want));
}

/// The new connection drops while the terminals are taken back: the shell may still run, so the view waits with its token and
/// looks for it when the connection is back.
#[gpui::test]
fn a_drop_while_taking_back_keeps_the_view_for_its_shell(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-adopt");
    let token = fixture.term.read_with(cx, |t, _| t.token().cloned());
    let next = fixture.next_link();
    next.set_down(true);
    attach(&wb, cx, &next, &fixture.folder);
    attached(&wb, cx);
    fixture.in_place(&wb, cx);
    fixture.waits(cx);
    assert_eq!(fixture.term.read_with(cx, |t, _| t.token().cloned()), token);
    next.set_down(false);
    next.comes_back(true);
    fixture.hears(cx, FIRST_PTY);
    assert_eq!(fixture.started(), 1, "no second shell");
}

/// The same when the user reloads again instead of waiting.
#[gpui::test]
fn a_reload_finds_the_shell_a_dropped_reload_could_not_reach(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-adopt-reload");
    let next = fixture.next_link();
    next.set_down(true);
    attach(&wb, cx, &next, &fixture.folder);
    attached(&wb, cx);
    fixture.waits(cx);
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    attached(&wb, cx);
    fixture.in_place(&wb, cx);
    fixture.hears(cx, FIRST_PTY);
    assert_eq!(fixture.started(), 1);
}

/// The shell ended by itself and the server no longer knows how: the view stays ended and says so, also after another reload.
#[gpui::test]
fn a_shell_that_ended_unseen_stays_ended_and_says_that_its_code_is_not_known(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-ended");
    fixture.link.pty_kill(FIRST_PTY);
    for _ in 0..2 {
        attach(&wb, cx, &fixture.next_link(), &fixture.folder);
        attached(&wb, cx);
        fixture.in_place(&wb, cx);
        shows(&fixture.term, cx, "its exit code is not known");
        wait_ticking(cx, "its end", |cx| fixture.term.read_with(cx, |t, _| t.has_exited() && t.exit_code().is_none()));
        assert_eq!(fixture.term.read_with(cx, |t, _| t.scrollback_text()).matches("its exit code is not known").count(), 1);
    }
    assert_eq!(fixture.started(), 1);
}

/// The connection comes back and the server says that the session is over: now it is proven gone.
#[gpui::test]
fn a_waiting_view_gets_a_new_shell_once_its_own_is_proven_gone(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-adopt-gone");
    let next = fixture.next_link();
    next.set_down(true);
    attach(&wb, cx, &next, &fixture.folder);
    attached(&wb, cx);
    fixture.waits(cx);
    next.set_down(false);
    next.comes_back(false);
    fixture.has_one_new_shell(cx);
    fixture.in_place(&wb, cx);
}

/// A second reload while the first still takes the terminals back: the views go on to the newest connection, whichever restore
/// ends first.
#[gpui::test(iterations = 10)]
fn a_reload_during_a_reload_loses_no_view(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-twice");
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    while !wb.read_with(cx, |wb, _| wb.persist.term_restoring) {
        assert!(cx.executor().tick(), "the restore starts");
    }
    assert!(wb.read_with(cx, |wb, _| wb.terminals.is_empty()), "still on their way");
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    attached(&wb, cx);
    fixture.in_place(&wb, cx);
    fixture.hears(cx, FIRST_PTY);
    assert_eq!(fixture.started(), 1);
}

/// The connection drops again while the new shell is started: nothing is wrong with the shell, so it starts on the next
/// connection, whether that resumed the session or not.
#[gpui::test]
fn a_drop_during_the_restart_is_tried_again_on_the_next_connection(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-restart");
    fixture.drops_during_the_restart(cx);
    fixture.link.set_down(false);
    fixture.link.comes_back(true);
    fixture.has_one_new_shell(cx);
    fixture.in_place(&wb, cx);
}

/// The same when the connection is back before the window knows that the start was cut off, or right after.
#[gpui::test(iterations = 10)]
fn a_restart_cut_off_by_a_short_drop_is_tried_again(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-blink");
    fixture.link.blinks.store(true, Ordering::SeqCst);
    fixture.link.comes_back(false);
    fixture.has_one_new_shell(cx);
    fixture.in_place(&wb, cx);
}

/// The same when the user reloads: the text is still there.
#[gpui::test]
fn a_reload_after_a_drop_during_the_restart_keeps_the_text(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-restart-reload");
    fixture.drops_during_the_restart(cx);
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    attached(&wb, cx);
    fixture.in_place(&wb, cx);
    fixture.has_one_new_shell(cx);
}

/// A shell that the server refuses to start is not tried again at every connection; the text stays, also through a reload,
/// which tries once.
#[gpui::test]
fn a_shell_that_cannot_start_is_not_tried_in_a_loop(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-refused");
    fixture.link.refuses.store(true, Ordering::SeqCst);
    fixture.link.comes_back(false);
    wait_ticking(cx, "the refusal", |cx| fixture.term.read_with(cx, |t, _| t.launch_failed()));
    fixture.link.refuses.store(false, Ordering::SeqCst);
    for resumed in [true, false] {
        fixture.link.comes_back(resumed);
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    }
    assert_eq!(fixture.started(), 1);
    fixture.in_place(&wb, cx);
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    attached(&wb, cx);
    fixture.in_place(&wb, cx);
    fixture.has_one_new_shell(cx);
}

/// The shell ended while the network was dead and nobody had noticed: the terminal says so after the reconnect, and stays ended
/// when the session ends too.
#[gpui::test]
fn a_shell_found_ended_after_a_reconnect_is_shown_as_ended(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-gone");
    fixture.link.ended_unseen.store(true, Ordering::SeqCst);
    fixture.server.started.lock().unwrap()[0].send(host::PtyEvent::Exit(None)).unwrap();
    shows(&fixture.term, cx, "its exit code is not known");
    assert!(fixture.term.read_with(cx, |t, _| t.has_exited() && t.exit_code().is_none()));
    fixture.link.comes_back(false);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(fixture.started(), 1, "not replaced");
    fixture.in_place(&wb, cx);
}

impl Fixture {
    fn close(&self, wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
        wb.update_in(cx, |wb, window, cx| wb.close_terminal(0, window, cx));
        assert!(wb.read_with(cx, |wb, _| wb.terminals.is_empty()));
    }

    fn shell_is_ended(&self, cx: &mut gpui::VisualTestContext) {
        wait_ticking(cx, "the end of its shell", |_| self.server.running.lock().unwrap().is_empty());
        assert_eq!(self.started(), 1);
    }
}

/// Closed while it waits for its shell: the shell must not run on where nobody can reach it.
#[gpui::test]
fn closing_a_waiting_terminal_ends_its_shell_once_the_session_is_back(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-close");
    let next = fixture.next_link();
    next.set_down(true);
    attach(&wb, cx, &next, &fixture.folder);
    attached(&wb, cx);
    fixture.waits(cx);
    fixture.close(&wb, cx);
    assert_eq!(*fixture.server.running.lock().unwrap(), [FIRST_PTY], "the connection is down");
    next.set_down(false);
    next.comes_back(true);
    fixture.shell_is_ended(cx);
}

/// The same when a reload, not the reconnect, brings the session back.
#[gpui::test]
fn a_reload_ends_the_shells_of_terminals_closed_while_offline(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-close-reload");
    fixture.link.set_down(true);
    fixture.close(&wb, cx);
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    fixture.shell_is_ended(cx);
}

/// The app starts again and the connection drops while it takes the terminals back: there is no view from before, and the shell
/// may still run. A new view waits for it in its place.
#[gpui::test]
fn a_drop_while_taking_back_after_a_start_waits_for_the_shell_too(cx: &mut gpui::TestAppContext) {
    let (wb, cx, mut fixture) = fixture(cx, "link-start");
    let next = fixture.next_link();
    next.set_down(true);
    attach(&wb, cx, &next, &fixture.folder);
    // As after a start of the app: only what is saved.
    wb.update(cx, |wb, _| wb.persist.parked = None);
    attached(&wb, cx);
    let before = std::mem::replace(&mut fixture.term, wb.read_with(cx, |wb, _| wb.terminals[0].clone()));
    assert_ne!(before, fixture.term);
    fixture.waits(cx);
    assert_eq!(fixture.started(), 1, "no second shell");
    next.set_down(false);
    next.comes_back(true);
    fixture.hears(cx, FIRST_PTY);
    shows(&fixture.term, cx, "Reconnected to terminal session");
    assert_eq!(fixture.started(), 1);
}

/// The server is too busy to answer while the connection stays up: no reconnect will come to ask again.
#[gpui::test]
fn a_shell_whose_server_did_not_answer_is_asked_for_again(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-silent");
    let next = fixture.next_link();
    next.silent.store(3, Ordering::SeqCst);
    attach(&wb, cx, &next, &fixture.folder);
    attached(&wb, cx);
    fixture.waits(cx);
    fixture.hears(cx, FIRST_PTY);
    assert_eq!(fixture.started(), 1);
    fixture.in_place(&wb, cx);
}

/// The retry that waits must not keep a connection the window has left: it would say its goodbye only a minute later.
#[gpui::test]
fn a_retry_that_waits_lets_a_replaced_connection_go(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-silent-replaced");
    let silent = fixture.next_link();
    silent.silent.store(usize::MAX, Ordering::SeqCst);
    attach(&wb, cx, &silent, &fixture.folder);
    attached(&wb, cx);
    fixture.waits(cx);
    attach(&wb, cx, &fixture.next_link(), &fixture.folder);
    attached(&wb, cx);
    fixture.hears(cx, FIRST_PTY);
    let held = Arc::downgrade(&silent);
    drop(silent);
    // Well under the first wait.
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(held.strong_count(), 0, "still held");
}

/// A folder the shell or the person removed since is not where the next terminal can start, whether or not the shell beside
/// it still runs.
#[gpui::test]
fn a_split_beside_an_ended_terminal_does_not_start_in_a_folder_that_is_gone(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-split-gone");
    let (here, gone) = (format!("{}/here", fixture.folder), format!("{}/gone", fixture.folder));
    std::fs::create_dir(&here).unwrap();
    let split = |cx: &mut gpui::VisualTestContext, reported: &str| {
        let before = wb.read_with(cx, |wb, _| wb.terminals.len());
        fixture.term.update(cx, |t, _| t.feed_for_test(format!("\x1b]7;file://{reported}\x07").as_bytes()));
        wb.update_in(cx, |wb, window, cx| {
            wb.active_terminal = 0;
            wb.split_terminal(&crate::workbench::SplitTerminal, window, cx);
        });
        wait_ticking(cx, "the split", |cx| wb.read_with(cx, |wb, _| wb.terminals.len()) > before);
        wb.read_with(cx, |wb, cx| wb.terminals.last().unwrap().read(cx).start_dir())
    };
    fixture.server.started.lock().unwrap()[0].send(host::PtyEvent::Exit(Some(0))).unwrap();
    wait_ticking(cx, "its end", |cx| fixture.term.read_with(cx, |t, _| t.has_exited()));
    assert_eq!(split(cx, &here).as_deref(), Some(here.as_str()));
    assert_eq!(split(cx, &gone).as_deref(), Some(fixture.folder.as_str()));
}

/// Its number may be another terminal's by now: an ended terminal has nothing to end.
#[gpui::test]
fn closing_an_ended_terminal_sends_no_kill(cx: &mut gpui::TestAppContext) {
    let (wb, cx, fixture) = fixture(cx, "link-ended-close");
    fixture.server.started.lock().unwrap()[0].send(host::PtyEvent::Exit(Some(5))).unwrap();
    wait_ticking(cx, "its end", |cx| fixture.term.read_with(cx, |t, _| t.exit_code() == Some(5)));
    fixture.close(&wb, cx);
    assert_eq!(*fixture.server.running.lock().unwrap(), [FIRST_PTY], "the fake server drops a terminal only when it is killed");
}
