use super::*;
use gpui::TestAppContext;
use std::sync::atomic::{AtomicBool, Ordering};

struct SaveRaceHost {
    local: Arc<dyn Host>,
    target: String,
    injected: AtomicBool,
    /// Reads of `target` get this file instead, once: the answer of a slow host that read before the last save.
    late_read: std::sync::Mutex<Option<String>>,
}

impl Host for SaveRaceHost {
    fn info(&self) -> &proto::HostInfo {
        self.local.info()
    }
    fn label(&self) -> String {
        self.local.label()
    }
    fn is_remote(&self) -> bool {
        false
    }
    fn call(&self, request: proto::Request) -> host::Result<proto::Response> {
        if matches!(&request, proto::Request::Write { path, .. } | proto::Request::WriteNew { path, .. } if path == &self.target)
            && !self.injected.swap(true, Ordering::SeqCst)
        {
            std::fs::write(&self.target, "created by another process\n").unwrap();
        }
        if matches!(&request, proto::Request::Read { path } if path == &self.target)
            && let Some(path) = self.late_read.lock().unwrap().take()
        {
            return self.local.call(proto::Request::Read { path });
        }
        self.local.call(request)
    }
    fn search(&self, query: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.local.search(query)
    }
    fn hash_tree(&self, root: &str, ignore: Vec<String>, gitignore: bool, limit: u32, only: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.local.hash_tree(root, ignore, gitignore, limit, only)
    }
    fn cancel(&self, id: u32) {
        self.local.cancel(id)
    }
    fn pty_spawn(&self, cols: u16, rows: u16, cwd: Option<String>, shell: Option<String>) -> host::Result<host::Pty> {
        self.local.pty_spawn(cols, rows, cwd, shell)
    }
    fn pty_input(&self, id: u32, data: Vec<u8>) {
        self.local.pty_input(id, data)
    }
    fn pty_resize(&self, id: u32, cols: u16, rows: u16) {
        self.local.pty_resize(id, cols, rows)
    }
    fn pty_kill(&self, id: u32) {
        self.local.pty_kill(id)
    }
    fn watch(&self, paths: Vec<String>) {
        self.local.watch(paths)
    }
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        self.local.fs_events()
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        self.local.status_events()
    }
    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> host::Result<host::Proc> {
        self.local.proc_spawn(program, args, cwd)
    }
    fn proc_input(&self, id: u32, data: Vec<u8>) {
        self.local.proc_input(id, data)
    }
    fn proc_kill(&self, id: u32) {
        self.local.proc_kill(id)
    }
}

#[gpui::test]
fn save_as_preserves_a_destination_created_after_its_existence_check(cx: &mut TestAppContext) {
    check_save_race(cx, false);
}

#[gpui::test]
fn save_local_copy_preserves_a_destination_created_after_its_existence_check(cx: &mut TestAppContext) {
    check_save_race(cx, true);
}

fn check_save_race(cx: &mut TestAppContext, local_copy: bool) {
    let root = crate::qa_workbench_tests::fresh(&format!("save-publication-race-{local_copy}"));
    let from = crate::ui::local_path(&root.join("source.txt"));
    let target = crate::ui::local_path(&root.join("copy.txt"));
    std::fs::write(&from, "document being saved\n").unwrap();
    let host =
        Arc::new(SaveRaceHost { local: Arc::new(host::local()), target: target.clone(), injected: AtomicBool::new(false), late_read: Default::default() });
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.remote.host = host.clone();
        wb.remote.local_host = host.clone();
        wb.replace_root(crate::ui::local_path(&root), cx);
        wb.open_file(from.clone(), window, cx);
    });
    cx.run_until_parked();
    wb.update_in(cx, |wb, window, cx| {
        if local_copy {
            wb.save_local_copy_to(from.clone(), target.clone(), cx);
        } else {
            wb.save_as_to(from.clone(), "copy.txt".into(), window, cx);
        }
    });
    cx.run_until_parked();
    assert!(host.injected.load(Ordering::SeqCst));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "created by another process\n", "saving must never overwrite a newly occupied destination");
    assert_eq!(std::fs::read_to_string(&from).unwrap(), "document being saved\n");
    assert!(wb.read_with(cx, |wb, cx| wb.tabs.editors.iter().any(|editor| editor.read(cx).path == from)));
    assert!(wb.read_with(cx, |wb, _| matches!(&wb.notice(), Some(Notice::Error(message)) if message.contains("already exists"))));
}

/// An open file on a host whose next read of it still answers `stale`.
fn open_with_late_read(cx: &mut TestAppContext, name: &str, stale: &str) -> (Entity<crate::editor::EditorView>, std::path::PathBuf) {
    let root = crate::qa_workbench_tests::fresh(name);
    let file = root.join("notes.txt");
    let before = root.join("before.txt");
    std::fs::write(&file, "text\n").unwrap();
    std::fs::write(&before, stale).unwrap();
    let target = crate::ui::local_path(&file);
    // Nothing is injected here.
    let host =
        Arc::new(SaveRaceHost { local: Arc::new(host::local()), target: target.clone(), injected: AtomicBool::new(true), late_read: Default::default() });
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.remote.host = host.clone();
        wb.remote.local_host = host.clone();
        wb.replace_root(crate::ui::local_path(&root), cx);
        wb.open_file(target, window, cx);
    });
    cx.run_until_parked();
    *host.late_read.lock().unwrap() = Some(crate::ui::local_path(&before));
    (wb.read_with(cx, |wb, _| wb.active_editor().cloned()).expect("an editor"), file)
}

/// The file was read again after an outside change, but typed in and saved before the answer came: the answer is old.
/// The order the read and the save end in differs from one iteration to the next.
#[gpui::test(iterations = 20)]
fn a_late_reload_does_not_replace_text_saved_meanwhile(cx: &mut TestAppContext) {
    let (ed, file) = open_with_late_read(cx, "late-reload", "an older version\n");
    ed.update(cx, |e, cx| {
        e.on_disk_change(proto::ChangeKind::Modified, cx);
        e.insert_at_for_test(0, "newer ", cx);
        e.save_now(cx);
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "newer text\n");
    assert_eq!(ed.read_with(cx, |e, _| (e.text(), e.is_dirty())), ("newer text\n".to_string(), false));
}

/// Typed after "Discard mine, load from disk" (or Reopen with Encoding), before the file was read.
#[gpui::test]
fn text_typed_while_a_file_is_read_again_is_kept(cx: &mut TestAppContext) {
    let (ed, _) = open_with_late_read(cx, "typed-during-reload", "from the disk\n");
    ed.update(cx, |e, cx| {
        e.insert_at_for_test(0, "discarded ", cx);
        e.reload(cx);
        e.insert_at_for_test(0, "typed later ", cx);
    });
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |e, _| (e.text(), e.is_dirty())), ("typed later discarded text\n".to_string(), true));
    ed.update(cx, |e, cx| e.reload(cx));
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |e, _| (e.text(), e.is_dirty())), ("text\n".to_string(), false), "asked again, it is loaded");
}
