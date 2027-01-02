use std::sync::atomic::Ordering;

use super::*;
use gpui::{Modifiers, ScrollDelta, TestAppContext, TouchPhase, VisualTestContext, point};

/// A remote host with deterministic spawn/transfer responses and recorded PTY input and cleanup.
pub(super) struct ImagePasteHost {
    local: Arc<dyn Host>,
    info: proto::HostInfo,
    pub(super) inputs: std::sync::Mutex<Vec<Vec<u8>>>,
    pub(super) uploads: std::sync::Mutex<Vec<Vec<u8>>>,
    killed: std::sync::Mutex<Vec<u32>>,
    fail: bool,
    remote: bool,
    /// How many are saved before `fail` begins.
    pub(super) good: std::sync::atomic::AtomicUsize,
    /// What was removed again.
    pub(super) removed: std::sync::Mutex<Vec<String>>,
    /// The bytes of each frame of an upload.
    pub(super) frames: std::sync::Mutex<Vec<usize>>,
    /// Set once this many frames have arrived.
    pub(super) cancel_after: std::sync::Mutex<Option<(usize, Arc<std::sync::atomic::AtomicBool>)>>,
    /// The connection is lost at the first frame of an upload.
    pub(super) lost: std::sync::atomic::AtomicBool,
    /// The upload that arrives in pieces: where its end is told, its size and what is there.
    arriving: std::sync::Mutex<Option<(std::sync::mpsc::Sender<host::ProcEvent>, usize, Vec<u8>)>>,
    /// What the next shell writes.
    pub(super) output: std::sync::Mutex<Option<std::sync::mpsc::Receiver<PtyEvent>>>,
    /// The program in front in its terminals.
    pub(super) foreground: std::sync::Mutex<Option<&'static str>>,
}

impl ImagePasteHost {
    pub(super) fn new(fail: bool) -> Arc<Self> {
        Self::with(fail, true)
    }

    /// A server runs Linux, whatever this computer runs: a Windows one takes no pictures.
    pub(super) fn with(fail: bool, remote: bool) -> Arc<Self> {
        let os = if remote { "linux" } else { std::env::consts::OS };
        Self::on(os, fail, remote)
    }

    /// One that runs `os`.
    pub(super) fn on(os: &str, fail: bool, remote: bool) -> Arc<Self> {
        let local: Arc<dyn Host> = Arc::new(host::local());
        Arc::new(Self {
            info: proto::HostInfo { os: os.into(), ..local.info().clone() },
            local,
            inputs: Default::default(),
            uploads: Default::default(),
            killed: Default::default(),
            fail,
            remote,
            good: Default::default(),
            removed: Default::default(),
            frames: Default::default(),
            cancel_after: Default::default(),
            lost: Default::default(),
            arriving: Default::default(),
            output: Default::default(),
            foreground: Default::default(),
        })
    }

    /// A frame of an upload is here.
    fn arrived(&self, bytes: usize) {
        let mut frames = self.frames.lock().unwrap();
        frames.push(bytes);
        if let Some((_, cancel)) = self.cancel_after.lock().unwrap().as_ref().filter(|(count, _)| frames.len() >= *count) {
            cancel.store(true, Ordering::Release);
        }
    }

    /// Whether the picture that is here now was saved.
    fn saved(&self, bytes: Vec<u8>) -> bool {
        let mut uploads = self.uploads.lock().unwrap();
        uploads.push(bytes);
        !self.fail || uploads.len() <= self.good.load(Ordering::Relaxed)
    }

    fn piece(&self, data: Vec<u8>) {
        self.arrived(data.len());
        let mut arriving = self.arriving.lock().unwrap();
        let Some((events, size, bytes)) = arriving.as_mut() else { return };
        bytes.extend(data);
        if self.lost.load(Ordering::Relaxed) {
            if self.fail {
                events.send(host::ProcEvent::Output(b"disk full\n".to_vec())).unwrap();
            }
            events.send(host::ProcEvent::Exit(None)).unwrap();
        } else if bytes.len() >= *size {
            let ended = if self.saved(std::mem::take(bytes)) {
                0
            } else {
                events.send(host::ProcEvent::Output(b"disk full\n".to_vec())).unwrap();
                1
            };
            events.send(host::ProcEvent::Exit(Some(ended))).unwrap();
        }
    }
}

