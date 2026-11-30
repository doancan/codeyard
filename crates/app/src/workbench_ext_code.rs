//! Workbench: running code extensions (docs/plugin-architecture.md §3, §6). Their commands join the palette; the first
//! one starts the extension's exthost (compiling its component once). Frames from exthosts arrive here: file, search
//! and process calls go to the broker on a background thread, calls that need the window are answered here, and
//! everything is checked against what the extension may do in this window before anything happens.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};

use ext_api::value::{self as v, Completion, LogLevel, Notify, Start};
use ext_proto::{ToApp, ToHost};
use futures::StreamExt;

use super::*;
use crate::ext_broker::{self, Scope, Sink};
use crate::ext_runtime::{self, Crashes, Event, Pending, Process};
use crate::workbench::notifications_glue::model::{Notification, Severity};

/// Lines of each extension's log kept for the Inspector (#108).
const LOG_LINES: usize = 500;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ExtensionWorkspace {
    env: v::EnvInfo,
    folders: Vec<String>,
}

impl ExtensionWorkspace {
    fn update_frame(&self) -> ToHost {
        ToHost::Workspace { env: self.env.clone(), folders: self.folders.clone() }
    }
}

pub(super) struct CodeState {
    tx: mpsc::Sender<(String, Event)>,
    rx: Option<mpsc::Receiver<(String, Event)>>,
    pub(super) procs: HashMap<String, Arc<Process>>,
    /// Requests waiting for their exthost to start.
    pub(super) queued: HashMap<String, Vec<ToHost>>,
    pub(super) pending: Arc<Mutex<Pending>>,
    crashes: Crashes,
    /// Crashed three times within a minute: not started again this session.
    pub(super) disabled: HashSet<String>,
    pub(super) cancels: HashMap<(String, u64), Arc<AtomicBool>>,
    /// The request that is a user action right now, per extension (`activeTab`, `open-external`).
    pub(super) user_action: HashMap<String, u64>,
    pub(super) logs: HashMap<String, VecDeque<(LogLevel, String)>>,
    /// The last command answer of each extension, for the Inspector (#108) and tests.
    pub(super) last_answer: HashMap<String, String>,
    pub(super) last_trap: HashMap<String, ext_proto::Trap>,
    pump: Option<gpui::Task<()>>,
    /// `timers.every`: dropping a task stops its timer.
    pub(super) timers: HashMap<(String, u64), gpui::Task<()>>,
    /// Timers skip their tick while the window is not focused. A test window never is, so tests turn this off unless it is what they
    /// check (`gate_timers_on_focus_for_test`).
    pub(super) focus_gates_timers: bool,
    /// `workspace-contains` checks already made, per extension and workspace roots, so a reload does not repeat them.
    checked_workspace: HashSet<(String, Vec<String>)>,
    /// The setting values each running exthost has, to send only changes.
    sent_settings: HashMap<String, Vec<(String, Option<String>)>>,
    workspace: Option<ExtensionWorkspace>,
    /// Progress shown for each extension: id → (title, message, percent).
    pub(super) progress: HashMap<(String, u64), (String, Option<String>, Option<u8>)>,
    /// Activations, call times and denials for the Inspector and the extension page (#108).
    pub(super) record: Arc<Mutex<crate::ext_inspector::Record>>,
    /// The build of the extension in development (`cyx dev` hot reload, workbench_ext_dev.rs).
    pub(super) dev: super::dev_glue::DevCode,
}

impl CodeState {
    /// The running exthost of `id`.
    pub(super) fn process(&self, id: &str) -> Option<Arc<Process>> {
        self.procs.get(id).cloned()
    }

    pub(super) fn record(&self) -> std::sync::MutexGuard<'_, crate::ext_inspector::Record> {
        self.record.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Started, or starting.
    pub(super) fn running(&self, id: &str) -> bool {
        self.procs.contains_key(id) || self.queued.contains_key(id)
    }
}

impl Default for CodeState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        CodeState {
            tx,
            rx: Some(rx),
            procs: HashMap::new(),
            queued: HashMap::new(),
            pending: Arc::default(),
            crashes: Crashes::default(),
            disabled: HashSet::new(),
            cancels: HashMap::new(),
            user_action: HashMap::new(),
            logs: HashMap::new(),
            last_answer: HashMap::new(),
            last_trap: HashMap::new(),
            pump: None,
            timers: HashMap::new(),
            focus_gates_timers: !cfg!(test),
            sent_settings: HashMap::new(),
            workspace: None,
            checked_workspace: HashSet::new(),
            progress: HashMap::new(),
            record: Arc::default(),
            dev: Default::default(),
        }
    }
}

/// Streams a ticket's data back to its exthost.
struct ToExthost {
    proc: Arc<Process>,
    ticket: u64,
}

impl Sink for ToExthost {
    fn event(&self, event: v::StreamEvent) {
        let _ = self.proc.send(&ToHost::Event { ticket: self.ticket, event });
    }
}

impl Workbench {
    /// Palette entries for the commands of active code extensions.
    pub(super) fn extension_commands(&self) -> Vec<Command> {
        let reg = crate::ext::current();
        let mut out = Vec::new();
        for e in reg.active.iter().filter(|e| e.manifest.code.is_some()) {
            for c in &e.manifest.contributions.commands {
                // The manifest stores full ids (`you.ext.refresh`); the extension is asked by its local id.
                let local = c.id.strip_prefix(e.id()).and_then(|r| r.strip_prefix('.')).unwrap_or(&c.id);
                out.push(Command { label: c.title.clone(), run: Run::Extension { extension: e.id().to_string(), command: local.to_string() } });
            }
        }
        out.extend(self.ext_view_commands());
        out
    }

