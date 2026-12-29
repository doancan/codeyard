//! The workbench's git network and branch operations: pick/create branch, pull, push, fetch, sync.
//! git runs where the files are (on the server over SSH); it can't prompt for a password,
//! so missing credentials produce an error that points at the terminal.

use gpui::{AppContext as _, Context, Focusable as _, Window};

use super::{InputPurpose, Notice, NoticeSource, OverlayKind, Workbench};
use crate::git;
use crate::picker::{PickItem, Picker, Source as PickSource};

#[path = "workbench_changes.rs"]
pub(super) mod changes;

#[derive(Clone, Copy, Debug)]
pub enum StashOp {
    Pop,
    Apply,
    Drop,
    /// Open what the stash holds as a diff.
    Show,
}

/// "Merge / Delete / Rename Branch", "Remove Remote": act on the name picked from the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchOp {
    Merge,
    Rebase,
    OpenWorktree,
    Delete,
    Rename,
    RemoveRemote,
    // --- git-refs --- (listed and run in `workbench_refs.rs`)
    DeleteTag,
    DeleteRemoteTag,
    PushTag,
    CheckoutDetached,
    CreateFrom,
    DeleteRemoteBranch,
    SetUpstream,
    RenameRemote,
    SetRemoteUrl,
    RemoveWorktree,
    CompareBranch,
    CompareCommit,
}

/// Row in the branch picker.
#[derive(Clone, Debug)]
pub enum BranchChoice {
    Create,
    CreateFrom,
    Detached,
    Local(String),
    Remote(String),
}

/// The explorer's TIMELINE section: git history of the active file.
#[derive(Default)]
pub struct Timeline {
    /// Loaded state: (file path, HEAD). Reloads when it changes.
    pub key: Option<(String, Option<String>, u64)>,
    pub entries: Vec<git::LogEntry>,
    /// Local history copies (newest first) and a save counter (incremented on every save).
    pub local: Vec<crate::history::Entry>,
    pub rev: u64,
    pub loading: bool,
    pub error: Option<gpui::SharedString>,
    pub root: Option<String>,
    pub task: Option<gpui::Task<()>>,
}

/// Branches that get an entry of their own in a commit's menu (the rest are reached through Checkout to…).
const MAX_BRANCH_ENTRIES: usize = 3;

impl Workbench {
    /// Refresh TIMELINE in the background when the active file or HEAD changes (while visible).
    pub(super) fn sync_timeline(&mut self, cx: &mut Context<Self>) {
        use super::Panel;
        if !self.view_shown(Panel::Explorer) || !self.sections.is_open("timeline", true) {
            return;
        }
        let active_path = self
            .tabs
            .active
            .filter(|_| !self.tabs.diff_active && !self.tabs.large_active && !self.tabs.page_active)
            .and_then(|i| self.tabs.editors.get(i))
            .map(|e| e.read(cx).path.clone());
        let target = self.vcs.status.as_ref().and_then(|st| {
            let path = active_path.clone()?;
            let rel = path.strip_prefix(&format!("{}/", st.root.trim_end_matches('/')))?.to_string();
            Some((st.root.clone(), rel, st.head.clone()))
        });
        let key = active_path.clone().map(|p| (p, target.as_ref().and_then(|t| t.2.clone()), self.timeline.rev));
        if key == self.timeline.key {
            return;
        }
        self.timeline.key = key;
        self.timeline.error = None;
        // Local history: copies in the data folder (a small directory read).
        self.timeline.local = match (&self.persist.data_dir, &active_path) {
            (Some(data), Some(path)) => crate::history::list(&crate::history::dir_for(data, &self.history_host(), path)),
            _ => Vec::new(),
        };
        let Some((root, rel, _)) = target else {
            self.timeline.entries.clear();
            self.timeline.root = None;
            self.timeline.loading = false;
            self.timeline.task = None;
            return;
        };
        self.timeline.loading = true;
        self.timeline.root = Some(root.clone());
        let host = self.remote.host.clone();
        let limit = cx.global::<crate::settings::Settings>().timeline_limit;
        let task = cx.background_executor().spawn(async move { git::file_log(host.as_ref(), &root, &rel, limit) });
        // A new request drops the old one (the task is cancelled when dropped).
        self.timeline.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.timeline.loading = false;
                match result {
                    Ok(log) => this.timeline.entries = log,
                    Err(e) => {
                        this.timeline.entries.clear();
                        this.timeline.error = Some(first_line(&e).to_string().into());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Server name in the history copies' key (empty locally).
    pub(super) fn history_host(&self) -> String {
        match &self.remote.conn {
            super::Conn::Connected { alias } | super::Conn::Reconnecting { alias, .. } => alias.clone(),
            _ => String::new(),
        }
    }

    /// Show a local history copy next to the editor's current version.
    pub(super) fn open_local_history(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.timeline.local.get(ix).cloned() else { return };
        let Some(ed) = self.active_editor().cloned() else { return };
        let (name, current) = {
            let e = ed.read(cx);
            (e.name.to_string(), e.text_lines().join("\n"))
        };
        match crate::history::read(&entry) {
            Ok(old) => {
                let ago =
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64).saturating_sub(entry.at_ms) / 1000;
                self.open_compare(
                    crate::i18n::tf("{} (saved {}) ↔ editor", &[&name, &git::ago_phrase(&git::relative_time(ago as i64))]),
                    crate::i18n::t("Local history"),
                    &old,
                    &current,
                    window,
                    cx,
                );
            }
            Err(e) => {
                self.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not read the saved copy: {}", &[&e]).into()));
                cx.notify();
            }
        }
    }

    /// A commit in Timeline: open this file's change as a diff.
    pub(super) fn open_timeline_entry(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(entry)) = (self.timeline.root.clone(), self.timeline.entries.get(ix).cloned()) else { return };
        self.open_commit_diff(root, entry, window, cx);
    }

    #[cfg(test)]
    pub fn timeline_local_for_test(&self) -> usize {
        self.timeline.local.len()
    }

    #[cfg(test)]
    pub fn open_local_history_for_test(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_local_history(ix, window, cx);
    }

    #[cfg(test)]
    pub fn open_timeline_entry_for_test(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_timeline_entry(ix, window, cx);
    }

    #[cfg(test)]
    pub fn timeline_subjects(&self) -> Vec<String> {
        self.timeline.entries.iter().map(|e| e.subject.clone()).collect()
    }

    /// A git operation in the SCM panel (result and busy state show there).
    pub(super) fn with_scm(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::scm::ScmPanel, &mut Context<crate::scm::ScmPanel>)) {
        if self.repo_root(cx).is_none() {
            return;
        }
        self.chrome.panel = Some(super::Panel::Scm);
        self.scm.update(cx, f);
        cx.notify();
    }

