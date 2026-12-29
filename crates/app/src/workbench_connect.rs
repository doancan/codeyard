//! Workbench: remote connection, workspace trust and recents.

use super::*;
use sha2::{Digest as _, Sha256};

fn ssh_workspace_host_id(alias: &str, hostname: &str, home: &str) -> Option<String> {
    if alias.trim().is_empty()
        || alias == LOCAL_AGENT_ALIAS
        || !matches!(host::ssh::target_of(alias), host::ssh::Target::Ssh(_))
        || hostname.trim().is_empty()
        || home.trim().is_empty()
    {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(b"codeyard:workspace-host:ssh:v1");
    for field in [alias, hostname, home] {
        digest.update((field.len() as u64).to_be_bytes());
        digest.update(field.as_bytes());
    }
    Some(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Workbench {
    pub(crate) fn open_recent(&mut self, r: RecentWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        // If already open in another window, switch to it instead of making a second copy.
        let me = window.window_handle();
        let key = Some((r.host.clone(), r.path.clone()));
        let open_elsewhere = cx
            .windows()
            .into_iter()
            .filter(|w| *w != me)
            .filter_map(|w| w.downcast::<Workbench>())
            .find(|w| w.read(cx).is_ok_and(|wb| wb.workspace_key(cx) == key));
        if let Some(w) = open_elsewhere {
            return self.switch_to_project(w.window_id(), window, cx);
        }
        if self.workspace_key(cx) == key {
            // A project whose connection failed: picking it again tries again.
            if matches!(self.remote.conn, Conn::Failed { .. }) {
                self.reconnect_lost(window, cx);
            }
            return;
        }
        let workspace_file = r.host.is_none() && crate::workspace_file::is_workspace_file(&r.path);
        // A folder (or workspace file) of this computer that was deleted or moved is not opened: this window asks whether to
        // remove it from the list, before any window is opened for it.
        if workspace_file && !std::path::Path::new(&r.path).is_file() {
            return self.ask_forget_unreachable(r, crate::i18n::t("The workspace file no longer exists on this computer.").into(), window, cx);
        }
        if r.host.is_none() && !workspace_file && !std::path::Path::new(&r.path).is_dir() {
            return self.ask_forget_unreachable(r, crate::i18n::t("The folder no longer exists on this computer.").into(), window, cx);
        }
        let again = r.clone();
        if self.open_as_new_project(window, cx, move |wb, window, cx| wb.open_recent(again, window, cx)) {
            return;
        }
        match r.host.clone() {
            None => {
                if self.remote.host.is_remote() {
                    self.disconnect(cx);
                    if self.remote.host.is_remote() {
                        return;
                    }
                }
                if workspace_file {
                    return self.open_path(&r.path, window, cx);
                }
                self.set_root(r.path, cx);
            }
            Some(alias) => {
                self.remote.pending_path = Some(r.path.clone());
                // If it can't connect or the folder is missing on the server, ask about removing (`connect` / `attach_host`).
                self.persist.opening_recent = Some(r);
                self.connect(alias, window, cx);
            }
        }
    }

    /// Opaque storage scope for the attached SSH target. A pending target does not own the current workspace.
    pub(super) fn workspace_host_id(&self) -> Option<String> {
        if !self.remote.host.is_remote() {
            return None;
        }
        let conn = match &self.remote.conn {
            Conn::Connecting { .. } => self.remote.connection_origin.as_ref()?,
            conn => conn,
        };
        let alias = match conn {
            Conn::Connected { alias } | Conn::Reconnecting { alias, .. } | Conn::Failed { alias, .. } => alias,
            _ => return None,
        };
        let info = self.remote.host.info();
        ssh_workspace_host_id(alias, &info.hostname, &info.home)
    }

    /// Running Docker containers or WSL distros: the selected one becomes the target connected through the agent.
    pub(super) fn show_remote_targets(&mut self, wsl: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !wsl {
            self.docker_contexts(docker_glue::Action::Attach, window, cx);
            return;
        }
        let task = cx.background_executor().spawn(async move {
            if wsl {
                host::ssh::list_wsl()
                    .map(|v| v.into_iter().map(|d| (format!("wsl:{d}"), d, crate::i18n::t("WSL distribution").to_string())).collect::<Vec<_>>())
            } else {
                host::ssh::list_containers().map(|v| v.into_iter().map(|(n, i)| (format!("docker:{n}"), n, i)).collect::<Vec<_>>())
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(list) if !list.is_empty() => {
                    let items = list.iter().map(|(_, n, d)| PickItem { label: n.clone().into(), detail: Some(d.clone().into()), keys: None }).collect();
                    let aliases = list.into_iter().map(|(a, ..)| a).collect();
                    let title = if wsl { crate::i18n::t("Connect to which WSL distribution?") } else { crate::i18n::t("Connect to which running container?") };
                    let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], title, "", None, cx));
                    this.show_overlay(picker, OverlayKind::RemoteTargets(aliases), window, cx);
                }
                Ok(_) => {
                    this.notify(
                        NoticeSource::Remote,
                        Notice::Info(if wsl { crate::i18n::t("No WSL distributions found.") } else { crate::i18n::t("No running containers.") }.into()),
                    );
                    cx.notify();
                }
                Err(e) => {
                    this.notify(NoticeSource::Remote, Notice::Error(e.lines().next().unwrap_or(crate::i18n::t("could not list")).to_string().into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn connect(&mut self, alias: String, window: &mut Window, cx: &mut Context<Self>) {
        // Another host while this window holds a project: a project of its own, so this one's terminals keep running.
        // (The same host, connected or not, is this project coming back: Reconnect, a reload.)
        if self.conn_alias().as_deref() != Some(alias.as_str()) && alias != LOCAL_AGENT_ALIAS {
            let pending = self.remote.pending_path.clone();
            let target = alias.clone();
            if self.open_as_new_project(window, cx, move |wb, window, cx| {
                wb.remote.pending_path = pending;
                wb.connect(target, window, cx);
            }) {
                self.remote.pending_path = None;
                return;
            }
        }
        #[cfg(test)]
        if let Some(host) = cx.try_global::<TestSsh>().map(|t| t.0.clone()) {
            return self.connect_using(alias, window, cx, move |_| async move { Ok(host) });
        }
        let bundle = self.remote.bundle.clone();
        let target = alias.clone();
        // The folder's saved session, so the terminals kept in it can be taken back (restore on).
        let pending = self.remote.pending_path.clone();
        let session = cx.global::<Settings>().restore_session.then(|| self.claim_remote_session(&alias, pending.as_deref())).flatten();
        // The session this window is in (Reload Window): its present connection must not take it back from the new one.
        let replaces = session.is_some() && session == self.remote.host.session();
        let hold = replaces.then(|| self.remote.host.hold_reconnect()).flatten();
        self.connect_using(alias, window, cx, move |progress| async move {
            let remote = if target == LOCAL_AGENT_ALIAS {
                host::ssh::spawn_local_agent(&bundle)
            } else {
                host::ssh::connect_session(&target, &bundle, session, |s| progress.store(s as u8, Ordering::Relaxed))
            }?;
            Ok(Arc::new(remote) as Arc<dyn Host>)
        });
        // Let go of below when no attempt started.
        self.remote.reconnect_hold = hold.filter(|_| matches!(self.remote.conn, Conn::Connecting { .. }));
    }

    /// A connection that was made but is not used (the files got unsaved changes, the attempt was given up): one that took this
    /// window's own session leaves it alone, so the present connection finds its terminals there; any other session ends with it.
    fn discard_connection(&mut self, unused: &Arc<dyn Host>) {
        if unused.session().is_some() && unused.session() == self.remote.host.session() {
            unused.keep_session();
        }
    }

    fn connect_using<F>(&mut self, alias: String, window: &mut Window, cx: &mut Context<Self>, connector: impl FnOnce(Arc<AtomicU8>) -> F)
    where
        F: std::future::Future<Output = host::Result<Arc<dyn Host>>> + Send + 'static,
    {
        if crate::docker::is_target(&alias) && !self.docker_available(cx) {
            self.remote.pending_path = None;
            self.persist.opening_recent = None;
            return;
        }
        if crate::docker::is_target(&alias) && !self.container_target_ready(&alias, window, cx) {
            self.remote.pending_path = None;
            self.persist.opening_recent = None;
            return;
        }
        if matches!(self.remote.conn, Conn::Connecting { .. }) || self.refuse_switch_if_dirty(cx) {
            return;
        }
        let return_workspace = if crate::docker::is_target(&alias)
            && let Conn::Connected { alias: source } = &self.remote.conn
            && matches!(host::ssh::target_of(source), host::ssh::Target::Ssh(_))
            && self.remote.host.is_remote()
        {
            Some(crate::container_monitor::ReturnWorkspace { host: self.remote.host.clone(), alias: source.clone(), root: self.root(cx) })
        } else {
            None
        };
        // Own request metadata: another UI action must not change this attempt's folder.
        let pending_path = self.remote.pending_path.take();
        self.remote.wanted_path = pending_path.clone().filter(|_| self.root(cx).is_none());
        let opening_recent = self.persist.opening_recent.take();
        let terminal_target = self.remote.docker.monitor.browser.terminal_target.take();
        let step = Arc::new(AtomicU8::new(Step::Probing as u8));
        self.remote.connection_origin = Some(std::mem::replace(&mut self.remote.conn, Conn::Connecting { alias: alias.clone(), step: step.clone() }));
        self.dismiss_notice();
        let task = cx.background_executor().spawn(connector(step.clone()));
        // Refresh the step indicator (while connecting).
        let progress = step.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let still = this
                    .update(cx, |this, cx| {
                        let current = matches!(&this.remote.conn, Conn::Connecting { step, .. } if Arc::ptr_eq(step, &progress));
                        if current {
                            cx.notify();
                        }
                        current
                    })
                    .unwrap_or(false);
                if !still {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if !matches!(&this.remote.conn, Conn::Connecting { step: current, .. } if Arc::ptr_eq(current, &step)) {
                    result.iter().for_each(|unused| this.discard_connection(unused));
                    return;
                }
                if crate::docker::is_target(&alias) && !cx.global::<Settings>().docker_enabled {
                    result.iter().for_each(|unused| this.discard_connection(unused));
                    this.cancel_pending_connection();
                    cx.notify();
                    return;
                }
                // Files can become dirty while the network request is in flight.
                if let Ok(unused) = &result
                    && this.refuse_switch_if_dirty(cx)
                {
                    this.discard_connection(unused);
                    this.cancel_pending_connection();
                    cx.notify();
                    return;
                }
                let origin = this.remote.connection_origin.take().unwrap_or(Conn::Local);
                match result {
                    Ok(remote) => {
                        this.remote.pending_path = pending_path;
                        this.persist.opening_recent = opening_recent;
                        this.remote.docker.monitor.browser.terminal_target = terminal_target;
                        if this.remote.docker.monitor.return_workspace.is_none() {
                            this.remote.docker.monitor.return_workspace = return_workspace;
                        }
                        this.attach_host(remote, alias, window, cx);
                    }
                    Err(e) => {
                        this.remote.reconnect_hold = None;
                        let message: SharedString = e.to_string().into();
                        if let Some(s) = &this.persist.state {
                            let _ = s.record_host_error(&alias, &message);
                        }
                        this.remote.pending_path = None;
                        // Reason and "Reconnect" button are in the toast; the red indicator also stays in the status bar.
                        let why = crate::i18n::tf("Could not connect to {}: {}", &[&alias, &message]);
                        let told = with_hint(&why, &message, &alias);
                        this.notify(NoticeSource::Remote, Notice::Error(told.clone().into()));
                        // A server out of reach is usually back later (VPN off, a reboot): the notice offers Reconnect, and the recent
                        // stays. Only a folder that is gone from a reachable server asks to be removed (`attach_host`).
                        this.persist.opening_recent = None;
                        this.remote.conn = if this.remote.host.is_remote() { origin } else { Conn::Failed { alias, message } };
                        super::project_rail::review_soon(cx);
                        // A new project window that could not connect closes, and its opener says why.
                        this.give_up_new_project(Some(told.into()), window, cx);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Abandon the attempt without abandoning the workspace that is still open.
    pub(super) fn cancel_pending_connection(&mut self) {
        if matches!(self.remote.conn, Conn::Connecting { .. }) {
            self.remote.conn = self.remote.connection_origin.take().unwrap_or(Conn::Local);
            self.remote.pending_path = None;
            self.remote.wanted_path = None;
            self.persist.opening_recent = None;
            self.remote.docker.monitor.browser.terminal_target = None;
            self.remote.reconnect_hold = None;
        }
    }

    /// Connection established: switch the host, open the remote home directory (or the pending folder).
    pub fn attach_host(&mut self, host: Arc<dyn Host>, alias: String, window: &mut Window, cx: &mut Context<Self>) {
        if crate::docker::is_target(&alias) && !cx.global::<Settings>().docker_enabled {
            self.remote.pending_path = None;
            self.remote.conn = Conn::Local;
            return;
        }
        self.stop_web_preview(cx);
        let info = host.info().clone();
        if crate::docker::is_target(&alias)
            && self.remote.docker.monitor.return_workspace.is_none()
            && let Conn::Connected { alias: source } = &self.remote.conn
            && matches!(host::ssh::target_of(source), host::ssh::Target::Ssh(_))
            && self.remote.host.is_remote()
        {
            self.remote.docker.monitor.return_workspace =
                Some(crate::container_monitor::ReturnWorkspace { host: self.remote.host.clone(), alias: source.clone(), root: self.root(cx) });
        }
        // The same session on a newer connection (Reload Window): its terminals go on, so they are saved as they are and their
        // views wait for them. Any other terminals end here and are not in what is saved.
        let same_session = host.session().is_some() && host.session() == self.remote.host.session() && !Arc::ptr_eq(&host, &self.remote.host);
        // Save with the old host: persist_session ignores editors belonging to another host.
        self.flush_backups(cx);
        let parked = same_session.then(|| {
            self.persist_session(cx);
            self.park_terminals(cx)
        });
        self.close_all_terminals(cx);
        if !same_session {
            self.persist_session(cx);
        }
        self.persist.parked = parked;
        self.persist.workspace_id = None;
        let replaced = std::mem::replace(&mut self.remote.host, host);
        if same_session {
            let unheard = replaced.retire();
            unheard.into_iter().for_each(|pty| self.remote.host.pty_kill_saved(pty));
        }
        self.remote.reconnect_hold = None;
        self.claim_attached_session();
        self.keep_terminals_through_drops(cx);
        self.listen_fs(cx);
        self.listen_opens(same_session, window, cx);
        self.listen_status(alias.clone(), cx);
        self.remote.conn = Conn::Connected { alias: alias.clone() };
        self.remote.wanted_path = None;
        if let Some(s) = self.persist.state.as_ref().filter(|_| alias != LOCAL_AGENT_ALIAS) {
            let _ = s.record_host_ok(&alias, info.version, &format!("{}-{}", info.arch, info.os));
        }
        self.shutdown_lsp(cx); // servers were running on the old host
        self.attach_ports(&alias, cx);
        self.clean_set_aside(cx);
        let chosen = self.remote.pending_path.take();
        // A workspace file (from Recents or a restart): the home folder first, then the file opens its own folders.
        let workspace_file = chosen.clone().filter(|p| crate::workspace_file::is_workspace_file(p));
        let chosen = if workspace_file.is_some() { None } else { chosen };
        // From a recent: does the folder still exist on the server? If not, offer to remove it and open the folder picker.
        if let (Some(r), Some(path)) = (self.persist.opening_recent.take(), chosen.clone().or_else(|| workspace_file.clone())) {
            let host = self.remote.host.clone();
            let is_file = workspace_file.is_some();
            let check = cx
                .background_executor()
                .spawn(async move { if is_file { host.stat(&path).map(|_| ()) } else { host.read_dir(&path).map(|_| ()) }.map_err(|e| e.to_string()) });
            cx.spawn_in(window, async move |this, cx| {
                if let Err(why) = check.await {
                    this.update_in(cx, |this, window, cx| {
                        this.ask_forget_unreachable(r, crate::i18n::tf("The folder could not be read on the server: {}", &[&why]), window, cx);
                        this.open_remote_folder(window, cx);
                    })
                    .ok();
                }
            })
            .detach();
        }
        let ask_folder = chosen.is_none() && workspace_file.is_none() && alias != LOCAL_AGENT_ALIAS;
        // A new connection opens no folder until one is chosen: the home folder would be read (and listed, and kept as a project)
        // only to be replaced a moment later.
        if !ask_folder {
            self.replace_root(chosen.unwrap_or(info.home), cx);
            // It holds a folder: a new project window no longer goes back to its opener (`give_up_new_project`).
            self.chrome.rail.opened_by = None;
        }
        if self.persist.pending_restore.is_none() {
            // Nothing takes them back.
            self.persist.parked = None;
        }
        self.sync_extension_workspace(Some(window), cx);
        // If the folder could not be replaced (unsaved files), Search Editors of the old connection must say so.
        self.sync_search_editors(cx);
        if let Some(file) = workspace_file {
            self.open_workspace_file(&file, window, cx);
        }
        self.chrome.panel = Some(Panel::Explorer);
        self.sync_container_monitor(cx);
        if self.remote.docker.monitor.browser.terminal_target.as_ref() == Some(&alias) {
            self.remote.docker.monitor.browser.terminal_target = None;
            self.open_terminal(window, cx);
        }
        // The tree holds the focus only when it is drawn: with no folder yet, a focus there would leave every key and command
        // with nowhere to go once the folder picker closes.
        if self.root(cx).is_some() {
            window.focus(&self.roots.primary.focus_handle(cx));
        } else {
            window.focus(&self.focus_handle);
        }
        // No folder chosen (new connection): ask which folder to open, like VS Code; Esc leaves the window connected without one.
        if ask_folder {
            self.open_remote_folder(window, cx);
        }
    }

    /// State of the remote connection: drop, reconnect, giving up.
    pub(super) fn listen_status(&mut self, alias: String, cx: &mut Context<Self>) {
        let source = self.remote.host.clone();
        let rx = self.remote.host.status_events();
        self.status_task = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            let mut rx = ui::bridge(rx);
            while let Some(status) = rx.next().await {
                let alias = alias.clone();
                let ok = this
                    .update(cx, |this, cx| {
                        if !Arc::ptr_eq(&this.remote.host, &source) {
                            return;
                        }
                        // Source-host status still matters, but cannot replace an in-flight target.
                        let pending = if matches!(this.remote.conn, Conn::Connecting { .. }) {
                            Some(std::mem::replace(&mut this.remote.conn, this.remote.connection_origin.take().unwrap_or(Conn::Local)))
                        } else {
                            None
                        };
                        match status {
                            host::ConnStatus::Reconnecting { attempt, .. } => {
                                if attempt == 1 {
                                    this.notify(NoticeSource::Remote, Notice::Info(crate::i18n::tf("The connection to {} dropped. Reconnecting…", &[&alias]).into()));
                                }
                                this.remote.conn = Conn::Reconnecting { alias, attempt };
                                this.ports_interrupted();
                            }
                            host::ConnStatus::Connected { resumed } => {
                                #[cfg(test)]
                                if resumed {
                                    this.remote.resumed_reconnects += 1;
                                }
                                this.remote.conn = Conn::Connected { alias };
                                this.ports_reconnected(cx);
                                this.reattach_lsp(cx);
                                this.terminals_reconnected(resumed, cx);
                                this.notify(NoticeSource::Remote, if resumed {
                                    Notice::Info(crate::i18n::t("Reconnected. Terminals kept running.").into())
                                } else {
                                    Notice::Error(crate::i18n::t("Reconnected, but the session on the server had ended. Terminals keep their text and have new shells.").into())
                                });
                            }
                            host::ConnStatus::Lost(e) => {
                                // Permanent loss: say why, that the work is safe, and what to do.
                                let dirty = this.any_dirty(cx);
                                let e = with_hint(&e, &e, &alias);
                                let lost = if dirty {
                                    crate::i18n::tf("Lost the connection to {}: {}. Your open files stay here and unsaved changes are kept, but they cannot be saved until you reconnect (File: Save a Copy to This Computer… keeps one locally).", &[&alias, &e])
                                } else {
                                    crate::i18n::tf("Lost the connection to {}: {}. Your open files stay here.", &[&alias, &e])
                                };
                                this.notify(NoticeSource::Remote, Notice::Error(lost.into()));
                                this.remote.conn = Conn::Failed { alias, message: crate::i18n::tf("Connection lost: {}", &[&e]).into() };
                                // Forwards wait: "Reconnect" brings them back on the same local ports.
                                this.ports_interrupted();
                                this.stop_ports();
                            }
                        }
                        if let Some(pending) = pending {
                            this.remote.connection_origin = Some(std::mem::replace(&mut this.remote.conn, pending));
                        }
                        super::project_rail::review_soon(cx);
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        }));
    }

    /// "Reconnect" (the notification button): re-establish the dropped connection, returning to the open folder.
    pub(super) fn reconnect_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Conn::Failed { alias, .. } = &self.remote.conn else { return };
        let alias = alias.clone();
        self.remote.pending_path = self.root(cx).or_else(|| self.remote.wanted_path.clone());
        self.connect(alias, window, cx);
    }

    /// `Remote: Reconnect` / `Developer: Reload Window`: connect to this window's server again and come back to where the
    /// window was. The folder and its tabs return (files with unsaved changes through their hot-exit backups), the
    /// terminals that kept running on the server are taken back from the window's session, and the forwards open again
    /// on the same local ports. It works while the connection is up (a stuck one), reconnecting, or given up on.
    pub(super) fn reconnect_host(&mut self, _: &ReconnectHost, window: &mut Window, cx: &mut Context<Self>) {
        let alias = match &self.remote.conn {
            Conn::Connected { alias } | Conn::Reconnecting { alias, .. } | Conn::Failed { alias, .. } if alias != LOCAL_AGENT_ALIAS => alias.clone(),
            Conn::Connecting { .. } => return,
            _ => {
                self.notify(
                    NoticeSource::Remote,
                    Notice::Info(crate::i18n::t("This window is not connected to a server, so there is nothing to reload.").into()),
                );
                cx.notify();
                return;
            }
        };
        self.remote.pending_path = self.root(cx).or_else(|| self.remote.wanted_path.clone());
        self.connect(alias, window, cx);
    }

    /// A switch of host or a reconnect replaces the editors. Files with unsaved changes are kept in their hot-exit backups
    /// and come back with the folder; only without hot exit (or with a change not backed up yet) they must be saved first.
    fn refuse_switch_if_dirty(&mut self, cx: &mut Context<Self>) -> bool {
        self.flush_backups(cx);
        (!cx.global::<Settings>().hot_exit || self.has_unbacked_dirty(cx)) && self.refuse_if_dirty(cx)
    }

    pub(super) fn disconnect(&mut self, cx: &mut Context<Self>) {
        if self.refuse_if_dirty(cx) {
            return;
        }
        self.cancel_pending_connection();
        self.remote.pending_path = None;
        self.remote.wanted_path = None;
        self.persist.opening_recent = None;
        self.invalidate_file_operation();
        self.flush_backups(cx);
        self.persist_session(cx);
        self.shutdown_lsp(cx);
        self.stop_web_preview(cx);
        self.cancel_all_forwards();
        self.stop_ports();
        self.close_all_terminals(cx);
        self.remote.host = Arc::new(host::local());
        self.remote.opens = Default::default();
        self.persist.remote_claim = None;
        self.listen_fs(cx);
        self.status_task = None;
        self.remote.conn = Conn::Local;
        self.remote.docker.monitor.clear();
        self.folder_task = None;
        self.persist.workspace_id = None;
        self.persist.pending_restore = None;
        self.persist.backup_task = None;
        self.persist.backed_up.clear();
        self.roots.extra_roots.clear();
        self.roots.extra_trees.clear();
        self.roots.pending_extra_roots.clear();
        self.roots.workspace = None;
        self.roots.workspace_request += 1;
        self.persist.pending_restore_workspace = None;
        self.cfg.folder_texts.clear();
        self.roots.favorites.clear();
        self.roots.file_index = None;
        self.roots.file_clip = None;
        self.cfg.dirty |= !self.cfg.project.is_empty();
        self.cfg.project.clear();
        self.cfg.folders.clear();
        self.vcs.branch = None;
        self.vcs.status = None;
        self.vcs.refresh = None;
        self.vcs.refreshing = false;
        self.vcs.refresh_again = false;
        self.vcs.scm_root = None;
        self.reset_repos(cx);
        self.vcs.tree_marks.clear();
        self.scm.update(cx, |s, cx| s.set_status(self.remote.host.clone(), None, cx));
        let h = self.remote.host.clone();
        self.search.update(cx, |s, cx| s.set_context(h, None, cx));
        self.close_editor_windows(cx);
        self.close_view_windows(cx);
        self.tabs = Default::default();
        self.tabs.active = None;
        self.tabs.opening = None;
        self.tabs.open_error = None;
        self.tabs.diff = None;
        self.tabs.diff_active = false;
        self.tabs.large = None;
        self.tabs.large_active = false;
        self.tabs.page = None;
        self.tabs.page_active = false;
        self.tabs._page_sub = None;
        let host = self.remote.host.clone();
        self.roots.primary.update(cx, |t, cx| t.set_root(host, None, cx));
        self.sync_extension_workspace(None, cx);
        cx.notify();
    }

    /// What the window holds, as Recents names it: (ssh alias, folder path), or the workspace file it was opened through.
    pub(crate) fn workspace_key(&self, cx: &App) -> Option<(Option<String>, String)> {
        let Some(root) = self.root(cx) else {
            return self.remote.wanted_path.clone().map(|path| (self.conn_alias(), path));
        };
        let path = self.roots.workspace.as_ref().filter(|w| Arc::ptr_eq(&w.host, &self.remote.host)).map_or(root, |w| w.path.clone());
        Some((self.folder_alias(), path))
    }

    /// The SSH alias of the host the open folder is on, also while its connection is down or being made again (`None` on this
    /// computer): a project whose link dropped is still that project, never a folder of this computer.
    pub(super) fn folder_alias(&self) -> Option<String> {
        if !self.remote.host.is_remote() {
            return None;
        }
        let conn = match &self.remote.conn {
            Conn::Connecting { .. } => self.remote.connection_origin.as_ref()?,
            conn => conn,
        };
        match conn {
            Conn::Connected { alias } | Conn::Reconnecting { alias, .. } | Conn::Failed { alias, .. } => Some(alias.clone()),
            Conn::Local | Conn::Connecting { .. } => None,
        }
    }

    /// Whether the window already holds a folder, or is connected (or connecting) to an SSH host.
    pub(crate) fn holds_workspace(&self, cx: &App) -> bool {
        self.root(cx).is_some() || self.host_alias().is_some() || self.remote.wanted_path.is_some()
    }

    /// The SSH alias of the window's host (`None` on this computer).
    pub(crate) fn host_alias(&self) -> Option<String> {
        match &self.remote.conn {
            Conn::Connected { alias } | Conn::Reconnecting { alias, .. } if self.remote.host.is_remote() => Some(alias.clone()),
            _ => None,
        }
    }

    /// Upgrade migration: language servers now start only in trusted folders. Folders opened before (servers already
    /// ran) count as trusted once; newly opened ones get the trust prompt.
    pub(crate) fn migrate_trust(state: &State) {
        const KEY: &str = "trust_migrated_v1";
        if state.get(KEY).is_some() {
            return;
        }
        for r in state.recent_workspaces(500).unwrap_or_default() {
            let _ = state.set(&format!("trust:{}:{}", r.host.as_deref().unwrap_or(""), r.path), "1");
        }
        let _ = state.set(KEY, "1");
    }

    /// Key of the trust record: the same path on a different server is a different folder.
    pub(super) fn trust_key(&self, root: &str) -> String {
        let alias = match &self.remote.conn {
            Conn::Connected { alias } | Conn::Reconnecting { alias, .. } if self.remote.host.is_remote() => alias.as_str(),
            _ => "",
        };
        format!("trust:{alias}:{root}")
    }

    /// Is the folder's author trusted? With the setting off, every folder is trusted.
    pub(super) fn is_trusted_root(&self, root: &str, cx: &App) -> bool {
        !cx.global::<Settings>().workspace_trust || self.trust_source(root).is_some()
    }

    /// Trust the folder: stored permanently, project settings (terminal.shell, lsp.servers) are reapplied.
    pub(super) fn trust_root(&mut self, root: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.trust_roots(&[root.to_string()], ui::file_name(root), window, cx);
    }

    /// Trust several folders in one step (a workspace: its file's folder and its folders), named `name` in the notice.
    pub(super) fn trust_roots(&mut self, roots: &[String], name: &str, window: &mut Window, cx: &mut Context<Self>) {
        for root in roots {
            self.cfg.trusted.insert(self.trust_key(root));
            if let Some(s) = &self.persist.state
                && let Err(e) = s.set(&self.trust_key(root), "1")
            {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Trust, &e);
            }
            // Start the language servers held back by the missing trust.
            self.lsp.restricted_notified.remove(root);
        }
        self.trust_applied(crate::i18n::tf("Trusted “{}”", &[&name]), window, cx);
    }

    /// What answering yes about `root` trusts: the whole open workspace when `root` is its file's folder or one of its
    /// folders, otherwise that folder alone.
    pub(super) fn trust_scope(&self, root: &str) -> (Option<String>, Vec<String>) {
        match self.workspace_trust_scope().filter(|(_, dirs)| dirs.iter().any(|d| d == root)) {
            Some((name, dirs)) => (Some(name), dirs),
            None => (None, vec![root.to_string()]),
        }
    }

    /// Before an action that runs commands in an untrusted folder (task, test, debug):
    /// runs immediately if trusted, otherwise after the local confirmation page. `Cancel` runs nothing.
    pub(super) fn require_trust(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let root = self.active_root(cx);
        // A workspace file with tasks or debug configurations is asked about too: it may sit outside every folder.
        let workspace = self.untrusted_workspace_dir(cx).filter(|dir| Some(dir) != root.as_ref());
        self.require_trust_for(root, window, cx, move |this, window, cx| this.require_trust_for(workspace, window, cx, then));
    }

    /// `require_trust` for the folder the commands will run in, when that is not the active file's folder.
    pub(super) fn require_trust_for(
        &mut self,
        root: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(root) = root.filter(|r| !self.is_trusted_root(r, cx)) else { return then(self, window, cx) };
        // A folder of the open workspace is asked about as the workspace, once for all of its folders.
        let (workspace, roots) = self.trust_scope(&root);
        let answer = crate::questions::trust(workspace.as_deref(), ui::file_name(&root)).ask(window, cx);
        let name = workspace.unwrap_or_else(|| ui::file_name(&root).to_string());
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update_in(cx, |this, window, cx| {
                    this.trust_roots(&roots, &name, window, cx);
                    then(this, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// "Workspace: Trust This Folder": trust without asking (opened from here when settings blocked it). With a
    /// workspace file open it trusts the workspace: the file's folder and every folder it lists (and the active folder,
    /// should the file not list it).
    pub(super) fn trust_this_folder(&mut self, _: &TrustWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((name, mut roots)) = self.workspace_trust_scope() {
            if let Some(root) = self.active_root(cx).filter(|r| !roots.contains(r)) {
                roots.push(root);
            }
            return self.trust_roots(&roots, &name, window, cx);
        }
        match self.active_root(cx) {
            Some(root) => self.trust_root(&root, window, cx),
            None => {
                self.notify(NoticeSource::Remote, Notice::Info(crate::i18n::t("Open a folder first.").into()));
                cx.notify();
            }
        }
    }

    /// Add a command run from the palette to "recently used".
    pub(super) fn remember_command(&mut self, label: String) {
        self.recent_commands.retain(|l| *l != label);
        self.recent_commands.insert(0, label);
        self.recent_commands.truncate(8);
        if let Some(s) = &self.persist.state
            && let Err(e) = s.set("recent_commands", &self.recent_commands.join("\n"))
        {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::History, &e);
        }
    }
}

/// In tests: every SSH connection made by `connect` reaches this host (a fixture on this computer) instead of ssh.
#[cfg(test)]
pub(crate) struct TestSsh(pub Arc<dyn Host>);
#[cfg(test)]
impl gpui::Global for TestSsh {}

#[cfg(test)]
impl Workbench {
    pub(crate) fn change_extension_test_host(&mut self, remote: Option<(Arc<dyn Host>, &str)>, root: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((host, alias)) = remote {
            self.remote.pending_path = Some(root.into());
            self.attach_host(host, alias.into(), window, cx);
        } else {
            self.disconnect(cx);
        }
    }
}

#[cfg(test)]
#[path = "workbench_connection_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "workbench_container_live_tests.rs"]
mod live_tests;

/// `text`, followed by what to do about the ssh failure `stderr` describes (nothing when it is not a known one).
fn with_hint(text: &str, stderr: &str, alias: &str) -> String {
    match ssh_hint(host::ssh_problem::classify(stderr), alias) {
        Some(hint) => format!("{text} {hint}"),
        None => text.to_string(),
    }
}

/// What the user can do about an ssh failure; `None` for one that is not recognised (ssh's own words stay).
pub(crate) fn ssh_hint(problem: host::ssh_problem::Problem, alias: &str) -> Option<String> {
    use crate::i18n::{t, tf};
    use host::ssh_problem::Problem as P;
    Some(match problem {
        P::HostKeyChanged => {
            tf("The server's host key changed. If you did not reinstall it, do not connect; otherwise remove the old key with: ssh-keygen -R {}", &[&alias])
        }
        P::HostKeyUnknown => tf("The server is not in known_hosts yet. Run “ssh {}” once in a terminal and accept its key.", &[&alias]),
        P::AuthRefused => {
            t("The server refused the key or password. Check the user name and key in the SSH config, or use Remote: Set Up Key Login….").to_string()
        }
        P::TooManyAuthFailures => t("Too many keys were offered. Give this host an IdentityFile and IdentitiesOnly yes in the SSH config.").to_string(),
        P::KeyPermissions => t("ssh ignores a private key that other users can read. Run chmod 600 on the key file.").to_string(),
        P::KeyPassphrase => t("The key needs its passphrase. Add it to the agent with ssh-add.").to_string(),
        P::UnknownHost => t("The host name was not found. Check its spelling, your network and your VPN.").to_string(),
        P::Refused => t("Nothing accepted the connection. Check that the SSH server is running and the port is right.").to_string(),
        P::TimedOut => t("The server did not answer. Check the address, your network or VPN, and any firewall.").to_string(),
        P::Unreachable => t("There is no route to the server. Check your network or VPN.").to_string(),
        P::Dropped => t("The connection was cut. Try again; if it keeps happening, check the network.").to_string(),
        P::NoCommonAlgorithm => {
            t("The server and this ssh share no algorithm. Update one of them, or allow the old one for this host in the SSH config.").to_string()
        }
        P::Proxy => t("The jump host or proxy command failed. Check ProxyJump and ProxyCommand for this host.").to_string(),
        P::BadConfig => t("The SSH config has an error: fix the line named above (Remote: Edit SSH Config).").to_string(),
        P::StaleControl => t("The shared connection was stale. Try again.").to_string(),
        P::TooManySessions => t("The server accepts no more sessions. Close other connections or raise MaxSessions on it.").to_string(),
        P::Other => return None,
    })
}

#[cfg(test)]
mod hint_tests {
    use super::*;
    use host::ssh_problem::Problem;

    #[test]
    fn every_known_problem_has_advice_and_an_unknown_one_keeps_sshs_words() {
        let all = [
            Problem::HostKeyChanged,
            Problem::HostKeyUnknown,
            Problem::AuthRefused,
            Problem::TooManyAuthFailures,
            Problem::KeyPermissions,
            Problem::KeyPassphrase,
            Problem::UnknownHost,
            Problem::Refused,
            Problem::TimedOut,
            Problem::Unreachable,
            Problem::Dropped,
            Problem::NoCommonAlgorithm,
            Problem::Proxy,
            Problem::BadConfig,
            Problem::StaleControl,
            Problem::TooManySessions,
        ];
        for p in all {
            assert!(ssh_hint(p, "box").is_some_and(|h| !h.is_empty()), "{p:?}");
        }
        assert_eq!(ssh_hint(Problem::Other, "box"), None);
        assert_eq!(with_hint("Could not connect to box: x", "something new", "box"), "Could not connect to box: x");
        assert!(with_hint("Lost", "ssh: connect to host box port 22: Operation timed out", "box").contains("did not answer"));
        assert!(ssh_hint(Problem::HostKeyChanged, "box").unwrap().contains("ssh-keygen -R box"));
    }
}
