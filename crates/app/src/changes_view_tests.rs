//! The page of all changes: the list it draws, and staging one block from it in a real repository, through the
//! workbench's command and through a host that is only reachable over its protocol.

use std::path::Path;
use std::sync::{Arc, mpsc};

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

use super::ChangesView;
use super::list::{self, Body, Budget, FileDiff, Line, Section, Skip, flatten};
use crate::git::Mark;
use crate::qa_integration_tests::{changes, git_in, repo, wait_ticking};
use crate::qa_workbench_tests::{open, setup};
use crate::workbench::Workbench;

/// `n` numbered lines, with the 1-based lines in `changed` rewritten.
fn numbered(n: usize, changed: &[usize]) -> String {
    (1..=n).map(|i| if changed.contains(&i) { format!("değişti {i}\n") } else { format!("satır {i}\n") }).collect()
}

fn text_file(section: Section, path: &str, old: &str, new: &str) -> FileDiff {
    FileDiff::new(section, path.into(), Mark::Modified, list::body_of(Some(old), Some(new)))
}

fn skipped(section: Section, path: &str, skip: Skip) -> FileDiff {
    FileDiff::new(section, path.into(), Mark::Modified, Body::Skipped(skip))
}

#[test]
fn an_empty_repository_page_says_no_changes() {
    let flat = flatten(&[]);
    assert_eq!(flat.lines, vec![Line::Empty]);
    assert!(flat.targets.is_empty());
}

#[test]
fn files_flatten_to_section_titles_headers_rows_and_folds() {
    let files = vec![
        text_file(Section::Staged, "src/a.rs", &numbered(30, &[]), &numbered(30, &[15])),
        text_file(Section::Changes, "src/b.rs", &numbered(3, &[]), &numbered(3, &[1])),
    ];
    let flat = flatten(&files);
    let l = &flat.lines;
    assert_eq!(l[0], Line::Section(Section::Staged, 1));
    assert_eq!(l[1], Line::File(0));
    // Lines 1..=11 fold, three lines of context, the change (removed then added), three lines, then the rest folds.
    assert_eq!(l[2], Line::Fold { file: 0, start: 0, len: 11 });
    assert!(matches!(l[3], Line::Row { file: 0, block: None, .. }));
    assert!(matches!(l[6], Line::Row { file: 0, block: Some(0), .. }));
    assert!(matches!(l[7], Line::Row { file: 0, block: Some(0), .. }));
    assert_eq!(l[11], Line::Fold { file: 0, start: 18, len: 12 });
    assert_eq!(l[12], Line::Gap);
    assert_eq!(l[13], Line::Section(Section::Changes, 1));
    assert_eq!(l[14], Line::File(1));
    assert_eq!(*l.last().unwrap(), Line::Gap);
    // One target per block, on its first line.
    assert_eq!(flat.targets.len(), 2);
    assert_eq!((flat.targets[0].file, flat.targets[0].line, flat.targets[0].header), (0, 6, 1));
    assert_eq!((flat.targets[1].file, flat.targets[1].header), (1, 14));
    assert!(matches!(l[flat.targets[1].line], Line::Row { file: 1, block: Some(0), .. }));
}

#[test]
fn a_collapsed_file_shows_its_header_only_and_f7_skips_it() {
    let mut files = vec![
        text_file(Section::Changes, "a.rs", &numbered(5, &[]), &numbered(5, &[2])),
        text_file(Section::Changes, "b.rs", &numbered(5, &[]), &numbered(5, &[4])),
    ];
    files[0].collapsed = true;
    let flat = flatten(&files);
    assert_eq!(&flat.lines[..3], &[Line::Section(Section::Changes, 2), Line::File(0), Line::File(1)]);
    assert_eq!(flat.targets.iter().map(|t| t.file).collect::<Vec<_>>(), vec![1]);
}

#[test]
fn files_past_the_limits_are_announced_and_keep_their_headers() {
    let files = vec![
        text_file(Section::Changes, "a.rs", "x\n", "y\n"),
        skipped(Section::Changes, "b.rs", Skip::OverCap),
        skipped(Section::Changes, "c.rs", Skip::OverCap),
    ];
    let flat = flatten(&files);
    let at = flat.lines.iter().position(|l| *l == Line::More(2)).expect("the note");
    assert_eq!(&flat.lines[at..], &[Line::More(2), Line::File(1), Line::File(2)]);
}

#[test]
fn the_budget_stops_at_the_file_count_or_the_byte_total_and_stays_closed() {
    let mut by_count = Budget::new(2, 1000);
    assert!(by_count.take(10) && by_count.take(10));
    assert!(!by_count.take(1) && by_count.is_full());
    let mut by_bytes = Budget::new(300, 15);
    assert!(by_bytes.take(10));
    assert!(!by_bytes.take(10), "over the byte total");
    assert!(!by_bytes.take(1), "a later small file is not read either: the files not loaded are the last ones");
}