impl Host for ImagePasteHost {
    fn info(&self) -> &proto::HostInfo {
        &self.info
    }
    fn label(&self) -> String {
        "ssh://fixture".into()
    }
    fn is_remote(&self) -> bool {
        self.remote
    }
    fn call(&self, request: proto::Request) -> host::Result<proto::Response> {
        if let proto::Request::ProcInput { data, .. } = request {
            self.piece(data);
            return Ok(proto::Response::Done);
        }
        self.local.call(request)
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
        let output = self.output.lock().unwrap().take();
        Ok(host::Pty { id: 7, events: output.unwrap_or_else(|| std::sync::mpsc::channel().1) })
    }
    fn pty_input(&self, _: u32, data: Vec<u8>) {
        self.inputs.lock().unwrap().push(data);
    }
    fn pty_resize(&self, _: u32, _: u16, _: u16) {}
    fn pty_status(&self, _: u32) -> host::PtyStatus {
        let name = self.foreground.lock().unwrap().map(str::to_string);
        host::PtyStatus { busy: Some(name.is_some()), name, cwd: None }
    }
    fn pty_kill(&self, id: u32) {
        self.killed.lock().unwrap().push(id);
    }
    fn watch(&self, _: Vec<String>) {}
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        self.local.fs_events()
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        self.local.status_events()
    }
    fn proc_spawn(&self, p: &str, a: Vec<String>, c: Option<String>) -> host::Result<host::Proc> {
        if p != "sh" {
            return self.local.proc_spawn(p, a, c);
        }
        let (events, received) = std::sync::mpsc::channel();
        events.send(host::ProcEvent::Output(b"codeyard-picture:/tmp/codeyard-paste-Abc123XY/image.png\n".to_vec())).unwrap();
        *self.arriving.lock().unwrap() = Some((events, a.last().unwrap().parse().unwrap(), Vec::new()));
        Ok(host::Proc { id: 1, events: received })
    }
    fn proc_input(&self, _: u32, _: Vec<u8>) {}
    fn proc_kill(&self, _: u32) {
        *self.arriving.lock().unwrap() = None;
    }
    fn exec(&self, program: &str, args: &[&str], _: Option<&str>, stdin: Option<Vec<u8>>) -> host::Result<host::ExecOutput> {
        if program == "rm" {
            self.removed.lock().unwrap().extend(args.last().map(|path| path.to_string()));
            return Ok(host::ExecOutput { code: Some(0), stdout: vec![], stderr: vec![] });
        }
        let bytes = stdin.unwrap();
        self.arrived(bytes.len());
        if self.lost.load(Ordering::Relaxed) {
            return Err(host::HostError::Disconnected("connection lost".into()));
        }
        Ok(if self.saved(bytes) {
            host::ExecOutput { code: Some(0), stdout: b"/tmp/codeyard-paste-Abc123XY/image.png".to_vec(), stderr: vec![] }
        } else {
            host::ExecOutput { code: Some(1), stdout: vec![], stderr: b"disk full".to_vec() }
        })
    }
}

#[gpui::test]
fn image_paste_survives_the_shell_finishing_startup_during_upload(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    term.update(cx, |term, cx| {
        term.starting = true;
        term.paste_image(gpui::Image::from_bytes(gpui::ImageFormat::Png, b"\x89PNG\r\n\x1a\nimage".to_vec()), cx);
        // The spawn reply arrives before the upload reply.
        term.pty = Some(7);
        term.starting = false;
        term.feed(b"\x1b[?2004h");
    });
    cx.run_until_parked();
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"\x1b[200~/tmp/codeyard-paste-Abc123XY/image.png\x1b[201~".to_vec()]);
}

#[gpui::test]
fn closing_a_terminal_during_image_upload_suppresses_the_late_error(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(true);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    let errors = Rc::new(RefCell::new(Vec::new()));
    let captured = errors.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| {
            if let TerminalEvent::ImagePasteFailed(error) = event {
                captured.borrow_mut().push(error.clone());
            }
        })
    });
    term.update(cx, |term, cx| {
        term.pty = Some(7);
        term.paste_image(gpui::Image::from_bytes(gpui::ImageFormat::Png, b"\x89PNG\r\n\x1a\nimage".to_vec()), cx);
        term.kill();
    });
    cx.run_until_parked();
    assert!(host.inputs.lock().unwrap().is_empty());
    assert!(errors.borrow().is_empty(), "a closed terminal must not raise late upload notices");
}

#[gpui::test]
fn typing_before_the_shell_starts_is_delivered_after_startup(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let (_term, cx) = cx.add_window_view(|window, cx| {
        let mut term = TerminalView::new(host.clone(), None, None, cx);
        for key in ["x", "enter"] {
            term.on_key_down(&KeyDownEvent { keystroke: gpui::Keystroke::parse(key).unwrap(), is_held: false }, window, cx);
        }
        term
    });
    cx.run_until_parked();
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"x\r".to_vec()]);
}

