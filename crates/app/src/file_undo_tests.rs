use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;
use crate::file_batch::{Operation, create_entry, move_entry};
use crate::qa_workbench_tests::fresh;

fn s(path: &Path) -> String {
    crate::ui::local_path(path)
}

fn write(path: &Path, text: &str) -> String {
    std::fs::write(path, text).unwrap();
    s(path)
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// As an operation leaves it.
fn as_it_is(host: &dyn Host, path: &str) -> Step {
    added(path, host.fingerprint(path).unwrap())
}

fn undo(host: &dyn Host, step: Step) -> Outcome {
    run(host, step.changes, &[], &[], &Progress::default(), &[])
}

fn refused(out: &Outcome) -> &str {
    assert!(out.undone.is_empty() && out.kept.is_empty() && out.left() == Step::default());
    &out.refused[0].1
}

fn kept(out: &Outcome) -> &str {
    assert!(out.undone.is_empty() && out.refused.is_empty());
    assert_eq!(out.left().changes.len(), 1, "it can be tried again");
    &out.kept[0].1
}

#[test]
fn a_move_goes_back_only_to_a_free_name_and_can_be_tried_again() {
    let _en = crate::i18n::LangGuard::set("en");
    let (host, dir) = (host::local(), fresh("undo-occupied"));
    std::fs::create_dir(dir.join("sub")).unwrap();
    let (from, to) = (write(&dir.join("a.txt"), "moved"), s(&dir.join("sub/a.txt")));
    let step = move_entry(&host, &from, &to).unwrap();
    // Edited in place: still the same file.
    write(&dir.join("sub/a.txt"), "moved and edited");
    write(&dir.join("a.txt"), "someone else's");
    let out = undo(&host, step);
    assert_eq!(kept(&out), format!("“{from}” is taken by something else now, which is never overwritten."));
    assert_eq!((read(dir.join("a.txt")), read(dir.join("sub/a.txt"))), ("someone else's".into(), "moved and edited".into()));
    std::fs::remove_file(dir.join("a.txt")).unwrap();
    // A dangling link takes a name as well.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("nowhere", dir.join("a.txt")).unwrap();
        kept(&undo(&host, out.left()));
        std::fs::remove_file(dir.join("a.txt")).unwrap();
    }
    assert_eq!(undo(&host, out.left()).undone.len(), 1);
    assert_eq!(read(dir.join("a.txt")), "moved and edited");
}

#[test]
fn a_file_replaced_or_gone_since_the_move_stays_as_it_is() {
    let _en = crate::i18n::LangGuard::set("en");
    let (host, dir) = (host::local(), fresh("undo-replaced"));
    let (from, to) = (write(&dir.join("a.txt"), "mine"), s(&dir.join("b.txt")));
    let step = move_entry(&host, &from, &to).unwrap();
    // The old one lives on, so the new one cannot get its number.
    std::fs::rename(dir.join("b.txt"), dir.join("old")).unwrap();
    write(&dir.join("b.txt"), "another");
    assert_eq!(refused(&undo(&host, step.clone())), "“b.txt” is another file now, so it stays.");
    assert_eq!((read(dir.join("b.txt")), dir.join("a.txt").exists()), ("another".into(), false));
    std::fs::remove_file(dir.join("b.txt")).unwrap();
    assert_eq!(refused(&undo(&host, step)), "“b.txt” is no longer there.");
}

