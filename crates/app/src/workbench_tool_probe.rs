//! Workbench: whether a tool Codeyard starts but does not ship (cargo-llvm-cov, Miri, samply) is installed on the machine
//! that runs the project. It is asked once per folder (and only a yes is remembered), in a folder the user trusts, and a missing
//! tool is said so with the command that installs it, which is shown and never run (it downloads).

use super::*;
use crate::i18n::tf;
use crate::rust_toolchain::tools::Tool;

/// Folders `probe` was asked about, for tests that check nothing is looked for in a folder that is not trusted.
#[cfg(test)]
pub(crate) static PROBED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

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
pub(super) async fn tool_installed(this: &gpui::WeakEntity<Workbench>, cx: &mut gpui::AsyncApp, root: &str, tool: Tool) -> bool {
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