#[gpui::test]
fn an_open_terminal_receives_commands_queued_during_startup(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let _term = cx.new(|cx| {
        let mut term = TerminalView::new(host.clone(), None, None, cx);
        term.send("queued command");
        term
    });
    cx.run_until_parked();
    assert!(host.killed.lock().unwrap().is_empty());
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"queued command".to_vec()]);
}

#[gpui::test]
fn closing_a_terminal_before_spawn_finishes_kills_the_late_shell(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let term = cx.new(|cx| {
        let mut term = TerminalView::new(host.clone(), None, None, cx);
        term.send("queued command");
        term.kill();
        term
    });
    cx.run_until_parked();
    assert_eq!(*host.killed.lock().unwrap(), vec![7]);
    assert!(host.inputs.lock().unwrap().is_empty(), "a cancelled shell must not receive queued commands");
    assert!(term.read_with(cx, |term, _| term.pty.is_none()));
}

#[gpui::test]
fn dropping_a_terminal_before_spawn_finishes_kills_the_late_shell(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let term = cx.new(|cx| TerminalView::new(host.clone(), None, None, cx));
    drop(term);
    cx.run_until_parked();
    assert_eq!(*host.killed.lock().unwrap(), vec![7]);
}

#[gpui::test]
fn ctrl_v_transfers_a_remote_clipboard_image_as_bracketed_path(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    term.update_in(cx, |t, window, cx| {
        t.pty = Some(7);
        t.feed(b"\x1b[?2004h");
        t.focus_handle.focus(window);
        cx.notify();
    });
    let data = b"\x89PNG\r\n\x1a\nimage".to_vec();
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, data.clone());
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert_eq!(*host.uploads.lock().unwrap(), vec![data]);
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"\x1b[200~/tmp/codeyard-paste-Abc123XY/image.png\x1b[201~".to_vec()]);
}

/// A screenshot on the clipboard and nothing else: Paste (⌘V) puts a file's path into a local terminal too, as it does into a remote one.
#[cfg(unix)]
#[gpui::test]
fn paste_saves_a_local_screenshot_and_types_its_path(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::with(false, false);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    term.update_in(cx, |t, window, cx| {
        t.pty = Some(7);
        t.feed(b"\x1b[?2004h");
        t.focus_handle.focus(window);
        cx.notify();
    });
    let data = b"\x89PNG\r\n\x1a\nimage".to_vec();
    cx.write_to_clipboard(ClipboardItem::new_image(&gpui::Image::from_bytes(gpui::ImageFormat::Png, data.clone())));
    term.update_in(cx, |t, window, cx| t.paste(&TermPaste, window, cx));
    cx.run_until_parked();
    assert_eq!(*host.uploads.lock().unwrap(), vec![data]);
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"\x1b[200~/tmp/codeyard-paste-Abc123XY/image.png\x1b[201~".to_vec()]);
    // Text beside the picture wins: nothing more is saved.
    cx.write_to_clipboard(ClipboardItem::new_string("echo hi".into()));
    term.update_in(cx, |t, window, cx| t.paste(&TermPaste, window, cx));
    cx.run_until_parked();
    assert_eq!(host.uploads.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[gpui::test]
fn clipboard_image_reaches_a_real_ssh_terminal_program(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};

    let Some(sshd) = crate::test_sshd::start("terminal-image-paste") else { return };
    let host: Arc<dyn Host> = Arc::new(host::ssh::connect(crate::test_sshd::ALIAS, &crate::bundled_agents::discover(), |_| {}).unwrap());
    let destination = sshd.dir.join("pasted-image.png");
    let script = "stty -echo; printf '__IMAGE_READY__\\n'; IFS= read -r image; \
        case \"$image\" in /tmp/codeyard-paste-????????/image.png) ;; *) exit 17;; esac; \
        trap 'rm -rf -- \"${image%/*}\"' EXIT; cat -- \"$image\" > \"$1\" && printf '__IMAGE_SAVED__\\n'";
    let pty = host
        .pty_spawn_ex(host::PtySpec {
            cols: 80,
            rows: 24,
            cwd: Some(crate::ui::local_path(&sshd.dir)),
            shell: Some("/bin/sh".into()),
            args: Some(vec!["-c".into(), script.into(), "codeyard-image-fixture".into(), crate::ui::local_path(&destination)]),
            ..Default::default()
        })
        .unwrap();
    let wait_for = |marker: &[u8]| {
        let deadline = Instant::now() + Duration::from_secs(10 * crate::test_sshd::timeout_scale());
        let mut output = Vec::new();
        while !output.windows(marker.len()).any(|part| part == marker) {
            assert!(Instant::now() < deadline, "remote image fixture did not report {}", String::from_utf8_lossy(marker));
            match pty.events.recv_timeout(Duration::from_millis(100)) {
                Ok(PtyEvent::Output(data)) => output.extend(data),
                Ok(PtyEvent::Exit(code)) => panic!("remote image fixture exited early: {code:?}: {}", String::from_utf8_lossy(&output)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(error) => panic!("remote image fixture disconnected: {error}"),
            }
        }
    };
    wait_for(b"__IMAGE_READY__");
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "owned SSH image fixture".into(), cx));
    term.update_in(cx, |term, window, _| {
        term.pty = Some(pty.id);
        term.focus_handle.focus(window);
    });
    let data = b"\x89PNG\r\n\x1a\nowned image payload".to_vec();
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, data.clone());
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    wait_for(b"__IMAGE_SAVED__");
    let saved = host.exec("cat", &["--", &crate::ui::local_path(&destination)], None, None).unwrap();
    assert!(saved.ok());
    assert_eq!(saved.stdout, data);
    term.update(cx, |term, _| term.pty = None);
    host.pty_kill(pty.id);
}