#[test]
fn three_hundred_large_files_flatten_in_one_pass() {
    // The list is rebuilt on the UI thread whenever a file folds or a stage reloads one: it must not scan per row.
    let changed: Vec<usize> = (1..=20).map(|i| i * 100 - 50).collect();
    let (old, new) = (numbered(2000, &[]), numbered(2000, &changed));
    let files: Vec<FileDiff> = (0..300).map(|i| text_file(Section::Changes, &format!("dosya-{i:03}.txt"), &old, &new)).collect();
    let started = std::time::Instant::now();
    let flat = flatten(&files);
    assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
    assert_eq!(flat.targets.len(), 300 * 20);
    // Per file: its header, 20 blocks of 2 rows with 3 lines of context on each side, 21 folds, and the gap after it.
    assert_eq!(flat.lines.len(), 1 + 300 * (1 + 20 * (2 + 6) + 21 + 1));
}

#[test]
fn syntax_colors_come_after_the_texts_and_skip_a_file_that_changed_meanwhile() {
    let (old, new) = ("fn a() {}\nfn b() {}\n", "fn a() {}\nfn b() { 1 }\n");
    let mut files = vec![text_file(Section::Changes, "a.rs", old, new), text_file(Section::Changes, "b.rs", old, new)];
    let colored = |f: &FileDiff| f.text().is_some_and(|t| !t.syn.1.is_empty());
    assert!(!files.iter().any(colored), "the page shows before any file is colored");
    let jobs = list::syntax_jobs(&files);
    assert_eq!(jobs.len(), 2);
    files[1] = text_file(Section::Changes, "b.rs", old, "fn a() {}\n");
    let done: Vec<_> = jobs.into_iter().map(list::SyntaxJob::run).collect();
    list::apply_syntax(&mut files, done);
    assert!(colored(&files[0]));
    assert!(!colored(&files[1]), "colors of the old text are not put on the new one");
}

#[test]
fn an_untracked_file_is_one_block_of_added_lines() {
    let Body::Text(text) = list::body_of(None, Some("# başlık\nİyi günler\n")) else { panic!("a text diff") };
    assert_eq!((text.model.blocks.len(), text.model.stats), (1, (2, 0)));
}

#[test]
fn texts_without_line_changes_binary_or_not_utf8_show_a_header() {
    // The texts are read with CRLF turned into LF, so a line-ending change arrives here as two equal texts.
    assert!(matches!(list::body_of(Some("a\nb\n"), Some("a\nb\n")), Body::Skipped(Skip::NoLineChanges)));
    assert!(matches!(list::body_of(Some("a\0"), Some("b\0")), Body::Skipped(Skip::Binary)));
    assert!(matches!(list::body_of(Some("caf\u{fffd}\n"), Some("x\n")), Body::Skipped(Skip::NotUtf8)));
}

// --- In a real repository ---

/// A repository with: a staged change to README.md, two changes in src/lib.rs, a CRLF file with one line changed and an
/// untracked file with a Turkish name.
fn changed_repo(name: &str) -> std::path::PathBuf {
    let dir = repo(name);
    std::fs::write(dir.join("crlf.txt"), "bir\r\niki\r\nüç\r\n").unwrap();
    git_in(&dir, &["add", "crlf.txt"]);
    git_in(&dir, &["commit", "-q", "-m", "crlf"]);
    std::fs::write(dir.join("README.md"), "# proje\nyeni satır\n").unwrap();
    git_in(&dir, &["add", "README.md"]);
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3, 9])).unwrap();
    std::fs::write(dir.join("crlf.txt"), "bir\r\nİKİ\r\nüç\r\n").unwrap();
    std::fs::create_dir_all(dir.join("notlar")).unwrap();
    std::fs::write(dir.join("notlar/çalışma ğüş.md"), "# başlık\n").unwrap();
    dir
}

/// src/lib.rs as `repo` commits it (`// satır N`), with the lines in `changed` rewritten.
fn numbered_lib(changed: &[usize]) -> String {
    (1..=10).map(|i| if changed.contains(&i) { format!("// changed {i}\n") } else { format!("// satır {i}\n") }).collect()
}

fn index_of(dir: &Path, rel: &str) -> String {
    git_in(dir, &["show", &format!(":{rel}")])
}

fn file_ix(view: &Entity<ChangesView>, section: Section, path: &str, cx: &mut VisualTestContext) -> Option<usize> {
    view.read_with(cx, |v, _| v.files.iter().position(|f| f.section == section && f.path == path))
}

