//! Workbench: *Rust: Audit Dependencies*. `cargo audit` runs in the background in a folder the user trusts, over the workspace's
//! `Cargo.lock` (the folder opened may be a member's), against the advisory database already on disk: the network is never
//! used (`--no-fetch`) and no lock file is made. What it finds is marked on the manifests' dependency lines (`cargo_audit.rs`) and replaces the last run's marks.

use super::*;
use crate::cargo_project::audit::{self, AuditError, ManifestFile};
use std::sync::atomic::AtomicBool;

gpui::actions!(cargo_audit, [AuditDependencies]);

/// How long `cargo audit` may take; it reads the lock file and the database on disk.
const AUDIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The biggest `Cargo.lock` and manifest that is read.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Offline (`--no-fetch`, `--stale`) and without the yanked check, which needs the crates.io index.
pub(in crate::workbench) const AUDIT_ARGS: [&str; 7] = ["audit", "--json", "--no-fetch", "--no-yanked", "--stale", "-f", "Cargo.lock"];

/// What the background run came to.
pub(in crate::workbench) enum Outcome {
    /// The marks to show, and how many advisories they stand for (one advisory can be marked on several lines).
    Marked {
        problems: Vec<(String, crate::lsp::Diagnostic)>,
        /// The lock file the findings are about.
        lock_path: String,
        advisories: usize,
        /// How old the advisory database is, when it is older than the limit (`audit::STALE_DATABASE_DAYS`).
        stale_database_days: Option<u64>,
    },
    NoLock,
    Failed(AuditError),
}

/// A text file of the folder, if it is there and not absurdly big.
fn read_text(host: &dyn Host, path: &str) -> Option<String> {
    host.stat(path).ok().filter(|m| matches!(m.kind, proto::Kind::File | proto::Kind::Symlink) && m.size <= MAX_FILE_BYTES)?;
    host.read(path).ok().map(|(bytes, _)| String::from_utf8_lossy(&bytes).into_owned())
}

/// A path as `cargo metadata` prints it, in the form the host's files are named by (a Windows host prints backslashes).
pub(in crate::workbench) fn host_path(host: &dyn Host, path: &str) -> String {
    if host.info().os == "windows" { path.replace('\\', "/") } else { path.to_string() }
}

/// The workspace root and what Cargo says about the workspace (`cargo metadata`, members only, offline). The folder opened may
/// be a member's, or hold the workspace in a subfolder; when Cargo cannot answer, the folder itself stands in.
pub(in crate::workbench) fn locate(host: &dyn Host, root: &str, cancel: &AtomicBool) -> (String, Option<String>) {
    let metadata = crate::cargo_project::read_metadata(host, root, cancel).ok();
    let workspace = metadata.as_deref().and_then(crate::cargo_project::parse_workspace_root).map_or_else(|| root.to_string(), |dir| host_path(host, &dir));
    (workspace, metadata)
}

/// The workspace's root manifest and its members' (as `metadata` lists them).
pub(in crate::workbench) fn manifests(host: &dyn Host, workspace: &str, metadata: Option<&str>) -> Vec<ManifestFile> {
    let mut paths = vec![ui::join(workspace, "Cargo.toml")];
    let members = metadata.and_then(|text| crate::cargo_project::parse_features(text).ok()).unwrap_or_default();
    for member in members {
        let manifest = host_path(host, &member.manifest);
        if !paths.contains(&manifest) {
            paths.push(manifest);
        }
    }
    paths.into_iter().filter_map(|path| Some(ManifestFile { text: read_text(host, &path)?, path })).collect()
}

/// The marks for `findings`: every advisory counts once, however many lines it is marked on, and one that no manifest can
/// place (none readable) is marked on the first line of the lock file, which was read, so it is never lost.
pub(in crate::workbench) fn marked(
    findings: &[audit::Finding],
    lock_path: &str,
    lock: &str,
    manifests: &[ManifestFile],
    stale_database_days: Option<u64>,
) -> Outcome {
    Outcome::Marked {
        problems: audit::place(findings, lock_path, lock, manifests),
        lock_path: lock_path.to_string(),
        advisories: findings.len(),
        stale_database_days,
    }
}

/// When the tool's advisory database (`~/.cargo/advisory-db`, a git checkout) was last fetched: the time of its `FETCH_HEAD`, which
/// every fetch writes, even one that brought nothing new. Read offline; `None` when it is not there.
pub(in crate::workbench) fn database_fetched_ms(host: &dyn Host, database: &str) -> Option<i64> {
    host.stat(&ui::join(database, ".git/FETCH_HEAD")).ok().map(|meta| meta.mtime_ms)
}

/// Cargo's home on the host, where `cargo audit` keeps its database: `CARGO_HOME` when it is set, else `~/.cargo`.
fn cargo_home(host: &dyn Host, cancel: &AtomicBool) -> String {
    let default = ui::join(&host.info().home, ".cargo");
    let asked = if host.info().os == "windows" {
        host.exec_cancellable("cmd", &["/d", "/c", "echo %CARGO_HOME%"], None, None, cancel)
    } else {
        host.exec_cancellable("sh", &["-c", "printf %s \"$CARGO_HOME\""], None, None, cancel)
    };
    let set = asked.ok().filter(|out| out.ok()).map(|out| out.stdout_str().trim().to_string());
    set.filter(|dir| !dir.is_empty() && dir != "%CARGO_HOME%").unwrap_or(default)
}