#[gpui::test]
fn remote_image_transfer_failure_reports_error_without_pasting_a_path(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(true);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    let errors = Rc::new(RefCell::new(Vec::new()));
    let captured = errors.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| {
            if let TerminalEvent::ImagePasteFailed(error) = event {
                captured.borrow_mut().push(error.clone());
            }
        })
    });
    term.update_in(cx, |t, window, cx| {
        t.pty = Some(7);
        t.focus_handle.focus(window);
        cx.notify();
    });
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, b"\x89PNG\r\n\x1a\nimage".to_vec());
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert!(host.inputs.lock().unwrap().is_empty());
    assert!(errors.borrow().iter().any(|error| error.contains("disk full")));
}

#[gpui::test]
fn ctrl_v_with_text_still_reaches_the_remote_program(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    term.update_in(cx, |t, window, cx| {
        t.pty = Some(7);
        t.focus_handle.focus(window);
        cx.notify();
    });
    cx.write_to_clipboard(ClipboardItem::new_string("text".into()));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert!(host.uploads.lock().unwrap().is_empty());
    assert_eq!(*host.inputs.lock().unwrap(), vec![vec![22]]);
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn ctrl_c_copies_a_terminal_selection(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update_in(cx, |t, window, cx| {
        t.feed(b"hello");
        let mut selection = Selection::new(SelectionType::Simple, GridPoint::new(Line(0), Column(0)), Side::Left);
        selection.update(GridPoint::new(Line(0), Column(4)), Side::Right);
        t.term.selection = Some(selection);
        t.focus_handle.focus(window);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()).as_deref(), Some("hello"));
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("hello"));
}

/// Claude Code and Codex erase and rewrite their lines on every frame; the selection must survive to be copied.
#[gpui::test]
fn a_selection_survives_a_tui_redrawing_its_lines(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, _| {
        t.feed(b"hello\r\nspinner |");
        let mut selection = Selection::new(SelectionType::Simple, GridPoint::new(Line(0), Column(0)), Side::Left);
        selection.update(GridPoint::new(Line(0), Column(4)), Side::Right);
        t.term.selection = Some(selection);
        // A frame: cursor up, erase the lines, write them again.
        t.feed(b"\x1b[1A\r\x1b[2Khello\r\n\x1b[2Kspinner /");
    });
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()).as_deref(), Some("hello"));
    // Leaving for the alternate screen still drops it: the cells it named are gone.
    term.update(cx, |t, _| t.feed(b"\x1b[?1049h"));
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()), None);
}

/// Small trackpad events must add up, rather than each being rounded away.
#[gpui::test]
fn terminal_wheel_preserves_small_trackpad_movements(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, cx| {
        t.feed("line\r\n".repeat(200).as_bytes());
        cx.notify();
    });
    cx.run_until_parked();
    let line_h = term.read_with(cx, |t, _| t.line_h());
    for _ in 0..8 {
        term.update_in(cx, |t, window, cx| {
            t.on_scroll(
                &ScrollWheelEvent {
                    position: t.cell_center(5, 5),
                    delta: ScrollDelta::Pixels(point(px(0.), line_h / 8.)),
                    modifiers: Modifiers::none(),
                    touch_phase: TouchPhase::Moved,
                },
                window,
                cx,
            );
        });
    }
    assert!(term.read_with(cx, |t, _| t.term.grid().display_offset()) >= 1, "a line of trackpad motion must scroll the terminal");
}