fn blocks_of(view: &Entity<ChangesView>, section: Section, path: &str, cx: &mut VisualTestContext) -> Option<usize> {
    let ix = file_ix(view, section, path, cx)?;
    view.read_with(cx, |v, _| v.files[ix].text().map(|t| t.model.blocks.len()))
}

/// Open the folder, wait for its status, then run Source Control: Open All Changes and wait for the page.
fn opened<'a>(dir: &Path, cx: &'a mut TestAppContext) -> (Entity<Workbench>, Entity<ChangesView>, &'a mut VisualTestContext) {
    let (wb, cx) = setup(cx);
    open(&wb, dir, cx);
    wait_ticking(cx, "status", |cx| changes(&wb, cx).is_some_and(|c| !c.is_empty()));
    wb.update_in(cx, |wb, window, cx| wb.open_all_changes(&crate::workbench::OpenAllChanges, window, cx));
    wait_ticking(cx, "the page", |cx| wb.read_with(cx, |wb, cx| wb.changes_view_for_test().is_some_and(|v| !v.read(cx).loading)));
    let view = wb.read_with(cx, |wb, _| wb.changes_view_for_test()).unwrap();
    (wb, view, cx)
}

fn wait_idle(view: &Entity<ChangesView>, cx: &mut VisualTestContext) {
    cx.run_until_parked();
    wait_ticking(cx, "the stage", |cx| view.read_with(cx, |v, _| !v.busy));
}

#[gpui::test]
fn the_page_lists_both_sections_and_stages_only_the_block_asked_for(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-stage");
    let (_wb, view, cx) = opened(&dir, cx);
    let listed = view.read_with(cx, |v, _| v.files.iter().map(|f| (f.section, f.path.clone())).collect::<Vec<_>>());
    assert_eq!(
        listed,
        vec![
            (Section::Staged, "README.md".to_string()),
            (Section::Changes, "crlf.txt".to_string()),
            (Section::Changes, "notlar/çalışma ğüş.md".to_string()),
            (Section::Changes, "src/lib.rs".to_string()),
        ]
    );
    assert_eq!(blocks_of(&view, Section::Changes, "crlf.txt", cx), Some(1), "CRLF lines line up; one line changed");
    assert_eq!(blocks_of(&view, Section::Changes, "notlar/çalışma ğüş.md", cx), Some(1), "untracked: all added");
    assert_eq!(blocks_of(&view, Section::Changes, "src/lib.rs", cx), Some(2));

    let lib = file_ix(&view, Section::Changes, "src/lib.rs", cx).unwrap();
    view.update(cx, |v, cx| v.apply_block(lib, 0, cx));
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[3]), "only the first block reached the index");
    assert_eq!(blocks_of(&view, Section::Staged, "src/lib.rs", cx), Some(1), "the file now shows in Staged Changes");
    assert_eq!(blocks_of(&view, Section::Changes, "src/lib.rs", cx), Some(1), "and keeps its other block in Changes");
    assert_eq!(view.read_with(cx, |v, _| v.outcome.clone().map(|(m, failed)| (m.to_string(), failed))), Some(("Staged 1 line".into(), false)));

    // The CRLF file's block is staged with the index's line endings.
    let crlf = file_ix(&view, Section::Changes, "crlf.txt", cx).unwrap();
    view.update(cx, |v, cx| v.apply_block(crlf, 0, cx));
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "crlf.txt"), "bir\r\nİKİ\r\nüç\r\n");
    assert_eq!(file_ix(&view, Section::Changes, "crlf.txt", cx), None, "nothing is left to stage in it");

    // Unstaging the staged block of src/lib.rs takes it out of the index again.
    let staged = file_ix(&view, Section::Staged, "src/lib.rs", cx).unwrap();
    view.update(cx, |v, cx| v.apply_block(staged, 0, cx));
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[]));
    assert_eq!(file_ix(&view, Section::Staged, "src/lib.rs", cx), None);
    assert_eq!(blocks_of(&view, Section::Changes, "src/lib.rs", cx), Some(2));
}

#[gpui::test]
fn a_file_changed_since_it_was_shown_is_not_written_and_reloads(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-stale");
    let (_wb, view, cx) = opened(&dir, cx);
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3, 5, 9])).unwrap();
    let lib = file_ix(&view, Section::Changes, "src/lib.rs", cx).unwrap();
    view.update(cx, |v, cx| v.apply_block(lib, 0, cx));
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[]), "nothing was written");
    let (message, failed) = view.read_with(cx, |v, _| v.outcome.clone()).unwrap();
    assert!(failed && message.contains("changed since"), "{message}");
    assert_eq!(blocks_of(&view, Section::Changes, "src/lib.rs", cx), Some(3), "the file shows what is on disk now");
}

