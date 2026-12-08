//! Workbench: squashing, rewording, reordering and autosquashing unpushed commits from the graph (#270). The menu offers *Squash N
//! Commits…* for the range picked with Shift-click, and *Move Commit Up / Down*, *Reword…*, *Commit Staged as Fixup* and *Autosquash
//! Fixup Commits* for one commit; what is allowed, and the refusals with their reasons, are in `git::rewrite`. Each is pinned to
//! the commit the branch was at in the graph and to the repository the menu was opened on.

use super::*;
use crate::git;

impl Workbench {
    /// *Squash N Commits…*: the messages of the commits, in order, in a card to edit as one text; then rewrite.
    pub(super) fn squash_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.scm.read(cx).range_run();
        let Some(repo) = self.vcs.menu_repo.clone() else { return };
        let (Some(tip), true) = (self.scm.read(cx).head_hash(), run.len() >= 2) else {
            return self.rewrite_unavailable(cx);
        };
        let (host, root, hashes) = (self.remote.host.clone(), repo.root.clone(), run.clone());
        let task = cx.background_executor().spawn(async move { git::default_squash_message(host.as_ref(), &root, &hashes) });
        cx.spawn_in(window, async move |this, cx| {
            let message = task.await;
            this.update_in(cx, |this, window, cx| match message {
                Ok(message) => this.show_squash_message(&message, run, tip, Some(repo), window, cx),
                Err(e) => this.notify_rewrite_failed(e, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Squash `run` into one commit with `message` (all of it: subject and body as edited).
    pub(super) fn finish_squash(&mut self, run: Vec<String>, tip: String, repo: Option<crate::scm::Target>, message: String, cx: &mut Context<Self>) {
        // No comparison with the repository Source Control shows now: the rewrite runs in `repo`, the one the menu was opened on,
        // and `run_in` checks that it is still the same repository (identity, not a snapshot of Source Control's state).
        let message = message.trim();
        if message.is_empty() {
            self.notify_rewrite_failed(crate::i18n::t("The message of the squashed commit cannot be empty.").to_string(), cx);
            return;
        }
        self.scm.update(cx, |s, cx| s.rewrite_in(repo, tip, git::Rewrite::Squash { run, message: message.to_string() }, cx));
    }

    /// *Move Commit Up / Down*.
    pub(super) fn move_commit(&mut self, hash: String, down: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.vcs.menu_repo.clone() else { return };
        let Some(tip) = self.scm.read(cx).head_hash() else { return self.rewrite_unavailable(cx) };
        self.scm.update(cx, |s, cx| s.rewrite_in(Some(repo), tip, git::Rewrite::Move { hash, down }, cx));
    }

    /// *Reword…*: the commit's message in the card, to edit; then rewrite.
    pub(super) fn reword_commit(&mut self, hash: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.vcs.menu_repo.clone() else { return };
        let Some(tip) = self.scm.read(cx).head_hash() else { return self.rewrite_unavailable(cx) };
        let (host, root, h) = (self.remote.host.clone(), repo.root.clone(), hash.clone());
        let task = cx.background_executor().spawn(async move { git::commit_message(host.as_ref(), &root, &h) });
        cx.spawn_in(window, async move |this, cx| {
            let message = task.await;
            this.update_in(cx, |this, window, cx| match message {
                Ok(message) => this.show_reword_message(&message, hash, tip, Some(repo), window, cx),
                Err(e) => this.notify_rewrite_failed(e, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Give `hash` the edited `message`.
    pub(super) fn finish_reword(&mut self, hash: String, tip: String, repo: Option<crate::scm::Target>, message: String, cx: &mut Context<Self>) {
        let message = message.trim_end();
        if message.trim().is_empty() {
            self.notify_rewrite_failed(crate::i18n::t("The message of the commit cannot be empty.").to_string(), cx);
            return;
        }
        self.scm.update(cx, |s, cx| s.rewrite_in(repo, tip, git::Rewrite::Reword { hash, message: format!("{message}\n") }, cx));
    }

    /// *Commit Staged as Fixup*: the staged changes become `fixup! <subject>` of this commit, for an autosquash to fold in.
    pub(super) fn fixup_commit(&mut self, hash: String, cx: &mut Context<Self>) {
        let Some(repo) = self.vcs.menu_repo.clone() else { return };
        self.scm.update(cx, |s, cx| s.run_in(repo, move |host, root| git::commit_fixup(host, root, &hash), |_, _, _| {}, cx));
    }

    /// *Autosquash Fixup Commits* (graph menu and *Git: Autosquash Fixup Commits*): every `fixup!` and `squash!` commit that is not
    /// pushed goes into the commit it names. From the palette it is pinned to the commit the status last read as HEAD.
    pub(super) fn autosquash_commits(&mut self, cx: &mut Context<Self>) {
        let repo = self.vcs.menu_repo.take().or_else(|| self.scm.read(cx).target(None).ok());
        let tip = self.scm.read(cx).head_hash().or_else(|| self.git_status().and_then(|s| s.head.clone()));
        let (Some(repo), Some(tip)) = (repo, tip) else { return self.rewrite_unavailable(cx) };
        self.scm.update(cx, |s, cx| s.rewrite_in(Some(repo), tip, git::Rewrite::Autosquash, cx));
    }

    fn rewrite_unavailable(&mut self, cx: &mut Context<Self>) {
        self.notify_rewrite_failed(crate::i18n::t("The graph does not show the current branch's latest commit. Reload it and try again.").to_string(), cx);
    }

    pub(super) fn notify_rewrite_failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.notify(NoticeSource::Git, Notice::Error(message.into()));
        cx.notify();
    }
}

#[cfg(test)]
#[path = "workbench_rewrite_tests.rs"]
mod tests;
