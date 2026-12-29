use std::sync::atomic::Ordering;

use gpui::{TestAppContext, VisualTestContext};

use super::super::scroll_tests::ImagePasteHost;
use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage";
const SAVED: &str = "/tmp/codeyard-paste-Abc123XY/image.png";

/// Files with these names, in a folder of this test's own.
fn files(test: &str, names: &[&str]) -> Vec<PathBuf> {
    let dir = crate::test_tmp::root().join(format!("terminal-files-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, PNG).unwrap();
            path
        })
        .collect()
}

type Told = Rc<RefCell<Vec<String>>>;

/// A terminal with a running program that reads pastes, and what it tells the user.
fn terminal(host: Arc<ImagePasteHost>, cx: &mut TestAppContext) -> (Entity<TerminalView>, Told, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    crate::system_clipboard::set_for_test(Vec::new(), 0);
    crate::system_clipboard::set_picture_for_test(None);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(host, "test".into(), cx));
    let told = Told::default();
    let log = told.clone();
    cx.update(|_, cx| {
        cx.subscribe(&term, move |_, event: &TerminalEvent, _| {
            if let TerminalEvent::PasteNotice(text) | TerminalEvent::ImagePasteFailed(text) = event {
                log.borrow_mut().push(text.clone());
            }
        })
        .detach();
    });
    term.update_in(cx, |t, window, cx| {
        t.pty = Some(7);
        t.feed(b"\x1b[?2004h");
        t.focus_handle.focus(window);
        cx.notify();
    });
    cx.run_until_parked();
    (term, told, cx)
}

fn paste(term: &Entity<TerminalView>, cx: &mut VisualTestContext) {
    term.update_in(cx, |t, window, cx| t.paste(&TermPaste, window, cx));
    cx.run_until_parked();
}

/// What the program was sent as pastes, one string each.
fn pasted(host: &ImagePasteHost) -> Vec<String> {
    let sent = std::mem::take(&mut *host.inputs.lock().unwrap());
    let inside = |bytes: Vec<u8>| {
        let text = String::from_utf8(bytes).unwrap();
        text.strip_prefix("\x1b[200~").and_then(|t| t.strip_suffix("\x1b[201~")).unwrap_or_else(|| panic!("not a paste: {text:?}")).to_string()
    };
    sent.into_iter().map(inside).collect()
}

#[cfg(unix)]
#[gpui::test]
fn files_copied_in_the_file_manager_are_pasted_as_quoted_paths(cx: &mut TestAppContext) {
    let host = ImagePasteHost::with(false, false);
    let (term, told, cx) = terminal(host.clone(), cx);
    let paths = files("copied", &["plain.png", "Ekran Resmi.png", "it's.txt", "çığ.pdf"]);
    let dir = paths[0].parent().unwrap().to_string_lossy().into_owned();
    crate::system_clipboard::set_for_test(paths, 1);
    // A file manager puts text beside the files: their names, on Linux their paths.
    let before = if cfg!(target_os = "linux") { format!("{dir}/") } else { String::new() };
    cx.write_to_clipboard(ClipboardItem::new_string(format!("{before}plain.png\n{before}Ekran Resmi.png")));
    paste(&term, cx);
    assert_eq!(pasted(&host), [format!("{dir}/plain.png '{dir}/Ekran Resmi.png' '{dir}/it'\"'\"'s.txt' {dir}/çığ.pdf")]);
    assert!(host.uploads.lock().unwrap().is_empty(), "a file has a path already");
    // No files: the text.
    crate::system_clipboard::set_for_test(Vec::new(), 2);
    paste(&term, cx);
    assert_eq!(pasted(&host), [format!("{before}plain.png\r{before}Ekran Resmi.png")]);
    assert!(told.borrow().is_empty());
}

#[gpui::test]
fn pictures_dropped_on_a_remote_terminal_are_sent_and_other_files_are_not(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, told, cx) = terminal(host.clone(), cx);
    let mut paths = files("remote", &["one.png", "notes.txt", "two.PNG"]);
    paths.push(paths[0].parent().unwrap().to_path_buf());
    term.update(cx, |t, cx| t.drop_paths(&paths, cx));
    cx.run_until_parked();
    assert_eq!(*host.uploads.lock().unwrap(), [PNG, PNG]);
    assert_eq!(pasted(&host), [format!("{SAVED} {SAVED}")], "both at once, in order");
    let notices = std::mem::take(&mut *told.borrow_mut());
    assert_eq!(notices.len(), 1);
    assert!(notices[0].starts_with("Not sent: notes.txt, terminal-files-remote.") && notices[0].contains("fixture"), "{notices:?}");
    term.update(cx, |t, cx| t.drop_paths(&paths[1..2], cx));
    cx.run_until_parked();
    assert!(told.borrow()[0].contains("notes.txt"), "{:?}", told.borrow());
    assert!(pasted(&host).is_empty());
}