#[gpui::test]
fn f7_moves_across_files_and_enter_stages_the_change_it_is_on(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-keys");
    let (_wb, view, cx) = opened(&dir, cx);
    view.update_in(cx, |v, window, cx| window.focus(&gpui::Focusable::focus_handle(v, cx)));
    let at = |view: &Entity<ChangesView>, cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.current_target().map(|t| v.files[t.file].path.clone()));
    // README.md (staged) has one block, crlf.txt one, the untracked file one, src/lib.rs two.
    assert_eq!(at(&view, cx).as_deref(), Some("README.md"));
    cx.simulate_keystrokes("f7");
    assert_eq!(at(&view, cx).as_deref(), Some("crlf.txt"));
    cx.simulate_keystrokes("f7 f7");
    assert_eq!(at(&view, cx).as_deref(), Some("src/lib.rs"));
    cx.simulate_keystrokes("shift-f7");
    assert_eq!(at(&view, cx).as_deref(), Some("notlar/çalışma ğüş.md"));
    cx.simulate_keystrokes("f7");
    cx.simulate_keystrokes("enter");
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[3]), "Enter staged the change F7 is on");
}

/// A key pressed and let go: a focused control takes Enter and Space as a click when the key comes up.
fn press(cx: &mut VisualTestContext, key: &str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.update(|window, cx| {
        window.dispatch_event(gpui::PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false }), cx);
        window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn enter_twice_stages_both_changes_of_a_file(cx: &mut TestAppContext) {
    // After the first stage the file also shows in Staged Changes, above: F7 must stay on the change that came next.
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("changes-page-enter-twice");
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3, 9])).unwrap();
    let (_wb, view, cx) = opened(&dir, cx);
    view.update_in(cx, |v, window, cx| window.focus(&gpui::Focusable::focus_handle(v, cx)));
    cx.simulate_keystrokes("enter");
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[3]));
    let at = view.read_with(cx, |v, _| v.current_target().map(|t| (v.files[t.file].section, t.block)));
    assert_eq!(at, Some((Section::Changes, 0)), "F7 is on the change that is left to stage");
    cx.simulate_keystrokes("enter");
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[3, 9]), "both changes are staged");
}

#[gpui::test]
fn enter_on_a_file_header_folds_it_once_and_writes_nothing(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-header");
    let (_wb, view, cx) = opened(&dir, cx);
    view.update_in(cx, |v, window, cx| window.focus(&gpui::Focusable::focus_handle(v, cx)));
    cx.run_until_parked();
    // Tab until the keyboard is on a control of the page: the page header's Previous, Next and Reload come first, then
    // the first file's header (README.md, staged).
    let on_header = |cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| {
            let handle = gpui::Focusable::focus_handle(v, cx);
            handle.contains_focused(window, cx) && !handle.is_focused(window)
        })
    };
    for _ in 0..40 {
        if on_header(cx) {
            break;
        }
        cx.simulate_keystrokes("tab");
    }
    assert!(on_header(cx), "Tab reaches the page's controls");
    for _ in 0..3 {
        cx.simulate_keystrokes("tab");
    }
    press(cx, "enter");
    wait_idle(&view, cx);
    assert!(view.read_with(cx, |v, _| v.files[0].collapsed), "Enter folded the header");
    assert_eq!(index_of(&dir, "README.md"), "# proje\nyeni satır\n", "nothing was unstaged");
    press(cx, "space");
    assert!(view.read_with(cx, |v, _| !v.files[0].collapsed), "Space unfolds it");
}

// --- Over a host that is only reachable through its protocol ---

/// The local agent behind a made-up root: a path under `fake` is only found by going through the host, so a stray
/// `std::fs` call on the page's paths fails.
struct Mapped {
    inner: host::RemoteHost,
    fake: String,
    real: String,
    /// What went through the host: `read <path>` and `exec <program> <args>`.
    log: std::sync::Mutex<Vec<String>>,
}

impl Mapped {
    fn map(&self, path: String) -> String {
        match path.strip_prefix(&self.fake) {
            Some(rest) => format!("{}{rest}", self.real),
            None => path,
        }
    }
}

