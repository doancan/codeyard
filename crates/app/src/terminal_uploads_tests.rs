use gpui::{TestAppContext, VisualTestContext};

use super::super::scroll_tests::ImagePasteHost;
use super::*;

fn picture(name: &str) -> Vec<Picture> {
    vec![Picture::Copied(gpui::Image::from_bytes(gpui::ImageFormat::Png, [b"\x89PNG\r\n\x1a\n", name.as_bytes()].concat()))]
}

fn terminal(host: Arc<ImagePasteHost>, cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host, "test".into(), cx));
    term.update(cx, |t, _| t.pty = Some(7));
    cx.run_until_parked();
    (term, cx)
}

/// The running save as if it had taken longer than `SAID_AFTER` (a test's host answers at once).
fn slow(t: &mut TerminalView) {
    t.uploads.running.as_mut().expect("a save is running").said = true;
}

#[gpui::test]
fn pastes_are_sent_one_at_a_time_in_order(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| {
        for name in ["first", "second", "third"] {
            t.paste_pictures(picture(name), cx);
        }
        assert_eq!(t.uploads.waiting.len(), 2);
        assert_eq!(t.upload_notice(), None, "a moment is not worth a notice");
        slow(t);
        assert_eq!(t.upload_notice().as_deref(), Some("Sending 3 pictures to fixture…"));
    });
    cx.run_until_parked();
    let sent: Vec<_> = host.uploads.lock().unwrap().iter().map(|bytes| String::from_utf8_lossy(&bytes[8..]).into_owned()).collect();
    assert_eq!(sent, ["first", "second", "third"]);
    assert_eq!(host.inputs.lock().unwrap().len(), 3);
    cx.executor().advance_clock(SAID_AFTER);
    cx.run_until_parked();
    assert_eq!(term.read_with(cx, |t, _| t.upload_notice()), None);
}

#[gpui::test]
fn cancelling_stops_the_running_and_the_waiting_and_a_later_paste_works(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| {
        t.paste_pictures(picture("first"), cx);
        t.paste_pictures(picture("second"), cx);
        slow(t);
        cx.notify();
    });
    let running = term.read_with(cx, |t, _| t.uploads.running.as_ref().unwrap().cancel.clone());
    term.update(cx, |t, cx| {
        t.cancel_uploads(cx);
        assert_eq!(t.upload_notice(), None);
        t.paste_pictures(picture("later"), cx);
    });
    assert!(running.load(Ordering::Acquire));
    cx.run_until_parked();
    assert_eq!(host.inputs.lock().unwrap().len(), 1);
    assert!(host.uploads.lock().unwrap().iter().all(|bytes| bytes.ends_with(b"later")));
}

#[gpui::test]
fn the_notice_has_a_button_that_cancels(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, cx) = terminal(host.clone(), cx);
    // Nothing runs behind it: the notice stays while it is looked at.
    let cancel = Arc::new(AtomicBool::new(false));
    let running = Running { pictures: 1, cancel: cancel.clone(), said: true };
    term.update(cx, |t, cx| {
        t.uploads.running = Some(running);
        cx.notify();
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("terminal-upload-cancel").expect("the button is drawn");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(cancel.load(Ordering::Acquire));
    assert_eq!(term.read_with(cx, |t, _| t.upload_notice()), None);
    assert!(term.read_with(cx, |t, _| t.selected_text()).is_none());
}

#[gpui::test]
fn a_paste_is_not_given_to_the_next_shell_and_a_closed_terminal_stops_it(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| {
        t.paste_pictures(picture("for shell 7"), cx);
        t.paste_pictures(picture("waits for shell 7"), cx);
        t.pty = Some(8);
    });
    cx.run_until_parked();
    assert!(host.inputs.lock().unwrap().is_empty());
    assert_eq!(*host.removed.lock().unwrap(), ["/tmp/codeyard-paste-Abc123XY"], "nobody opens it");
    assert!(!host.uploads.lock().unwrap().iter().any(|bytes| bytes.ends_with(b"waits for shell 7")));
    let mut uploads = Uploads::default();
    let cancel = Arc::new(AtomicBool::new(false));
    uploads.running = Some(Running { pictures: 1, cancel: cancel.clone(), said: false });
    drop(uploads);
    assert!(cancel.load(Ordering::Acquire));
}

#[gpui::test]
fn the_notice_leaves_the_find_bar_free(cx: &mut TestAppContext) {
    let (term, cx) = terminal(ImagePasteHost::new(false), cx);
    term.update_in(cx, |t, window, cx| {
        t.uploads.running = Some(Running { pictures: 1, cancel: Default::default(), said: true });
        t.find(&TermFind, window, cx);
    });
    cx.run_until_parked();
    let (find, button) = (cx.debug_bounds("term-find-bar").unwrap(), cx.debug_bounds("terminal-upload-cancel").unwrap());
    assert!(!find.intersects(&button), "{find:?} {button:?}");
}