/// Screen row whose text is `text`.
fn row_of(t: &TerminalView, text: &str) -> usize {
    t.screen_text().lines().position(|l| l == text).unwrap_or_else(|| panic!("{text:?} on screen"))
}

/// Select columns `from..=to` of screen row `row` directly.
fn select(t: &mut TerminalView, row: usize, from: usize, to: usize) {
    let line = Line(row as i32 - t.term.grid().display_offset() as i32);
    let mut selection = Selection::new(SelectionType::Simple, GridPoint::new(line, Column(from)), Side::Left);
    selection.update(GridPoint::new(line, Column(to)), Side::Right);
    t.term.selection = Some(selection);
}

/// A redraw that also scrolls (Claude Code adding a message below) keeps the selection on its text; when the text itself
/// changes, the selection goes.
#[gpui::test]
fn a_selection_follows_its_text_when_a_redraw_scrolls(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    cx.run_until_parked();
    term.update(cx, |t, _| {
        let rows = t.size.rows;
        for i in 0..rows + 5 {
            t.feed(format!("line {i}\r\n").as_bytes());
        }
        let row = row_of(t, "line 12");
        select(t, row, 0, 6);
        // One frame: rewrite the selected line in place, then two new lines at the bottom scroll everything up.
        t.feed(format!("\x1b[{};1H\x1b[2Kline 12\x1b[{rows};1H\r\nnew a\r\nnew b", row + 1).as_bytes());
        assert_eq!(t.selected_text().as_deref(), Some("line 12"));
        assert_eq!(t.term.selection.as_ref().and_then(|s| s.to_range(&t.term)).map(|r| r.start.line), Some(Line(row as i32 - 2)), "two lines up");
        let row = row_of(t, "line 12");
        t.feed(format!("\x1b[{};1H\x1b[2Kline 99", row + 1).as_bytes());
        assert_eq!(t.selected_text(), None, "the text it named is gone");
    });
}

/// `terminal.copyOnSelection`: "agents" copies only while Claude Code or Codex runs, "always" copies every selection.
#[gpui::test]
fn a_mouse_selection_is_copied_while_an_agent_runs(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "zsh".into(), cx));
    term.update(cx, |t, _| t.feed(b"hello world"));
    cx.run_until_parked();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    let drag = |cx: &mut VisualTestContext| {
        let (from, to) = term.read_with(cx, |t, _| (t.cell_center(0, 0), t.cell_center(0, 4)));
        let (from, to) = (point(from.x - px(1.), from.y), point(to.x + px(1.), to.y));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        cx.read_from_clipboard().and_then(|c| c.text())
    };
    assert_eq!(drag(cx).as_deref(), Some("before"), "a plain shell keeps Ctrl+C for copying");
    term.update(cx, |t, _| t.title = "✳ Claude Code".into());
    assert_eq!(drag(cx).as_deref(), Some("hello"));
    term.update(cx, |t, _| t.title = "zsh".into());
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_copy_on_selection = "always".into()));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    assert_eq!(drag(cx).as_deref(), Some("hello"));
}

#[test]
fn agents_are_known_by_their_program_name() {
    for name in ["claude", "Codex", "claude.exe", "codex.cmd"] {
        assert!(selection::is_agent(name), "{name}");
    }
    for name in ["node", "claudette", "zsh", ""] {
        assert!(!selection::is_agent(name), "{name}");
    }
}

/// A drag that goes to a program reading the mouse says that Shift selects.
#[gpui::test]
fn a_drag_into_a_mouse_program_hints_at_shift(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, _| t.feed(b"\x1b[?1000hhello"));
    cx.run_until_parked();
    let (from, to) = term.read_with(cx, |t, _| (t.cell_center(0, 0), t.cell_center(0, 4)));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    assert!(term.read_with(cx, |t, _| t.shift_hint));
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()), None, "the drag went to the program");
}