impl host::Host for Mapped {
    fn info(&self) -> &proto::HostInfo {
        self.inner.info()
    }
    fn label(&self) -> String {
        "mapped".into()
    }
    fn is_remote(&self) -> bool {
        true
    }
    fn call(&self, req: proto::Request) -> host::Result<proto::Response> {
        let req = match req {
            proto::Request::Read { path } => {
                self.log.lock().unwrap().push(format!("read {path}"));
                proto::Request::Read { path: self.map(path) }
            }
            proto::Request::Stat { path } => proto::Request::Stat { path: self.map(path) },
            proto::Request::Exec { program, args, cwd, stdin } => {
                self.log.lock().unwrap().push(format!("exec {program} {}", args.join(" ")));
                proto::Request::Exec { program, args, cwd: cwd.map(|c| self.map(c)), stdin }
            }
            other => other,
        };
        self.inner.call(req)
    }
    fn search(&self, q: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.inner.search(q)
    }
    fn hash_tree(&self, r: &str, i: Vec<String>, g: bool, l: u32, o: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.inner.hash_tree(r, i, g, l, o)
    }
    fn cancel(&self, id: u32) {
        self.inner.cancel(id)
    }
    fn pty_spawn(&self, c: u16, r: u16, cwd: Option<String>, sh: Option<String>) -> host::Result<host::Pty> {
        self.inner.pty_spawn(c, r, cwd, sh)
    }
    fn pty_input(&self, p: u32, d: Vec<u8>) {
        self.inner.pty_input(p, d)
    }
    fn pty_resize(&self, p: u32, c: u16, r: u16) {
        self.inner.pty_resize(p, c, r)
    }
    fn pty_kill(&self, p: u32) {
        self.inner.pty_kill(p)
    }
    fn watch(&self, p: Vec<String>) {
        self.inner.watch(p)
    }
    fn fs_events(&self) -> mpsc::Receiver<host::FsChanges> {
        self.inner.fs_events()
    }
    fn status_events(&self) -> mpsc::Receiver<host::ConnStatus> {
        self.inner.status_events()
    }
    fn proc_spawn(&self, p: &str, a: Vec<String>, cwd: Option<String>) -> host::Result<host::Proc> {
        self.inner.proc_spawn(p, a, cwd)
    }
    fn proc_input(&self, p: u32, d: Vec<u8>) {
        self.inner.proc_input(p, d)
    }
    fn proc_kill(&self, p: u32) {
        self.inner.proc_kill(p)
    }
}

#[gpui::test]
fn over_a_remote_host_the_page_reads_and_stages_through_the_host_only(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-remote");
    let (_wb, cx) = setup(cx);
    let fake = "/codeyard-remote-only/repo".to_string();
    assert!(!Path::new(&fake).exists());
    let real = crate::ui::local_path(&dir);
    let mapped: Arc<dyn host::Host> = Arc::new(Mapped { inner: host::local(), fake: fake.clone(), real, log: Default::default() });
    let files = vec![
        list::Listed { section: Section::Changes, path: "src/lib.rs".into(), orig: None, mark: Mark::Modified },
        list::Listed { section: Section::Changes, path: "notlar/çalışma ğüş.md".into(), orig: None, mark: Mark::Untracked },
    ];
    let view = cx.new(|cx| ChangesView::new(mapped, fake, files, cx));
    wait_ticking(cx, "the page", |cx| view.read_with(cx, |v, _| !v.loading));
    let order: Vec<String> = view.read_with(cx, |v, _| v.files.iter().map(|f| f.path.clone()).collect());
    assert_eq!(order, ["notlar/çalışma ğüş.md", "src/lib.rs"], "the page lists the files in path order, whatever order they came in");
    assert_eq!(blocks_of(&view, Section::Changes, "src/lib.rs", cx), Some(2), "read through the host");
    let lib = file_ix(&view, Section::Changes, "src/lib.rs", cx).unwrap();
    view.update(cx, |v, cx| v.apply_block(lib, 1, cx));
    wait_idle(&view, cx);
    assert_eq!(index_of(&dir, "src/lib.rs"), numbered_lib(&[9]), "the second block was staged through the host");
    assert_eq!(blocks_of(&view, Section::Staged, "src/lib.rs", cx), Some(1));
}

#[gpui::test]
fn folding_a_file_above_keeps_f7_on_its_change(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-fold-anchor");
    let (_wb, view, cx) = opened(&dir, cx);
    let lib = file_ix(&view, Section::Changes, "src/lib.rs", cx).unwrap();
    let readme = file_ix(&view, Section::Staged, "README.md", cx).unwrap();
    view.update(cx, |v, _| v.current = v.flat.targets.iter().position(|t| t.file == lib && t.block == 0).unwrap());
    view.update(cx, |v, cx| v.toggle_file(readme, cx));
    let at = view.read_with(cx, |v, _| v.current_target().map(|t| (v.files[t.file].path.clone(), t.block)));
    assert_eq!(at, Some(("src/lib.rs".to_string(), 0)), "Enter would stage the change F7 was on");
}