    /// What `extension` may do in this window: declared, minus the user's switches, masked by trust.
    pub(super) fn extension_scope(&self, active: &crate::ext::Active, cx: &App) -> Scope {
        let roots = self.all_roots(cx);
        let trusted = roots.iter().all(|r| self.is_trusted_root(r, cx));
        let trust = if trusted { ext_core::trust::Trust::Trusted } else { ext_core::trust::Trust::Untrusted };
        let revoked = self.extension_revoked(active.id());
        let mut eff = ext_core::trust::effective(&active.manifest, &revoked, trust);
        // A self-managed instance stands in for its provider's host (#184): where `net` allows that host (still on, in
        // a trusted folder), it allows the instance's too.
        for i in self.extension_instances(active.id()) {
            let home = active.manifest.oauth_provider(&i.provider).and_then(|o| o.home());
            if home.is_some_and(|h| eff.permissions.allows_net(&h)) && !eff.permissions.net.contains(&i.host) {
                eff.permissions.net.push(i.host);
            }
        }
        // Servers the user allowed for `net-from-setting` join `net` while that switch is on, in a trusted folder.
        if eff.permissions.net_from_setting.is_some() {
            for h in self.extension_user_hosts(active.id()) {
                if !eff.permissions.net.contains(&h) {
                    eff.permissions.net.push(h);
                }
            }
        }
        // Programs inside the package: the workspace host's platform's package, fetched from the registry when needed.
        let programs = active.manifest.has_native_programs().then(|| {
            let registries = crate::ext_registry::registries(cx.global::<Settings>());
            crate::ext_programs::of_extension(self.cfg.dir.clone(), registries, active.manifest.id.clone(), active.dir.clone())
        });
        Scope {
            extension: active.id().to_string(),
            permissions: eff.permissions,
            roots,
            trusted,
            dependencies: active.manifest.dependencies.iter().map(|(d, _)| d.to_string()).collect(),
            revoked,
            programs,
        }
    }