/// ⌥-drag selects while a program reads the mouse, like Shift (Terminal.app and iTerm).
#[gpui::test]
fn alt_drag_selects_in_a_mouse_program(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, _| t.feed(b"\x1b[?1000hhello"));
    cx.run_until_parked();
    let (from, to) = term.read_with(cx, |t, _| (t.cell_center(0, 0), t.cell_center(0, 4)));
    let (from, to) = (point(from.x - px(1.), from.y), point(to.x + px(1.), to.y));
    let alt = Modifiers { alt: true, ..Modifiers::none() };
    cx.simulate_mouse_down(from, MouseButton::Left, alt);
    cx.simulate_mouse_move(to, Some(MouseButton::Left), alt);
    cx.simulate_mouse_up(to, MouseButton::Left, alt);
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()).as_deref(), Some("hello"));
}

/// By default the right button opens our menu, also while the program (Claude Code, tmux, htop; over SSH too) reads the mouse.
#[gpui::test]
fn right_click_opens_the_menu_in_a_mouse_program(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    let opened = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = opened.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| {
            if matches!(event, TerminalEvent::ContextMenu(_)) {
                seen.set(seen.get() + 1);
            }
        })
    });
    term.update(cx, |t, _| t.feed(b"\x1b[?1000h\x1b[?1006hhello"));
    cx.run_until_parked();
    let at = term.read_with(cx, |t, _| t.cell_center(0, 2));
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    assert_eq!(opened.get(), 1);
}

/// A mouse mode a dropped connection left on is switched off by Reset Terminal, and the text stays.
#[gpui::test]
fn reset_terminal_switches_off_a_stuck_mouse_mode(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, _| t.feed(b"kept\x1b[?1049h\x1b[?1000h\x1b[?1006h\x1b[?1h"));
    let stuck = TermMode::MOUSE_MODE | TermMode::SGR_MOUSE | TermMode::ALT_SCREEN | TermMode::APP_CURSOR;
    for flag in [TermMode::MOUSE_REPORT_CLICK, TermMode::SGR_MOUSE, TermMode::ALT_SCREEN, TermMode::APP_CURSOR] {
        assert!(term.read_with(cx, |t, _| t.term.mode().contains(flag)), "{flag:?} is on");
    }
    term.update(cx, |t, _| t.reset_modes());
    assert!(term.read_with(cx, |t, _| !t.term.mode().intersects(stuck)));
    assert!(term.read_with(cx, |t, _| t.screen_text().contains("kept")), "the text is still there");
}

/// Dropped files are typed as quoted paths; a remote shell cannot see them.
#[gpui::test]
fn dropped_files_are_typed_as_paths(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, cx| {
        t.drop_paths(&["/tmp/a b.txt".into(), "/tmp/c.txt".into()], cx);
    });
    // An output-only terminal has no shell to type into: the point here is that nothing panics and nothing is selected.
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()), None);
}

/// A shell that ends (or an SSH connection that drops) while a program reads the mouse leaves a terminal whose output can
/// still be selected.
#[gpui::test]
fn an_ended_terminal_no_longer_reads_the_mouse(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update(cx, |t, _| t.feed(b"\x1b[?1000h\x1b[?1006hhello"));
    term.update(cx, |t, cx| t.on_exit(None, cx));
    assert!(term.read_with(cx, |t, _| !t.term.mode().intersects(TermMode::MOUSE_MODE)));
    let (from, to) = term.read_with(cx, |t, _| (t.cell_center(0, 0), t.cell_center(0, 4)));
    let (from, to) = (point(from.x - px(1.), from.y), point(to.x + px(1.), to.y));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(term.read_with(cx, |t, _| t.selected_text()).as_deref(), Some("hello"));
}

/// A terminal whose program input is recorded, with `setup` already parsed (mouse modes the program turned on).
fn recording_terminal<'a>(cx: &'a mut TestAppContext, setup: &'static [u8]) -> (Arc<ImagePasteHost>, Entity<TerminalView>, &'a mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let host = ImagePasteHost::new(false);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host.clone(), "test".into(), cx));
    term.update(cx, |t, _| {
        t.pty = Some(7);
        t.feed(setup);
    });
    cx.run_until_parked();
    (host, term, cx)
}

