//! Workbench: profile a test or a program with samply. The release build with debug information, `samply record` and the
//! viewer all run on the machine that holds the project, one after the other, with their output in one "Profile" terminal. The
//! profile is saved in `target/codeyard-profile/`; `samply load` serves it on 127.0.0.1 and opens the profiler page in the browser
//! (the page itself comes from profiler.firefox.com; the profile stays on this machine). Over SSH the profile and its symbols are
//! copied to a temporary folder here first, and the viewer runs here.

use std::path::{Path, PathBuf};

use gpui::{Context, Entity, Window};

use super::super::*;
use super::runnables::{Action, Entry, Place, RustProfileRunnable};
use crate::i18n::{t, tf};
use crate::rust_toolchain::profile;
use crate::rust_toolchain::runnables as run;
use crate::rust_toolchain::tools::Tool;

/// The profile in progress: its pipeline, the process it is waiting on, and the terminal it writes to.
#[derive(Default)]
pub(in super::super) struct ProfileState {
    run: Option<gpui::Task<()>>,
    running: Option<(Arc<dyn Host>, u32)>,
    output: Option<Entity<TerminalView>>,
}

/// Why a profile did not get as far as the viewer.
enum Stopped {
    /// The window or the workbench went away: nothing is left to tell.
    Gone,
    /// Said in the terminal and in a notice.
    Failed(String),
}

impl Workbench {
    /// *Rust: Profile Runnable at Cursor*.
    pub(in super::super) fn rust_profile_runnable(&mut self, _: &RustProfileRunnable, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned().filter(|ed| ed.read(cx).language() == "Rust") else {
            self.notify(NoticeSource::Language, Notice::Info(t("Open a Rust file first").into()));
            cx.notify();
            return;
        };
        self.offer_runnables(editor, Place::Cursor, Action::Profile, window, cx);
    }