#[gpui::test]
fn a_file_read_again_replaces_its_header_unless_it_is_a_rename_or_a_conflict(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = changed_repo("changes-page-header-only");
    let (_wb, view, cx) = opened(&dir, cx);
    let crlf = file_ix(&view, Section::Changes, "crlf.txt", cx).unwrap();
    // As the page shows a file whose only change was its line endings.
    view.update(cx, |v, _| v.files[crlf].body = Body::Skipped(Skip::NoLineChanges));
    let changed = || vec![(Section::Changes, Some((Mark::Modified, list::body_of(Some("a\n"), Some("b\n")))))];
    view.update(cx, |v, _| v.replace_file("crlf.txt", changed()));
    assert_eq!(blocks_of(&view, Section::Changes, "crlf.txt", cx), Some(1), "the header-only entry shows the new change");
    view.update(cx, |v, _| v.files[crlf].body = Body::Skipped(Skip::Conflict));
    view.update(cx, |v, _| v.replace_file("crlf.txt", changed()));
    assert_eq!(view.read_with(cx, |v, _| v.files[crlf].skip().cloned()), Some(Skip::Conflict), "a conflict is resolved in its own diff");
}

#[gpui::test]
fn page_keys_scroll_the_page_for_the_keyboard(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("changes-page-keys");
    let long: String = (1..=400).map(|i| if i % 40 == 0 { format!("değişti {i}\n") } else { format!("satır {i}\n") }).collect();
    std::fs::write(dir.join("uzun.txt"), &long).unwrap();
    let (_wb, view, cx) = opened(&dir, cx);
    view.update_in(cx, |v, window, cx| window.focus(&gpui::Focusable::focus_handle(v, cx)));
    cx.run_until_parked();
    let top = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.scroll_top());
    assert_eq!(top(cx), 0.);
    press(cx, "pagedown");
    let down = top(cx);
    assert!(down > 0., "{down}");
    press(cx, "end");
    assert!(top(cx) > down);
    press(cx, "home");
    assert_eq!(top(cx), 0.);
}

#[test]
fn a_file_deleted_on_disk_reads_again_as_a_deleted_header() {
    let dir = repo("changes-page-reload-deleted");
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3])).unwrap();
    git_in(&dir, &["add", "src/lib.rs"]);
    std::fs::remove_file(dir.join("src/lib.rs")).unwrap();
    let root = crate::ui::local_path(&dir);
    let reloaded = list::reload(&host::local(), &root, "src/lib.rs");
    let changes = reloaded.iter().find(|(section, _)| *section == Section::Changes).and_then(|(_, now)| now.as_ref());
    let Some((mark, body)) = changes else { panic!("the deletion is a change") };
    assert_eq!(*mark, Mark::Deleted);
    assert!(matches!(body, Body::Skipped(Skip::Deleted)), "a deletion shows its header only, as when the page opens");
}

/// A committed 400-line file with every 20th line changed: a page taller than the window, with folds between changes.
fn long_change_repo(name: &str) -> std::path::PathBuf {
    let dir = repo(name);
    let text =
        |changed: bool| -> String { (1..=400).map(|i| if changed && i % 20 == 0 { format!("değişti {i}\n") } else { format!("satır {i}\n") }).collect() };
    std::fs::write(dir.join("uzun.txt"), text(false)).unwrap();
    git_in(&dir, &["add", "uzun.txt"]);
    git_in(&dir, &["commit", "-q", "-m", "uzun"]);
    std::fs::write(dir.join("uzun.txt"), text(true)).unwrap();
    dir
}

#[gpui::test]
fn keys_still_reach_the_page_after_the_focused_control_leaves_the_list(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = long_change_repo("changes-page-focus-gone");
    let (_wb, view, cx) = opened(&dir, cx);
    view.update_in(cx, |v, window, cx| window.focus(&gpui::Focusable::focus_handle(v, cx)));
    cx.run_until_parked();
    // Previous, Next, Reload, the file's header, its Open Diff, then the fold above the first change.
    for _ in 0..6 {
        cx.simulate_keystrokes("tab");
    }
    press(cx, "enter");
    assert!(view.read_with(cx, |v, _| !v.files[0].expanded.is_empty()), "Enter opened the fold");
    let before = view.read_with(cx, |v, _| v.current);
    cx.simulate_keystrokes("f7");
    assert_ne!(view.read_with(cx, |v, _| v.current), before, "F7 after the fold went away");
    // The header scrolls away and is no longer drawn: Home still brings the page back.
    for _ in 0..3 {
        cx.simulate_keystrokes("tab");
    }
    press(cx, "end");
    let top = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.scroll_top());
    assert!(top(cx) > 0.);
    press(cx, "home");
    assert_eq!(top(cx), 0., "Home after the focused header scrolled away");
}