#[test]
fn names_that_differ_only_in_case_and_turkish_letters_go_back() {
    let (host, dir) = (host::local(), fresh("undo-case"));
    for (old, new) in [("Readme.md", "README.md"), ("Isparta.txt", "ısparta.txt"), ("İzmir.txt", "i̇zmir.txt"), ("çağrı", "ÇAĞRI")] {
        let from = write(&dir.join(old), old);
        let step = move_entry(&host, &from, &s(&dir.join(new))).unwrap();
        let out = undo(&host, step);
        assert_eq!(out.undone.len(), 1, "{old} -> {new}: {:?} {:?}", out.kept, out.refused);
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(names, [old]);
        std::fs::remove_file(dir.join(old)).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_link_is_moved_back_itself() {
    let (host, dir) = (host::local(), fresh("undo-link"));
    std::fs::create_dir(dir.join("sub")).unwrap();
    std::fs::create_dir(dir.join("target")).unwrap();
    write(&dir.join("target/keep"), "keep");
    std::os::unix::fs::symlink("target", dir.join("link")).unwrap();
    let step = move_entry(&host, &s(&dir.join("link")), &s(&dir.join("sub/link"))).unwrap();
    assert_eq!(undo(&host, step).undone.len(), 1);
    assert_eq!(std::fs::read_link(dir.join("link")).unwrap(), Path::new("target"));
    let copy = host.copy_path(&s(&dir.join("link")), &s(&dir.join("copy")));
    copy.unwrap();
    assert_eq!(undo(&host, as_it_is(&host, &s(&dir.join("copy")))).undone.len(), 1);
    assert_eq!(read(dir.join("target/keep")), "keep");
}

#[test]
fn what_was_created_or_copied_is_removed_only_while_it_is_as_it_was_left() {
    let _en = crate::i18n::LangGuard::set("en");
    let (host, dir) = (host::local(), fresh("undo-added"));
    let path = s(&dir.join("new/deep/file.txt"));
    let first = first_missing(&host, &path);
    assert_eq!(first, s(&dir.join("new")), "the folders made for it go with it");
    assert_eq!(first_missing(&host, &s(&dir.join("other.txt"))), s(&dir.join("other.txt")));
    host.create_file(&path).unwrap();
    let step = as_it_is(&host, &first);
    let out = run(&host, step.changes.clone(), &[], std::slice::from_ref(&path), &Progress::default(), &[]);
    assert_eq!(kept(&out), "“new” has unsaved changes in a tab.");
    write(&dir.join("new/note"), "");
    assert_eq!(refused(&undo(&host, step.clone())), "“new” has changed since, so it stays.");
    assert!(dir.join("new/note").exists());
    std::fs::remove_file(dir.join("new/note")).unwrap();
    assert_eq!(undo(&host, step.clone()).undone.len(), 1);
    assert!(!dir.join("new").exists());
    assert_eq!(refused(&undo(&host, step)), "“new” is no longer there.");
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_is_reported_and_the_step_stays() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (host, dir) = (host::local(), fresh("undo-read-only"));
    let home = dir.join("home");
    std::fs::create_dir(&home).unwrap();
    let step = move_entry(&host, &write(&home.join("a"), "a"), &s(&dir.join("a"))).unwrap();
    let made = as_it_is(&host, &write(&home.join("b"), "b"));
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = undo(&host, step);
    let made = undo(&host, made);
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
    kept(&out);
    kept(&made);
    assert!(dir.join("a").exists() && home.join("b").exists());
    assert_eq!(undo(&host, out.left()).undone.len(), 1);
    assert_eq!(undo(&host, made.left()).undone.len(), 1);
}

#[test]
fn a_batch_undoes_what_was_done_and_says_what_is_left() {
    let (host, dir) = (host::local(), fresh("undo-batch"));
    std::fs::create_dir(dir.join("dest")).unwrap();
    let paths: Vec<_> = ["a", "b", "c", "d"].map(|name| write(&dir.join(name), name)).to_vec();
    write(&dir.join("dest/b"), "keep");
    let done = crate::file_batch::run(&host, &paths, &Operation::Move(s(&dir.join("dest"))), &Progress::default(), &[]);
    let step: Step = done.completed.into_iter().map(|item| item.undo).collect();
    assert_eq!(step.changes.len(), 3, "b was never moved");
    write(&dir.join("c"), "in the way");
    let out = undo(&host, step);
    assert_eq!((out.undone.len(), out.kept.len()), (2, 1));
    assert_eq!(["a", "b", "c", "d"].map(|name| read(dir.join(name))), ["a", "b", "in the way", "d"]);
    assert_eq!(read(dir.join("dest/b")), "keep");
    // Cancelled before it starts: everything stays, in its order.
    let progress = Progress::default();
    progress.cancel.store(true, Ordering::Release);
    let left = out.left();
    assert_eq!(run(&host, left.changes.clone(), &[], &[], &progress, &[]).left(), left);
}

/// The Trash on this computer gives back what it took; another file of the same name in it is not touched.
#[cfg(not(windows))]
#[test]
fn a_file_comes_back_from_the_trash() {
    use crate::file_batch::delete_entry;
    let (host, dir) = (host::local(), fresh("undo-trash"));
    let name = "undo trash ğ.txt";
    let one = delete_entry(&host, &write(&dir.join(name), "one"), true).unwrap();
    let two = delete_entry(&host, &write(&dir.join(name), "two"), true).unwrap();
    assert!(!dir.join(name).exists());
    assert_eq!(undo(&host, one.clone()).undone.len(), 1);
    assert_eq!(read(dir.join(name)), "one");
    let out = undo(&host, two);
    kept(&out);
    std::fs::remove_file(dir.join(name)).unwrap();
    assert_eq!(undo(&host, out.left()).undone.len(), 1);
    assert_eq!(read(dir.join(name)), "two");
    // Emptied meanwhile.
    refused(&undo(&host, one));
}

/// Answers the request at `at` with a lost connection, after carrying it out (`done`) or not, and everything after it.
struct Dropping {
    local: host::RemoteHost,
    at: Mutex<Option<usize>>,
    done: bool,
    /// Runs after a request was carried out, before its answer is back.
    after: fn(&proto::Request),
}

impl Host for Dropping {
    fn info(&self) -> &proto::HostInfo {
        self.local.info()
    }
    fn label(&self) -> String {
        "ssh://dropping".into()
    }
    fn is_remote(&self) -> bool {
        true
    }
    fn call(&self, request: proto::Request) -> host::Result<proto::Response> {
        let mut at = self.at.lock().unwrap();
        match at.as_mut() {
            None => {
                let answer = self.local.call(request.clone());
                (self.after)(&request);
                answer
            }
            Some(0) => Err(HostError::Disconnected("gone".into())),
            Some(1) if matches!(request, proto::Request::Rename { .. } | proto::Request::DeleteUnchanged { .. }) => {
                *at = Some(0);
                if self.done {
                    self.local.call(request)?;
                }
                Err(HostError::Uncertain("lost".into()))
            }
            Some(left) => {
                if matches!(request, proto::Request::Rename { .. } | proto::Request::DeleteUnchanged { .. }) {
                    *left -= 1;
                }
                self.local.call(request)
            }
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
    fn pty_spawn(&self, c: u16, r: u16, d: Option<String>, s: Option<String>) -> host::Result<host::Pty> {
        self.local.pty_spawn(c, r, d, s)
    }
    fn pty_input(&self, _: u32, _: Vec<u8>) {}
    fn pty_resize(&self, _: u32, _: u16, _: u16) {}
    fn pty_kill(&self, _: u32) {}
    fn watch(&self, _: Vec<String>) {}
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        self.local.fs_events()
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        Host::status_events(&self.local)
    }
    fn proc_spawn(&self, p: &str, a: Vec<String>, c: Option<String>) -> host::Result<host::Proc> {
        self.local.proc_spawn(p, a, c)
    }
    fn proc_input(&self, _: u32, _: Vec<u8>) {}
    fn proc_kill(&self, _: u32) {}
}

#[test]
fn an_undo_cut_off_by_the_connection_goes_on_where_it_stopped() {
    for done in [true, false] {
        let dir = fresh(&format!("undo-dropped-{done}"));
        std::fs::create_dir(dir.join("dest")).unwrap();
        let host = Dropping { local: host::local(), at: Mutex::new(None), done, after: |_| {} };
        let mut step: Step =
            ["a", "b", "c"].map(|name| move_entry(&host, &write(&dir.join(name), name), &s(&dir.join("dest").join(name))).unwrap()).into_iter().collect();
        step.changes.extend(as_it_is(&host, &write(&dir.join("new"), "")).changes);
        // The new file and c are back; b's answer is lost; a is not reached.
        *host.at.lock().unwrap() = Some(3);
        let out = undo(&host, step);
        assert_eq!((out.undone.len(), out.kept.len(), out.remaining.len()), (2, 1, 1));
        assert_eq!(dir.join("b").exists(), done);
        let left = out.left();
        assert_eq!(left.changes.len(), 2);
        assert_eq!(undo(&host, left.clone()).left(), left, "still away: nothing is lost");
        *host.at.lock().unwrap() = None;
        let out = undo(&host, left);
        assert_eq!((out.undone.len(), out.left()), (2, Step::default()));
        assert_eq!(["a", "b", "c", "new"].map(|name| read(dir.join(name))), ["a", "b", "c", ""]);
        assert!(!dir.join("new").exists());
    }
}

/// Another program writes to what a copy, a paste or a new file made as soon as it is there: that is not how it was left.
#[test]
fn an_edit_right_after_the_operation_is_kept() {
    let after = |request: &proto::Request| {
        let written = match request {
            proto::Request::Copy { to: path, .. } | proto::Request::CreateFile { path } | proto::Request::WriteNew { path, .. } => path.clone(),
            proto::Request::CreateDir { path } => format!("{path}/note"),
            _ => return,
        };
        std::fs::write(written, "edited").unwrap();
    };
    let dir = fresh("undo-edited-at-once");
    std::fs::create_dir(dir.join("dest")).unwrap();
    let host = Dropping { local: host::local(), at: Mutex::new(None), done: true, after };
    let copied = crate::file_batch::run(&host, &[write(&dir.join("a"), "a")], &Operation::Copy(s(&dir.join("dest"))), &Progress::default(), &[]);
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, b"\x89PNG\r\n\x1a\nbytes".to_vec());
    let (pasted, paste) = crate::explorer_image_paste::save_into(&host, &s(&dir), image).unwrap();
    let steps = [
        (dir.join("dest/a"), copied.completed[0].undo.clone()),
        (PathBuf::from(pasted), paste),
        (dir.join("new/file"), create_entry(&host, &s(&dir.join("new/file")), false).unwrap()),
        (dir.join("folders/in/note"), create_entry(&host, &s(&dir.join("folders/in")), true).unwrap()),
    ];
    let lost: Vec<_> =
        steps.into_iter().filter(|(path, step)| !undo(&host, step.clone()).undone.is_empty() || read(path.clone()) != "edited").map(|(path, _)| path).collect();
    assert_eq!(lost, Vec::<PathBuf>::new(), "taken away with the edit in it");
}

#[test]
fn the_history_keeps_fifty_steps_of_one_place() {
    let place = |name: &str| (String::from("Local"), Some(name.to_string()));
    let step = |n: u64| Step { changes: vec![Change::Added { path: format!("/{n}"), as_left: n }], lost: None };
    let mut history = History::default();
    history.push(place("/a"), Step::default());
    assert_eq!(history.take(place("/a")), None, "an operation that did nothing is no step");
    (0..60).for_each(|n| history.push(place("/a"), step(n)));
    let steps: Vec<_> = std::iter::from_fn(|| history.take(place("/a"))).collect();
    assert_eq!(steps, (10..60).rev().map(step).collect::<Vec<_>>());
    history.push(place("/a"), step(1));
    assert_eq!(history.take(place("/b")), None);
    assert_eq!(history.take(place("/a")), None, "forgotten with the place");
    assert!(!history.is_waiting());
    let running = history.begin();
    assert!(history.is_waiting());
    drop(running);
    assert!(!history.is_waiting());
}