#[gpui::test]
fn the_notice_and_the_hint_leave_what_is_above_them_free(cx: &mut TestAppContext) {
    let (term, cx) = terminal(ImagePasteHost::new(false), cx);
    let output = "file\r\n".repeat(200);
    term.update(cx, |t, cx| {
        t.feed(format!("\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07{output}").as_bytes());
        t.uploads.running = Some(Running { pictures: 1, cancel: Default::default(), said: true });
        cx.notify();
    });
    cx.run_until_parked();
    let pinned = cx.update(|window, cx| crate::terminal::sticky::sticky_bounds_for_test(&term, window, cx)).expect("the command is pinned");
    let button = cx.debug_bounds("terminal-upload-cancel").unwrap();
    assert!(button.top() > pinned.bottom(), "{pinned:?} {button:?}");
    term.update_in(cx, |t, window, cx| {
        t.uploads.running = None;
        t.shift_hint = true;
        t.find(&TermFind, window, cx);
    });
    cx.run_until_parked();
    let (find, hint) = (cx.debug_bounds("term-find-bar").unwrap(), cx.debug_bounds("terminal-shift-hint").unwrap());
    assert!(hint.top() > find.bottom() && hint.right() == find.right(), "{find:?} {hint:?}");
}

/// A connection carries whole frames in order: a picture in one frame would hold up every key pressed after it.
#[gpui::test]
fn a_large_picture_goes_in_pieces_and_a_cancel_stops_the_rest(cx: &mut TestAppContext) {
    let large = |bytes: usize| vec![Picture::Copied(gpui::Image::from_bytes(gpui::ImageFormat::Png, [&b"\x89PNG\r\n\x1a\n"[..], &vec![7; bytes]].concat()))];
    let host = ImagePasteHost::new(false);
    let (term, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| t.paste_pictures(large(1_000_000), cx));
    cx.run_until_parked();
    assert_eq!(host.uploads.lock().unwrap()[0].len(), 1_000_008, "all of it arrives");
    let frames = std::mem::take(&mut *host.frames.lock().unwrap());
    assert!(frames.iter().all(|&bytes| bytes <= 128 * 1024), "{frames:?}");
    assert_eq!(host.inputs.lock().unwrap().len(), 1);

    let cancel = Arc::new(AtomicBool::new(false));
    *host.cancel_after.lock().unwrap() = Some((2, cancel.clone()));
    let result = cx.executor().block(async { save_all(host.as_ref(), large(1_000_000), &cancel) });
    assert_eq!(result, Err(Failed::Cancelled));
    assert_eq!(host.frames.lock().unwrap().len(), 2, "nothing is sent after the cancel");
    assert_eq!(*host.removed.lock().unwrap(), ["/tmp/codeyard-paste-Abc123XY"], "what was there is removed");
}

/// A screen reader's user cannot see the notice appear.
#[gpui::test]
fn the_notice_is_announced(cx: &mut TestAppContext) {
    let (term, cx) = terminal(ImagePasteHost::new(false), cx);
    term.update(cx, |t, cx| {
        t.uploads.running = Some(Running { pictures: 1, cancel: Default::default(), said: true });
        cx.notify();
    });
    cx.run_until_parked();
    let mut nodes = Vec::new();
    crate::a11y_controls::append_nodes(&cx.update(|window, cx| crate::a11y_controls::snapshot(window, cx)), &mut nodes);
    let notice = nodes.iter().find(|(_, node)| node.role() == accesskit::Role::Status).expect("the notice is in the tree");
    assert_eq!(notice.1.live(), Some(accesskit::Live::Polite));
}

/// The terminal's shell is gone with the connection, but the user still waits for the picture.
#[gpui::test]
fn an_upload_that_ends_with_the_connection_says_so(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    host.lost.store(true, Ordering::Relaxed);
    let (term, cx) = terminal(host.clone(), cx);
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| {
            if let TerminalEvent::ImagePasteFailed(error) = event {
                log.borrow_mut().push(error.clone());
            }
        })
        .detach();
    });
    term.update(cx, |t, cx| {
        t.paste_pictures(picture("first"), cx);
        t.on_exit(None, cx);
    });
    cx.run_until_parked();
    assert_eq!(told.borrow().len(), 1, "{:?}", told.borrow());
    assert!(told.borrow()[0].contains("connection"), "{:?}", told.borrow());
}

/// The agent ends a program that no longer reads without an exit code, as a lost connection does. What it said tells them apart.
#[test]
fn a_full_disk_in_the_middle_of_an_upload_is_not_a_lost_connection() {
    let host = ImagePasteHost::new(true);
    host.lost.store(true, Ordering::Relaxed);
    let Err(Failed::Because(error)) = save_all(host.as_ref(), picture("first"), &AtomicBool::new(false)) else { panic!("it was not saved") };
    assert!(error.contains("disk full"), "{error}");
}