/// Claude Code's fullscreen view (and tmux, vim) select text themselves: they need the drag, not only the press and the
/// release, and a plain drag must not ask for Shift.
#[gpui::test]
fn a_program_that_follows_drags_gets_every_cell_of_the_drag(cx: &mut TestAppContext) {
    // What Claude Code sends: the terminal keeps only the last of 1000 / 1002 / 1003, so its drags arrive in any-motion mode.
    let (host, term, cx) = recording_terminal(cx, b"\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006hhello world");
    assert!(term.read_with(cx, |t, _| t.term.mode().contains(TermMode::MOUSE_MOTION)));
    let cells: Vec<_> = term.read_with(cx, |t, _| (0..5).map(|c| t.cell_center(0, c)).collect());
    cx.simulate_mouse_down(cells[0], MouseButton::Left, Modifiers::none());
    for at in &cells[1..] {
        cx.simulate_mouse_move(*at, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_move(point(at.x + px(1.), at.y), Some(MouseButton::Left), Modifiers::none());
    }
    cx.simulate_mouse_up(cells[4], MouseButton::Left, Modifiers::none());
    let sent: Vec<String> = host.inputs.lock().unwrap().iter().map(|b| String::from_utf8_lossy(b).into_owned()).collect();
    assert_eq!(sent, ["\x1b[<0;1;1M", "\x1b[<32;2;1M", "\x1b[<32;3;1M", "\x1b[<32;4;1M", "\x1b[<32;5;1M", "\x1b[<0;5;1m"], "one report per cell");
    assert!(term.read_with(cx, |t, _| !t.shift_hint && t.selected_text().is_none()), "the program selects, not the terminal");
}

/// A pointer that only moves over the terminal tells the program nothing, whatever it asked for (`?1003h`): Claude Code's menus
/// would select the line under it. `terminal.mouseHover` tells it.
#[gpui::test]
fn hover_moves_reach_the_program_only_when_asked_for(cx: &mut TestAppContext) {
    let (host, term, cx) = recording_terminal(cx, b"\x1b[?1003h\x1b[?1006hhello");
    let at = term.read_with(cx, |t, _| t.cell_center(0, 2));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    assert!(host.inputs.lock().unwrap().is_empty(), "off by default");
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"\x1b[<0;3;1M".to_vec(), b"\x1b[<0;3;1m".to_vec()], "a click still goes there");
    host.inputs.lock().unwrap().clear();
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_mouse_hover = true));
    cx.simulate_mouse_move(point(at.x + px(1.), at.y), None, Modifiers::none());
    cx.simulate_mouse_move(at, None, Modifiers::none());
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"\x1b[<35;3;1M".to_vec()]);
}

/// A click in the command being typed moves the shell's cursor to that character; outside it, or over a suggestion, nothing is sent.
#[gpui::test]
fn a_click_in_the_typed_command_moves_the_cursor(cx: &mut TestAppContext) {
    let (host, term, cx) = recording_terminal(cx, "\x1b]133;A\x07$ \x1b]133;B\x07echo 你 abc".as_bytes());
    let click = |cx: &mut VisualTestContext, row: usize, col: usize| {
        let at = term.read_with(cx, |t, _| t.cell_center(row, col));
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        std::mem::take(&mut *host.inputs.lock().unwrap()).concat()
    };
    assert_eq!(click(cx, 0, 11), b"\x1b[D\x1b[D", "before the b");
    assert_eq!(click(cx, 0, 2), b"\x1b[D".repeat(10), "a wide character is one step");
    assert_eq!(click(cx, 0, 0), b"\x1b[D".repeat(10), "the prompt itself: the start of the command");
    assert!(click(cx, 0, 13).is_empty(), "it is there already");
    assert!(click(cx, 3, 4).is_empty(), "not in the command");
    // The shell moved its cursor to the b: a click further right goes on from there, and one past the end to the end.
    term.update(cx, |t, _| t.feed(b"\x1b[2D"));
    assert_eq!(click(cx, 0, 12), b"\x1b[C");
    assert_eq!(click(cx, 0, 30), b"\x1b[C\x1b[C", "the end of the command");
    term.update(cx, |t, _| t.feed(b"\x1b[2C"));
    term.update(cx, |t, _| t.feed(b"\x1b[90mdef\x1b[0m\x1b[3D"));
    assert!(click(cx, 0, 15).is_empty(), "a suggestion is not accepted by a click");
    term.update(cx, |t, _| t.feed(b"\r\n\x1b]133;C\x07out"));
    assert!(click(cx, 0, 4).is_empty(), "a command runs");
}

