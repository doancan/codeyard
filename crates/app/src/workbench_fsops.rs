//! Workbench: Explorer file operations: create, rename, move, paste, delete; ssh prompts.

use crate::picker::InputKind;

use super::notifications_glue::errors::{self, Verb};
use super::notifications_glue::model::{NoticeAction, Notification, Severity};
use super::*;
use crate::file_undo::Step;

#[cfg(test)]
#[path = "workbench_file_input_tests.rs"]
mod input_tests;

impl Workbench {
    /// A prompt from ssh: queue it, show it when its turn comes.
    pub fn ask(&mut self, request: AskRequest, reply: AskReply, window: &mut Window, cx: &mut Context<Self>) {
        self.remote.asks.push_back((request, reply));
        self.next_ask(window, cx);
    }

    #[cfg(test)]
    pub fn pending_asks(&self) -> (bool, usize) {
        (self.asking(), self.remote.asks.len())
    }

    pub(super) fn asking(&self) -> bool {
        matches!(self.overlay, Some(Overlay { kind: OverlayKind::Ask { .. }, .. }))
    }

    pub(super) fn next_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking() {
            return;
        }
        let Some((request, reply)) = self.remote.asks.pop_front() else { return };
        // If another picker is open, close it as if Esc was pressed (so the theme preview is reverted).
        if self.overlay.is_some() {
            self.on_overlay_event(&PickerEvent::Dismiss, window, cx);
        }
        let prompt = request.prompt.trim().to_string();
        let lower = prompt.to_lowercase();
        let picker = cx.new(|cx| {
            let picker = match request.kind {
                AskKind::Secret => {
                    let what = if lower.contains("passphrase") {
                        crate::i18n::t("Passphrase")
                    } else if lower.contains("password") {
                        crate::i18n::t("Password")
                    } else {
                        crate::i18n::t("Response")
                    };
                    Picker::new(vec![PickSource::Secret { verb: crate::i18n::t("Send") }], what, "", None, cx)
                }
                AskKind::Text => {
                    Picker::new(vec![PickSource::Input { verb: crate::i18n::t("Send"), kind: InputKind::Name }], crate::i18n::t("Username"), "", None, cx)
                }
                AskKind::HostKey | AskKind::Confirm => {
                    let (yes, no) = if request.kind == AskKind::HostKey {
                        (crate::i18n::t("Trust this host and connect"), crate::i18n::t("Cancel"))
                    } else {
                        (crate::i18n::t("Allow"), crate::i18n::t("Deny"))
                    };
                    let items = vec![PickItem { label: yes.into(), detail: None, keys: None }, PickItem { label: no.into(), detail: None, keys: None }];
                    Picker::new(vec![PickSource::List { prefix: "", items }], "", "", None, cx)
                }
            };
            picker.with_message(prompt)
        });
        self.show_overlay(picker, OverlayKind::Ask { kind: request.kind, reply }, window, cx);
    }

    pub(super) fn finish_ask(&mut self, answer: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay { kind: OverlayKind::Ask { reply, .. }, .. }) = self.close_overlay(window, cx)
            && reply.send(answer).is_err()
        {
            // A disconnected receiver is normal on cancellation. The send error contains the answer.
            crate::diagnostics::log::debug("ssh", format_args!("SSH prompt closed after the requester disconnected"));
        }
        self.next_ask(window, cx);
    }

    pub(super) fn show_input(
        &mut self,
        purpose: InputPurpose,
        verb: &'static str,
        placeholder: &str,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking() {
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        // Graph forms store only a commit, so capture their repository here too.
        let git_root = match &purpose {
            InputPurpose::CreateBranch { root }
            | InputPurpose::RenameBranch { root, .. }
            | InputPurpose::AddRemote { root }
            | InputPurpose::AddWorktree { root }
            | InputPurpose::CreateBranchFrom { root, .. }
            | InputPurpose::RenameRemote { root, .. }
            | InputPurpose::SetRemoteUrl { root, .. } => Some(root.clone()),
            InputPurpose::CommitBranch { .. } | InputPurpose::CommitTag { .. } | InputPurpose::StashNamed { .. } => {
                let Some(root) = self.repo_root(cx) else { return };
                Some(root)
            }
            _ => None,
        };
        let context = git_root.map(|root| super::types::InputContext::Git { host: self.remote.host.clone(), root }).or_else(|| {
            matches!(
                purpose,
                InputPurpose::Create { .. }
                    | InputPurpose::Rename { .. }
                    | InputPurpose::NewFile { .. }
                    | InputPurpose::SaveAs { .. }
                    | InputPurpose::SaveLocalCopy { .. }
            )
            .then(|| super::types::InputContext::Workspace { host: self.remote.host.clone(), root: self.root(cx) })
        });
        let kind = input_kind(&purpose);
        let picker = cx.new(|cx| Picker::new(vec![PickSource::Input { verb, kind }], placeholder, initial, None, cx));
        self.show_overlay(picker, OverlayKind::Input { purpose, context }, window, cx);
    }

    /// [`show_input`](Self::show_input), masked on screen and never prefilled: for a password or token.
    pub(super) fn show_secret_input(&mut self, purpose: InputPurpose, verb: &'static str, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking() {
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::Secret { verb }], placeholder, "", None, cx));
        self.show_overlay(picker, OverlayKind::Input { purpose, context: None }, window, cx);
    }

    pub fn start_create(&mut self, dir: String, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (verb, placeholder) = if is_dir {
            (crate::i18n::t("Create folder"), crate::i18n::t("Name of the new folder"))
        } else {
            (crate::i18n::t("Create file"), crate::i18n::t("Name of the new file"))
        };
        self.show_input(InputPurpose::Create { dir, is_dir }, verb, placeholder, "", window, cx);
    }

    pub(super) fn start_rename(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.all_roots(cx).contains(&path) {
            return;
        }
        let name = ui::file_name(&path).to_string();
        self.show_input(InputPurpose::Rename { path }, crate::i18n::t("Rename to"), crate::i18n::t("New name"), &name, window, cx);
    }

    /// A file operation in the background; `then` on completion, a status bar message on error.
    pub(super) fn fs_op(
        &mut self,
        op: impl FnOnce(&dyn Host) -> host::Result<Step> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fs_op_on(None, op, then, window, cx);
    }

    /// Like `fs_op`, for an operation on a known path: a failure names the path, the cause and a next step, and (on this computer)
    /// offers to show the folder. `op` says how to take back what it did.
    pub(super) fn fs_op_on(
        &mut self,
        subject: Option<(String, Verb)>,
        op: impl FnOnce(&dyn Host) -> host::Result<Step> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = self.remote.host.clone();
        let root = self.root(cx);
        let operation_host = host.clone();
        let task = cx.background_executor().spawn(async move { op(operation_host.as_ref()) });
        let running = self.begin_undoable();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&host, &this.remote.host) || this.root(cx) != root {
                    return;
                }
                match result {
                    Ok(step) => {
                        this.record_undo(step, cx);
                        then(this, window, cx);
                    }
                    Err(e) => {
                        this.report_file_failure(subject, &e);
                        cx.notify();
                    }
                }
            })
            .ok();
            drop(running);
        })
        .detach();
    }

    fn report_file_failure(&mut self, subject: Option<(String, Verb)>, error: &host::HostError) {
        let Some((path, verb)) = subject else {
            return self.notify(NoticeSource::Files, Notice::Error(error.to_string().into()));
        };
        let text = errors::describe_host(error, std::path::Path::new(&path), verb);
        let mut n = Notification::new(Severity::Error, NoticeSource::Files, text.full()).detail(text.detail);
        if !self.remote.host.is_remote() {
            n = n.action(NoticeAction::Reveal(std::path::PathBuf::from(&path)));
        }
        self.notify_with(n);
    }

    pub(super) fn finish_input(&mut self, purpose: InputPurpose, name: String, window: &mut Window, cx: &mut Context<Self>) {
        match purpose {
            // Answered in on_extension_overlay_event before it gets here.
            InputPurpose::ExtInput { .. } => {}
            // Applied in on_overlay_event, which keeps the prompt open on an invalid abbreviation.
            InputPurpose::EmmetWrap => {}
            InputPurpose::RenameSymbol { client, path, pos } => self.rename_symbol_to(client, path, pos, name, cx),
            InputPurpose::EditBreakpoint { path, line } => self.finish_edit_breakpoint(path, line, name, cx),
            InputPurpose::AddWatch => self.finish_add_watch(name, cx),
            InputPurpose::FunctionBreakpoint => self.finish_function_breakpoint(name, cx),
            InputPurpose::LaunchInput => self.answer_launch_input(name, window, cx),
            InputPurpose::TaskInput => self.answer_task_input(name, window, cx),
            InputPurpose::RenameTerminal { terminal } => self.finish_rename_terminal(terminal, name, cx),
            InputPurpose::AddInstance { extension, provider } => self.finish_add_extension_instance(extension, provider, name, window, cx),
            InputPurpose::AllowHost { extension } => self.finish_allow_extension_host(extension, name, window, cx),
            InputPurpose::SetVariable { parent, name: var } => self.finish_set_variable(parent, var, name, cx),
            InputPurpose::PortLabel { remote } => self.finish_port_label(remote, name, cx),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            InputPurpose::RuntimeCommand => self.run_runtime_command(&name, window, cx),
            InputPurpose::PortForward => {
                self.submit_port_field(&name, cx);
            }
            InputPurpose::PortLocal { remote } => self.finish_port_local(remote, name, cx),
            InputPurpose::DataBreakpoint => self.finish_data_breakpoint(name, cx),
            InputPurpose::NewFile { base } => {
                // A path typed in full is the user's own choice; a name relative to the folder stays inside it.
                if let Some(problem) = new_name_problem(&name).filter(|_| !name.starts_with('/')) {
                    self.notify(NoticeSource::Files, Notice::Error(problem.into()));
                    return cx.notify();
                }
                let target = if name.starts_with('/') { name.clone() } else { ui::join(&base, &name) };
                let (t, parent) = (target.clone(), parent_of(&target));
                self.fs_op_on(
                    Some((target.clone(), Verb::Create)),
                    move |h| create(h, &t, false),
                    move |this, window, cx| {
                        this.roots.primary.update(cx, |t, cx| t.reload(&parent, cx));
                        this.roots.file_index = None;
                        this.open_file(target, window, cx);
                    },
                    window,
                    cx,
                );
            }
            InputPurpose::SaveAs { from } => self.save_as_to(from, name, window, cx),
            InputPurpose::SaveLocalCopy { from } => self.save_local_copy_to(from, name, cx),
            InputPurpose::CreateBranch { root } => self.git_checkout(root, name, false, true, window, cx),
            InputPurpose::RenameBranch { root, old } => {
                let n = name.trim().to_string();
                self.git_task(&crate::i18n::tf("Renaming {}…", &[&old]), cx, move |h| {
                    crate::git::rename_branch(h, &root, &old, &n).map(|_| crate::i18n::tf("Renamed {0} to {1}", &[&old, &n]))
                });
            }
            InputPurpose::AddWorktree { root } => match name.trim().rsplit_once(char::is_whitespace) {
                Some((path, branch)) if !path.trim().is_empty() => {
                    let (path, branch) = (path.trim().to_string(), branch.trim().to_string());
                    self.git_task(crate::i18n::t("Adding worktree…"), cx, move |h| {
                        crate::git::add_worktree(h, &root, &path, &branch)
                            .map(|_| crate::i18n::tf("Added worktree {}: open it with Git: Open Worktree…", &[&path]))
                    });
                }
                _ => {
                    self.notify(NoticeSource::Files, Notice::Error(crate::i18n::t("Enter: path branch").into()));
                    cx.notify();
                }
            },
            InputPurpose::AddRemote { root } => match name.trim().split_once(char::is_whitespace) {
                Some((n, url)) if !url.trim().is_empty() => {
                    let (n, url) = (n.to_string(), url.trim().to_string());
                    self.git_task(crate::i18n::t("Adding remote…"), cx, move |h| {
                        crate::git::add_remote(h, &root, &n, &url).map(|_| crate::i18n::tf("Added remote {}", &[&n]))
                    });
                }
                _ => {
                    self.notify(NoticeSource::Files, Notice::Error(crate::i18n::t("Enter the remote as: name url").into()));
                    cx.notify();
                }
            },
            InputPurpose::Scratch => self.create_scratch(name, window, cx),
            // --- compare ---
            InputPurpose::CompareFolder { first } => self.finish_compare_input(first, name, window, cx),
            InputPurpose::SaveTheme => self.save_theme_as(name, window, cx),
            InputPurpose::CloneUrl => self.ask_clone_target(name, window, cx),
            InputPurpose::PullComment(pull) => self.add_ext_pull_comment(*pull, name, window, cx),
            InputPurpose::ConnectHost => {
                let host = name.trim().to_string();
                if !host.is_empty() {
                    self.connect(host, window, cx);
                }
            }
            InputPurpose::AddSshHost => self.finish_add_ssh_host(name, window, cx),
            InputPurpose::EditHostField { alias, field } => self.finish_edit_host_field(alias, field, name, cx),
            InputPurpose::FilterLog { path } => self.run_filter_log(path, name, window, cx),
            InputPurpose::CloneTarget { url } => self.run_clone(url, name, window, cx),
            InputPurpose::NewExtension { kind } => self.create_extension(kind, name, window, cx),
            InputPurpose::InstallFromRegistry => self.review_registry_extension(name, None, window, cx),
            InputPurpose::CommitBranch { hash, repo } => {
                if repo.is_some() {
                    self.scm.update(cx, |s, cx| s.commit_op_in(repo, hash, crate::graph::CommitOp::Branch(name), window, cx));
                }
            }
            InputPurpose::CommitTag { hash, repo } => {
                // Tag names cannot hold a space, so whatever follows the first word is the message of an annotated tag.
                let op = match name.trim().split_once(char::is_whitespace) {
                    Some((tag, message)) if !message.trim().is_empty() => {
                        crate::graph::CommitOp::AnnotatedTag { name: tag.to_string(), message: message.trim().to_string() }
                    }
                    _ => crate::graph::CommitOp::Tag(name.trim().to_string()),
                };
                if repo.is_some() {
                    self.scm.update(cx, |s, cx| s.commit_op_in(repo, hash, op, window, cx));
                }
            }
            // --- git-refs ---
            InputPurpose::CreateBranchFrom { .. } | InputPurpose::RenameRemote { .. } | InputPurpose::SetRemoteUrl { .. } | InputPurpose::StashNamed { .. } => {
                self.finish_ref_input(purpose, name, cx)
            }
            InputPurpose::SaveProject { path } => self.save_project(path, name, cx),
            InputPurpose::Create { dir, is_dir } => {
                if let Some(problem) = new_name_problem(&name) {
                    self.notify(NoticeSource::Files, Notice::Error(problem.into()));
                    return cx.notify();
                }
                let target = ui::join(&dir, &name);
                let t = target.clone();
                self.fs_op_on(
                    Some((target.clone(), Verb::Create)),
                    move |h| create(h, &t, is_dir),
                    move |this, window, cx| {
                        this.roots.primary.update(cx, |t, cx| t.reload(&dir, cx));
                        this.roots.file_index = None;
                        if !is_dir {
                            this.open_file(target, window, cx);
                        }
                    },
                    window,
                    cx,
                );
            }
            InputPurpose::Setting { key } => self.finish_setting_input(key, name, window, cx),
            InputPurpose::SaveCommand => self.finish_save_command(name, window, cx),
            InputPurpose::RailLabel(target) => self.set_rail_label(target, name, cx),
            InputPurpose::ProjectFolder { rename, put } => self.finish_folder_input(rename, put, name, window, cx),
            InputPurpose::Profile(purpose) => self.finish_profile_input(purpose, name, window, cx),
            InputPurpose::Rename { path } => {
                if let Some(problem) = rename_problem(&name) {
                    self.notify(NoticeSource::Files, Notice::Error(problem.into()));
                    return cx.notify();
                }
                let target = ui::join(&parent_of(&path), &name);
                if target != path {
                    self.move_path(path, target, false, window, cx);
                }
            }
        }
    }

    /// Move or rename a path; open tabs, backups and favorites follow the new path.
    /// `check`: stop if the target exists (rename silently overwrites it; for drag-and-drop and paste).
    pub(super) fn move_path(&mut self, path: String, target: String, check: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Language servers can update import paths before the move (`willRenameFiles`).
        let clients = self.rename_clients();
        if clients.is_empty() {
            return self.move_path_now(path, target, check, window, cx);
        }
        let (host, from, to) = (self.remote.host.clone(), path.clone(), target.clone());
        let task = cx.background_executor().spawn(async move {
            let (mut edits, mut failures) = (Vec::new(), Vec::new());
            // Don't ask the server if the target is taken: the move gets rejected anyway, and imports shouldn't break.
            if !check || host.stat(&to).is_err() {
                edits = crate::file_batch::will_rename(&clients, &from, &to, &mut failures);
            }
            (edits, failures)
        });
        let running = self.begin_undoable();
        cx.spawn_in(window, async move |this, cx| {
            let (edits, failures) = task.await;
            this.update_in(cx, |this, window, cx| {
                for f in failures {
                    this.log_output(format!("{f}; imports were not updated"));
                }
                // Edits apply *after* the move (paths mapped to the new location), so a background task
                // writing to the moved file can't race the rename.
                this.lsp.pending_rename_edits = edits;
                this.move_path_now(path, target, check, window, cx);
            })
            .ok();
            drop(running);
        })
        .detach();
    }

    #[cfg(test)]
    pub fn move_path_for_test(&mut self, from: String, to: String, window: &mut Window, cx: &mut Context<Self>) {
        self.move_path(from, to, false, window, cx);
    }

    pub(super) fn move_path_now(&mut self, path: String, target: String, check: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = (path.clone(), target.clone());
        let edits = std::mem::take(&mut self.lsp.pending_rename_edits);
        self.fs_op(
            move |h| {
                if check && h.stat(&to).is_ok() {
                    return Err(host::HostError::Op(proto::Error::AlreadyExists(to.clone())));
                }
                crate::file_batch::move_entry(h, &from, &to)
            },
            move |this, _, cx| {
                for edit in &edits {
                    this.apply_workspace_edit(edit, cx);
                }
                let (old_parent, new_parent) = (parent_of(&path), parent_of(&target));
                this.roots.primary.update(cx, |t, cx| {
                    t.reload(&old_parent, cx);
                    if new_parent != old_parent {
                        t.reload(&new_parent, cx);
                    }
                });
                this.roots.file_index = None;
                // Open tabs follow the new path (including those under it for a folder).
                let under = format!("{path}/");
                for ed in this.all_editors() {
                    let p = ed.read(cx).path.clone();
                    let new = if p == path { Some(target.clone()) } else { p.strip_prefix(&under).map(|rest| format!("{target}/{rest}")) };
                    if let Some(new) = new {
                        ed.update(cx, |e, cx| e.set_path(new, cx));
                        // The hot-exit backup must not stay at the old path (ghost tab on reopen).
                        if this.persist.backed_up.contains_key(&p) {
                            this.drop_backup(&p, cx);
                        }
                    }
                }
                this.favorites_moved(&path, Some(&target), cx);
                this.breakpoints_moved(&path, Some(&target), cx);
                this.schedule_backup(cx);
                this.persist_session(cx);
                cx.notify();
            },
            window,
            cx,
        );
    }

    /// Drag-and-drop: move into the folder (dropping into itself or onto its current place does nothing).
    /// Explorer drag-and-drop: asks before moving if `explorer.confirmDragAndDrop` is on.
    pub(super) fn confirm_drop(&mut self, from: String, to_dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let noop = to_dir.is_empty() || to_dir == from || to_dir.starts_with(&format!("{from}/")) || parent_of(&from) == to_dir;
        if noop || !cx.global::<Settings>().confirm_drag_and_drop {
            return self.drop_entry(from, to_dir, window, cx);
        }
        let (host, root) = (self.remote.host.clone(), self.root(cx));
        let answer = crate::questions::move_into(ui::file_name(&from), ui::file_name(&to_dir)).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update_in(cx, |this, window, cx| {
                    if Arc::ptr_eq(&host, &this.remote.host) && this.root(cx) == root {
                        this.drop_entry(from, to_dir, window, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn drop_entry(&mut self, from: String, to_dir: String, window: &mut Window, cx: &mut Context<Self>) {
        if to_dir.is_empty() || to_dir == from || to_dir.starts_with(&format!("{from}/")) || parent_of(&from) == to_dir {
            return;
        }
        let target = ui::join(&to_dir, ui::file_name(&from));
        self.move_path(from, target, true, window, cx);
    }

    /// Tree ⌘V: move if cut, copy as "name copy.ext" if copied.
    pub(super) fn paste_entry(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_file_clipboard(dir, window, cx);
    }

    pub(super) fn confirm_delete(&mut self, path: String, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.all_roots(cx).contains(&path) {
            return;
        }
        let name = ui::file_name(&path).to_string();
        let under = format!("{path}/");
        let dirty = self.all_editors().iter().any(|e| {
            let e = e.read(cx);
            e.is_dirty() && (e.path == path || e.path.starts_with(&under))
        });
        // The Trash, or on an SSH host its folder of deleted files.
        let trash = cx.global::<Settings>().enable_trash;
        let unsaved = if dirty { crate::i18n::t("Unsaved changes stay open in their tabs; saving recreates the file.") } else { "" };
        let sep = if unsaved.is_empty() { "" } else { " " };
        let (title, detail, verb) = if trash && self.remote.host.is_remote() {
            let host = self.file_host_name();
            (
                crate::i18n::tf("Delete “{0}” on {1}?", &[&name, &host]),
                format!("{}{sep}{unsaved}", crate::file_undo::set_aside_note(&host)),
                crate::i18n::t("Delete"),
            )
        } else if trash {
            (
                crate::i18n::tf("Move “{}” to the Trash?", &[&name]),
                format!("{}{sep}{unsaved}", crate::i18n::t("You can restore it from the Trash.")),
                crate::i18n::t("Move to Trash"),
            )
        } else {
            let what = if is_dir { crate::i18n::t("The folder and everything in it will be deleted.") } else { "" };
            let sep_what = if what.is_empty() { "" } else { " " };
            match self.remote.host.is_remote() {
                // The question names the host and the button says it is permanent.
                true => {
                    let host = self.file_host_name();
                    (
                        crate::i18n::tf("Permanently delete “{0}” on {1}?", &[&name, &host]),
                        format!("{what}{sep_what}{}{sep}{unsaved}", crate::i18n::tf("It is deleted from {} at once and can't be restored.", &[&host])),
                        crate::i18n::t("Delete Permanently"),
                    )
                }
                false => (
                    crate::i18n::tf("Delete “{}” permanently?", &[&name]),
                    format!("{what}{sep_what}{}{sep}{unsaved}", crate::i18n::t("This can't be undone.")),
                    crate::i18n::t("Delete"),
                ),
            }
        };
        // The trash is recoverable: if the setting is off, move without asking.
        let ask = !trash || cx.global::<Settings>().confirm_delete;
        let (host, root) = (self.remote.host.clone(), self.root(cx));
        let answer = ask.then(|| crate::questions::delete_entry(&title, &detail, verb, trash).ask(window, cx));
        cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = answer
                && answer.await != Some(0)
            {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&host, &this.remote.host) || this.root(cx) != root {
                    return;
                }
                let p = path.clone();
                if !trash {
                    this.fs_op_on(
                        Some((path.clone(), Verb::Delete)),
                        move |h| crate::file_batch::delete_entry(h, &p, false),
                        move |this, window, cx| this.after_delete(path, window, cx),
                        window,
                        cx,
                    );
                    return;
                }
                let operation_host = host.clone();
                let task = cx.background_executor().spawn(async move { crate::file_batch::delete_entry(operation_host.as_ref(), &p, true) });
                let running = this.begin_undoable();
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await;
                    this.update_in(cx, |this, window, cx| {
                        if !Arc::ptr_eq(&host, &this.remote.host) || this.root(cx) != root {
                            return;
                        }
                        match result {
                            Ok(step) => {
                                this.record_undo(step, cx);
                                this.after_delete(path, window, cx);
                                this.clean_set_aside(cx);
                            }
                            // E.g. a file on another disk can't go to the trash; ask explicitly about permanent deletion.
                            Err(e) if crate::file_batch::can_delete_for_good(&e) => {
                                // The question names the file; the cause is a plain sentence, not the operating system's text.
                                let cause = errors::describe_host(&e, std::path::Path::new(&path), Verb::Delete).cause;
                                this.confirm_permanent_delete(path, cause.trim_end_matches('.').to_string(), window, cx)
                            }
                            Err(e) => {
                                this.report_file_failure(Some((path, Verb::Delete)), &e);
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                    drop(running);
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn confirm_permanent_delete(&mut self, path: String, why: String, window: &mut Window, cx: &mut Context<Self>) {
        let context = super::types::InputContext::Workspace { host: self.remote.host.clone(), root: self.root(cx) };
        let name = ui::file_name(&path).to_string();
        let answer = crate::questions::delete_permanently(&name, &why, self.remote.host.is_remote()).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                if !context.matches(this, cx) {
                    return;
                }
                let p = path.clone();
                this.fs_op_on(
                    Some((path.clone(), Verb::Delete)),
                    move |h| crate::file_batch::delete_entry(h, &p, false),
                    move |this, window, cx| this.after_delete(path, window, cx),
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// Terminal ⌘-click: URL opens in this machine's browser; file location in the editor. A relative path
    /// is relative to the project root (the terminal opens there); files are looked up on the host (on the server over SSH).
    pub(crate) fn open_link(&mut self, link: crate::links::Link, window: &mut Window, cx: &mut Context<Self>) {
        self.open_link_as(link, crate::links::LinkAction::Open, window, cx);
    }

    pub(super) fn open_link_as(&mut self, link: crate::links::Link, action: crate::links::LinkAction, window: &mut Window, cx: &mut Context<Self>) {
        use crate::links::{Link, LinkAction};
        let sandbox = matches!(link, Link::Sandbox { .. });
        match link {
            Link::Url(url) => {
                cx.open_url(&url);
            }
            Link::File { path, line, col } | Link::Sandbox { path, line, col } => {
                let mut candidates: Vec<String> =
                    if ui::is_absolute_path(&path) { vec![path.clone()] } else { self.root(cx).map(|r| ui::join(&r, &path)).into_iter().collect() };
                // Prefer the mounted artifact. Codex may also have written the same relative path in the workspace.
                if sandbox
                    && let Some(relative) = path.strip_prefix("/mnt/data/")
                    && !ui::is_absolute_path(relative)
                    && let Some(root) = self.root(cx)
                {
                    candidates.push(ui::join(&root, relative));
                }
                let host = self.remote.host.clone();
                let context = super::types::InputContext::Workspace { host: host.clone(), root: self.root(cx) };
                let task =
                    cx.background_executor().spawn(async move { candidates.into_iter().find(|c| host.stat(c).is_ok_and(|m| m.kind == proto::Kind::File)) });
                cx.spawn_in(window, async move |this, cx| {
                    let found = task.await;
                    this.update_in(cx, |this, window, cx| {
                        if !context.matches(this, cx) {
                            return;
                        }
                        match found {
                            Some(abs) if action == LinkAction::Preview => this.open_file_as(this.remote.host.clone(), abs, true, window, cx),
                            Some(abs) if action == LinkAction::WebPreview && crate::web_preview::is_html(&abs) => {
                                this.preview_html_path(Some(abs), true, window, cx)
                            }
                            Some(abs) if action == LinkAction::Changes => this.git_open_changes(abs, window, cx),
                            Some(abs) => {
                                let (l, c) = (line.unwrap_or(1).saturating_sub(1), col.unwrap_or(1).saturating_sub(1));
                                this.open_location(abs, l, c, window, cx);
                            }
                            None => {
                                let message = if sandbox {
                                    crate::i18n::tf(
                                        "Sandbox file “{}” is unavailable. Ask the CLI to save it in the project and link to its local path.",
                                        &[&path],
                                    )
                                } else {
                                    crate::i18n::tf("No file “{}” in this project", &[&path])
                                };
                                this.notify(NoticeSource::Files, Notice::Info(message.into()));
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Drop the deleted path from the tree, tabs and favorites.
    pub(super) fn after_delete(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let parent = parent_of(&path);
        self.reload_in_trees(&parent, cx);
        self.roots.file_index = None;
        // Clean tabs on the deleted path are closed (also those in the other group); one with
        // unsaved changes stays open and is marked "deleted from disk".
        let under = format!("{path}/");
        let gone = |e: &Entity<EditorView>, cx: &App| {
            let ep = &e.read(cx).path;
            *ep == path || ep.starts_with(&under)
        };
        for e in self.all_editors() {
            if gone(&e, cx) && e.read(cx).is_dirty() {
                e.update(cx, |e, cx| {
                    e.mark_deleted_on_disk();
                    cx.notify();
                });
            }
        }
        self.close_editor_windows_of_deleted(gone, cx);
        for group in self.tabs.groups.values_mut() {
            let active = group.active.and_then(|index| group.editors.get(index)).cloned();
            group.editors.retain(|ed| !gone(ed, cx) || ed.read(cx).is_dirty());
            group.active = active.and_then(|ed| group.editors.iter().position(|e| *e == ed)).or((!group.editors.is_empty()).then_some(0));
        }
        let empty: Vec<_> = self.tabs.groups.keys().copied().filter_map(|id| self.tabs.key(id)).collect();
        for key in empty {
            self.tabs.remove_empty(key);
        }
        while let Some(ix) = self.tabs.editors.iter().position(|e| gone(e, cx) && !e.read(cx).is_dirty()) {
            self.remove_editor(ix, window, cx);
        }
        self.favorites_moved(&path, None, cx);
        self.breakpoints_moved(&path, None, cx);
    }
}

/// Create `path` with the folders it is missing; all of them are taken back together.
fn create(host: &dyn Host, path: &str, is_dir: bool) -> host::Result<Step> {
    let first = crate::file_undo::first_missing(host, path);
    if is_dir {
        host.create_dir(path)?
    } else {
        host.create_file(path)?
    }
    Ok(crate::file_undo::added(host, &first))
}

/// Why `name` cannot be the new name of a file or folder in its own place: a rename never moves the entry (that is
/// what dragging and cut and paste are for), so a path, an empty name or `.` and `..` are refused.
fn rename_problem(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return Some(crate::i18n::t("Enter a name for the file or folder.").into());
    }
    if name.contains(['/', '\\', '\0']) {
        return Some(crate::i18n::t("A file or folder name cannot contain a slash.").into());
    }
    None
}

/// Why `name` cannot be created inside the folder it is typed for: empty, or a path that goes up (`..`) or starts at the
/// root. A name with slashes inside is fine: `a/b.txt` makes the folder `a` as well.
fn new_name_problem(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name == "." {
        return Some(crate::i18n::t("Enter a name for the file or folder.").into());
    }
    if name.starts_with(['/', '\\']) || name.split(['/', '\\']).any(|part| part == "..") {
        return Some(crate::i18n::t("A new name cannot start with a slash or go up with two dots.").into());
    }
    None
}

/// What the text field of `purpose` asks for, and so what it accepts. Every purpose is named: a new one has to choose,
/// so an address or an expression is never held to the rule of a file name again.
pub(super) fn input_kind(purpose: &InputPurpose) -> InputKind {
    use InputPurpose as P;
    match purpose {
        P::Rename { .. }
        | P::RenameSymbol { .. }
        | P::RenameRemote { .. }
        | P::Scratch
        | P::SaveTheme
        | P::NewExtension { .. }
        | P::SaveProject { .. }
        | P::ProjectFolder { .. }
        | P::Profile(_) => InputKind::Name,
        P::RailLabel(project_rail::project_folders::Target::Project(_)) => InputKind::Text,
        P::RailLabel(_) => InputKind::Name,
        // Relative paths and branch or tag names (`feature/x`).
        P::Create { .. }
        | P::NewFile { .. }
        | P::SaveAs { .. }
        | P::CloneTarget { .. }
        | P::CreateBranch { .. }
        | P::RenameBranch { .. }
        | P::CreateBranchFrom { .. }
        | P::CommitBranch { .. }
        | P::CommitTag { .. } => InputKind::Path,
        P::CloneUrl | P::SetRemoteUrl { .. } => InputKind::Url,
        P::AddRemote { .. } => InputKind::Remote,
        P::ExtInput { .. } | P::EmmetWrap => InputKind::Text,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        P::RuntimeCommand => InputKind::Value,
        P::SaveCommand
        | P::SaveLocalCopy { .. }
        | P::AddWorktree { .. }
        | P::CompareFolder { .. }
        | P::EditBreakpoint { .. }
        | P::AddWatch
        | P::FunctionBreakpoint
        | P::LaunchInput
        | P::TaskInput
        | P::RenameTerminal { .. }
        | P::SetVariable { .. }
        | P::DataBreakpoint
        | P::PullComment(_)
        | P::AddInstance { .. }
        | P::AllowHost { .. }
        | P::ConnectHost
        | P::AddSshHost
        | P::EditHostField { .. }
        | P::FilterLog { .. }
        | P::InstallFromRegistry
        | P::StashNamed { .. }
        | P::Setting { .. }
        | P::PortLabel { .. }
        | P::PortForward
        | P::PortLocal { .. } => InputKind::Value,
    }
}

#[cfg(test)]
#[path = "workbench_input_kind_tests.rs"]
mod input_kind_tests;
