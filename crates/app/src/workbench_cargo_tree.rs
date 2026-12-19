//! Workbench: *Cargo: Show Why a Dependency Is Here* (`cargo tree -i`) and *Cargo: Show Duplicate Dependencies*
//! (`cargo tree -d`). Cargo runs in the background, only in a folder the user trusts; the answer opens as a read-only page,
//! cut the way the rust-analyzer views are. Without Cargo the notice says what to install.

use super::*;
use crate::cargo_project::deps::manifest::Kind;
use crate::cargo_project::deps::tree::{self, Answer};
use crate::rust_toolchain::views;
use std::sync::atomic::AtomicBool;

gpui::actions!(cargo_deps, [WhyDependency, ShowDuplicateDependencies]);

/// How many versions of one crate are asked about when its name is ambiguous.
const MAX_VERSIONS: usize = 6;

/// How long `cargo tree` may take (it reads the lock file and the local index, never the network).
const TREE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// What is asked of `cargo tree`, and where.
struct Question {
    crate_name: Option<String>,
    /// The table the dependency is written in.
    kind: Kind,
    /// The manifest the question is about; `None` asks about the folder's own.
    manifest: Option<String>,
    root: String,
    host: Arc<dyn Host>,
}

impl Question {
    /// The command line for the crate (or, asking by version, `spec`).
    fn args(&self, spec: Option<&str>) -> Option<Vec<String>> {
        let mut args = match spec.or(self.crate_name.as_deref()) {
            Some(name) => tree::why_args(name, self.kind)?,
            None => tree::duplicates_args(),
        };
        if let Some(manifest) = &self.manifest {
            args = cargo_argv(manifest, &args);
        }
        Some(args)
    }

    fn title(&self) -> String {
        match &self.crate_name {
            Some(name) => tf("Why {} is here", &[name]),
            None => t("Duplicate dependencies").to_string(),
        }
    }

    /// What to say when Cargo had nothing to list.
    fn nothing_message(&self) -> String {
        match &self.crate_name {
            Some(name) => tf("{} is not in the normal dependency graph: it may be a dev, build or other platform's dependency", &[name]),
            None => t("Every crate is built in one version only").to_string(),
        }
    }

    fn exec(&self, args: &[String], cancel: &AtomicBool) -> Answer {
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        match self.host.exec_cancellable("cargo", &argv, Some(&self.root), None, cancel) {
            Ok(out) => tree::answer(out.ok(), &out.stdout_str(), &out.stderr_str()),
            Err(e) => Answer::Failed(crate::cargo_project::explain_failure(&e.to_string())),
        }
    }

    /// Cargo's answer; a crate in several versions is asked by each version and the answers put together.
    fn run(&self, args: &[String], cancel: &AtomicBool) -> Answer {
        let answer = self.exec(args, cancel);
        if self.crate_name.is_none() {
            return answer;
        }
        let answer = match &answer {
            Answer::Failed(text) => match tree::ambiguous_specs(text) {
                specs if specs.is_empty() => answer,
                specs => {
                    let each = specs
                        .iter()
                        .take(MAX_VERSIONS)
                        .filter_map(|spec| self.args(Some(spec)))
                        .map(|args| tree::why_answer(self.exec(&args, cancel)))
                        .collect();
                    tree::combine(each)
                }
            },
            _ => answer,
        };
        tree::why_answer(answer)
    }
}

impl Workbench {
    /// *Cargo: Show Why a Dependency Is Here*: the dependency under the cursor of the open `Cargo.toml`.
    pub(in crate::workbench) fn cargo_why_dependency(&mut self, _: &WhyDependency, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.cargo_editor(cx) else { return };
        self.cargo_why_in(&ed, None, window, cx);
    }

    /// The dependency at the cursor (or `at`, the span of a key) of `ed`.
    pub(in crate::workbench) fn cargo_why_in(&mut self, ed: &Entity<EditorView>, at: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        let (text, _, cursor) = ed.read(cx).cargo_snapshot();
        let manifest = manifest::parse(&text).ok();
        let dep = manifest.and_then(|m| match at {
            Some(span) => m.deps.into_iter().find(|d| d.key_span == span),
            None => m.dep_at(cursor).cloned(),
        });
        let Some(dep) = dep else {
            return notify(self, t("Put the cursor on a dependency first"), cx);
        };
        let path = ed.read(cx).path.clone();
        let Some(root) = path.rsplit_once('/').map(|(dir, _)| dir.to_string()) else { return };
        // A manifest outside every open folder is trusted (or not) as its own folder.
        let trust_root = self.root_of(&path, cx).or_else(|| Some(root.clone()));
        let question = Question { crate_name: Some(dep.package), kind: dep.kind, manifest: Some(path), root, host: ed.read(cx).host_arc() };
        self.ask_cargo_tree(question, trust_root, window, cx);
    }

    /// *Cargo: Show Duplicate Dependencies*: for the open manifest, else for the active folder.
    pub(in crate::workbench) fn cargo_show_duplicates(&mut self, _: &ShowDuplicateDependencies, window: &mut Window, cx: &mut Context<Self>) {
        let manifest = self.active_editor().map(|e| e.read(cx).path.clone()).filter(|path| is_manifest(path));
        let root = manifest.as_deref().and_then(|m| m.rsplit_once('/')).map(|(dir, _)| dir.to_string()).or_else(|| self.active_root(cx));
        let Some(root) = root else {
            return notify(self, t("Open a folder first"), cx);
        };
        let trusted = self.root_of(&root, cx).or_else(|| Some(root.clone()));
        let question = Question { crate_name: None, kind: Kind::Normal, manifest, root, host: self.remote.host.clone() };
        self.ask_cargo_tree(question, trusted, window, cx);
    }

    fn ask_cargo_tree(&mut self, question: Question, trust_root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // Cargo reads the folder's configuration and may fetch its pinned toolchain: only in a folder the user trusts.
        self.require_trust_for(trust_root, window, cx, move |this, window, cx| this.run_cargo_tree(question, window, cx));
    }

    fn run_cargo_tree(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let Some(args) = question.args(None) else {
            return notify(self, t("That is not a crate name Cargo can be asked about"), cx);
        };
        notify(self, t("Asking Cargo…"), cx);
        let (title, nothing) = (question.title(), question.nothing_message());
        let task = cx.background_executor().spawn(async move {
            crate::rust_toolchain::probe::within(TREE_LIMIT, move |cancel| question.run(&args, cancel))
                .unwrap_or_else(|| Answer::Failed(t("Cargo did not answer within 30 seconds").to_string()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = task.await;
            this.update_in(cx, |this, window, cx| {
                this.dismiss_notice();
                match answer {
                    Answer::Tree(text) => this.show_pull_page(format!("{title}.md"), &views::text_document(&title, &text), window, cx),
                    Answer::Nothing => notify(this, nothing, cx),
                    Answer::Failed(why) => {
                        this.notify(NoticeSource::Language, Notice::Error(tf("Cargo could not answer: {}", &[&why]).into()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }
}