/// The middle button goes to a program that reads the mouse (press, drag and release), not to a paste; Shift keeps it ours.
#[gpui::test]
fn a_mouse_program_gets_the_middle_button(cx: &mut TestAppContext) {
    let (host, term, cx) = recording_terminal(cx, b"[?1002h[?1006hhello");
    let (from, to) = term.read_with(cx, |t, _| (t.cell_center(0, 1), t.cell_center(0, 3)));
    cx.simulate_mouse_down(from, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Middle), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Middle, Modifiers::none());
    let sent = |host: &ImagePasteHost| host.inputs.lock().unwrap().iter().map(|b| String::from_utf8_lossy(b).into_owned()).collect::<Vec<_>>();
    assert_eq!(sent(&host), ["[<1;2;1M", "[<33;4;1M", "[<1;4;1m"]);
    host.inputs.lock().unwrap().clear();
    cx.simulate_mouse_down(from, MouseButton::Middle, Modifiers::shift());
    cx.simulate_mouse_up(from, MouseButton::Middle, Modifiers::shift());
    assert!(sent(&host).iter().all(|s| !s.starts_with("[<")), "Shift pastes instead: {:?}", sent(&host));
}

/// `terminal.rightClick: "program"` gives the right button to a program that reads the mouse; Shift still opens the menu,
/// and so does a right click where no program reads the mouse.
#[gpui::test]
fn right_click_can_go_to_the_program(cx: &mut TestAppContext) {
    let (host, term, cx) = recording_terminal(cx, b"[?1000h[?1006hhello");
    let menus = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = menus.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| {
            if matches!(event, TerminalEvent::ContextMenu(_)) {
                seen.set(seen.get() + 1);
            }
        })
    });
    let at = term.read_with(cx, |t, _| t.cell_center(0, 2));
    let click = |cx: &mut VisualTestContext, mods: Modifiers| {
        cx.simulate_mouse_down(at, MouseButton::Right, mods);
        cx.simulate_mouse_up(at, MouseButton::Right, mods);
    };
    click(cx, Modifiers::none());
    assert_eq!((menus.get(), host.inputs.lock().unwrap().len()), (1, 0), "the menu by default");

    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_right_click = "program".into()));
    click(cx, Modifiers::none());
    assert_eq!(menus.get(), 1, "no menu");
    assert_eq!(*host.inputs.lock().unwrap(), vec![b"[<2;3;1M".to_vec(), b"[<2;3;1m".to_vec()]);

    host.inputs.lock().unwrap().clear();
    click(cx, Modifiers::shift());
    assert_eq!((menus.get(), host.inputs.lock().unwrap().len()), (2, 0), "Shift opens the menu");

    term.update(cx, |t, _| t.feed(b"[?1000l"));
    click(cx, Modifiers::none());
    assert_eq!((menus.get(), host.inputs.lock().unwrap().len()), (3, 0), "no program reads the mouse: the menu");
}

/// Over SSH, Claude Code copies its selection with OSC 52. By default that write is taken right after a copy in the program
/// (a drag let go, or Ctrl+C), never from output on its own, such as a file printed with `cat`.
#[gpui::test]
fn a_program_may_copy_right_after_a_copy_in_it(cx: &mut TestAppContext) {
    let (_host, term, cx) = recording_terminal(cx, b"\x1b[?1002h\x1b[?1006hhello");
    let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|c| c.text());
    let osc52 = |cx: &mut VisualTestContext, text: &'static [u8]| {
        term.update(cx, |t, cx| t.feed_and_report_for_test(text, cx));
        cx.run_until_parked();
    };
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("mine".into()));
    osc52(cx, b"\x1b]52;c;Y2F0\x07");
    assert_eq!(clipboard(cx).as_deref(), Some("mine"), "output on its own cannot replace the clipboard");

    let (from, to) = term.read_with(cx, |t, _| (t.cell_center(0, 0), t.cell_center(0, 4)));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(from, MouseButton::Left, Modifiers::none());
    osc52(cx, b"\x1b]52;c;Y2F0\x07");
    assert_eq!(clipboard(cx).as_deref(), Some("mine"), "a plain click is not a copy");

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    osc52(cx, b"\x1b]52;c;aGVsbG8=\x07");
    assert_eq!(clipboard(cx).as_deref(), Some("hello"), "the drag's copy arrives");

    term.update(cx, |t, _| t.program_mouse = Default::default());
    cx.update(|window, cx| {
        term.update(cx, |t, cx| t.on_key_down(&KeyDownEvent { keystroke: gpui::Keystroke::parse("ctrl-c").unwrap(), is_held: false }, window, cx))
    });
    osc52(cx, b"\x1b]52;c;d29ybGQ=\x07");
    assert_eq!(clipboard(cx).as_deref(), Some("world"), "Ctrl+C in the program copies too");

    term.update(cx, |t, _| t.program_mouse = Default::default());
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.terminal_allow_clipboard_write = "always".into()));
    osc52(cx, b"\x1b]52;c;Y2F0\x07");
    assert_eq!(clipboard(cx).as_deref(), Some("cat"), "\"always\" takes every write");
}