    /// Run a command of an extension (palette, menu, key binding): start its exthost if needed, then ask it.
    pub(super) fn run_extension_command(&mut self, extension: &str, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let reg = crate::ext::current();
        let Some(active) = reg.active.iter().find(|e| e.id() == extension).cloned() else { return };
        if self.cfg.exts.code.disabled.contains(extension) {
            let msg = crate::i18n::tf("{} crashed three times and is turned off until Codeyard restarts.", &[&extension]);
            self.notify(NoticeSource::Extensions, Notice::Error(msg.into()));
            cx.notify();
            return;
        }
        let (id, answer) = self.cfg.exts.code.pending.lock().unwrap_or_else(|p| p.into_inner()).add(extension);
        self.cfg.exts.code.user_action.insert(extension.to_string(), id);
        self.cfg.exts.code.record().request_sent(extension, id, &format!("command:{command}"));
        let msg = ToHost::Handle { id, deadline_ms: 0, request: ext_runtime::command(command, "null") };
        self.send_to_extension(&active, &format!("command:{command}"), Some(msg), window, cx);
        let ext = extension.to_string();
        let answer = crate::ui::bridge(answer);
        cx.spawn_in(window, async move |this, cx| {
            let mut answer = answer;
            let result = answer.next().await;
            let _ = this.update(cx, |this, cx| {
                if this.cfg.exts.code.user_action.get(&ext) == Some(&id) {
                    this.cfg.exts.code.user_action.remove(&ext);
                }
                if let Some(Ok(v::Response::Json(j))) = &result {
                    this.cfg.exts.code.last_answer.insert(ext.clone(), j.clone());
                }
                // Turned off by this very crash: that notice says more than the failed command.
                if let Some(Err(e)) = result.filter(|_| !this.cfg.exts.code.disabled.contains(&ext)) {
                    this.notify(NoticeSource::Extensions, Notice::Error(format!("{ext}: {}", explain(&e)).into()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Publish the current host and folders together before an exthost handles new workspace work.
    pub(super) fn sync_extension_workspace(&mut self, window: Option<&Window>, cx: &App) -> ExtensionWorkspace {
        let code = &self.cfg.exts.code;
        let theme = window.map_or_else(
            || code.workspace.as_ref().map_or(v::ThemeKind::Light, |workspace| workspace.env.theme),
            |window| {
                if matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark) {
                    v::ThemeKind::Dark
                } else {
                    v::ThemeKind::Light
                }
            },
        );
        let roots = self.all_roots(cx);
        let env = v::EnvInfo {
            codeyard_version: env!("CARGO_PKG_VERSION").into(),
            api_version: ext_api::VERSION.to_string(),
            language: crate::i18n::LANGUAGES[crate::i18n::current()].code.to_string(),
            theme,
            platform: if cfg!(target_os = "macos") {
                v::Platform::Macos
            } else if cfg!(windows) {
                v::Platform::Windows
            } else {
                v::Platform::Linux
            },
            remote: self.remote.host.is_remote(),
            workspace_trusted: roots.iter().all(|root| self.is_trusted_root(root, cx)),
            workspace_host_id: self.workspace_host_id(),
        };
        let workspace = ExtensionWorkspace { env, folders: roots.iter().map(|root| ext_broker::uri(root)).collect() };
        if code.workspace.as_ref() != Some(&workspace) {
            let update = workspace.update_frame();
            for process in code.procs.values() {
                let _ = process.send(&update);
            }
            self.cfg.exts.code.workspace = Some(workspace.clone());
        }
        workspace
    }

    /// Send `msg` to the extension's exthost, starting it first (compile and handshake run in the background).
    /// `msg` is `None` to only activate it (`workspace-contains`).
    pub(super) fn send_to_extension(&mut self, active: &crate::ext::Active, reason: &str, msg: Option<ToHost>, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_extension_pump(window, cx);
        let workspace = self.sync_extension_workspace(Some(window), cx);
        let id = active.id().to_string();
        if let Some(p) = self.cfg.exts.code.procs.get(&id) {
            match &msg {
                None => return,
                Some(m) if p.send(m).is_ok() => return,
                Some(_) => {}
            }
        }
        let starting = self.cfg.exts.code.queued.contains_key(&id);
        self.cfg.exts.code.queued.entry(id.clone()).or_default().extend(msg);
        if starting {
            return;
        }
        let Some(exthost) = ext_runtime::exthost_path() else {
            self.cfg.exts.code.queued.remove(&id);
            self.notify(NoticeSource::Extensions, Notice::Error(crate::i18n::tf("{} cannot run: codeyard-exthost is missing beside Codeyard.", &[&id]).into()));
            cx.notify();
            return;
        };
        let scope = self.extension_scope(active, cx);
        let Some(cfg_dir) = self.cfg.dir.clone() else {
            self.cfg.exts.code.queued.remove(&id);
            return;
        };
        let data = crate::ext::data_root(&cfg_dir);
        let settings_now = extension_settings(active, cx);
        self.cfg.exts.code.sent_settings.insert(id.clone(), settings_now.clone());
        let package_dir = active.dir.clone();
        let wasm_path = active.file(ext_pkg::COMPONENT);
        let granted = ext_runtime::granted_interfaces(&scope.permissions);
        let status_items = active.manifest.status_item_ids();
        let untrusted = !scope.trusted;
        let tx = self.cfg.exts.code.tx.clone();
        let reason = reason.to_string();
        let why = reason.clone();
        // The extension in development runs without the OS sandbox (its author's folder); everything installed runs in it.
        let sandbox = crate::ext::dev_dir().is_none_or(|d| d != active.dir);
        let began = std::time::Instant::now();
        let starting_workspace = workspace.clone();
        let task = cx.background_executor().spawn(async move {
            // Checked here, not at startup (`ext_runtime::code_loads_here`): the check runs a process.
            if sandbox {
                ext_runtime::code_runs_here(&id)?;
            }
            let wasm = std::fs::read(&wasm_path).map_err(|e| format!("{}: {e}", wasm_path.display()))?;
            // The sandbox lets the exthost write only here, so it must exist first.
            std::fs::create_dir_all(data.join("data").join(&id)).map_err(|e| e.to_string())?;
            let cache = ext_runtime::Cache::new(&data);
            cache.gc();
            let compiled = if sandbox { cache.compiled(&exthost, &wasm)? } else { cache.compiled_dev(&exthost, &wasm, &id)? };
            let start = ext_runtime::Start {
                id: &id,
                package_dir: &package_dir,
                compiled,
                data_dir: data.join("data").join(&id),
                granted,
                untrusted,
                env: workspace.env,
                settings: settings_now,
                folders: workspace.folders,
                status_items,
                reason,
                sandbox,
            };
            let hello = start.hello();
            Process::start(&exthost, hello, tx).map(|p| (id, p))
        });
        let ext = active.id().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let started = task.await;
            if started.is_ok() {
                // The cold start of an extension: the sandbox check, reading and (cached) compiling the component, spawning the exthost
                // and its handshake. Not the first request's own work.
                crate::perf::sample("extensions.activation_ms", began.elapsed().as_secs_f64() * 1000.0);
            }
            let _ = this.update(cx, |this, cx| {
                let code = &mut this.cfg.exts.code;
                let queued = code.queued.remove(&ext).unwrap_or_default();
                let started = started.and_then(|(id, process)| {
                    // The window may have changed workspaces while the exthost was compiling.
                    if let Some(workspace) = code.workspace.as_ref().filter(|workspace| **workspace != starting_workspace) {
                        process.send(&workspace.update_frame())?;
                    }
                    Ok((id, process))
                });
                match started {
                    Ok((id, p)) => {
                        code.record().activated(&id, &why);
                        let p = Arc::new(p);
                        for m in &queued {
                            let _ = p.send(m);
                        }
                        code.procs.insert(id, p);
                        this.watch_extension_memory(cx);
                    }
                    Err(e) => {
                        code.pending.lock().unwrap_or_else(|p| p.into_inner()).fail_all(&ext, &e);
                        this.notify(NoticeSource::Extensions, Notice::Error(crate::i18n::tf("{0} could not start: {1}", &[&ext, &e]).into()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Start listening to exthosts once per window.
    fn ensure_extension_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rx) = self.cfg.exts.code.rx.take() else { return };
        let mut events = crate::ui::bridge(rx);
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some((id, event)) = events.next().await {
                if this.update_in(cx, |this, window, cx| this.on_extension_event(&id, event, window, cx)).is_err() {
                    break;
                }
            }
        });
        self.cfg.exts.code.pump = Some(task);
        // Stop exthosts nobody used for a while; the next event starts them again.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(60)).await;
                if this.update(cx, |this, _| this.stop_idle_extensions()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn stop_idle_extensions(&mut self) {
        // A running watch keeps an exthost, as a timer does by firing.
        let idle: Vec<String> = self
            .cfg
            .exts
            .code
            .procs
            .iter()
            .filter(|(id, p)| p.idle_for() > ext_runtime::IDLE && !self.extension_watches(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in idle {
            if let Some(p) = self.cfg.exts.code.procs.remove(&id) {
                std::thread::spawn(move || p.stop());
            }
        }
    }

    fn on_extension_event(&mut self, id: &str, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Message(ToApp::Start { ticket, call }) => self.on_extension_call(id, ticket, call, window, cx),
            Event::Message(ToApp::Notify(n)) => self.on_extension_notify(id, n, window, cx),
            Event::Message(ToApp::Activated(Err(e))) => {
                self.notify(NoticeSource::Extensions, Notice::Error(crate::i18n::tf("{0} failed to start: {1}", &[&id, &e]).into()));
                cx.notify();
            }
            Event::Message(ToApp::Denied { call, denied }) => self.cfg.exts.code.record().denied(id, &call, &denied),
            Event::Message(ToApp::Trap(t)) => {
                self.log_extension(id, LogLevel::Error, format!("trap: {} {}", t.message, t.frames.join(" ← ")));
                self.cfg.exts.code.last_trap.insert(id.to_string(), t);
            }
            Event::Message(_) => {}
            Event::Exited { crashed, reason } => {
                self.on_extension_exited(id, crashed, cx);
                self.end_interrupted_progress(id, &reason, cx);
                self.forget_extension_watches(id);
                let code = &mut self.cfg.exts.code;
                code.procs.remove(id);
                code.record().exited(id);
                code.pending.lock().unwrap_or_else(|p| p.into_inner()).fail_all(id, &reason);
                if crashed {
                    if code.crashes.record(id, std::time::Instant::now()) {
                        code.disabled.insert(id.to_string());
                        let msg = crate::i18n::tf("{} crashed three times in a minute and was turned off.", &[&id]);
                        self.notify(NoticeSource::Extensions, Notice::Error(msg.into()));
                    } else {
                        self.log_extension(id, LogLevel::Error, format!("stopped: {reason}"));
                    }
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn log_extension(&mut self, id: &str, level: LogLevel, line: String) {
        let log = self.cfg.exts.code.logs.entry(id.to_string()).or_default();
        if log.len() >= LOG_LINES {
            log.pop_front();
        }
        log.push_back((level, line));
    }

    fn on_extension_notify(&mut self, id: &str, n: Notify, window: &mut Window, cx: &mut Context<Self>) {
        match n {
            Notify::Log { level, message } => self.log_extension(id, level, message),
            Notify::Respond { id: req, result } => {
                self.cfg.exts.code.record().request_answered(id, req, result.is_err());
                self.cfg.exts.code.pending.lock().unwrap_or_else(|p| p.into_inner()).answer(id, req, result);
                self.dev_request_answered(id);
            }
            Notify::Cancel { ticket } => {
                if let Some(c) = self.cfg.exts.code.cancels.remove(&(id.to_string(), ticket)) {
                    c.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Notify::StartProgress { id: p, title, .. } => {
                self.cfg.exts.code.progress.insert((id.to_string(), p), (title, None, None));
                self.show_extension_progress(id, p, cx);
            }
            Notify::ReportProgress { id: p, message, percent } => {
                if let Some(entry) = self.cfg.exts.code.progress.get_mut(&(id.to_string(), p)) {
                    entry.1 = message;
                    entry.2 = percent;
                }
                self.show_extension_progress(id, p, cx);
            }
            Notify::EndProgress { id: p } => {
                if let Some((title, ..)) = self.cfg.exts.code.progress.remove(&(id.to_string(), p)) {
                    // The one history entry of this run: the ticks before it were toasts only.
                    let text = crate::i18n::tf("{0}: {1} — done", &[&id, &title]);
                    self.notify_with(Notification::new(Severity::Info, NoticeSource::Extensions, text).id(progress_entry_id(id, p)));
                    cx.notify();
                }
            }
            Notify::Every { id: t, seconds } => self.start_extension_timer(id, t, seconds, window, cx),
            Notify::ClearTimer { id: t } => {
                self.cfg.exts.code.timers.remove(&(id.to_string(), t));
            }
            Notify::Invalidate { view } => self.on_ext_view_invalidate(id, &view, window, cx),
            Notify::ScmRefresh { provider } => self.on_ext_scm_refresh(id, &provider, window, cx),
            n @ (Notify::WatchDocuments { .. } | Notify::WatchFiles { .. } | Notify::StopWatch { .. }) => self.on_extension_watch(id, n, cx),
            // Status items, diagnostics and decorations (#104).
            n @ (Notify::SetStatusItem { .. }
            | Notify::RemoveStatusItem { .. }
            | Notify::SetDiagnostics { .. }
            | Notify::ClearDiagnostics { .. }
            | Notify::SetDecorations { .. }) => self.on_provider_notify(id, n, cx),
        }
    }

    /// A host call that returns a ticket: checked, then run on a background thread or answered from the window.
    pub(super) fn on_extension_call(&mut self, id: &str, ticket: u64, call: Start, window: &mut Window, cx: &mut Context<Self>) {
        let arrived = std::time::Instant::now();
        let Some(proc) = self.cfg.exts.code.procs.get(id).cloned() else { return };
        let reg = crate::ext::current();
        let Some(active) = reg.active.iter().find(|e| e.id() == id).cloned() else { return };
        let scope = self.extension_scope(&active, cx);
        let record = self.cfg.exts.code.record.clone();
        record.lock().unwrap_or_else(|p| p.into_inner()).ticket_started(id, ticket, call.wit_name(), arrived);
        // The first clipboard read and the first remote process per session ask (workbench_ext_prompts.rs).
        let Some(call) = self.ask_first_use(&active, &scope, ticket, call, window, cx) else { return };
        let complete = |p: &Arc<Process>, c: Completion| {
            record.lock().unwrap_or_else(|p| p.into_inner()).ticket_done(id, ticket, &c, None);
            let _ = p.send(&ToHost::Complete { ticket, completion: c });
        };
        match &call {
            Start::ShowNotice { severity, message, .. } => {
                let text = format!("{id}: {message}");
                self.notify(NoticeSource::Extensions, if *severity == v::Severity::Error { Notice::Error(text.into()) } else { Notice::Info(text.into()) });
                cx.notify();
                complete(&proc, Completion::Chosen(Vec::new()));
            }
            Start::QuickPick { items, options } => self.extension_quick_pick(id, ticket, items, options, window, cx),
            Start::InputBox { options } => {
                let placeholder = format!("{id}: {}", options.prompt.clone().or(options.title.clone()).unwrap_or_default());
                let purpose = InputPurpose::ExtInput { extension: id.to_string(), ticket };
                // A token the user pastes for `secrets` (docs/plugin-architecture.md §6.4) is masked as it is typed.
                if options.password {
                    self.show_secret_input(purpose, "OK", &placeholder, window, cx);
                } else {
                    self.show_input(purpose, "OK", &placeholder, options.value.as_deref().unwrap_or(""), window, cx);
                }
            }
            Start::ActiveDocument | Start::Selections | Start::ReadDocument { .. } | Start::ApplyEdits { .. } | Start::SetSelections { .. } => {
                let c = self.extension_document_call(id, &scope, &call, cx);
                complete(&proc, c);
            }
            Start::OpenExternal { url } => {
                let user = self.cfg.exts.code.user_action.contains_key(id);
                let c = if !url.starts_with("https://") {
                    Completion::Failed(v::Error::Invalid("only https: links open".into()))
                } else if !user {
                    Completion::Failed(v::Error::Denied(v::Denied { permission: "a user action (a command or a link click)".into(), why: v::Why::NotDeclared }))
                } else {
                    cx.open_url(url);
                    Completion::Done
                };
                complete(&proc, c);
            }
            Start::Execute { command, args_json } => match scope.may_execute(command) {
                Err(e) => complete(&proc, Completion::Failed(e)),
                Ok(()) if command.starts_with("core:") => self.execute_core_for_extension(id, ticket, scope, command, args_json, proc, window, cx),
                Ok(()) => self.execute_for_extension(id, ticket, command, args_json, proc, window, cx),
            },
            Start::WriteClipboard { text } => {
                let c = if scope.permissions.clipboard.writes() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                    Completion::Done
                } else {
                    Completion::Failed(v::Error::Denied(v::Denied { permission: "clipboard = \"write\"".into(), why: v::Why::NotDeclared }))
                };
                complete(&proc, c);
            }
            Start::Fetch { .. }
            | Start::Session { .. }
            | Start::AuthFetch { .. }
            | Start::SecretGet { .. }
            | Start::SecretSet { .. }
            | Start::SecretDelete { .. } => self.extension_account_call(&active, scope, ticket, call, proc, window, cx),
            Start::ReadClipboard => {
                let c = if scope.permissions.clipboard.reads() {
                    Completion::Text(cx.read_from_clipboard().and_then(|i| i.text()))
                } else {
                    Completion::Failed(v::Error::Denied(v::Denied { permission: "clipboard = \"read\"".into(), why: v::Why::NotDeclared }))
                };
                complete(&proc, c);
            }
            _ => {
                let host = self.remote.host.clone();
                let cancel = Arc::new(AtomicBool::new(false));
                self.cfg.exts.code.cancels.insert((id.to_string(), ticket), cancel.clone());
                let p = proc.clone();
                let ext = id.to_string();
                cx.background_executor()
                    .spawn(async move {
                        let sink = ToExthost { proc: p.clone(), ticket };
                        let started = std::time::Instant::now();
                        let c = ext_broker::run(host.as_ref(), &scope, &call, &sink, &cancel)
                            .unwrap_or_else(|| Completion::Failed(v::Error::Other(format!("{} is not available in this version", call.wit_name()))));
                        record.lock().unwrap_or_else(|p| p.into_inner()).ticket_done(&ext, ticket, &c, Some(started.elapsed()));
                        let _ = p.send(&ToHost::Complete { ticket, completion: c });
                    })
                    .detach();
            }
        }
    }

    /// `commands.execute` for an extension's own or a dependency's command: forwarded to that extension, and its
    /// answer completes the ticket.
    #[allow(clippy::too_many_arguments)]
    fn execute_for_extension(
        &mut self,
        caller: &str,
        ticket: u64,
        command: &str,
        args_json: &str,
        proc: Arc<Process>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reg = crate::ext::current();
        let target = reg.active.iter().find(|e| command.strip_prefix(e.id()).is_some_and(|r| r.starts_with('.'))).cloned();
        let Some(target) = target else {
            let c = Completion::Failed(v::Error::NotFound(format!("{command} is not available")));
            self.cfg.exts.code.record().ticket_done(caller, ticket, &c, None);
            let _ = proc.send(&ToHost::Complete { ticket, completion: c });
            return;
        };
        let local = command[target.id().len() + 1..].to_string();
        let record = self.cfg.exts.code.record.clone();
        let caller = caller.to_string();
        let (id, answer) = self.cfg.exts.code.pending.lock().unwrap_or_else(|p| p.into_inner()).add(target.id());
        let msg = ToHost::Handle { id, deadline_ms: 0, request: ext_runtime::command(&local, args_json) };
        self.send_to_extension(&target, &format!("command:{local}"), Some(msg), window, cx);
        let answer = crate::ui::bridge(answer);
        cx.background_executor()
            .spawn(async move {
                let mut answer = answer;
                let c = match answer.next().await {
                    Some(Ok(v::Response::Json(j))) => Completion::Json(j),
                    Some(Ok(_)) => Completion::Json("null".into()),
                    Some(Err(e)) => Completion::Failed(e),
                    None => Completion::Failed(v::Error::Cancelled),
                };
                record.lock().unwrap_or_else(|p| p.into_inner()).ticket_done(&caller, ticket, &c, None);
                let _ = proc.send(&ToHost::Complete { ticket, completion: c });
            })
            .detach();
    }

    /// After a settings reload: stop the exthosts of extensions that were uninstalled or turned off, and tell the
    /// others about their settings that changed (`request.settings-changed`).
    pub(super) fn sync_running_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_extension_workspace(Some(window), cx);
        let reg = crate::ext::current();
        for e in reg.active.iter() {
            let id = e.id().to_string();
            let Some(p) = self.cfg.exts.code.procs.get(&id).cloned() else { continue };
            let now = extension_settings(e, cx);
            let before = self.cfg.exts.code.sent_settings.get(&id).cloned().unwrap_or_default();
            if now == before {
                continue;
            }
            let keys: Vec<String> = now.iter().filter(|kv| !before.contains(kv)).map(|(k, _)| k.clone()).collect();
            let _ = p.send(&ToHost::Settings(now.clone()));
            let (req, _answer) = self.cfg.exts.code.pending.lock().unwrap_or_else(|e| e.into_inner()).add(&id);
            let _ = p.send(&ToHost::Handle { id: req, deadline_ms: 0, request: v::Request::SettingsChanged { keys } });
            self.cfg.exts.code.sent_settings.insert(id, now);
        }
        self.stop_removed_extensions();
        self.reload_dev_code(window, cx);
        // Another window may have changed a permission switch.
        self.refresh_extension_grants(cx);
        self.activate_for_workspace(window, cx);
    }

    /// `[activation] workspace-contains`: start an extension when a workspace folder has a matching file. The check
    /// runs once per extension and set of folders, in the background, on the window's host.
    fn activate_for_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.all_roots(cx);
        if roots.is_empty() {
            return;
        }
        let reg = crate::ext::current();
        for e in reg.active.iter().filter(|e| e.manifest.code.is_some()) {
            let globs: Vec<String> = e
                .manifest
                .activation
                .iter()
                .filter_map(|a| match a {
                    ext_manifest::Activation::WorkspaceContains(g) => Some(g.clone()),
                    _ => None,
                })
                .collect();
            let key = (e.id().to_string(), roots.clone());
            if globs.is_empty() || self.cfg.exts.code.running(e.id()) || !self.cfg.exts.code.checked_workspace.insert(key) {
                continue;
            }
            let host = self.remote.host.clone();
            let roots = roots.clone();
            let id = e.id().to_string();
            let found = cx.background_executor().spawn(async move {
                roots
                    .iter()
                    .any(|root| host.list_files(root, 20_000).is_ok_and(|l| l.paths.iter().any(|p| globs.iter().any(|g| crate::globs::path_matches(g, p)))))
            });
            cx.spawn_in(window, async move |this, cx| {
                if !found.await {
                    return;
                }
                let _ = this.update_in(cx, |this, window, cx| {
                    let reg = crate::ext::current();
                    if let Some(active) = reg.active.iter().find(|e| e.id() == id) {
                        this.send_to_extension(active, "workspace-contains", None, window, cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Stop the exthosts of extensions that were uninstalled, turned off or replaced since they started.
    fn stop_removed_extensions(&mut self) {
        let reg = crate::ext::current();
        let gone: Vec<String> = self.cfg.exts.code.procs.keys().filter(|id| !reg.active.iter().any(|e| e.id() == id.as_str())).cloned().collect();
        for id in gone {
            if let Some(p) = self.cfg.exts.code.procs.remove(&id) {
                std::thread::spawn(move || p.stop());
            }
        }
    }
}

/// The history entry of one progress run: the same text-free identity whether it ends well or not.
fn progress_entry_id(extension: &str, run: u64) -> String {
    format!("ext-progress:{extension}:{run}")
}

impl Workbench {
    /// Complete a ticket of `extension` from the window (a pick, an input).
    pub(super) fn complete_extension_ticket(&mut self, extension: &str, ticket: u64, completion: Completion) {
        self.cfg.exts.code.record().ticket_done(extension, ticket, &completion, None);
        if let Some(p) = self.cfg.exts.code.procs.get(extension) {
            let _ = p.send(&ToHost::Complete { ticket, completion });
        }
    }

    fn extension_quick_pick(&mut self, id: &str, ticket: u64, items: &[v::PickItem], options: &v::PickOptions, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let rows =
            items.iter().take(10_000).map(|i| PickItem { label: i.label.clone().into(), detail: i.detail.clone().map(Into::into), keys: None }).collect();
        // The publisher is named in the prompt, so an extension cannot pose as Codeyard.
        let prompt = format!("{id}: {}", options.placeholder.clone().or(options.title.clone()).unwrap_or_default());
        let picker = cx.new(|cx| {
            let picker = Picker::new(vec![PickSource::List { prefix: "", items: rows }], &prompt, "", None, cx);
            if options.many {
                picker.with_many_selection(items.iter().take(10_000).enumerate().filter_map(|(index, item)| item.picked.then_some(index)))
            } else {
                picker
            }
        });
        self.show_overlay(picker, OverlayKind::ExtPick { extension: id.to_string(), ticket }, window, cx);
    }

    /// Picks and inputs of extensions: the answer completes their ticket; Escape answers "nothing".
    pub(super) fn on_extension_overlay_event(&mut self, event: &PickerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let answer = match event {
            PickerEvent::Confirm(Pick::Item { index, .. }) => Some(Completion::Chosen(vec![*index as u32])),
            PickerEvent::ConfirmMany(indices) => Some(Completion::Chosen(indices.iter().map(|&index| index as u32).collect())),
            PickerEvent::Confirm(Pick::Input) => {
                let text = self.overlay.as_ref().map(|o| o.picker.read(cx).query().to_string());
                Some(Completion::Text(text))
            }
            PickerEvent::Dismiss => None,
            _ => return,
        };
        let Some(ov) = self.close_overlay(window, cx) else { return };
        let (ext, ticket, nothing) = match ov.kind {
            OverlayKind::ExtPick { extension, ticket } => (extension, ticket, Completion::Chosen(Vec::new())),
            OverlayKind::Input { purpose: InputPurpose::ExtInput { extension, ticket }, .. } => (extension, ticket, Completion::Text(None)),
            _ => return,
        };
        self.complete_extension_ticket(&ext, ticket, answer.unwrap_or(nothing));
    }

    /// The extension ended while a progress run was open: that run is recorded as failed (same entry as its "done" would have been),
    /// with the reason the process gave.
    fn end_interrupted_progress(&mut self, id: &str, reason: &str, cx: &mut Context<Self>) {
        let mut open: Vec<u64> = self.cfg.exts.code.progress.keys().filter(|(ext, _)| ext == id).map(|(_, p)| *p).collect();
        open.sort_unstable();
        for p in open {
            let Some((title, ..)) = self.cfg.exts.code.progress.remove(&(id.to_string(), p)) else { continue };
            let text = crate::i18n::tf("{0}: {1} did not finish: the extension stopped", &[&id, &title]);
            self.notify_with(Notification::new(Severity::Error, NoticeSource::Extensions, text).detail(reason).id(progress_entry_id(id, p)));
        }
        cx.notify();
    }

    pub(in crate::workbench) fn show_extension_progress(&mut self, id: &str, p: u64, cx: &mut Context<Self>) {
        let Some((title, message, percent)) = self.cfg.exts.code.progress.get(&(id.to_string(), p)) else { return };
        let mut text = format!("{id}: {title}");
        if let Some(m) = message {
            text.push_str(&format!(" — {m}"));
        }
        if let Some(pc) = percent {
            text.push_str(&format!(" ({pc}%)"));
        }
        // A ticking message: shown, never recorded, or one task would fill the history.
        self.flash(text);
        cx.notify();
    }

    /// `timers.every`: a request every `seconds` (at least `limits::TIMER_MIN_SECONDS`), skipped while the window is
    /// not focused. An active timer keeps the exthost from being stopped as idle.
    fn start_extension_timer(&mut self, id: &str, timer: u64, seconds: u32, window: &mut Window, cx: &mut Context<Self>) {
        let every = std::time::Duration::from_secs(seconds.max(ext_manifest::limits::TIMER_MIN_SECONDS) as u64);
        let ext = id.to_string();
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(every).await;
                let alive = this.update_in(cx, |this, window, _| {
                    if !window.is_window_active() && this.cfg.exts.code.focus_gates_timers {
                        return;
                    }
                    let Some(p) = this.cfg.exts.code.procs.get(&ext).cloned() else { return };
                    let (req, _answer) = this.cfg.exts.code.pending.lock().unwrap_or_else(|e| e.into_inner()).add(&ext);
                    let _ = p.send(&ToHost::Handle { id: req, deadline_ms: 0, request: v::Request::Timer { id: timer } });
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.cfg.exts.code.timers.insert((id.to_string(), timer), task);
    }

    /// Documents: the active editor's, or an open one. A command the user started may read and edit the active
    /// document and set its selections (Chrome's `activeTab`); anything else needs `read` (and `write` to edit) on the
    /// document's path.
    fn extension_document_call(&mut self, id: &str, scope: &Scope, call: &Start, cx: &mut Context<Self>) -> Completion {
        let user = self.cfg.exts.code.user_action.contains_key(id);
        let active = self.active_editor().cloned();
        let active_path = active.as_ref().map(|e| e.read(cx).path.clone());
        let editor_for = |this: &Self, uri: &str| -> Option<(Entity<crate::editor::EditorView>, String)> {
            let path = ext_broker::normalize(uri)?;
            this.tabs.editors.iter().find(|e| ext_broker::normalize(&e.read(cx).path).as_deref() == Some(path.as_str())).map(|e| (e.clone(), path))
        };
        let may = |path: &str, write: bool| -> Result<(), v::Error> {
            if user && active_path.as_deref().and_then(ext_broker::normalize).as_deref() == Some(path) {
                return Ok(());
            }
            if write { scope.may_write(path).map(|_| ()) } else { scope.may_read(path).map(|_| ()) }
        };
        let document = |e: &Entity<crate::editor::EditorView>| {
            let ed = e.read(cx);
            // The language id authors match on (`rust`, `python`), as language servers get it; else the lowercase name.
            let language = crate::lsp::language_of(&ed.path).map_or_else(|| ed.language().to_ascii_lowercase(), |(id, _)| id.to_string());
            v::Document { uri: ext_broker::uri(&ed.path), language, version: ed.lsp_buffer_version() as u32, text: ed.text() }
        };
        let range16 =
            |r: crate::lsp::Range16| v::Range { start: v::Position { line: r.0.0, character: r.0.1 }, end: v::Position { line: r.1.0, character: r.1.1 } };
        let to16 = |r: &v::Range| -> crate::lsp::Range16 { ((r.start.line, r.start.character), (r.end.line, r.end.character)) };
        match call {
            Start::ActiveDocument => match &active {
                None => Completion::Document(None),
                Some(e) => match may(&ext_broker::normalize(&e.read(cx).path).unwrap_or_default(), false) {
                    Ok(()) => Completion::Document(Some(document(e))),
                    Err(err) => Completion::Failed(err),
                },
            },
            Start::Selections => match &active {
                None => Completion::Ranges(Vec::new()),
                Some(e) => match may(&ext_broker::normalize(&e.read(cx).path).unwrap_or_default(), false) {
                    Ok(()) => Completion::Ranges(vec![range16(e.read(cx).lsp_selection())]),
                    Err(err) => Completion::Failed(err),
                },
            },
            Start::ReadDocument { uri } => match editor_for(self, uri) {
                None => Completion::Document(None),
                Some((e, path)) => match may(&path, false) {
                    Ok(()) => Completion::Document(Some(document(&e))),
                    Err(err) => Completion::Failed(err),
                },
            },
            Start::ApplyEdits { uri, version, edits } => match editor_for(self, uri) {
                None => Completion::Failed(v::Error::NotFound(format!("{uri} is not open"))),
                Some((e, path)) => match may(&path, true) {
                    Err(err) => Completion::Failed(err),
                    Ok(()) => {
                        let edits: Vec<_> = edits.iter().map(|t| (to16(&t.range), t.new_text.clone())).collect();
                        let current = e.read(cx).lsp_buffer_version();
                        let applied = (current as u32 == *version) && e.update(cx, |ed, cx| ed.apply_lsp_edits_if_unchanged(current, &edits, cx));
                        if applied {
                            Completion::Done
                        } else {
                            Completion::Failed(v::Error::Invalid("the document changed since that version; read it again".into()))
                        }
                    }
                },
            },
            Start::SetSelections { uri, selections } => match editor_for(self, uri) {
                None => Completion::Failed(v::Error::NotFound(format!("{uri} is not open"))),
                Some((e, path)) => match may(&path, false) {
                    Err(err) => Completion::Failed(err),
                    Ok(()) => {
                        if let Some(r) = selections.first() {
                            e.update(cx, |ed, cx| ed.set_lsp_selection(to16(r), cx));
                        }
                        Completion::Done
                    }
                },
            },
            _ => Completion::Failed(v::Error::Invalid("not a document call".into())),
        }
    }
}

/// The extension's own settings, as JSON: the user's value (`ext.<id>.<key>` in settings.jsonc) or the default.
fn extension_settings(active: &crate::ext::Active, cx: &App) -> Vec<(String, Option<String>)> {
    let user = &cx.global::<Settings>().ext_settings;
    active
        .manifest
        .contributions
        .settings
        .iter()
        .map(|s| {
            let value = user
                .get(&format!("ext.{}.{}", active.id(), s.key))
                .map(|v| v.to_string())
                .or_else(|| s.default.as_ref().and_then(|d| serde_json::to_string(d).ok()));
            (s.key.clone(), value)
        })
        .collect()
}

/// An API error in plain words, with its fix when it is a denial.
pub(super) fn explain(e: &v::Error) -> String {
    match e {
        v::Error::Denied(d) => match ext_manifest::parse_ungrantable_line(&d.permission) {
            Some((call, reason)) => crate::i18n::tf("denied: {0}; this cannot be granted: {1}", &[&call, &reason]),
            None => crate::i18n::tf("denied ({0}); add to [permissions]: {1}", &[&d.why.as_str(), &d.permission]),
        },
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "workbench_ext_progress_tests.rs"]
mod progress_tests;
