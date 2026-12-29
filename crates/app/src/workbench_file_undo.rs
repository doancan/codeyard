//! Undo of the Explorer's file operations: what the workbench records, and what it does with the result.

use super::*;
use crate::file_batch::Progress;
use crate::file_undo::{Change, Identity, Lost, Place, Running, Step, summary};
use crate::tree::UndoFileOperation;

#[cfg(test)]
#[path = "explorer_undo_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "explorer_undo_ssh_tests.rs"]
mod ssh_tests;

impl Workbench {
    fn undo_place(&self, cx: &App) -> Place {
        (self.remote.host.label(), self.root(cx))
    }

    /// A file operation starts: an undo asked for meanwhile waits for what it did.
    pub(super) fn begin_undoable(&self) -> Running {
        self.roots.file_undo.begin()
    }

    /// What a file operation did, to be taken back by the next undo.
    pub(super) fn record_undo(&mut self, step: Step, cx: &App) {
        let place = self.undo_place(cx);
        self.roots.file_undo.push(place, step);
    }

    pub(super) fn record_transfer(&mut self, cx: &App) {
        self.record_undo(Step { lost: Some(Lost::Transferred), ..Default::default() }, cx);
    }

    /// This window wrote `path` (a save, a language server's edit): a move of it can still be taken back.
    pub(super) fn note_file_written(&self, path: &str, cx: &mut Context<Self>) {
        if !self.roots.file_undo.moved_to(path) {
            return;
        }
        let (host, path) = (self.remote.host.clone(), path.to_string());
        let task = {
            let (host, path) = (host.clone(), path.clone());
            cx.background_executor().spawn(async move { host.lstat(&path) })
        };
        let running = self.begin_undoable();
        cx.spawn(async move |this, cx| {
            let meta = task.await;
            this.update(cx, |this, _| {
                if let Ok(meta) = meta
                    && Arc::ptr_eq(&host, &this.remote.host)
                {
                    this.roots.file_undo.rewritten(&path, Identity::from(&meta));
                }
            })
            .ok();
            drop(running);
        })
        .detach();
    }

    /// Remove what the folder of deleted files has kept for too long. Nobody waits for it; a failure is only written down.
    pub(crate) fn clean_set_aside(&self, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        let task = cx.background_executor().spawn(async move { host.clean_set_aside() });
        cx.spawn(async move |this, cx| {
            if let Err(error) = task.await {
                this.update(cx, |this, _| this.log_output(format!("The folder of deleted files was not cleaned up: {error}"))).ok();
            }
        })
        .detach();
    }

    pub(super) fn undo_file_operation(&mut self, _: &UndoFileOperation, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.file_operation.is_some() || self.roots.file_undo.is_waiting() {
            self.notify(NoticeSource::Files, Notice::Info(crate::i18n::t("Wait for the file operation to finish, or cancel it from the status bar.").into()));
            return cx.notify();
        }
        let place = self.undo_place(cx);
        let Some(step) = self.roots.file_undo.take(place.clone()) else {
            self.notify(NoticeSource::Files, Notice::Info(crate::i18n::t("There is no file operation to undo.").into()));
            return cx.notify();
        };
        if step.changes.is_empty() {
            let trash = cx.global::<Settings>().enable_trash;
            self.notify(NoticeSource::Files, Notice::Info(step.lost.map(|lost| lost.text(trash)).unwrap_or_default().into()));
            return cx.notify();
        }
        let progress = Arc::new(Progress { total: step.changes.len(), ..Default::default() });
        self.roots.file_operation = Some(progress.clone());
        cx.notify();
        let host = self.remote.host.clone();
        let unsaved: Vec<String> = self.all_editors().iter().map(|e| e.read(cx)).filter(|e| e.is_dirty()).map(|e| e.path.clone()).collect();
        let clients = if step.changes.iter().any(|change| matches!(change, Change::Moved { .. })) { self.rename_clients() } else { Vec::new() };
        let task = {
            let (host, progress) = (host.clone(), progress.clone());
            let changes = step.changes;
            cx.background_executor().spawn(async move { crate::file_undo::run(host.as_ref(), changes, &unsaved, &progress, &clients) })
        };
        let lost = step.lost;
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                // Another host or folder is open: these steps went with the one before.
                if !this.roots.file_operation.as_ref().is_some_and(|p| Arc::ptr_eq(p, &progress)) || !Arc::ptr_eq(&host, &this.remote.host) {
                    return;
                }
                this.roots.file_operation = None;
                this.roots.file_undo.push(place, result.left());
                this.after_undo(result, lost, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn after_undo(&mut self, result: crate::file_undo::Outcome, lost: Option<Lost>, window: &mut Window, cx: &mut Context<Self>) {
        let unreached = !result.remaining.is_empty();
        let whereabouts = crate::file_undo::whereabouts(&result);
        if result.kept_in.is_some() {
            self.clean_set_aside(cx);
        }
        for (change, edits) in &result.undone {
            match change {
                Change::Moved { from, to, .. } => {
                    self.after_move(to.clone(), from.clone(), cx);
                    for edit in edits {
                        self.apply_workspace_edit(edit, cx);
                    }
                }
                Change::Trashed { from, .. } => {
                    self.reload_in_trees(&parent_of(from), cx);
                }
                Change::Added { path, .. } => self.after_delete(path.clone(), window, cx),
            }
        }
        self.roots.file_index = None;
        for warning in result.warnings {
            self.log_output(warning);
        }
        let undone: Vec<Change> = result.undone.into_iter().map(|(change, _)| change).collect();
        let problems: Vec<String> = result.kept.into_iter().chain(result.refused).map(|(_, why)| why).collect();
        problems.iter().for_each(|problem| self.log_output(problem.clone()));
        let mut text: Vec<String> = Vec::new();
        if !undone.is_empty() {
            text.push(summary(&undone));
        }
        text.extend(whereabouts);
        if let Some(first) = problems.first() {
            text.push(first.clone());
        }
        if problems.len() > 1 {
            text.push(crate::i18n::tn("{} more item was not undone; see Output.", "{} more items were not undone; see Output.", problems.len() - 1, &[]));
        }
        if unreached {
            text.push(crate::i18n::t("The rest was not reached; undo again to go on.").into());
        }
        text.extend(lost.map(|lost| lost.text(cx.global::<Settings>().enable_trash)));
        let text = text.join("\n");
        self.notify(NoticeSource::Files, if problems.is_empty() { Notice::Info(text.into()) } else { Notice::Error(text.into()) });
        self.schedule_backup(cx);
        self.persist_session(cx);
        cx.notify();
    }

    /// The language servers that want to know about a move before it happens (`willRenameFiles`).
    pub(super) fn rename_clients(&self) -> Vec<Arc<crate::lsp::Client>> {
        self.lsp
            .servers
            .values()
            .filter_map(|slot| match slot {
                lsp_glue::ServerSlot::Running(c) if c.capabilities["workspace"]["fileOperations"]["willRename"].is_object() => Some(c.clone()),
                _ => None,
            })
            .collect()
    }
}