    /// *Git: Add Co-author…*: the people who wrote this repository's recent commits; the one picked goes into the commit message
    /// as a `Co-authored-by` trailer.
    pub(super) fn show_coauthor_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        let host = self.remote.host.clone();
        let task = cx.background_executor().spawn(async move { git::coauthors(host.as_ref(), &root) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(list) if list.is_empty() => {
                    this.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("No one else has authored a commit in this repository yet.").into()));
                    cx.notify();
                }
                Ok(list) => {
                    let items = list.iter().map(|who| PickItem { label: who.clone().into(), detail: None, keys: None }).collect();
                    let picker = cx.new(|cx| {
                        Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Add a co-author to the commit message"), "", None, cx)
                    });
                    this.show_overlay(picker, OverlayKind::CoAuthors(list), window, cx);
                }
                Err(e) => {
                    this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not list the authors: {}", &[&first_line(&e)]).into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Stash picker (pop / apply / drop).
    pub(super) fn show_stash_picker(&mut self, op: StashOp, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        // The list and the pick belong to this repository, whatever is selected by the time a stash is picked.
        let repo = self.scm.read(cx).target(None).ok();
        let host = self.remote.host.clone();
        let task = cx.background_executor().spawn(async move { git::stash_list(host.as_ref(), &root) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(list) if list.is_empty() => {
                    this.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("There are no stashes.").into()));
                    cx.notify();
                }
                Ok(list) => {
                    let items = list.iter().map(|(r, m)| PickItem { label: m.clone().into(), detail: Some(r.clone().into()), keys: None }).collect();
                    let (refs, msgs) = list.into_iter().unzip();
                    let title = match op {
                        StashOp::Pop => crate::i18n::t("Pick a stash to pop"),
                        StashOp::Apply => crate::i18n::t("Pick a stash to apply"),
                        StashOp::Drop => crate::i18n::t("Pick a stash to drop"),
                        StashOp::Show => crate::i18n::t("Pick a stash to show"),
                    };
                    let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], title, "", None, cx));
                    this.show_overlay(picker, OverlayKind::Stashes { refs, msgs, op, repo }, window, cx);
                }
                Err(e) => {
                    this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not list stashes: {}", &[&first_line(&e)]).into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The active file's repository and its path relative to the repository.
    pub(super) fn active_in_repo(&mut self, cx: &mut Context<Self>) -> Option<(String, String)> {
        let root = self.repo_root(cx)?;
        let Some(path) = self.active_editor().map(|e| e.read(cx).path.clone()) else {
            self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("Open a file first.").into()));
            cx.notify();
            return None;
        };
        match path.strip_prefix(&format!("{}/", root.trim_end_matches('/'))) {
            Some(rel) => Some((root, rel.to_string())),
            None => {
                self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("This file is not in the repository.").into()));
                cx.notify();
                None
            }
        }
    }

    /// "Git: View File History": commits (including renames); the picked commit's change
    /// to this file opens side by side.
    pub(super) fn show_file_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, rel)) = self.active_in_repo(cx) else { return };
        let host = self.remote.host.clone();
        let (r, f) = (root.clone(), rel.clone());
        let task = cx.background_executor().spawn(async move { git::file_log(host.as_ref(), &r, &f, 300) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(log) if log.is_empty() => {
                    this.notify(NoticeSource::Git, Notice::Info(crate::i18n::tf("{} has no commits yet.", &[&crate::ui::file_name(&rel)]).into()));
                    cx.notify();
                }
                Ok(log) => {
                    let items = log
                        .iter()
                        .map(|e| PickItem {
                            label: e.subject.clone().into(),
                            detail: Some(format!("{} · {} · {}", e.short, e.author, e.when).into()),
                            keys: None,
                        })
                        .collect();
                    let title = crate::i18n::tf("History of {}", &[&crate::ui::file_name(&rel)]);
                    let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], &title, "", None, cx));
                    this.show_overlay(picker, OverlayKind::FileHistory { root, log }, window, cx);
                }
                Err(e) => {
                    this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not read the history: {}", &[&first_line(&e)]).into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// What the commit changed in the file: the parent's version ↔ the commit's.
    pub(super) fn open_commit_diff(&mut self, root: String, entry: git::LogEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.open_commit_diff_from(root, entry, None, window, cx);
    }

    /// `old_path`: the renamed file's name in the parent.
    pub(super) fn open_commit_diff_from(&mut self, root: String, entry: git::LogEntry, old_path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        let e = entry.clone();
        let task = cx.background_executor().spawn(async move {
            let h = host.as_ref();
            // The first commit has no parent, and an added or deleted file is missing on one side: that side is empty. A failure of
            // git is not: it would look like "file added".
            if git::parent_is_cut(h, &root, &e.hash)? {
                return Err(crate::i18n::t("This copy of the repository is a shallow clone and ends at this commit, so the file before it is not available.")
                    .to_string());
            }
            let old = git::show_checked(h, &root, &format!("{}^", e.hash), old_path.as_deref().unwrap_or(&e.path))?;
            let new = git::show_checked(h, &root, &e.hash, &e.path)?;
            Ok::<_, String>((old.unwrap_or_default(), new.unwrap_or_default()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                let (old, new) = match result {
                    Ok(sides) => sides,
                    Err(why) => {
                        this.notify_detailed(
                            NoticeSource::Git,
                            Notice::Error(crate::i18n::tf("Could not read {0} at {1}: {2}", &[&entry.path, &entry.short, &first_line(&why)]).into()),
                            why,
                        );
                        return cx.notify();
                    }
                };
                let label = format!("{} {} · {}", entry.short, entry.subject, entry.author);
                let view = cx.new(|cx| crate::diff::DiffView::new(entry.path.clone(), false, &old, &new, cx).with_label(label));
                window.focus(&view.focus_handle(cx));
                this.tabs.diff = Some(view);
                this.reveal_editor_area(window, cx);
                this.tabs.diff_active = true;
                this.tabs.page_active = false;
                this.tabs.large_active = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Commit picked in the graph: list the files it changed, open the picked one side by side.
    pub(super) fn show_commit_files(&mut self, commit: crate::graph::GraphCommit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        let host = self.remote.host.clone();
        let (r, h) = (root.clone(), commit.hash.clone());
        let task = cx.background_executor().spawn(async move { crate::graph::changed_files(host.as_ref(), &r, &h) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(files) if files.is_empty() => {
                    this.notify(NoticeSource::Git, Notice::Info(crate::i18n::tf("{} changed no files (merge or empty commit).", &[&commit.short]).into()));
                    cx.notify();
                }
                Ok(files) => this.show_changed_files(root, commit, files, window, cx),
                Err(e) => {
                    this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not read the commit: {}", &[&first_line(&e)]).into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The picker of a commit's files (a stash is a commit too); the picked file opens as a diff.
    pub(super) fn show_changed_files(
        &mut self,
        root: String,
        commit: crate::graph::GraphCommit,
        files: Vec<(char, String, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = files
            .iter()
            .map(|(status, path, old)| PickItem {
                label: crate::ui::file_name(path).to_string().into(),
                detail: Some(
                    match old {
                        Some(o) => format!("{status} · {o} → {path}"),
                        None => format!("{status} · {path}"),
                    }
                    .into(),
                ),
                keys: None,
            })
            .collect();
        let title = format!("{} {} — {}", commit.short, commit.subject, commit.author);
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], &title, "", None, cx));
        self.show_overlay(picker, OverlayKind::CommitFiles { root, commit, files }, window, cx);
    }

    /// "Git: Blame Line": who last changed the line under the cursor.
    pub(super) fn blame_line(&mut self, cx: &mut Context<Self>) {
        let Some((root, rel)) = self.active_in_repo(cx) else { return };
        let Some(ed) = self.active_editor().cloned() else { return };
        let (line, contents) = {
            let e = ed.read(cx);
            (e.cursor_position().0.saturating_sub(1), e.is_dirty().then(|| e.text_lines().join("\n")))
        };
        let host = self.remote.host.clone();
        let task = cx.background_executor().spawn(async move { git::blame_line(host.as_ref(), &root, &rel, line, contents) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.notify(
                    NoticeSource::Git,
                    match result {
                        Ok(b) if b.hash.chars().all(|c| c == '0') => Notice::Info(crate::i18n::tf("Line {}: not committed yet", &[&(line + 1)]).into()),
                        Ok(b) => Notice::Info(
                            crate::i18n::tf("Line {}: {} · {}, {} · {}", &[&(line + 1), &b.short, &b.author, &git::ago_phrase(&b.when), &b.subject]).into(),
                        ),
                        Err(e) => Notice::Error(crate::i18n::tf("Could not blame: {}", &[&first_line(&e)]).into()),
                    },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The "…" in the SCM header: the commonly used items from VS Code's menu.
    pub(super) fn open_scm_menu(&mut self, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use super::*;
        let entries: Vec<(&str, Box<dyn gpui::Action>, bool)> = vec![
            (crate::i18n::t("Open All Changes"), Box::new(OpenAllChanges), false),
            // Pull, Push, Fetch and Stash are git terms and stay as they are in every language.
            // --- git-sync ---
            (crate::i18n::t("Sync"), Box::new(GitSync), true),
            ("Pull", Box::new(GitPull), false),
            (crate::i18n::t("Pull (Rebase)"), Box::new(GitPullRebase), false),
            (crate::i18n::t("Pull from…"), Box::new(GitPullFrom), false),
            ("Push", Box::new(GitPush), false),
            (crate::i18n::t("Push to…"), Box::new(GitPushTo), false),
            ("Fetch", Box::new(GitFetch), false),
            (crate::i18n::t("Fetch (All Remotes)"), Box::new(GitFetchAll), false),
            (crate::i18n::t("Publish Branch"), Box::new(GitPublishBranch), false),
            (crate::i18n::t("Pull Automatically"), Box::new(GitToggleAutoPull), true),
            (crate::i18n::t("Checkout to…"), Box::new(GitCheckout), true),
            (crate::i18n::t("Create Branch…"), Box::new(GitCreateBranch), false),
            (crate::i18n::t("Commit (Amend)"), Box::new(GitCommitAmend), true),
            // --- git-sync ---
            (crate::i18n::t("Commit Signed Off"), Box::new(GitCommitSignedOff), false),
            (crate::i18n::t("Add Co-author…"), Box::new(GitAddCoAuthor), false),
            (crate::i18n::t("Commit (No Verify)"), Box::new(GitCommitNoVerify), false),
            (crate::i18n::t("Commit & Push"), Box::new(GitCommitAndPush), false),
            (crate::i18n::t("Commit & Sync"), Box::new(GitCommitAndSync), false),
            (crate::i18n::t("Undo Last Commit"), Box::new(GitUndoLastCommit), false),
            ("Stash", Box::new(GitStash), true),
            (crate::i18n::t("Stash (Include Untracked)"), Box::new(GitStashIncludeUntracked), false),
            // --- git-refs ---
            (crate::i18n::t("Stash Staged Changes"), Box::new(GitStashStaged), false),
            (crate::i18n::t("Stash with Name…"), Box::new(GitStashNamed), false),
            (crate::i18n::t("Show Stash…"), Box::new(GitShowStash), false),
            (crate::i18n::t("Pop Latest Stash"), Box::new(GitPopLatestStash), false),
            (crate::i18n::t("Pop Stash…"), Box::new(GitPopStash), false),
            (crate::i18n::t("Apply Stash…"), Box::new(GitApplyStash), false),
            (crate::i18n::t("Drop Stash…"), Box::new(GitDropStash), false),
            // --- git-refs ---
            (crate::i18n::t("Create Tag…"), Box::new(GitCreateTag), true),
            (crate::i18n::t("Delete Tag…"), Box::new(GitDeleteTag), false),
            (crate::i18n::t("Push Tags"), Box::new(GitPushTags), false),
            (crate::i18n::t("Stage All Changes"), Box::new(GitStageAll), true),
            (crate::i18n::t("Unstage All Changes"), Box::new(GitUnstageAll), false),
            (crate::i18n::t("Discard All Changes"), Box::new(GitDiscardAll), false),
            (crate::i18n::t("Show Git Output"), Box::new(ShowGitOutput), true),
        ];
        // "Pull Automatically" is checked while `git.autoPull` pulls at all (`open` or `always`).
        let auto_pull = cx.global::<crate::settings::Settings>().git_auto_pull != "off";
        let toggle = entries.iter().position(|e| e.1.as_any().is::<GitToggleAutoPull>());
        self.show_action_menu_checked(entries, |i| (Some(i) == toggle).then_some(auto_pull), position, window, cx);
    }

    /// The GRAPH section's "…" menu: how history is shown (checked), which commits are listed, then the history actions.
    pub(super) fn open_graph_menu(&mut self, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use super::*;
        use crate::graph::GraphView;
        use crate::menu::MenuItem;
        use crate::scm::GraphOption;
        let state = self.scm.read(cx).graph_menu_state(cx);
        let key = |a: &dyn gpui::Action| Command { label: String::new(), run: Run::Action(a.boxed_clone()) }.shortcut(cx);
        let mut items = Vec::new();
        let mut commands = Vec::new();
        let mut actions: Vec<Box<dyn gpui::Action>> = Vec::new();
        for view in GraphView::ALL {
            items.push(MenuItem::new(view.label()).checked(state.view == view));
            commands.push(MenuCmd::Graph(GraphOption::View(view)));
        }
        let toggles = [
            (crate::i18n::t("All Branches"), state.all_branches, GraphOption::AllBranches, true),
            (crate::i18n::t("Only My Commits"), state.only_mine, GraphOption::OnlyMine, state.has_identity),
            (crate::i18n::t("Hide Merge Commits"), state.hide_merges, GraphOption::HideMerges, true),
        ];
        for (i, (label, on, option, enabled)) in toggles.into_iter().enumerate() {
            let item = MenuItem::new(label).checked(on).enabled(enabled);
            items.push(if i == 0 { item.separator() } else { item });
            commands.push(MenuCmd::Graph(option));
        }
        items.push(MenuItem::new(crate::i18n::t("Search Commits")).checked(state.search_open).separator());
        commands.push(MenuCmd::Graph(GraphOption::Search));
        items.push(MenuItem::new(crate::i18n::t("Go to Current Commit")));
        commands.push(MenuCmd::Graph(GraphOption::GoToHead));
        // Pull, Push, Fetch and Sync are git terms and stay as they are in every language.
        let mut remote: Vec<(&str, Box<dyn gpui::Action>)> = Vec::new();
        if state.has_remote {
            remote.extend([
                (crate::i18n::t("Sync"), Box::new(GitSync) as Box<dyn gpui::Action>),
                ("Pull", Box::new(GitPull)),
                (crate::i18n::t("Pull (Rebase)"), Box::new(GitPullRebase)),
                ("Push", Box::new(GitPush)),
                (crate::i18n::t("Fetch (All Remotes)"), Box::new(GitFetchAll)),
                (crate::i18n::t("Push Tags"), Box::new(GitPushTags)),
            ]);
        }
        remote.extend([
            (crate::i18n::t("Checkout to…"), Box::new(GitCheckout) as Box<dyn gpui::Action>),
            (crate::i18n::t("Create Branch…"), Box::new(GitCreateBranch)),
            (crate::i18n::t("Create Tag…"), Box::new(GitCreateTag)),
        ]);
        for (i, (label, action)) in remote.into_iter().enumerate() {
            let item = MenuItem::new(label).shortcut(key(action.as_ref()));
            items.push(if i == 0 { item.separator() } else { item });
            commands.push(MenuCmd::Dispatch(actions.len()));
            actions.push(action);
        }
        items.push(MenuItem::new(crate::i18n::t("Reload history")).separator());
        commands.push(MenuCmd::Graph(GraphOption::Reload));
        let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
        self.show_menu(items, commands, actions, target, position, window, cx);
    }

    /// Right-click on a commit in the graph: copy, files, open branch/tag, cherry-pick, revert, reset.
    /// Right click on a changed file in Source Control: the actions that do not depend on the tree being open.
    pub(super) fn open_scm_file_menu(&mut self, rel: &str, staged: bool, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use super::{MenuCmd, MenuTarget};
        use crate::menu::MenuItem;
        use crate::scm::FileAction;
        let Some(root) = self.vcs.scm_root.clone().or_else(|| self.root(cx)) else { return };
        let Some(change) = self.git_status().and_then(|s| s.changes.iter().find(|c| c.path == rel).cloned()) else { return };
        let command = MenuCmd::ScmFile;
        let mut rows = vec![
            (MenuItem::new(crate::i18n::t("Open Changes")), command(FileAction::Diff(staged))),
            (
                MenuItem::new(crate::i18n::t("Open File"))
                    .enabled(change.unstaged != Some(git::Mark::Deleted) && (change.staged != Some(git::Mark::Deleted) || change.unstaged.is_some())),
                command(FileAction::Open),
            ),
        ];
        if staged && change.staged.is_some() {
            rows.push((MenuItem::new(crate::i18n::t("Unstage")).separator(), command(FileAction::Unstage)));
        } else if !staged && change.unstaged.is_some() {
            let conflict = change.unstaged == Some(git::Mark::Conflict);
            rows.push((
                MenuItem::new(if conflict { crate::i18n::t("Mark as resolved (stage)") } else { crate::i18n::t("Stage") }).separator(),
                command(FileAction::Stage),
            ));
            if !conflict {
                rows.push((MenuItem::new(crate::i18n::t("Discard changes")), command(FileAction::Discard)));
            }
        }
        rows.extend([
            (MenuItem::new(crate::i18n::t("Copy Path")).separator(), MenuCmd::CopyPath),
            (MenuItem::new(crate::i18n::t("Copy Relative Path")), MenuCmd::CopyRelativePath),
        ]);
        if change.unstaged == Some(git::Mark::Untracked) {
            rows.push((MenuItem::new(crate::i18n::t("Add to .gitignore")).separator(), MenuCmd::GitIgnore));
        }
        let (items, commands): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let target = MenuTarget { path: crate::ui::join(&root, rel), is_dir: false, tab: None };
        self.show_menu(items, commands, Vec::new(), target, position, window, cx);
    }

    pub(super) fn run_scm_file_action(&mut self, action: crate::scm::FileAction, absolute: String, window: &mut Window, cx: &mut Context<Self>) {
        use crate::scm::FileAction;
        let Some(status) = self.git_status() else { return };
        let Some(rel) = absolute.strip_prefix(&format!("{}/", status.root.trim_end_matches('/'))).map(str::to_owned) else { return };
        let Some(change) = status.changes.iter().find(|c| c.path == rel) else { return };
        match action {
            FileAction::Open => self.open_file(crate::ui::join(&status.root, &rel), window, cx),
            FileAction::Diff(staged) => self.open_diff(rel, staged, window, cx),
            FileAction::Stage if change.unstaged.is_some() => self.scm.update(cx, |s, cx| s.stage(vec![rel], cx)),
            FileAction::Unstage if change.staged.is_some() => self.scm.update(cx, |s, cx| s.unstage(vec![rel], cx)),
            FileAction::Discard if change.unstaged.is_some() && change.unstaged != Some(git::Mark::Conflict) => {
                self.scm.update(cx, |s, cx| s.confirm_discard(vec![change.clone()], window, cx));
            }
            _ => {}
        }
    }

    pub(super) fn open_commit_menu(
        &mut self,
        commit: crate::graph::GraphCommit,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Every action of this menu runs in the repository whose history it was opened on.
        self.vcs.menu_repo = self.scm.read(cx).history_target();
        use super::{MenuCmd, MenuTarget};
        use crate::graph::ResetMode;
        use crate::menu::MenuItem;
        let run = self.scm.read(cx).range_run();
        let squash = (run.len() >= 2 && run.contains(&commit.hash))
            .then(|| (MenuItem::new(&crate::i18n::tn("Squash {} Commit…", "Squash {} Commits…", run.len(), &[])), MenuCmd::CommitSquash));
        let mut rows: Vec<(MenuItem, MenuCmd)> = vec![
            (MenuItem::new(crate::i18n::t("Copy Commit Hash")), MenuCmd::CopyHash),
            (MenuItem::new(crate::i18n::t("Copy Message")), MenuCmd::CopySubject),
            (MenuItem::new(crate::i18n::t("Show Changed Files…")), MenuCmd::CommitFiles),
            (MenuItem::new(crate::i18n::t("Create Branch Here…")).separator(), MenuCmd::CommitBranch),
            (MenuItem::new(crate::i18n::t("Create Tag Here…")), MenuCmd::CommitTag),
            (MenuItem::new(crate::i18n::t("Checkout (Detached)")), MenuCmd::CommitCheckout),
            (MenuItem::new(crate::i18n::t("Cherry-pick")).separator(), MenuCmd::CommitCherryPick),
            (MenuItem::new(crate::i18n::t("Revert")), MenuCmd::CommitRevert),
            (MenuItem::new(crate::i18n::t("Reset Soft to Here")).separator(), MenuCmd::CommitReset(ResetMode::Soft)),
            (MenuItem::new(crate::i18n::t("Reset Mixed to Here")), MenuCmd::CommitReset(ResetMode::Mixed)),
            (MenuItem::new(crate::i18n::t("Reset Hard to Here…")), MenuCmd::CommitReset(ResetMode::Hard)),
            (MenuItem::new(crate::i18n::t("Move Commit Up")).separator(), MenuCmd::CommitMove { down: false }),
            (MenuItem::new(crate::i18n::t("Move Commit Down")), MenuCmd::CommitMove { down: true }),
            (MenuItem::new(crate::i18n::t("Reword…")), MenuCmd::CommitReword),
            (MenuItem::new(crate::i18n::t("Commit Staged as Fixup")), MenuCmd::CommitFixup),
            (MenuItem::new(crate::i18n::t("Autosquash Fixup Commits")), MenuCmd::CommitAutosquash),
        ];
        rows.extend(squash);
        // A branch that points here is one entry away: the detached checkout is the only one without a branch to go to.
        let branches = crate::scm::switchable_branches(&commit);
        let at = rows.iter().position(|(_, cmd)| matches!(cmd, MenuCmd::CommitCheckout)).map_or(rows.len(), |i| i + 1);
        for (i, name) in branches.iter().enumerate().take(MAX_BRANCH_ENTRIES) {
            rows.insert(at + i, (MenuItem::new(&crate::i18n::tf("Checkout {}", &[name])), MenuCmd::CommitCheckoutBranch(i as u8)));
        }
        let (items, commands): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let target = MenuTarget { path: commit.hash, is_dir: false, tab: None };
        self.show_menu(items, commands, Vec::new(), target, position, window, cx);
    }

    /// Right click on a worktree row: open it here, copy or reveal its folder, remove it.
    pub(super) fn open_worktree_menu(&mut self, menu: crate::scm::WorktreeMenu, window: &mut Window, cx: &mut Context<Self>) {
        use super::{MenuCmd, MenuTarget};
        use crate::menu::MenuItem;
        let mut rows: Vec<(MenuItem, MenuCmd)> = Vec::new();
        if menu.can_open {
            rows.push((MenuItem::new(crate::i18n::t("Open Worktree")), MenuCmd::WorktreeOpen));
        }
        rows.push((MenuItem::new(crate::i18n::t("Copy Path")).separator(), MenuCmd::CopyPath));
        if !self.remote.host.is_remote() {
            rows.push((MenuItem::new(crate::i18n::t("Reveal in Finder")), MenuCmd::Reveal));
        }
        if menu.can_remove {
            rows.push((MenuItem::new(crate::i18n::t("Remove Worktree…")).separator(), MenuCmd::WorktreeRemove));
        }
        let (items, commands): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let target = MenuTarget { path: menu.path, is_dir: true, tab: None };
        self.show_menu(items, commands, Vec::new(), target, menu.position, window, cx);
    }

    /// Open a file of the commit in a diff tab (compared with its parent).
    pub(super) fn open_commit_file(&mut self, commit: crate::graph::GraphCommit, file: crate::graph::FileChange, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        let entry =
            git::LogEntry { hash: commit.hash, short: commit.short, author: commit.author, when: commit.when, subject: commit.subject, path: file.path };
        self.open_commit_diff_from(root, entry, file.old, window, cx);
    }

    /// An action pinned to a repository when its picker or input opened is confirmed: it goes ahead only while that
    /// repository is still the one Source Control acts on (same path, same identity). Otherwise it says so and does
    /// nothing, rather than running in the repository selected since.
    pub(super) fn repo_unchanged(&mut self, pinned: &Option<crate::scm::Target>, cx: &mut Context<Self>) -> bool {
        let current = self.scm.read(cx).target(None).ok();
        let same = pinned.is_some() && *pinned == current;
        if !same {
            self.notify(NoticeSource::Git, Notice::Error(crate::i18n::t("Repository changed while the operation was pending.").into()));
            cx.notify();
        }
        same
    }

    pub(super) fn repo_root(&mut self, cx: &mut Context<Self>) -> Option<String> {
        match self.git_status() {
            Some(st) => Some(st.root.clone()),
            None => {
                self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("This folder is not a git repository.").into()));
                cx.notify();
                None
            }
        }
    }

    /// Branch in the status bar or "Git: Checkout to…": list the branches.
    pub(super) fn show_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        let repo = self.scm.read(cx).target(None).ok();
        let host = self.remote.host.clone();
        let source_host = host.clone();
        let r = root.clone();
        let task = cx.background_executor().spawn(async move { git::branch_infos(host.as_ref(), &r) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if !this.git_context_matches(&source_host, &root) {
                    return;
                }
                let infos = match result {
                    Ok(b) => b,
                    Err(e) => {
                        this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not list branches: {}", &[&e]).into()));
                        cx.notify();
                        return;
                    }
                };
                let (local, remote): (Vec<_>, Vec<_>) = infos.into_iter().partition(|b| !b.remote);
                // Remote branches that have a local tracking branch are not listed again.
                let remote: Vec<_> = remote.into_iter().filter(|r| !local.iter().any(|l| r.name.split_once('/').is_some_and(|(_, b)| b == l.name))).collect();
                let mut choices = vec![BranchChoice::Create, BranchChoice::CreateFrom, BranchChoice::Detached];
                let mut items = vec![
                    PickItem { label: crate::i18n::t("+ Create new branch…").into(), detail: None, keys: None },
                    PickItem { label: crate::i18n::t("+ Create new branch from…").into(), detail: None, keys: None },
                    PickItem { label: crate::i18n::t("Check out detached…").into(), detail: None, keys: None },
                ];
                for b in local {
                    items.push(PickItem { label: b.name.clone().into(), detail: Some(super::refs_glue::branch_detail(&b).into()), keys: None });
                    choices.push(BranchChoice::Local(b.name));
                }
                for b in remote {
                    items.push(PickItem { label: b.name.clone().into(), detail: Some(super::refs_glue::branch_detail(&b).into()), keys: None });
                    choices.push(BranchChoice::Remote(b.name));
                }
                let picker =
                    cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Select a branch to check out"), "", None, cx));
                this.show_overlay(picker, OverlayKind::Branches { host: source_host, root, choices, repo }, window, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn pick_branch(&mut self, root: String, choice: BranchChoice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            BranchChoice::Create => self.start_create_branch(root, window, cx),
            BranchChoice::CreateFrom => self.show_branch_op_picker(BranchOp::CreateFrom, window, cx),
            BranchChoice::Detached => self.show_branch_op_picker(BranchOp::CheckoutDetached, window, cx),
            BranchChoice::Local(b) => self.git_checkout(root, b, false, false, window, cx),
            BranchChoice::Remote(b) => self.git_checkout(root, b, true, false, window, cx),
        }
    }

    pub(super) fn start_create_branch(&mut self, root: String, window: &mut Window, cx: &mut Context<Self>) {
        self.show_input(
            InputPurpose::CreateBranch { root },
            crate::i18n::t("Create branch"),
            crate::i18n::t("Name of the new branch (from the current one)"),
            "",
            window,
            cx,
        );
    }

    pub(super) fn create_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.repo_root(cx) {
            self.start_create_branch(root, window, cx);
        }
    }

    pub(super) fn git_checkout(&mut self, root: String, branch: String, remote: bool, create: bool, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        let source_host = host.clone();
        let source_root = root.clone();
        let b = branch.clone();
        let task = cx.background_executor().spawn(async move { git::checkout(host.as_ref(), &root, &b, remote, create) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if !this.git_context_matches(&source_host, &source_root) {
                    return;
                }
                match result {
                    // Changes in the way: offer to put them in a stash and switch.
                    Err(e) if git::is_checkout_blocked(&e) && !create => this.confirm_stash_and_switch(source_root, branch, remote, window, cx),
                    Err(e) => {
                        this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not switch to {0}: {1}", &[&branch, &first_line(&e)]).into()))
                    }
                    Ok(()) => this.notify(NoticeSource::Git, Notice::Info(crate::i18n::tf("Switched to {}", &[&branch]).into())),
                }
                this.refresh_git(0, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The switch was refused because of local changes: stash them (untracked files too) and switch, on request. Nothing is
    /// applied on the other branch by itself: the stash stays until the user pops it.
    fn confirm_stash_and_switch(&mut self, root: String, branch: String, remote: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_git(
            window,
            &crate::i18n::tf("Stash your changes and switch to {}?", &[&branch]),
            crate::i18n::t("Your uncommitted changes would be overwritten by the switch. They go into a stash first; Git: Pop Latest Stash brings them back."),
            crate::i18n::t("Stash & Switch"),
            cx,
            move |this, cx| {
                this.git_task(&crate::i18n::tf("Switching to {}…", &[&branch]), cx, move |h| {
                    let options =
                        git::StashOptions { untracked: true, message: Some(crate::i18n::tf("Before switching to {}", &[&branch])), ..Default::default() };
                    git::stash_push(h, &root, &options)?;
                    git::checkout(h, &root, &branch, remote, false)
                        .map_err(|e| crate::i18n::tf("Your changes are in the stash, but the switch failed: {}", &[&first_line(&e)]))?;
                    Ok(crate::i18n::tf("Switched to {}. Your changes are in the stash: Git: Pop Latest Stash brings them back.", &[&branch]))
                });
            },
        );
    }

    /// Delayed Git UI must still belong to the host and repository that produced it.
    pub(super) fn git_context_matches(&self, host: &std::sync::Arc<dyn host::Host>, root: &str) -> bool {
        std::sync::Arc::ptr_eq(&self.remote.host, host) && self.git_status().is_some_and(|status| status.root == root)
    }

    /// Ask for a branch or remote name (list depends on `op`), then run the operation.
    pub(super) fn show_branch_op_picker(&mut self, op: BranchOp, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        let current = self.git_status().and_then(|s| s.branch.clone());
        let host = self.remote.host.clone();
        let source_host = host.clone();
        let r = root.clone();
        let task = cx.background_executor().spawn(async move {
            match op {
                BranchOp::RemoveRemote => git::remotes(host.as_ref(), &r).map(|v| v.into_iter().map(|(n, u)| (n, Some(u))).collect::<Vec<_>>()),
                BranchOp::OpenWorktree => git::worktrees(host.as_ref(), &r),
                // --- git-refs ---
                op if op.is_ref_op() => super::refs_glue::list_for(op, host.as_ref(), &r),
                _ => git::branches(host.as_ref(), &r).map(|(l, _)| l.into_iter().map(|n| (n, None)).collect()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if !this.git_context_matches(&source_host, &root) {
                    return;
                }
                let entries = match result {
                    Ok(v) => v,
                    Err(e) => {
                        this.notify(NoticeSource::Git, Notice::Error(crate::i18n::tf("Could not list: {}", &[&first_line(&e)]).into()));
                        cx.notify();
                        return;
                    }
                };
                // Merge and delete don't apply to the current branch.
                let entries: Vec<(String, Option<String>)> = entries
                    .into_iter()
                    .filter(|(n, _)| !(matches!(op, BranchOp::Merge | BranchOp::Rebase | BranchOp::Delete) && current.as_deref() == Some(n.as_str())))
                    .collect();
                if entries.is_empty() {
                    this.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("Nothing to choose from.").into()));
                    cx.notify();
                    return;
                }
                let title = match op {
                    BranchOp::Merge => crate::i18n::tf("Merge into {}", &[&current.as_deref().unwrap_or("HEAD")]),
                    BranchOp::Rebase => crate::i18n::tf("Rebase {} onto…", &[&current.as_deref().unwrap_or("HEAD")]),
                    BranchOp::OpenWorktree => crate::i18n::t("Open which worktree?").into(),
                    BranchOp::Delete => crate::i18n::t("Delete which branch?").into(),
                    BranchOp::Rename => crate::i18n::t("Rename which branch?").into(),
                    BranchOp::RemoveRemote => crate::i18n::t("Remove which remote?").into(),
                    // --- git-refs ---
                    op => super::refs_glue::title_for(op),
                };
                let items = entries
                    .iter()
                    .map(|(n, d)| PickItem { label: super::refs_glue::label_for(op, n).to_string().into(), detail: d.clone().map(Into::into), keys: None })
                    .collect();
                let names = entries.into_iter().map(|(n, _)| n).collect();
                let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], &title, "", None, cx));
                this.show_overlay(picker, OverlayKind::BranchOp { host: source_host, root, op, names }, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Operate on the picked name. Irreversible ones ask a local confirm sheet first.
    pub(super) fn run_branch_op(&mut self, root: String, op: BranchOp, name: String, window: &mut Window, cx: &mut Context<Self>) {
        match op {
            BranchOp::Rename => {
                let initial = name.clone();
                self.show_input(
                    InputPurpose::RenameBranch { root, old: name },
                    crate::i18n::t("Rename branch"),
                    crate::i18n::t("New branch name"),
                    &initial,
                    window,
                    cx,
                );
            }
            BranchOp::Merge => {
                let into = self.git_status().and_then(|s| s.branch.clone()).unwrap_or_else(|| "HEAD".into());
                self.confirm_git(
                    window,
                    &crate::i18n::tf("Merge {} into {}?", &[&name, &into]),
                    crate::i18n::t("A merge commit is created unless it can fast-forward. Conflicts are resolved in Source Control."),
                    crate::i18n::t("Merge"),
                    cx,
                    move |this, cx| {
                        this.git_task(&crate::i18n::tf("Merging {}…", &[&name]), cx, move |h| match git::merge_with_reused(h, &root, &name) {
                            Ok((false, _)) => Ok(crate::i18n::tf("Merged {}", &[&name])),
                            Ok((true, reused)) => {
                                let stopped = crate::i18n::tf("Merge of {} has conflicts: resolve them in Source Control (or Git: Abort Merge)", &[&name]);
                                Ok(git::reused_note(&reused).map_or_else(|| stopped.clone(), |note| format!("{stopped}. {note}")))
                            }
                            Err(e) => Err(e),
                        });
                    },
                );
            }
            BranchOp::Rebase => {
                let cur = self.git_status().and_then(|s| s.branch.clone()).unwrap_or_else(|| "HEAD".into());
                self.confirm_git(window, &crate::i18n::tf("Rebase {} onto {}?", &[&cur, &name]), crate::i18n::t("Your commits on this branch are rewritten on top of it (their hashes change). Conflicts stop the rebase; resolve them and use Git: Continue Rebase, or Git: Abort Rebase."), crate::i18n::t("Rebase"), cx, move |this, cx| {
                    this.git_task(&crate::i18n::tf("Rebasing onto {}…", &[&name]), cx, move |h| match git::rebase_with_reused(h, &root, &name) {
                        Ok((false, _)) => Ok(crate::i18n::tf("Rebased onto {}", &[&name])),
                        Ok((true, reused)) => {
                            let stopped = crate::i18n::t("Rebase stopped on conflicts: resolve them, then Git: Continue Rebase (or Abort Rebase)");
                            Ok(git::reused_note(&reused).map_or_else(|| stopped.to_string(), |note| format!("{stopped}. {note}")))
                        }
                        Err(e) => Err(e),
                    });
                });
            }
            BranchOp::OpenWorktree => self.open_path(&name, window, cx),
            BranchOp::Delete => {
                // First count how many commits remain only on this branch, so the confirm text can say it.
                let host = self.remote.host.clone();
                let source_host = host.clone();
                let (r, n) = (root.clone(), name.clone());
                let task = cx.background_executor().spawn(async move { git::unmerged_commits(host.as_ref(), &r, &n) });
                cx.spawn_in(window, async move |this, cx| {
                    let unmerged = task.await;
                    this.update_in(cx, |this, window, cx| {
                        if !this.git_context_matches(&source_host, &root) {
                            return;
                        }
                        let lost = match unmerged {
                            Ok(lost) => lost,
                            // Without the count nobody knows what would be lost.
                            Err(e) => {
                                let why = crate::i18n::tf("Could not tell whether {0} is merged: {1}", &[&name, &first_line(&e)]);
                                this.notify(NoticeSource::App, Notice::Error(why.into()));
                                cx.notify();
                                return;
                            }
                        };
                        let detail = match lost {
                            0 => crate::i18n::t("The branch is fully merged into the current branch.").to_string(),
                            n => crate::i18n::tf(
                                "{0} commit{1} only exist on this branch and will be lost (the reflog keeps them for a while).",
                                &[&n, &if n == 1 { "" } else { "s" }],
                            ),
                        };
                        this.confirm_git(window, &crate::i18n::tf("Delete branch {}?", &[&name]), &detail, crate::i18n::t("Delete"), cx, move |this, cx| {
                            this.git_task(&crate::i18n::tf("Deleting {}…", &[&name]), cx, move |h| {
                                git::delete_branch(h, &root, &name, lost).map(|_| crate::i18n::tf("Deleted {}", &[&name]))
                            });
                        });
                    })
                    .ok();
                })
                .detach();
            }
            BranchOp::RemoveRemote => {
                self.confirm_git(
                    window,
                    &crate::i18n::tf("Remove remote {}?", &[&name]),
                    crate::i18n::t("Only the connection is removed; the remote repository itself is untouched."),
                    crate::i18n::t("Remove"),
                    cx,
                    move |this, cx| {
                        this.git_task(&crate::i18n::tf("Removing {}…", &[&name]), cx, move |h| {
                            git::remove_remote(h, &root, &name).map(|_| crate::i18n::tf("Removed remote {}", &[&name]))
                        });
                    },
                );
            }
            // --- git-refs ---
            op => self.run_ref_op(root, op, name, window, cx),
        }
    }

    /// A Git confirmation is valid only for the repository and host named when it opened.
    pub(super) fn confirm_git(
        &mut self,
        window: &mut Window,
        title: &str,
        detail: &str,
        verb: &str,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(root) = self.git_status().map(|status| status.root.clone()) else { return };
        let host = self.remote.host.clone();
        self.confirm(window, title, detail, verb, cx, move |this, cx| {
            if this.git_context_matches(&host, &root) {
                then(this, cx);
            }
        });
    }

    /// Local confirm sheet; `then` runs if anything but "Cancel" is picked.
    pub(super) fn confirm(
        &mut self,
        window: &mut Window,
        title: &str,
        detail: &str,
        verb: &str,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        // Callers already pass title, detail and button in the UI language.
        let answer = crate::questions::git(title, detail, verb).ask(window, cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Some(0) {
                this.update(cx, |this, cx| then(this, cx)).ok();
            }
        })
        .detach();
    }

    /// Git operation in the background; the result goes to a notification, state is refreshed.
    pub(super) fn git_task(&mut self, working: &str, cx: &mut Context<Self>, f: impl FnOnce(&dyn host::Host) -> Result<String, String> + Send + 'static) {
        self.git_task_then(working, cx, f, |_, _| {});
    }

    /// `git_task`, then `after` runs with the outcome already shown (e.g. to reload the stash list).
    pub(super) fn git_task_then(
        &mut self,
        working: &str,
        cx: &mut Context<Self>,
        f: impl FnOnce(&dyn host::Host) -> Result<String, String> + Send + 'static,
        after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        // A sync rewrites the working tree: a checkout or a stash waits for it instead of racing it.
        if self.vcs.sync.running == Some(super::sync_glue::Running::Sync) {
            self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("A sync is running: try again when it is done.").into()));
            cx.notify();
            return;
        }
        self.notify(NoticeSource::Git, Notice::Info(working.to_string().into()));
        cx.notify();
        self.vcs.sync.local_ops += 1;
        let host = self.remote.host.clone();
        let source_host = host.clone();
        let source_root = self.git_status().map(|status| status.root.clone());
        let task = cx.background_executor().spawn(async move { f(host.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.vcs.sync.local_ops = this.vcs.sync.local_ops.saturating_sub(1);
                if !std::sync::Arc::ptr_eq(&this.remote.host, &source_host) || this.git_status().map(|status| status.root.clone()) != source_root {
                    return;
                }
                match result {
                    Ok(m) => this.notify(NoticeSource::Git, Notice::Info(m.into())),
                    Err(e) => this.notify(NoticeSource::Git, Notice::Error(first_line(&e).to_string().into())),
                }
                this.refresh_git(0, cx);
                after(this, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Git: Initialize Repository": `git init` in the folder that is open, when it is not a repository yet.
    pub(super) fn git_init(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.all_roots(cx).into_iter().next() else {
            self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("Open a folder first.").into()));
            cx.notify();
            return;
        };
        if self.git_status().is_some() {
            self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("This folder is already a git repository.").into()));
            cx.notify();
            return;
        }
        self.git_task(crate::i18n::t("Initializing repository…"), cx, move |h| {
            git::init(h, &root).map(|_| crate::i18n::t("Initialized an empty Git repository").to_string())
        });
    }

    pub(super) fn git_abort_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        self.confirm_git(
            window,
            crate::i18n::t("Abort the merge?"),
            crate::i18n::t("Everything resolved so far in this merge is discarded."),
            crate::i18n::t("Abort Merge"),
            cx,
            move |this, cx| {
                this.git_task(crate::i18n::t("Aborting merge…"), cx, move |h| {
                    git::merge_abort(h, &root).map(|_| crate::i18n::t("Merge aborted").to_string())
                });
            },
        );
    }

    /// The cherry-pick or revert the repository is waiting in, if it is in one.
    fn waiting_sequencer(&mut self, cx: &mut Context<Self>) -> Option<(String, git::Sequencer)> {
        let root = self.repo_root(cx)?;
        let which = match self.git_status().map(|s| s.op) {
            Some(crate::repos::OpState::CherryPicking) => git::Sequencer::CherryPick,
            Some(crate::repos::OpState::Reverting) => git::Sequencer::Revert,
            _ => {
                self.notify(NoticeSource::Git, Notice::Info(crate::i18n::t("No cherry-pick or revert is in progress.").into()));
                cx.notify();
                return None;
            }
        };
        Some((root, which))
    }

    /// *Continue* once its conflicts are resolved and staged: the commit is made with the message the operation had.
    pub(super) fn git_continue_sequencer(&mut self, cx: &mut Context<Self>) {
        let Some((root, which)) = self.waiting_sequencer(cx) else { return };
        let done = if which == git::Sequencer::CherryPick { crate::i18n::t("Cherry-pick finished") } else { crate::i18n::t("Revert finished") };
        self.git_task(crate::i18n::t("Continuing…"), cx, move |h| git::sequencer(h, &root, which, git::Step::Continue).map(|_| done.to_string()));
    }

    pub(super) fn git_abort_sequencer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, which)) = self.waiting_sequencer(cx) else { return };
        let (title, done) = match which {
            git::Sequencer::CherryPick => (crate::i18n::t("Abort the cherry-pick?"), crate::i18n::t("Cherry-pick aborted")),
            git::Sequencer::Revert => (crate::i18n::t("Abort the revert?"), crate::i18n::t("Revert aborted")),
        };
        self.confirm_git(
            window,
            title,
            crate::i18n::t("Everything resolved so far is discarded and the files go back to how they were."),
            crate::i18n::t("Abort"),
            cx,
            move |this, cx| {
                this.git_task(crate::i18n::t("Aborting…"), cx, move |h| git::sequencer(h, &root, which, git::Step::Abort).map(|_| done.to_string()));
            },
        );
    }

    pub(super) fn git_continue_rebase(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        self.git_task(crate::i18n::t("Continuing rebase…"), cx, move |h| match git::rebase_continue(h, &root) {
            Ok(false) => Ok(crate::i18n::t("Rebase finished").to_string()),
            Ok(true) => Ok(crate::i18n::t("Rebase stopped again on conflicts: resolve and stage them, then Git: Continue Rebase").to_string()),
            Err(e) => Err(e),
        });
    }

    pub(super) fn git_abort_rebase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root(cx) else { return };
        self.confirm_git(
            window,
            crate::i18n::t("Abort the rebase?"),
            crate::i18n::t("The branch goes back to how it was before the rebase started."),
            crate::i18n::t("Abort Rebase"),
            cx,
            move |this, cx| {
                this.git_task(crate::i18n::t("Aborting rebase…"), cx, move |h| {
                    git::rebase_abort(h, &root).map(|_| crate::i18n::t("Rebase aborted").to_string())
                });
            },
        );
    }

    pub(super) fn git_add_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.repo_root(cx) {
            self.show_input(
                InputPurpose::AddWorktree { root },
                crate::i18n::t("Add worktree"),
                crate::i18n::t("path branch (new branch is created if it does not exist)"),
                "",
                window,
                cx,
            );
        }
    }

    pub(super) fn git_add_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.repo_root(cx) {
            self.show_input(
                InputPurpose::AddRemote { root },
                crate::i18n::t("Add remote"),
                crate::i18n::t("name url (e.g. origin https://host/repo.git)"),
                "",
                window,
                cx,
            );
        }
    }

    pub(super) fn git_create_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo_root(cx).is_some() {
            self.show_input(
                InputPurpose::CommitTag { hash: "HEAD".into(), repo: self.scm.read(cx).target(None).ok() },
                crate::i18n::t("Create tag"),
                crate::i18n::t("Tag name, then an optional message for an annotated tag (at HEAD)"),
                "",
                window,
                cx,
            );
        }
    }
}

/// What to show of a git failure: the explanation when the cause is a usual one, otherwise the line that says what went wrong.
/// Git opens its fetch and push output with "From <url>" / "To <url>", so the first line after those is used.
pub(super) fn first_line(e: &str) -> String {
    git::explain(e).unwrap_or_else(|| headline(e).to_string())
}

fn headline(e: &str) -> &str {
    let mut lines = e.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.clone().next();
    lines.find(|l| !l.starts_with("From ") && !l.starts_with("To ")).or(first).unwrap_or(e.trim())
}

#[cfg(test)]
mod first_line_tests {
    use super::first_line;

    #[test]
    fn a_failure_headline_skips_the_from_and_to_lines_of_git() {
        let clobber = "From https://github.com/x/y\n ! [rejected] v1 -> v1  (would clobber existing tag)";
        assert_eq!(first_line(clobber), "! [rejected] v1 -> v1  (would clobber existing tag)");
        // A cause that is not recognized stays git's own line.
        assert_eq!(
            first_line("To github.com:x/y.git\n ! [remote rejected] main -> main (pre-receive hook declined)"),
            "! [remote rejected] main -> main (pre-receive hook declined)"
        );
        assert!(
            first_line("To github.com:x/y.git\n ! [remote rejected] main -> main (protected branch hook declined)")
                .starts_with("The server protects this branch"),
            "a protected branch says so"
        );
        assert!(
            first_line("To github.com:x/y.git\n ! [rejected] main -> main (fetch first)").starts_with("The remote has commits you do not have"),
            "a known cause is explained"
        );
        assert_eq!(first_line("remote: Permission denied\nfatal: unable to access"), "remote: Permission denied", "a remote's own words stay");
        assert_eq!(first_line("fatal: not a git repository"), "fatal: not a git repository");
        assert_eq!(first_line("From https://x/y"), "From https://x/y", "nothing else to show: the line itself");
        assert_eq!(first_line(""), "");
    }
}

#[cfg(test)]
#[path = "workbench_git_context_tests.rs"]
mod context_tests;