#[gpui::test]
fn folding_a_file_leaves_the_page_where_it_is(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = long_change_repo("changes-page-fold-scroll");
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3])).unwrap();
    let (_wb, view, cx) = opened(&dir, cx);
    let lib = file_ix(&view, Section::Changes, "src/lib.rs", cx).unwrap();
    let long = file_ix(&view, Section::Changes, "uzun.txt", cx).unwrap();
    // F7 deep in the long file, the page scrolled back to the top by the reader.
    view.update(cx, |v, _| v.current = v.flat.targets.iter().position(|t| t.file == long && t.block == 15).unwrap());
    view.update(cx, |v, cx| v.toggle_file(lib, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.scroll_top()), 0., "folding a file does not jump to F7's change");
}

fn listed(section: Section, path: &str, mark: Mark) -> list::Listed {
    list::Listed { section, path: path.into(), orig: None, mark }
}

fn load_one(host: &dyn host::Host, dir: &Path, file: list::Listed) -> FileDiff {
    let mut files = list::load(host, &crate::ui::local_path(dir), vec![file], Budget::new(list::MAX_FILES, list::MAX_BYTES));
    files.pop().unwrap()
}

/// Makes `path` unreadable; `false` when this account reads it anyway (root).
#[cfg(unix)]
fn make_unreadable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::read(path).is_err()
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_shows_why_and_is_not_a_deletion() {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("changes-page-unreadable");
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3])).unwrap();
    if !make_unreadable(&dir.join("src/lib.rs")) {
        return;
    }
    let file = load_one(&host::local(), &dir, listed(Section::Changes, "src/lib.rs", Mark::Modified));
    let reason = file.skip().map(|skip| skip.reason()).unwrap_or_default();
    assert!(reason.starts_with("Cannot read: ") && reason.contains("permission denied"), "the header says why: {reason:?}");
    assert_ne!(file.skip(), Some(&Skip::Deleted));
    // After a stage the page reads the file again: the same reason, not a deletion.
    let reloaded = list::reload(&host::local(), &crate::ui::local_path(&dir), "src/lib.rs");
    let Some((_, Some((mark, body)))) = reloaded.into_iter().find(|(section, _)| *section == Section::Changes) else { panic!("a change") };
    assert_ne!(mark, Mark::Deleted);
    assert!(matches!(body, Body::Skipped(Skip::Unreadable(_))), "a file read again that cannot be read is not shown as deleted");
}

#[cfg(unix)]
#[test]
fn a_file_missing_on_disk_is_still_a_deletion_and_a_folder_is_not_an_error() {
    let dir = repo("changes-page-gone-vs-folder");
    std::fs::remove_file(dir.join("README.md")).unwrap();
    let file = load_one(&host::local(), &dir, listed(Section::Changes, "README.md", Mark::Deleted));
    assert_eq!(file.skip(), Some(&Skip::Deleted));
    // A path that is a folder on disk (a submodule's) has no text to read and no error to show.
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let file = load_one(&host::local(), &dir, listed(Section::Changes, "sub", Mark::Modified));
    assert!(!matches!(file.skip(), Some(Skip::Unreadable(_))));
}

fn mapped(dir: &Path) -> (Arc<Mapped>, String) {
    let fake = "/codeyard-remote-only/size".to_string();
    let host = Arc::new(Mapped { inner: host::local(), fake: fake.clone(), real: crate::ui::local_path(dir), log: Default::default() });
    (host, fake)
}

fn over_the_cap() -> String {
    "x\n".repeat(crate::diff::guard::MAX_BYTES / 2 + 1)
}

#[test]
fn a_working_file_over_the_cap_is_not_read_at_all() {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("changes-page-big-working");
    std::fs::write(dir.join("src/lib.rs"), over_the_cap()).unwrap();
    let (host, fake) = mapped(&dir);
    let mut files = list::load(host.as_ref(), &fake, vec![listed(Section::Changes, "src/lib.rs", Mark::Modified)], Budget::new(10, list::MAX_BYTES));
    assert_eq!(files.pop().unwrap().skip(), Some(&Skip::TooLarge));
    let log = host.log.lock().unwrap().clone();
    assert!(!log.iter().any(|call| call.starts_with("read ")), "the working file was fetched: {log:?}");
    assert!(!log.iter().any(|call| call.starts_with("exec git show")), "an object was fetched: {log:?}");
}