fn stale_database_days(host: &dyn Host, cancel: &AtomicBool) -> Option<u64> {
    let fetched = database_fetched_ms(host, &ui::join(&cargo_home(host, cancel), "advisory-db"))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
    audit::stale_database_days(fetched, i64::try_from(now.as_millis()).ok()?)
}

fn run_audit(host: &dyn Host, root: &str, cancel: &AtomicBool) -> Outcome {
    let (workspace, metadata) = locate(host, root, cancel);
    // The tool would write a lock file when there is none, and that may ask the network for versions.
    let lock_path = ui::join(&workspace, "Cargo.lock");
    let Some(lock) = read_text(host, &lock_path) else { return Outcome::NoLock };
    let output = match host.exec_cancellable("cargo", &AUDIT_ARGS, Some(&workspace), None, cancel) {
        Ok(output) => output,
        Err(e) => return Outcome::Failed(AuditError::Failed(crate::cargo_project::explain_failure(&e.to_string()))),
    };
    match audit::interpret(&output.stdout_str(), &output.stderr_str()) {
        Ok(findings) => marked(&findings, &lock_path, &lock, &manifests(host, &workspace, metadata.as_deref()), stale_database_days(host, cancel)),
        Err(e) => Outcome::Failed(e),
    }
}

impl Workbench {
    /// *Rust: Audit Dependencies* for the folder the active file is in.
    pub(in crate::workbench) fn cargo_audit_dependencies(&mut self, _: &AuditDependencies, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.active_root(cx) else {
            return notify(self, t("Open a folder first"), cx);
        };
        // Cargo reads the folder's configuration (aliases, pinned toolchain): only where the user trusts it.
        self.require_trust_for(Some(root.clone()), window, cx, move |this, _, cx| this.run_cargo_audit(root, cx));
    }

    fn run_cargo_audit(&mut self, root: String, cx: &mut Context<Self>) {
        notify(self, t("Auditing dependencies…"), cx);
        let host = self.remote.host.clone();
        let task = cx.background_executor().spawn(async move {
            crate::rust_toolchain::probe::within(AUDIT_LIMIT, move |cancel| run_audit(host.as_ref(), &root, cancel))
                .unwrap_or_else(|| Outcome::Failed(AuditError::Failed(tf("cargo audit did not answer within {} seconds", &[&AUDIT_LIMIT.as_secs()]))))
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                this.dismiss_notice();
                this.finish_cargo_audit(outcome, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::workbench) fn finish_cargo_audit(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Marked { problems, lock_path, advisories, stale_database_days } => {
                let mut message = match advisories {
                    0 => t("No known vulnerabilities or warnings in Cargo.lock").to_string(),
                    n => tn("{} audit finding in Problems", "{} audit findings in Problems", n, &[]),
                };
                if let Some(days) = stale_database_days {
                    message = format!("{message}. {}", tf("The advisory database is {} days old: run `cargo audit update-db`", &[&days]));
                }
                self.set_audit_problems(problems, cx);
                self.jobs.audit_lock = Some(lock_path);
                notify(self, message, cx);
            }
            Outcome::NoLock => notify(self, t("No Cargo.lock: run a build first"), cx),
            Outcome::Failed(AuditError::NotInstalled) => notify(self, t("cargo-audit is not installed: run `cargo install cargo-audit`"), cx),
            Outcome::Failed(AuditError::NoDatabase) => {
                notify(self, t("There is no advisory database: run `cargo audit update-db` once (it needs the network)"), cx)
            }
            Outcome::Failed(AuditError::Failed(why)) => {
                self.notify(NoticeSource::Language, Notice::Error(tf("cargo audit failed: {}", &[&why]).into()));
                cx.notify();
            }
        }
    }

    /// Replace the audit's marks (an empty list clears them); the open editors of the files involved follow.
    pub(in crate::workbench) fn set_audit_problems(&mut self, new: Vec<(String, crate::lsp::Diagnostic)>, cx: &mut Context<Self>) {
        if new == self.jobs.audit {
            return;
        }
        let touched: std::collections::BTreeSet<String> = self.jobs.audit.iter().chain(&new).map(|(p, _)| p.clone()).collect();
        self.jobs.audit = new;
        self.refresh_diagnostics_in(&touched, cx);
    }

    /// Files changed on disk: marks that are about a changed file are out of date (the dependencies they stand on may have moved
    /// or gone), so they are cleared; *Rust: Audit Dependencies* marks again. A changed manifest clears its own marks, a changed
    /// `Cargo.lock` (`cargo update`, a checkout) all of them.
    pub(in crate::workbench) fn audit_inputs_changed(&mut self, changed: &[String], cx: &mut Context<Self>) {
        if self.jobs.audit.is_empty() {
            return;
        }
        let lock_changed = self.jobs.audit_lock.as_ref().is_some_and(|lock| changed.contains(lock));
        if lock_changed {
            return self.set_audit_problems(Vec::new(), cx);
        }
        let kept: Vec<_> = self.jobs.audit.iter().filter(|(path, _)| !changed.contains(path)).cloned().collect();
        self.set_audit_problems(kept, cx);
    }

    /// What the marks stand on: the files whose change makes them out of date (`audit_inputs_changed`).
    pub(in crate::workbench) fn audit_watch_paths(&self) -> impl Iterator<Item = &String> {
        self.jobs.audit.iter().map(|(path, _)| path).chain(self.jobs.audit_lock.as_ref().filter(|_| !self.jobs.audit.is_empty()))
    }
}
