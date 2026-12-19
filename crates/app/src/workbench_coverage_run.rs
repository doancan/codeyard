//! Workbench: *Run All Tests with Coverage*. The tests run through the coverage tool of each runner (`coverage_run`) on the
//! machine that holds the project, local or SSH, in the same Test Results terminal as any run. Afterwards the reports they
//! wrote are read and shown, so the gutter and the Testing view fill in without turning coverage on by hand.
//! Whether cargo-llvm-cov exists is asked once per folder (and only a yes is remembered), in a folder the user trusts.

use gpui::{Context, Window};

use super::*;
use crate::coverage_run::{self, Missing};
use crate::i18n::{t, tf};
use crate::rust_toolchain::tools::Tool;
use crate::testexp::{Job, Kind};

gpui::actions!(workbench, [RunTestsWithCoverage]);

/// Folders `probe` was asked about, for tests that check nothing is looked for in a folder that is not trusted.
#[cfg(test)]
pub(super) static PROBED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether `tool` runs on the machine behind `host`, within `rust_probe::LIMIT`. Cargo reads the folder's configuration
/// (aliases, a pinned toolchain), so this runs only in a folder the user trusts.
fn probe(host: Arc<dyn Host>, root: &str, tool: Tool) -> bool {
    #[cfg(test)]
    PROBED.lock().unwrap().push(root.to_string());
    let root = root.to_string();
    crate::rust_toolchain::probe::within(crate::rust_toolchain::probe::LIMIT, move |cancel| {
        let (program, args) = tool.probe();
        host.exec_cancellable(program, args, Some(&root), None, cancel).is_ok_and(|output| output.ok())
    })
    .unwrap_or(false)
}

/// What `tool_installed` found out in one look at the workbench.
enum Plan {
    Known(bool),
    Ask(gpui::Task<bool>),
}

/// Whether `tool` is installed on the machine that runs the tests of `root`. Asked off the UI thread, the answer remembered; a
/// missing tool is said so with the command that installs it, which is shown and never run (it downloads).
async fn tool_installed(this: &gpui::WeakEntity<Workbench>, cx: &mut gpui::AsyncApp, root: &str, tool: Tool) -> bool {
    let asked = root.to_string();
    let Ok(plan) = this.update(cx, |this, cx| match this.lsp.rust.tools.known(tool, &asked, std::time::Instant::now()) {
        Some(found) => Plan::Known(found),
        None => {
            this.notify(NoticeSource::Language, Notice::Info(tf("Looking for {}…", &[&tool.name()]).into()));
            cx.notify();
            let host = this.remote.host.clone();
            Plan::Ask(cx.background_executor().spawn(async move { probe(host, &asked, tool) }))
        }
    }) else {
        return false;
    };
    let (found, probed) = match plan {
        Plan::Known(found) => (found, false),
        Plan::Ask(task) => (task.await, true),
    };
    let remembered = root.to_string();
    this.update(cx, |this, cx| {
        if probed {
            this.lsp.rust.tools.remember(tool, &remembered, found, std::time::Instant::now());
            this.dismiss_notice();
        }
        if !found {
            let host = this.remote.host.label();
            let text = tf("{0} is not installed on {1}. Install it with `{2}`.", &[&tool.name(), &host, &tool.install()]);
            this.notify(NoticeSource::Language, Notice::Warning(text.into()));
        }
        cx.notify();
    })
    .ok();
    found
}

impl Workbench {
    /// The coverage variants of the jobs, and the jobs left out: those of a runner with no known coverage flags, and the Rust
    /// ones when cargo-llvm-cov is not installed. Says why when nothing is left to run.
    pub(super) async fn plan_coverage_jobs(
        this: &gpui::WeakEntity<Workbench>,
        cx: &mut gpui::AsyncApp,
        root: &str,
        jobs: Vec<Job>,
        nextest: bool,
    ) -> (Vec<Job>, Vec<Job>) {
        let llvm_cov = !Self::has_rust_jobs(&jobs) || tool_installed(this, cx, root, Tool::LlvmCov).await;
        let (mut planned, mut left_out) = (Vec::new(), Vec::new());
        for job in jobs {
            match coverage_run::coverage_job(&job, nextest).filter(|_| llvm_cov || job.kind != Kind::Rust) {
                Some(job) => planned.push(job),
                None => left_out.push(job),
            }
        }
        if planned.is_empty() && llvm_cov {
            let text = t("There is no coverage tool for these tests. Rust (cargo-llvm-cov), Go, Jest and Vitest are supported.");
            this.update(cx, |this, cx| {
                this.notify(NoticeSource::App, Notice::Info(text.into()));
                cx.notify();
            })
            .ok();
        }
        (planned, left_out)
    }

    /// The run is over: the reports it wrote are shown, and what the tools said is missing is named.
    pub(super) fn show_run_coverage(&mut self, written: &[&'static str], missing: &[Missing], cx: &mut Context<Self>) {
        let c = &mut self.jobs.coverage;
        c.shown = true;
        c.expanded = true;
        let unlisted = coverage_run::unlisted(&self.coverage_entries(cx), written);
        // A report that is not found for a reason already given does not get a second notice that would replace it.
        self.load_coverage(missing.is_empty() && unlisted.is_empty(), std::time::Duration::ZERO, cx);
        for m in missing {
            let text = match m {
                Missing::LlvmTools => t("cargo-llvm-cov needs the llvm-tools component. Install it with `rustup component add llvm-tools-preview`."),
                Missing::VitestProvider => t("Vitest needs a coverage provider. Install it with `npm install -D @vitest/coverage-v8`."),
            };
            self.notify(NoticeSource::App, Notice::Warning(text.into()));
        }
        if !unlisted.is_empty() {
            let files = unlisted.join(", ");
            self.notify(NoticeSource::App, Notice::Warning(tf("Coverage was written to {}, which testing.coverageFiles does not include.", &[&files]).into()));
        }
    }

    /// "Test: Run All Tests with Coverage".
    pub(super) fn run_tests_with_coverage(&mut self, _: &RunTestsWithCoverage, window: &mut Window, cx: &mut Context<Self>) {
        self.run_all_tests_with_coverage(window, cx);
    }
}

#[cfg(test)]
#[path = "workbench_coverage_run_tests.rs"]
mod tests;