    /// Saves, builds in release mode, records and shows the profile of `entry`. Building runs the project's build scripts, so the
    /// trust question has come first.
    pub(super) fn start_profile_trusted(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = entry.item.debug.clone() else { return };
        if self.dbg.save_task.is_some() {
            return;
        }
        let root = entry.root.clone();
        if !self.debug_unsaved_editors(&root, cx).is_empty() {
            self.save_before_debug(root.clone(), cx, Box::new(move |this, window, cx| this.start_profile_trusted(entry, window, cx)));
            return;
        }
        self.stop_profile();
        let out = self.profile_output(window, cx);
        let (host, local) = (self.remote.host.clone(), self.remote.local_host.clone());
        let windows = host.info().os == "windows";
        let generation = self.lsp.generation;
        let label = entry.item.label.clone();
        self.lsp.rust.profile.run = Some(cx.spawn(async move |this, cx| {
            let stopped = profile_pipeline(&this, cx, &out, host, local, &root, &label, &plan, windows).await;
            this.update(cx, |this, cx| {
                this.lsp.rust.profile.run = None;
                this.lsp.rust.profile.running = None;
                if let Err(Stopped::Failed(why)) = stopped
                    && this.lsp.generation == generation
                {
                    this.notify(NoticeSource::Language, Notice::Error(why.into()));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Ends what the last profile was doing: its pipeline stops and the process it waits on (the build, the recording or the
    /// viewer) is killed.
    pub(super) fn stop_profile(&mut self) {
        let state = &mut self.lsp.rust.profile;
        state.run = None;
        if let Some((host, id)) = state.running.take() {
            host.proc_kill(id);
        }
    }

    /// `term` was closed: when it is the profile's, that ends the profile (and with it the viewer's server).
    pub(in super::super) fn profile_terminal_closed(&mut self, term: &Entity<TerminalView>) {
        if self.lsp.rust.profile.output.as_ref() == Some(term) {
            self.stop_profile();
            self.lsp.rust.profile.output = None;
        }
    }

    /// The "Profile" terminal, cleared and shown (without taking focus).
    fn profile_output(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let term = match self.lsp.rust.profile.output.clone().filter(|view| self.terminals.contains(view)) {
            Some(view) => {
                view.update(cx, |view, cx| view.reset_output(cx));
                view
            }
            None => {
                let host = self.remote.host.clone();
                let view = cx.new(|cx| TerminalView::output_only(host, t("Profile").into(), cx));
                self.term_subs.retain(|(w, _)| w.upgrade().is_some());
                self.term_subs.push((
                    view.downgrade(),
                    cx.subscribe_in(&view, window, |this, _, event: &TerminalEvent, window, cx| match event {
                        TerminalEvent::OpenLink(link) => this.open_link(link.clone(), window, cx),
                        TerminalEvent::TitleChanged | TerminalEvent::Exited => cx.notify(),
                        _ => {}
                    }),
                ));
                self.terminals.push(view.clone());
                self.lsp.rust.profile.output = Some(view.clone());
                view
            }
        };
        if let Some(ix) = self.terminals.iter().position(|x| *x == term) {
            self.active_terminal = ix;
        }
        self.chrome.bottom = Bottom::Terminal;
        self.chrome.panel_open = true;
        term
    }
}

fn say(out: &Entity<TerminalView>, cx: &mut gpui::AsyncApp, line: &str) {
    out.update(cx, |t, cx| t.append(format!("{line}\n").as_bytes(), cx)).ok();
}

/// Runs `command` on `host` in `cwd` with its output in `out`; its exit code (`None` when it did not start or was cut off).
/// With `build`, cargo's JSON lines go there instead of into `out`. The process is the one the profile waits on, so Stop (or
/// closing the terminal) kills it.
async fn run_shown(
    this: &gpui::WeakEntity<Workbench>,
    cx: &mut gpui::AsyncApp,
    out: &Entity<TerminalView>,
    host: &Arc<dyn Host>,
    command: String,
    cwd: String,
    mut build: Option<&mut profile::BuildOutput>,
) -> Result<Option<i32>, Stopped> {
    say(out, cx, &format!("\x1b[1m$ {command}\x1b[0m"));
    let (h, line) = (host.clone(), command);
    let spawned = cx
        .background_executor()
        .spawn(async move {
            let (program, args) = super::super::tests_glue::shell(&*h, &line);
            h.proc_spawn(program, args, Some(cwd))
        })
        .await;
    let proc = match spawned {
        Ok(proc) => proc,
        Err(e) => {
            say(out, cx, &tf("Could not start the profiler: {}", &[&e]));
            return Ok(None);
        }
    };
    let id = proc.id;
    if this.update(cx, |this, _| this.lsp.rust.profile.running = Some((host.clone(), id))).is_err() {
        host.proc_kill(id);
        return Err(Stopped::Gone);
    }
    let mut events = ui::bridge(proc.events);
    let mut exit = None;
    while let Some(event) = futures::StreamExt::next(&mut events).await {
        match event {
            host::ProcEvent::Output(data) => {
                let shown = build.as_deref_mut().map_or(data.clone(), |build| build.push(&data));
                out.update(cx, |t, cx| t.append(&shown, cx)).ok();
            }
            host::ProcEvent::Exit(code) => {
                exit = code;
                break;
            }
        }
    }
    if let Some(build) = build {
        let rest = build.finish();
        out.update(cx, |t, cx| t.append(&rest, cx)).ok();
    }
    this.update(cx, |this, _| this.lsp.rust.profile.running = None).ok();
    Ok(exit)
}

/// How long a copy of a profile stays in the temporary folder: the viewer has read it long before.
const COPY_KEEP: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Removes the copies of earlier runs (folders named after the process that made them) that were last written more than
/// `keep` ago, and returns how many went. The folders of this process are left alone. A copy that cannot be removed stays for
/// the next run: this is housekeeping, and the profile being opened does not depend on it.
fn remove_old_copies(copies: &Path, keep: std::time::Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(copies) else { return 0 };
    let own = format!("{}-", std::process::id());
    let now = std::time::SystemTime::now();
    entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with(&own))
        .filter(|entry| entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|written| now.duration_since(written).is_ok_and(|age| age > keep)))
        .filter(|entry| std::fs::remove_dir_all(entry.path()).is_ok())
        .count()
}

/// Where the profile of the viewer is: the file itself when the project is on this machine, otherwise a copy (with its symbols)
/// in a folder of its own under the temporary folder. Copies of earlier runs are cleared out first.
fn local_copy(host: &dyn Host, remote_file: &str) -> Result<PathBuf, String> {
    let name = remote_file.rsplit('/').next().unwrap_or("profile.json.gz");
    let copies = std::env::temp_dir().join("codeyard-profile");
    remove_old_copies(&copies, COPY_KEEP);
    let dir = copies.join(format!("{}-{}", std::process::id(), name.trim_end_matches(".json.gz")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let local = dir.join(name);
    for (from, to) in [(remote_file.to_string(), local.clone()), (profile::symbols_file(remote_file), dir.join(profile::symbols_file(name)))] {
        let (data, _) = host.read(&from).map_err(|e| e.to_string())?;
        std::fs::write(&to, data).map_err(|e| e.to_string())?;
    }
    Ok(local)
}

#[allow(clippy::too_many_arguments)]
async fn profile_pipeline(
    this: &gpui::WeakEntity<Workbench>,
    cx: &mut gpui::AsyncApp,
    out: &Entity<TerminalView>,
    host: Arc<dyn Host>,
    local: Arc<dyn Host>,
    root: &str,
    label: &str,
    plan: &run::DebugPlan,
    windows: bool,
) -> Result<(), Stopped> {
    if !super::super::tool_probe_glue::tool_installed(this, cx, root, Tool::Samply).await {
        return Ok(());
    }
    // 1. The release build with debug information, and the program cargo reports.
    let mut args = profile::release_args(&plan.build_args);
    args.push("--message-format=json".into());
    let command = profile::build_command(&args, windows)
        .ok_or_else(|| Stopped::Failed(t("A name in the command cannot be written for this machine's shell, so it was not profiled.").to_string()))?;
    this.update(cx, |this, cx| {
        this.notify(NoticeSource::Language, Notice::Info(t("Building for profiling…").into()));
        cx.notify();
    })
    .map_err(|_| Stopped::Gone)?;
    // A process of its own, not one command call: a first release build can take longer than any call may wait, and Stop kills it.
    let mut build = profile::BuildOutput::default();
    let exit = run_shown(this, cx, out, &host, command, root.to_string(), Some(&mut build)).await;
    this.update(cx, |this, _| this.dismiss_notice()).ok();
    let exit = exit?;
    let text = build.json();
    if exit != Some(0) || !crate::cargo_project::build_finished(text) {
        say(out, cx, &crate::cargo_project::diagnostics(text));
        return Err(Stopped::Failed(t("The build failed. See the Profile terminal for the compiler errors.").to_string()));
    }
    let program = run::built_executables(text, plan.test)
        .into_iter()
        .next()
        .ok_or_else(|| Stopped::Failed(t("Cargo did not report a program to profile").to_string()))?;
    // 2. Record it. samply writes nothing into a folder that is not there, and says so only after the program has run.
    let file = format!("{}/{}.json.gz", ui::join(root, profile::DIR), profile::file_stem(label));
    let (h, dir, target) = (host.clone(), ui::join(root, profile::DIR), ui::join(root, "target"));
    cx.background_executor()
        .spawn(async move {
            let _ = h.create_dir(&target);
            match h.create_dir(&dir) {
                Err(host::HostError::Op(proto::Error::AlreadyExists(_))) | Ok(()) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        })
        .await
        .map_err(|e| Stopped::Failed(tf("Could not make the folder for the profile: {}", &[&e])))?;
    let cwd = plan.cwd.as_deref().map(|c| if ui::is_absolute_path(c) { c.to_string() } else { ui::join(root, c) });
    let record = profile::record_command(&program.path, &plan.program_args, &file, windows)
        .ok_or_else(|| Stopped::Failed(t("A name in the command cannot be written for this machine's shell, so it was not profiled.").to_string()))?;
    let exit = run_shown(this, cx, out, &host, record, cwd.unwrap_or_else(|| root.to_string()), None).await?;
    if exit != Some(0) {
        return Err(Stopped::Failed(t("The program did not finish, so there is no profile. See the Profile terminal.").to_string()));
    }
    // 3. Show it: samply's viewer runs on this machine.
    let remote = host.is_remote();
    let viewed = if remote {
        let (h, f) = (host.clone(), file.clone());
        cx.background_executor().spawn(async move { local_copy(h.as_ref(), &f) }).await.map(|p| ui::local_path(&p))
    } else {
        Ok(file.clone())
    }
    .map_err(|e| Stopped::Failed(tf("Could not copy the profile: {}", &[&e])))?;
    let load = profile::load_command(&viewed, local.info().os == "windows")
        .ok_or_else(|| Stopped::Failed(t("The profile's path cannot be written for this machine's shell.").to_string()))?;
    this.update(cx, |this, cx| {
        let text = tf("Profile saved to {}. Opening it in samply; the profiler page loads from profiler.firefox.com.", &[&file]);
        this.notify(NoticeSource::Language, Notice::Info(text.into()));
        cx.notify();
    })
    .map_err(|_| Stopped::Gone)?;
    let folder = if remote { std::env::temp_dir().to_string_lossy().into_owned() } else { root.to_string() };
    let exit = run_shown(this, cx, out, &local, load, folder, None).await?;
    match exit {
        Some(0) | None => Ok(()),
        Some(_) => Err(Stopped::Failed(tf("samply could not open the profile. Install it here with `{}` if it is not installed.", &[&Tool::Samply.install()]))),
    }
}

#[cfg(test)]
#[path = "workbench_rust_profile_tests.rs"]
mod tests;
