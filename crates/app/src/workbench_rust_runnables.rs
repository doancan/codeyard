//! Workbench: run and debug what rust-analyzer calls runnables: the gutter marks, *Rust: Run Runnable at Cursor* and the
//! list that offers *Run* and *Debug* for each. Running types the command into the task terminal (the same path as
//! tasks and tests); debugging builds the target with Cargo and starts the executable it reports under the debugger.

use gpui::{Context, Entity, Window};
use serde_json::json;

#[cfg(not(test))]
use super::super::tasks::Task;
use super::super::*;
use crate::i18n::{t, tf};
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::rust_toolchain::runnables as run;
use crate::rust_toolchain::tools::Tool;
use crate::rust_toolchain::{miri, profile};

gpui::actions!(workbench, [RustRunRunnable, RustRunMiri, RustProfileRunnable]);

/// How long the server has to list the runnables of a file.
const LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Where in the file the user asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// The cursor (the palette command).
    Cursor,
    /// A gutter mark.
    Line(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Action {
    Run,
    Debug,
    /// Interpreted by Miri, which reports undefined behaviour (nightly only).
    Miri,
    /// Recorded by samply and shown in its profiler.
    Profile,
}

/// One row of the list: a runnable and what to do with it.
#[derive(Clone, Debug)]
pub(in super::super) struct Entry {
    pub(super) item: run::Item,
    action: Action,
    pub(super) root: String,
}

impl Entry {
    /// The line under the row: the command Run types, or the build and program Debug starts. `pinned`: the folder pins a nightly
    /// toolchain, which Miri then runs on without being told to.
    fn detail(&self, windows: bool, pinned: bool) -> String {
        match (self.action, &self.item.debug) {
            (Action::Debug, Some(plan)) => plan.describe(windows),
            (Action::Profile, Some(plan)) => {
                format!("cargo {} \u{2192} samply", run::DebugPlan { build_args: profile::release_args(&plan.build_args), ..plan.clone() }.describe(windows))
            }
            (Action::Miri, _) => self.item.miri.as_deref().map(|command| miri::on_toolchain(command, pinned)).unwrap_or_default(),
            _ => self.item.command.clone(),
        }
    }

    fn label(&self) -> String {
        match self.action {
            Action::Run => tf("Run {}", &[&self.item.label]),
            Action::Debug => tf("Debug {}", &[&self.item.label]),
            Action::Miri => tf("Run {} under Miri", &[&self.item.label]),
            Action::Profile => tf("Profile {}", &[&self.item.label]),
        }
    }
}

/// The rows for these items: *Run* for each, then *Debug* where the runnable can be debugged.
fn entries(items: Vec<run::Item>, root: &str) -> Vec<Entry> {
    items
        .into_iter()
        .flat_map(|item| {
            let debug = item.debug.is_some().then(|| Entry { item: item.clone(), action: Action::Debug, root: root.to_string() });
            let miri = item.miri.is_some().then(|| Entry { item: item.clone(), action: Action::Miri, root: root.to_string() });
            let profile = item.debug.is_some().then(|| Entry { item: item.clone(), action: Action::Profile, root: root.to_string() });
            [Some(Entry { item, action: Action::Run, root: root.to_string() }), debug, miri, profile]
        })
        .flatten()
        .collect()
}

/// Whether the folder pins a nightly toolchain (`rust-toolchain.toml`, or the older `rust-toolchain`).
fn pins_nightly(host: &dyn Host, root: &str) -> bool {
    ["rust-toolchain.toml", "rust-toolchain"]
        .iter()
        .find_map(|name| host.read(&ui::join(root, name)).ok())
        .is_some_and(|(data, _)| miri::pins_nightly(&String::from_utf8_lossy(&data)))
}

/// What the server and the text said about the file.
enum Offer {
    /// rust-analyzer's list (the whole file).
    Server(Vec<crate::lsp::Runnable>),
    /// The project's test finder and `fn main`.
    Text(Vec<run::Item>),
}

impl Workbench {
    /// The settings that change what runs.
    pub(in super::super) fn rust_run_options(&self, root: Option<String>, cx: &gpui::App) -> run::Options {
        run::Options { target: cx.global::<Settings>().rust_build.target.clone(), root, nextest: false, windows: self.remote.host.info().os == "windows" }
    }

    /// *Rust: Run Runnable at Cursor*.
    pub(in super::super) fn rust_run_runnable(&mut self, _: &RustRunRunnable, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned().filter(|ed| ed.read(cx).language() == "Rust") else {
            self.notify(NoticeSource::Language, Notice::Info(t("Open a Rust file first").into()));
            cx.notify();
            return;
        };
        self.offer_runnables(editor, Place::Cursor, Action::Run, window, cx);
    }

    /// *Rust: Run with Miri at Cursor*.
    pub(in super::super) fn rust_run_miri(&mut self, _: &RustRunMiri, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned().filter(|ed| ed.read(cx).language() == "Rust") else {
            self.notify(NoticeSource::Language, Notice::Info(t("Open a Rust file first").into()));
            cx.notify();
            return;
        };
        self.offer_runnables(editor, Place::Cursor, Action::Miri, window, cx);
    }

    /// The gutter mark of `line` in `editor` was pressed.
    pub(in super::super) fn run_mark_pressed(&mut self, editor: &Entity<EditorView>, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.offer_runnables(editor.clone(), Place::Line(line), Action::Run, window, cx);
    }

    /// Lists what can run at `place`. `prefer` is what the person asked for: `Run` offers every row, `Miri` only those under Miri.
    pub(super) fn offer_runnables(&mut self, editor: Entity<EditorView>, place: Place, prefer: Action, window: &mut Window, cx: &mut Context<Self>) {
        let path = editor.read(cx).path.clone();
        let Some(root) = self.root_of(&path, cx) else {
            self.notify(NoticeSource::Language, Notice::Info(t("Open a file inside a folder to run it.").into()));
            cx.notify();
            return;
        };
        let options = self.rust_run_options(Some(root.clone()), cx);
        let runner = cx.global::<Settings>().rust_build.test_runner;
        // Cargo reads the folder's configuration, so nextest is looked for only where the user has trusted the folder.
        let trusted = self.is_trusted_root(&root, cx);
        let nextest_known = self.lsp.rust.nextest.known(&root, std::time::Instant::now());
        let asks = runner != crate::rust_toolchain::nextest::TestRunner::Cargo && trusted && nextest_known.is_none();
        if asks {
            self.notify(NoticeSource::Language, Notice::Info(t("Looking for cargo-nextest…").into()));
            cx.notify();
        }
        let host = editor.read(cx).host_arc();
        let (text, cursor, cached, client) = editor.update(cx, |e, _| {
            let client = e.lsp_context().map(|(client, ..)| client);
            (e.buffer_text(), e.cursor_lsp_position(), e.runnables(), client)
        });
        let server = client.filter(|c| c.config.language == "rust" && c.capabilities["experimental"]["runnables"].is_object());
        let rel = path.strip_prefix(&format!("{}/", root.trim_end_matches('/'))).unwrap_or(&path).to_string();
        let (task_root, task_rel, task_text) = (root.clone(), rel, text.clone());
        let mut task_options = options.clone();
        let uri = crate::lsp::path_to_uri(&path);
        let task = cx.background_executor().spawn(async move {
            // Tests run through nextest when the setting and the machine allow it.
            let found = if !asks { nextest_known.unwrap_or(false) && trusted } else { super::nextest::probe(host.clone(), &task_root) };
            task_options.nextest = runner.uses_nextest(found);
            let list = match (cached, server) {
                (Some(list), _) => Some(list.to_vec()),
                (None, Some(client)) => client
                    .request(crate::lsp::RUNNABLES, json!({ "textDocument": { "uri": uri }, "position": serde_json::Value::Null }), LIST_TIMEOUT)
                    .ok()
                    .map(|v| crate::lsp::parse_runnables(&v)),
                (None, None) => None,
            };
            let items = match list {
                Some(list) => Offer::Server(list),
                None => {
                    let context = crate::cargo_project::context_on_host(host.as_ref(), &task_root, &task_rel);
                    Offer::Text(run::fallback_items(&task_rel, &task_text, context.as_ref(), &task_options))
                }
            };
            (items, task_options.nextest, found, asks)
        });
        let generation = self.lsp.generation;
        cx.spawn_in(window, async move |this, cx| {
            let (offer, nextest, found, asked) = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.lsp.generation != generation {
                    return;
                }
                let root_key = root.clone();
                let options = run::Options { nextest, ..options };
                if asked {
                    this.lsp.rust.nextest.remember(&root_key, found, std::time::Instant::now());
                    this.dismiss_notice();
                }
                let items = match (offer, place) {
                    (Offer::Server(list), Place::Cursor) => run::items_at(&list, cursor, &options),
                    (Offer::Server(list), Place::Line(line)) => run::items(&list, &options).into_iter().filter(|i| i.line == line).collect(),
                    (Offer::Text(items), Place::Cursor) => run::fallback_at(items, &text, cursor.0),
                    (Offer::Text(items), Place::Line(line)) => items.into_iter().filter(|i| i.line == line).collect(),
                };
                this.present_runnables(items, root, place, prefer, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn present_runnables(&mut self, items: Vec<run::Item>, root: String, place: Place, prefer: Action, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = entries(items, &root);
        if matches!(prefer, Action::Miri | Action::Profile) {
            rows.retain(|e| e.action == prefer);
        }
        if rows.is_empty() {
            let message = match (place, prefer) {
                (Place::Cursor, Action::Miri) => t("Nothing to run under Miri at the cursor: put it inside a test or main."),
                (Place::Cursor, Action::Profile) => t("Nothing to profile at the cursor: put it inside a test or main."),
                (Place::Cursor, _) => t("Nothing to run at the cursor: put it inside a test or main."),
                (Place::Line(_), _) => t("Nothing to run on this line."),
            };
            self.notify(NoticeSource::Language, Notice::Info(message.into()));
            cx.notify();
            return;
        }
        // The palette command runs the nearest runnable; the list is for choosing between several, or for debugging.
        if place == Place::Cursor && rows.iter().filter(|e| e.action == prefer).count() == 1 {
            let first = rows[0].clone();
            return self.start_runnable(first, window, cx);
        }
        self.show_runnable_list(rows, window, cx);
    }

    /// The tests related to the item at the cursor: always the list, so they can be seen before one runs.
    pub(super) fn offer_related_runnables(&mut self, items: Vec<run::Item>, root: String, window: &mut Window, cx: &mut Context<Self>) {
        if items.is_empty() {
            self.notify(NoticeSource::Language, Notice::Info(t("No tests are related to the item at the cursor.").into()));
            return cx.notify();
        }
        self.show_runnable_list(entries(items, &root), window, cx);
    }

    /// A runnable the server named (an action under a hover, a lens): what it says is run, as the list's *Run* does.
    pub(in super::super) fn run_server_runnable(&mut self, path: String, runnable: crate::lsp::Runnable, window: &mut Window, cx: &mut Context<Self>) {
        self.start_server_runnable(path, runnable, Action::Run, window, cx);
    }

    /// The same, under the debugger.
    pub(in super::super) fn debug_server_runnable(&mut self, path: String, runnable: crate::lsp::Runnable, window: &mut Window, cx: &mut Context<Self>) {
        self.start_server_runnable(path, runnable, Action::Debug, window, cx);
    }

    fn start_server_runnable(&mut self, path: String, runnable: crate::lsp::Runnable, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root_of(&path, cx) else {
            self.notify(NoticeSource::Language, Notice::Info(t("Open a file inside a folder to run it.").into()));
            return cx.notify();
        };
        let generation = self.lsp.generation;
        cx.spawn_in(window, async move |this, cx| {
            let nextest = super::nextest::use_nextest(&this, cx, &root).await;
            this.update_in(cx, |this, window, cx| {
                if this.lsp.generation != generation {
                    return;
                }
                let options = run::Options { nextest, ..this.rust_run_options(Some(root.clone()), cx) };
                match entries(run::items(&[runnable], &options), &root).into_iter().find(|e| e.action == action) {
                    Some(entry) => this.start_runnable(entry, window, cx),
                    None => {
                        this.notify(NoticeSource::Language, Notice::Info(t("The server's runnable cannot be run or debugged here.").into()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Shows the list once it is known whether the folder pins a nightly toolchain (the Miri rows say which command runs); that
    /// is read from the machine that holds the project, so only when a row needs it.
    fn show_runnable_list(&mut self, rows: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = rows.iter().find(|e| e.action == Action::Miri).map(|e| e.root.clone()) else {
            return self.show_runnable_rows(rows, false, window, cx);
        };
        let (host, generation) = (self.remote.host.clone(), self.lsp.generation);
        cx.spawn_in(window, async move |this, cx| {
            let pinned = cx.background_executor().spawn(async move { pins_nightly(host.as_ref(), &root) }).await;
            this.update_in(cx, |this, window, cx| {
                if this.lsp.generation == generation {
                    this.show_runnable_rows(rows, pinned, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_runnable_rows(&mut self, rows: Vec<Entry>, pinned: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let windows = self.remote.host.info().os == "windows";
        let list = rows.iter().map(|e| PickItem { label: e.label().into(), detail: Some(e.detail(windows, pinned).into()), keys: None }).collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items: list }], t("Run or debug"), "", None, cx));
        self.show_overlay(picker, OverlayKind::RustChoice(super::Choice::Runnables(rows)), window, cx);
    }

    /// The list's answer: run or debug the row.
    pub(super) fn chose_runnable(&mut self, rows: Vec<Entry>, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = rows.get(index).cloned() {
            self.start_runnable(entry, window, cx);
        }
    }

    pub(in super::super) fn start_runnable(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        match entry.action {
            Action::Run => {
                // Tests record the command instead of starting Cargo.
                if entry.item.command.starts_with("cargo nextest ") {
                    self.notify(NoticeSource::Language, Notice::Info(crate::rust_toolchain::nextest::notice().into()));
                    cx.notify();
                }
                self.start_cargo_task(&entry.item, entry.item.command.clone(), window, cx);
            }
            Action::Profile => {
                let root = entry.root.clone();
                self.require_trust_for(Some(root), window, cx, move |this, window, cx| this.start_profile_trusted(entry, window, cx));
            }
            Action::Miri => {
                let root = entry.root.clone();
                self.require_trust_for(Some(root), window, cx, move |this, window, cx| this.start_miri_trusted(entry, window, cx));
            }
            Action::Debug => {
                let root = entry.root.clone();
                self.require_trust_for(Some(root), window, cx, move |this, window, cx| this.debug_runnable_trusted(entry, window, cx));
            }
        }
    }

    /// Runs `command` for `item` as a task in the task terminal. Tests record it instead of starting Cargo.
    fn start_cargo_task(&mut self, item: &run::Item, command: String, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            let _ = (&window, &cx);
            self.lsp.rust.ran.push((item.label.clone(), command));
        }
        #[cfg(not(test))]
        {
            let source = if item.kind == crate::lsp::RunnableKind::Run { "run" } else { "test" };
            self.run_task(Task::shell(item.label.clone(), command, source), window, cx);
        }
    }

    /// Runs the runnable under Miri when it is installed on the machine that holds the project; says how to install it when it
    /// is not (nothing is installed from here: Miri, the nightly toolchain and its sources all download). Cargo reads the
    /// folder's configuration, so this runs only in a folder the user trusts.
    fn start_miri_trusted(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = entry.item.miri.clone() else { return };
        let (host, root, generation) = (self.remote.host.clone(), entry.root.clone(), self.lsp.generation);
        cx.spawn_in(window, async move |this, cx| {
            let (pin_host, pin_root) = (host.clone(), root.clone());
            let pinned = cx.background_executor().spawn(async move { pins_nightly(pin_host.as_ref(), &pin_root) }).await;
            let tool = if pinned { Tool::MiriPinned } else { Tool::Miri };
            if !super::super::tool_probe_glue::tool_installed(&this, cx, &root, tool).await {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                if this.lsp.generation != generation {
                    return;
                }
                this.notify(
                    NoticeSource::Language,
                    Notice::Info(t("Miri is slow and cannot call foreign code. Its first run also builds its own copy of the standard library.").into()),
                );
                cx.notify();
                let command = miri::on_toolchain(&command, pinned);
                this.start_cargo_task(&entry.item, command, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Saves, builds with Cargo and starts the executable the build reported under the debugger.
    fn debug_runnable_trusted(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = entry.item.debug.clone() else { return };
        if self.dbg.save_task.is_some() {
            return;
        }
        let root = entry.root.clone();
        if !self.debug_unsaved_editors(&root, cx).is_empty() {
            self.save_before_debug(root.clone(), cx, Box::new(move |this, window, cx| this.debug_runnable_trusted(entry, window, cx)));
            return;
        }
        self.dbg.prepare_epoch = self.dbg.prepare_epoch.wrapping_add(1);
        let prepare_epoch = self.dbg.prepare_epoch;
        self.notify(NoticeSource::Language, Notice::Info(if plan.test { t("Building the tests…") } else { t("Building…") }.into()));
        cx.notify();
        let host = self.remote.host.clone();
        let (build_root, args) = (root.clone(), plan.build_args.clone());
        let build = cx.background_executor().spawn(async move {
            let mut args = args;
            args.push("--message-format=json".into());
            let output = host
                .exec("cargo", &args.iter().map(String::as_str).collect::<Vec<_>>(), Some(&build_root), None)
                .map_err(|e| crate::cargo_project::explain_failure(&e.to_string()))?;
            let text = format!("{}\n{}", output.stdout_str(), output.stderr_str());
            if output.code != Some(0) || !crate::cargo_project::build_finished(&text) {
                return Err(crate::cargo_project::diagnostics(&text));
            }
            Ok(run::built_executables(&text, plan.test))
        });
        let generation = self.lsp.generation;
        cx.spawn_in(window, async move |this, cx| {
            let built = build.await;
            this.update_in(cx, |this, window, cx| {
                if this.root(cx).as_deref() != Some(&root) || this.lsp.generation != generation || this.dbg.prepare_epoch != prepare_epoch {
                    return;
                }
                let executables = match built {
                    Ok(list) if !list.is_empty() => list,
                    Ok(_) => {
                        this.notify(NoticeSource::Language, Notice::Error(t("Cargo did not report an executable to debug").into()));
                        return cx.notify();
                    }
                    Err(output) => {
                        for line in output.lines() {
                            this.lsp.output.push_back(line.to_string());
                        }
                        while this.lsp.output.len() > 5000 {
                            this.lsp.output.pop_front();
                        }
                        this.set_task_problems(crate::problems::parse_output(&output, &root), cx);
                        this.notify(NoticeSource::Language, Notice::Error(t("The build failed. See Output and Problems for the compiler errors.").into()));
                        return cx.notify();
                    }
                };
                this.dismiss_notice();
                let title = tf("Debug {}", &[&entry.item.label]);
                let plan = entry.item.debug.as_ref().expect("checked above");
                let configs = run::launch_configs(&title, plan, &root, &executables);
                this.choose_debug_config_trusted(configs, window, cx);
            })
            .ok();
        })
        .detach();
    }
}