#[test]
fn a_staged_or_committed_object_over_the_cap_is_not_read_at_all() {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("changes-page-big-index");
    std::fs::write(dir.join("src/lib.rs"), over_the_cap()).unwrap();
    git_in(&dir, &["add", "src/lib.rs"]);
    let (host, fake) = mapped(&dir);
    let mut files = list::load(host.as_ref(), &fake, vec![listed(Section::Staged, "src/lib.rs", Mark::Modified)], Budget::new(10, list::MAX_BYTES));
    assert_eq!(files.pop().unwrap().skip(), Some(&Skip::TooLarge), "the staged side");
    assert!(!host.log.lock().unwrap().iter().any(|call| call.starts_with("exec git show")), "an object was fetched");
    // The index side of the unstaged section is the same big object, with a small file on disk.
    std::fs::write(dir.join("src/lib.rs"), "small\n").unwrap();
    let mut files = list::load(host.as_ref(), &fake, vec![listed(Section::Changes, "src/lib.rs", Mark::Modified)], Budget::new(10, list::MAX_BYTES));
    assert_eq!(files.pop().unwrap().skip(), Some(&Skip::TooLarge), "the index side");
    assert!(!host.log.lock().unwrap().iter().any(|call| call.starts_with("exec git show")), "an object was fetched");
}

#[test]
fn files_under_the_cap_are_still_read_and_a_file_in_neither_side_stays_empty() {
    let dir = repo("changes-page-under-cap");
    std::fs::write(dir.join("src/lib.rs"), numbered_lib(&[3])).unwrap();
    std::fs::write(dir.join("yeni dosya ü.txt"), "merhaba\n").unwrap();
    let (host, fake) = mapped(&dir);
    let files = list::load(
        host.as_ref(),
        &fake,
        vec![listed(Section::Changes, "src/lib.rs", Mark::Modified), listed(Section::Changes, "yeni dosya ü.txt", Mark::Untracked)],
        Budget::new(10, list::MAX_BYTES),
    );
    assert!(files.iter().all(|f| f.text().is_some_and(|t| t.model.blocks.len() == 1)), "an untracked file with a space and a Turkish letter has no object yet");
}

#[test]
fn a_file_read_again_is_shown_only_in_the_sections_git_lists_it_in() {
    let dir = repo("changes-page-reload-unchanged-big");
    let big = "x".repeat(crate::diff::guard::MAX_BYTES + 1);
    std::fs::write(dir.join("big.txt"), &big).unwrap();
    git_in(&dir, &["add", "big.txt"]);
    git_in(&dir, &["commit", "-q", "-m", "big"]);
    let root = crate::ui::local_path(&dir);
    // Unchanged in both sections: the size cap must not make up a change that is too large to show.
    let reloaded = list::reload(&host::local(), &root, "big.txt");
    assert!(reloaded.iter().all(|(_, entry)| entry.is_none()), "nothing changed: {:?}", reloaded.iter().map(|(s, e)| (*s, e.is_some())).collect::<Vec<_>>());
    // Changed only in the working tree: the Changes section says it is too large, Staged stays empty.
    std::fs::write(dir.join("big.txt"), format!("{big}y")).unwrap();
    let reloaded = list::reload(&host::local(), &root, "big.txt");
    let entry = |section| reloaded.iter().find(|(s, _)| *s == section).and_then(|(_, e)| e.as_ref());
    assert!(entry(Section::Staged).is_none());
    assert!(matches!(entry(Section::Changes), Some((Mark::Modified, Body::Skipped(Skip::TooLarge)))));
}

#[test]
fn a_staged_rename_read_again_after_a_stage_stays_a_rename() {
    let dir = repo("changes-page-reload-renamed");
    let text =
        |changed: &[usize]| -> String { (1..=20).map(|i| if changed.contains(&i) { format!("değişti {i}\n") } else { format!("satır {i}\n") }).collect() };
    std::fs::write(dir.join("eski.txt"), text(&[])).unwrap();
    git_in(&dir, &["add", "eski.txt"]);
    git_in(&dir, &["commit", "-q", "-m", "eski"]);
    git_in(&dir, &["mv", "eski.txt", "yeni.txt"]);
    // One hunk is staged, another is still in the working tree.
    std::fs::write(dir.join("yeni.txt"), text(&[2])).unwrap();
    git_in(&dir, &["add", "yeni.txt"]);
    std::fs::write(dir.join("yeni.txt"), text(&[2, 18])).unwrap();
    let root = crate::ui::local_path(&dir);
    let reloaded = list::reload(&host::local(), &root, "yeni.txt");
    let section = |wanted: Section| reloaded.iter().find(|(section, _)| *section == wanted).and_then(|(_, now)| now.as_ref());
    let Some((mark, body)) = section(Section::Staged) else { panic!("the rename is still staged") };
    assert_eq!(*mark, Mark::Renamed, "not an add: its HEAD side is the old path");
    assert!(matches!(body, Body::Skipped(Skip::Renamed)), "a rename shows its header only, as when the page opens");
    let Some((mark, Body::Text(text))) = section(Section::Changes) else { panic!("the working-tree hunk is a change") };
    assert_eq!(*mark, Mark::Modified);
    assert_eq!(text.model.blocks.len(), 1);
}