#[gpui::test]
fn a_picture_that_cannot_be_read_is_named_and_nothing_is_pasted(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, told, cx) = terminal(host.clone(), cx);
    let paths = files("broken", &["good.png", "large.png", "text.png"]);
    std::fs::File::create(&paths[1]).unwrap().set_len((32 << 20) + 1).unwrap();
    std::fs::write(&paths[2], "not a picture").unwrap();
    for (bad, why) in [(1, "large.png: "), (2, "text.png: ")] {
        term.update(cx, |t, cx| t.drop_paths(&[paths[0].clone(), paths[bad].clone()], cx));
        cx.run_until_parked();
        assert!(told.borrow().last().unwrap().contains(why), "{:?}", told.borrow());
    }
    assert!(pasted(&host).is_empty());
    assert!(host.uploads.lock().unwrap().is_empty(), "the good one is not left on the host for nothing");
}

#[cfg(unix)]
#[gpui::test]
fn a_file_the_shell_cannot_be_given_is_named_and_the_others_are_pasted(cx: &mut TestAppContext) {
    let host = ImagePasteHost::with(false, false);
    let (term, told, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| t.drop_paths(&["/tmp/good.txt".into(), "/tmp/two\nlines.txt".into()], cx));
    cx.run_until_parked();
    assert_eq!(pasted(&host), ["/tmp/good.txt "]);
    assert_eq!(*told.borrow(), ["Not pasted: two?lines.txt. The shell in this terminal can't open that path."]);
}

#[gpui::test]
fn what_was_sent_before_a_failure_is_taken_back(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(true);
    host.good.store(1, Ordering::Relaxed);
    let (term, told, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| t.drop_paths(&files("half", &["a.png", "b.png", "c.png"]), cx));
    cx.run_until_parked();
    assert_eq!(host.uploads.lock().unwrap().len(), 2);
    assert_eq!(*host.removed.lock().unwrap(), ["/tmp/codeyard-paste-Abc123XY"]);
    assert!(told.borrow()[0].contains("disk full") && pasted(&host).is_empty());
}

#[gpui::test]
fn a_windows_host_is_said_to_take_no_pictures_before_anything_is_sent(cx: &mut TestAppContext) {
    let host = ImagePasteHost::on("windows", false, true);
    let (term, told, cx) = terminal(host.clone(), cx);
    term.update(cx, |t, cx| t.drop_paths(&files("windows", &["a.png"]), cx));
    cx.run_until_parked();
    assert!(told.borrow()[0].contains("Windows host"), "{:?}", told.borrow());
    assert!(host.uploads.lock().unwrap().is_empty() && pasted(&host).is_empty());
}

/// A screenshot pasted in a terminal of a Windows computer is saved there, and the shell gets the path as it reads it.
#[gpui::test]
fn a_picture_pasted_on_windows_is_saved_there(cx: &mut TestAppContext) {
    let host = ImagePasteHost::on("windows", false, false);
    let (term, told, cx) = terminal(host.clone(), cx);
    let picture = gpui::Image::from_bytes(gpui::ImageFormat::Png, PNG.to_vec());
    cx.write_to_clipboard(ClipboardItem::new_image(&picture));
    // Only a path with a drive has a name in WSL.
    let shells: &[&str] = if cfg!(windows) { &["powershell.exe", "wsl.exe"] } else { &["powershell.exe"] };
    for shell in shells {
        term.update(cx, |t, _| t.launched = (Some(shell.to_string()), None));
        paste(&term, cx);
        assert!(told.borrow().is_empty(), "{shell}: {:?}", told.borrow());
        let sent = pasted(&host).concat();
        let path = sent.trim_matches('\'');
        let saved = match path.strip_prefix("/mnt/") {
            Some(in_wsl) if *shell == "wsl.exe" => PathBuf::from(in_wsl.replacen('/', ":/", 1)),
            _ => PathBuf::from(path),
        };
        assert_eq!(path.starts_with("/mnt/"), *shell == "wsl.exe", "{path}");
        assert_eq!(std::fs::read(&saved).unwrap(), PNG, "{shell}: {path}");
        std::fs::remove_dir_all(saved.parent().unwrap()).unwrap();
    }
    assert!(host.uploads.lock().unwrap().is_empty());
}

