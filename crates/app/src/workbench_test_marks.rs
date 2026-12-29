//! Workbench: the gutter marks that run and debug the tests of Go, Python, JavaScript and TypeScript files. They are the
//! tests the Testing view finds, read from the editor's own text; what starts, starts through that view, so the results show
//! there and an untrusted folder asks first. Rust has marks of its own (workbench_rust_runnables.rs).

use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, Entity, Window};
use host::Host;

use super::tests_glue::{RunFor, read_package_json, shell_family, test_file};
use super::*;
use crate::i18n::{t, tf};
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::testexp::{self, Kind, TestFile};

/// The test of a pressed mark.
pub(super) struct TestMark {
    file: TestFile,
    test: usize,
    root: String,
}

/// A row of the list a mark opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Run,
    Debug,
    RunFile,
}

impl TestMark {
    /// Tests that no debugger here can start are only run.
    fn actions(&self) -> Vec<Action> {
        let debug = (self.file.kind != Kind::Js).then_some(Action::Debug);
        let file = self.file.command.is_some().then_some(Action::RunFile);
        [Some(Action::Run), debug, file].into_iter().flatten().collect()
    }

    fn row(&self, action: Action) -> PickItem {
        let test = &self.file.tests[self.test];
        let (label, detail) = match action {
            Action::Run => (tf("Run {}", &[&test.name]), Some(test.command.clone())),
            Action::Debug => (tf("Debug {}", &[&test.name]), None),
            Action::RunFile => (t("Run Tests in File").to_string(), self.file.command.clone()),
        };
        PickItem { label: label.into(), detail: detail.map(Into::into), keys: None }
    }
}

/// Whether the tests of the file at `rel` get marks here.
fn has_marks(rel: &str) -> bool {
    testexp::is_candidate(rel) && testexp::kind_of(rel) != Some(Kind::Rust)
}

/// The tests in `text`, planned for the runner of `root`; `None`: none, or the runner is not known.
fn tests_in(host: &dyn Host, root: &str, rel: &str, text: &str) -> Option<TestFile> {
    let package_json = (testexp::kind_of(rel) == Some(Kind::Js)).then(|| read_package_json(host, root)).flatten();
    test_file(rel, text, package_json.as_deref(), None, shell_family(host))
}

impl Workbench {
    /// The folder a file's tests run in and its path there, if its tests get marks.
    fn marked_test_file(&self, ed: &Entity<EditorView>, cx: &App) -> Option<(String, String)> {
        let e = ed.read(cx);
        let root = self.root_of(&e.path, cx).filter(|_| e.uses_host(&self.remote.host))?;
        let rel = crate::coverage::relative_to(&root, &e.path)?;
        has_marks(&rel).then_some((root, rel))
    }

    /// Looks for the tests of `ed` after `delay`, away from the UI thread; a newer call replaces one that still waits.
    pub(super) fn schedule_test_marks(&mut self, ed: &Entity<EditorView>, delay: Duration, cx: &mut Context<Self>) {
        let place = self.marked_test_file(ed, cx);
        ed.update(cx, |e, cx| match place {
            Some((root, rel)) => {
                let find = move |host: Arc<dyn Host>, text: String| {
                    tests_in(host.as_ref(), &root, &rel, &text).map(|f| f.tests.iter().map(|t| t.line).collect()).unwrap_or_default()
                };
                e.find_test_marks(find, delay, cx);
            }
            None => e.clear_test_marks(cx),
        });
    }

    /// A `package.json` names the runner of its folder's tests: the marks of the open files follow it.
    pub(super) fn test_runner_files_changed(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let roots: Vec<String> = self.all_roots(cx).into_iter().filter(|root| paths.contains(&ui::join(root, "package.json"))).collect();
        if roots.is_empty() {
            return;
        }
        for ed in self.all_editors() {
            if self.marked_test_file(&ed, cx).is_some_and(|(root, _)| roots.contains(&root)) {
                self.schedule_test_marks(&ed, Duration::ZERO, cx);
            }
        }
    }

    /// The mark of `line` (0-based) was pressed: the list of what can start there.
    pub(super) fn test_mark_pressed(&mut self, ed: &Entity<EditorView>, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, rel)) = self.marked_test_file(ed, cx) else { return };
        let (host, text, generation) = (self.remote.host.clone(), ed.read(cx).buffer_text(), self.lsp.generation);
        let place = root.clone();
        let found = cx.background_executor().spawn(async move { tests_in(host.as_ref(), &place, &rel, &text) });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                if this.lsp.generation != generation {
                    return;
                }
                let mark = found.and_then(|file| {
                    let test = file.tests.iter().position(|t| t.line == line as usize)?;
                    Some(TestMark { file, test, root })
                });
                match mark {
                    Some(mark) => this.show_test_mark(mark, window, cx),
                    None => {
                        this.notify(NoticeSource::App, Notice::Info(t("Nothing to run on this line.").into()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_test_mark(&mut self, mark: TestMark, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let items = mark.actions().into_iter().map(|action| mark.row(action)).collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Run or debug"), "", None, cx));
        self.show_overlay(picker, OverlayKind::TestMark(mark), window, cx);
    }

    /// The list was answered with row `index`.
    pub(super) fn chose_test_action(&mut self, mark: TestMark, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = mark.actions().get(index).copied() else { return };
        let TestMark { file, test, root } = mark;
        let job = match action {
            Action::Debug => {
                let test = file.tests[test].clone();
                return self.debug_test(file, test, root, window, cx);
            }
            Action::Run => testexp::job_for(&file, Some(test)),
            Action::RunFile => testexp::job_for(&file, None),
        };
        let Some(mut job) = job else { return };
        if self.root(cx).as_ref() == Some(&root) {
            self.jobs.tests.put_file(file);
        } else {
            // The Testing view lists the first folder's tests; another folder's results stay in the Test Results terminal.
            job.scope.clear();
        }
        self.run_test_jobs_in(root, vec![job], RunFor::Results, window, cx);
    }
}

#[cfg(test)]
#[path = "workbench_test_marks_tests.rs"]
mod tests;
