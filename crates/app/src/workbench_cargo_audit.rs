//! Workbench: *Rust: Audit Dependencies*. `cargo audit` runs in the background in a folder the user trusts, over the folder's own
//! `Cargo.lock`, against the advisory database already on disk: the network is never used (`--no-fetch`) and no lock file is
//! made. What it finds is marked on the manifests' dependency lines (`cargo_audit.rs`) and replaces the last run's marks.

use super::*;
use crate::cargo_project::audit::{self, AuditError, ManifestFile};

gpui::actions!(cargo_audit, [AuditDependencies]);

/// How long `cargo audit` may take; it reads the lock file and the database on disk.
const AUDIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The biggest `Cargo.lock` and manifest that is read.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Offline (`--no-fetch`, `--stale`) and without the yanked check, which needs the crates.io index.
pub(in crate::workbench) const AUDIT_ARGS: [&str; 7] = ["audit", "--json", "--no-fetch", "--no-yanked", "--stale", "-f", "Cargo.lock"];

/// What the background run came to.
enum Outcome {
    Marked(Vec<(String, crate::lsp::Diagnostic)>),
    NoLock,
    Failed(AuditError),
}

/// A text file of the folder, if it is there and not absurdly big.
fn read_text(host: &dyn Host, path: &str) -> Option<String> {
    host.stat(path).ok().filter(|m| matches!(m.kind, proto::Kind::File | proto::Kind::Symlink) && m.size <= MAX_FILE_BYTES)?;
    host.read(path).ok().map(|(bytes, _)| String::from_utf8_lossy(&bytes).into_owned())
}

/// The folder's manifest and its members' (Cargo knows them; `--offline` keeps it off the network).
fn manifests(host: &dyn Host, root: &str) -> Vec<ManifestFile> {
    let mut paths = vec![ui::join(root, "Cargo.toml")];
    let members = crate::cargo_project::read_metadata(host, root).and_then(|text| crate::cargo_project::parse_features(&text)).unwrap_or_default();
    for member in members {
        #[cfg(windows)]
        let member_manifest = member.manifest.replace('\\', "/");
        #[cfg(not(windows))]
        let member_manifest = member.manifest;
        if !paths.contains(&member_manifest) {
            paths.push(member_manifest);
        }
    }
    paths.into_iter().filter_map(|path| Some(ManifestFile { text: read_text(host, &path)?, path })).collect()
}

fn run_audit(host: &dyn Host, root: &str) -> Outcome {
    // The tool would write a lock file when there is none, and that may ask the network for versions.
    let Some(lock) = read_text(host, &ui::join(root, "Cargo.lock")) else { return Outcome::NoLock };
    let output = match host.exec("cargo", &AUDIT_ARGS, Some(root), None) {
        Ok(output) => output,
        Err(e) => return Outcome::Failed(AuditError::Failed(crate::cargo_project::explain_failure(&e.to_string()))),
    };
    match audit::interpret(&output.stdout_str(), &output.stderr_str()) {
        Ok(findings) => Outcome::Marked(audit::place(&findings, &lock, &manifests(host, root))),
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
            crate::rust_toolchain::probe::within(AUDIT_LIMIT, move || run_audit(host.as_ref(), &root))
                .unwrap_or_else(|| Outcome::Failed(AuditError::Failed(t("cargo audit did not answer within 60 seconds").to_string())))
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

    fn finish_cargo_audit(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Marked(found) => {
                let message = match found.len() {
                    0 => t("No known vulnerabilities or warnings in Cargo.lock").to_string(),
                    n => tn("{} audit finding in Problems", "{} audit findings in Problems", n, &[]),
                };
                self.set_audit_problems(found, cx);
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
}