#[gpui::test]
fn ctrl_v_in_a_remote_terminal_sends_a_copied_picture_file_and_leaves_other_files_to_the_program(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (_term, _, cx) = terminal(host.clone(), cx);
    let paths = files("ctrl-v", &["shot.png", "notes.txt"]);
    crate::system_clipboard::set_for_test(vec![paths[0].clone()], 1);
    cx.write_to_clipboard(ClipboardItem::new_string("shot.png".into()));
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    // On Linux such a text is not taken for the name of a copied file (`files_beside`).
    if cfg!(not(target_os = "linux")) {
        assert_eq!(pasted(&host), [SAVED]);
    }
    host.inputs.lock().unwrap().clear();
    crate::system_clipboard::set_for_test(vec![paths[1].clone()], 2);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert_eq!(*host.inputs.lock().unwrap(), [vec![22]]);
}

#[gpui::test]
fn paste_as_image_takes_the_picture_beside_text(cx: &mut TestAppContext) {
    let host = ImagePasteHost::new(false);
    let (term, told, cx) = terminal(host.clone(), cx);
    cx.write_to_clipboard(ClipboardItem::new_string("A1\tB1".into()));
    let picture = gpui::Image::from_bytes(gpui::ImageFormat::Png, PNG.to_vec());
    crate::system_clipboard::set_picture_for_test(Some(picture));
    paste(&term, cx);
    assert_eq!(pasted(&host), ["A1\tB1"], "Paste gives the text");
    cx.dispatch_action(TermPasteAsImage);
    cx.run_until_parked();
    assert_eq!(pasted(&host), [SAVED]);
    assert!(told.borrow().is_empty());
    crate::system_clipboard::set_picture_for_test(None);
    cx.dispatch_action(TermPasteAsImage);
    cx.run_until_parked();
    assert_eq!(*told.borrow(), ["There is no picture on the clipboard."]);
    assert!(pasted(&host).is_empty());
}

#[cfg(unix)]
#[gpui::test]
fn a_local_path_given_to_ssh_is_pasted_with_a_warning(cx: &mut TestAppContext) {
    let host = ImagePasteHost::with(false, false);
    let (term, told, cx) = terminal(host.clone(), cx);
    let paths = files("elsewhere", &["a.png"]);
    for (program, warned) in [("vim", 0), ("/usr/bin/ssh", 1), ("docker", 2)] {
        *host.foreground.lock().unwrap() = Some(program);
        term.update(cx, |t, cx| t.drop_paths(&paths, cx));
        cx.run_until_parked();
        assert_eq!(pasted(&host).len(), 1, "{program}");
        assert_eq!(told.borrow().len(), warned, "{program}");
    }
    assert!(told.borrow()[0].contains("inside ssh"), "{:?}", told.borrow());
}

#[test]
fn wsl_is_known_by_its_program() {
    for shell in ["wsl", "wsl.exe", r"C:\Windows\System32\wsl.exe", "C:/Windows/System32/bash.exe"] {
        assert!(is_wsl(shell), "{shell}");
    }
    for shell in ["bash", "/bin/bash", r"C:\Program Files\Git\bin\bash.exe", "pwsh.exe", "/usr/bin/zsh"] {
        assert!(!is_wsl(shell), "{shell}");
    }
}

#[test]
fn a_windows_path_is_given_to_wsl_as_it_sees_it() {
    for (path, wanted) in [
        (r"C:\Users\Ayşe\a b.png", Some("/mnt/c/Users/Ayşe/a b.png")),
        ("d:/x.png", Some("/mnt/d/x.png")),
        (r"C:\", Some("/mnt/c/")),
        (r"\\wsl.localhost\Ubuntu\home\me\x.png", Some("/home/me/x.png")),
        (r"\\wsl$\Ubuntu\tmp", Some("/tmp")),
        (r"\\server\share\x.png", None),
        ("x.png", None),
    ] {
        assert_eq!(path_in_wsl(path).as_deref(), wanted, "{path}");
    }
}
