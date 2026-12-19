//! Sync Changes through the workbench: the button's states, the confirmation, the guard against two syncs at once, pull
//! conflicts, commit variants, post-commit commands and the background fetch. The remote is a real bare repository.

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::qa_integration_tests::{git_in, repo_with_remote, setup_with, wait_ticking};
use crate::qa_workbench_tests::open;
use crate::settings::Settings;
use crate::workbench::Workbench;

/// `settings` over the defaults, with the confirmation off unless a test is about it.
fn quiet() -> Settings {
    Settings { git_confirm_sync: false, git_autofetch: false, ..Settings::default() }
}

struct Fixture {
    dir: PathBuf,
    bare: PathBuf,
    other: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let (dir, bare, other) = repo_with_remote(name);
        let dir = crate::ui::canonical_for_test(dir);
        Fixture { dir, bare, other }
    }

    /// Someone else commits `file` and pushes.
    fn push_elsewhere(&self, file: &str, text: &str) {
        git_in(&self.other, &["pull", "-q", "--rebase"]);
        std::fs::write(self.other.join(file), text).unwrap();
        git_in(&self.other, &["add", "-A"]);
        git_in(&self.other, &["commit", "-q", "-m", &format!("remote {file}")]);
        git_in(&self.other, &["push", "-q"]);
    }

    fn commit_here(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join(file), text).unwrap();
        git_in(&self.dir, &["add", "-A"]);
        git_in(&self.dir, &["commit", "-q", "-m", &format!("local {file}")]);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for p in [&self.dir, &self.bare, &self.other] {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

fn status(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<std::sync::Arc<crate::git::Status>> {
    wb.read_with(cx, |wb, _| wb.git_status())
}

fn notice(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |wb, _| wb.notice_text()).unwrap_or_default()
}

fn label(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<String> {
    wb.read_with(cx, |wb, _| wb.scm_panel()).read_with(cx, |s, _| s.sync_label_for_test())
}

fn refresh(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update(cx, |wb, cx| wb.refresh_git(0, cx));
}

fn run(wb: &Entity<Workbench>, cx: &mut VisualTestContext, command: &str) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
}

fn opened<'a>(cx: &'a mut TestAppContext, f: &Fixture, settings: Settings) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (wb, cx) = setup_with(cx, settings);
    open(&wb, &f.dir, cx);
    wait_ticking(cx, "git status", |cx| status(&wb, cx).is_some());
    (wb, cx)
}

fn head_subject(dir: &Path) -> String {
    git_in(dir, &["log", "-1", "--format=%s"]).trim().to_string()
}

#[gpui::test]
fn the_sync_button_follows_ahead_behind_and_publish(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-button");
    let (wb, cx) = opened(cx, &f, quiet());
    wait_ticking(cx, "the panel reads the remotes", |cx| wb.read_with(cx, |wb, _| wb.scm_panel()).read_with(cx, |s, _| s.has_remote_for_test()));
    assert_eq!(label(&wb, cx), None, "in step with the upstream: no button");

    f.commit_here("a.txt", "a\n");
    refresh(&wb, cx);
    wait_ticking(cx, "ahead 1", |cx| label(&wb, cx).is_some());
    assert_eq!(label(&wb, cx).as_deref(), Some("Sync Changes ↑1"));

    f.push_elsewhere("b.txt", "b\n");
    git_in(&f.dir, &["fetch", "-q"]);
    refresh(&wb, cx);
    wait_ticking(cx, "ahead 1 behind 1", |cx| label(&wb, cx).as_deref() == Some("Sync Changes ↓1 ↑1"));

    // A branch without an upstream offers to publish.
    git_in(&f.dir, &["checkout", "-q", "-b", "feature"]);
    refresh(&wb, cx);
    wait_ticking(cx, "publish", |cx| label(&wb, cx).as_deref() == Some("Publish Branch"));
    run(&wb, cx, "Git: Sync");
    wait_ticking(cx, "published", |cx| notice(&wb, cx) == "Published to origin" && status(&wb, cx).is_some_and(|s| s.upstream.is_some()));
    assert!(!git_in(&f.bare, &["branch", "--list", "feature"]).trim().is_empty(), "the branch is on the remote");
    wait_ticking(cx, "button gone", |cx| label(&wb, cx).is_none());
}

#[gpui::test]
fn sync_asks_first_when_it_moves_commits_and_skips_the_question_when_off(cx: &mut TestAppContext) {
    // Off by default: Sync pulls and pushes at once. This test turns the question on.
    assert!(!Settings::default().git_confirm_sync);
    let f = Fixture::new("sync-confirm");
    let (wb, cx) = opened(cx, &f, Settings { git_confirm_sync: true, ..Settings::default() });
    f.push_elsewhere("b.txt", "b\n");
    git_in(&f.dir, &["fetch", "-q"]);
    refresh(&wb, cx);
    wait_ticking(cx, "behind 1", |cx| status(&wb, cx).is_some_and(|s| s.behind == 1));

    run(&wb, cx, "Git: Sync");
    wait_ticking(cx, "the question", |cx| cx.has_pending_prompt());
    let (title, detail) = cx.pending_prompt().unwrap();
    assert_eq!(title, "Sync changes?");
    assert!(detail.contains("origin/main"), "{detail}");
    crate::question::cancel_keeps_focus(&wb, cx, "Cancel");
    cx.run_until_parked();
    assert!(!f.dir.join("b.txt").exists(), "cancelled: nothing pulled");

    run(&wb, cx, "Git: Sync");
    wait_ticking(cx, "the question again", |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Sync");
    wait_ticking(cx, "pulled", |cx| notice(&wb, cx) == "Pulled" && f.dir.join("b.txt").exists());

    // Fetch-only syncs and direct Pull / Push never ask; nor does Sync once the setting is off.
    run(&wb, cx, "Git: Fetch");
    wait_ticking(cx, "fetched", |cx| notice(&wb, cx) == "Fetched");
    assert!(!cx.has_pending_prompt());
    wb.update(cx, |_, cx| cx.set_global(quiet()));
    f.push_elsewhere("c.txt", "c\n");
    git_in(&f.dir, &["fetch", "-q"]);
    refresh(&wb, cx);
    wait_ticking(cx, "behind again", |cx| status(&wb, cx).is_some_and(|s| s.behind == 1));
    run(&wb, cx, "Git: Sync");
    wait_ticking(cx, "pulled without asking", |_| f.dir.join("c.txt").exists());
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn two_syncs_never_run_at_once(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-busy");
    let (wb, cx) = opened(cx, &f, quiet());
    wb.update(cx, |wb, cx| {
        wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx);
        assert!(wb.sync_running_for_test());
        wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx);
        assert_eq!(wb.notice_text().as_deref(), Some("A sync is already running."));
    });
    wait_ticking(cx, "the first one ends", |cx| notice(&wb, cx) == "Fetched");
    assert!(!wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
}

/// A sync asked for while a background fetch runs (or the push after a commit) is not dropped: it starts when the fetch is done.
#[gpui::test]
fn a_sync_asked_for_during_a_background_fetch_runs_when_it_is_done(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-queued");
    let (wb, cx) = opened(cx, &f, Settings { git_autofetch: true, ..quiet() });
    f.push_elsewhere("q.txt", "q\n");
    wb.update(cx, |wb, cx| {
        assert!(wb.autofetch_for_test(true, cx));
        wb.sync_for_test(vec![crate::git::SyncOp::Pull], cx);
        assert_eq!(wb.notice_text().as_deref(), Some("Fetching in the background: the sync starts when it is done."));
    });
    wait_ticking(cx, "the queued pull", |_| f.dir.join("q.txt").exists());
    wait_ticking(cx, "ends", |cx| !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
}

#[gpui::test]
fn a_pull_that_conflicts_points_at_the_way_out(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-conflict");
    let (wb, cx) = opened(cx, &f, quiet());
    f.commit_here("README.md", "mine\n");
    f.push_elsewhere("README.md", "theirs\n");
    run(&wb, cx, "Git: Pull");
    wait_ticking(cx, "merge conflict", |cx| notice(&wb, cx).contains("Pull has conflicts"));
    assert!(git_in(&f.dir, &["status", "--porcelain"]).contains("UU README.md"));
    git_in(&f.dir, &["merge", "--abort"]);

    run(&wb, cx, "Git: Pull (Rebase)");
    wait_ticking(cx, "rebase conflict", |cx| notice(&wb, cx).contains("Rebase stopped on conflicts"));
    git_in(&f.dir, &["rebase", "--abort"]);

    // A dirty tree that the pull would overwrite is refused in plain words.
    git_in(&f.dir, &["reset", "-q", "--hard", "origin/main"]);
    f.push_elsewhere("README.md", "theirs again\n");
    std::fs::write(f.dir.join("README.md"), "unsaved\n").unwrap();
    run(&wb, cx, "Git: Pull");
    wait_ticking(cx, "refused", |cx| notice(&wb, cx).contains("Pull failed: Commit or stash your changes first"));
}

#[gpui::test]
fn pull_follows_the_rebase_setting(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-rebase-setting");
    let (wb, cx) = opened(cx, &f, Settings { git_rebase_when_sync: crate::git::PullMode::Rebase, ..quiet() });
    f.commit_here("local.txt", "l\n");
    f.push_elsewhere("remote.txt", "r\n");
    run(&wb, cx, "Git: Pull");
    wait_ticking(cx, "pulled", |cx| notice(&wb, cx) == "Pulled" && f.dir.join("remote.txt").exists());
    assert_eq!(git_in(&f.dir, &["rev-list", "--merges", "--count", "HEAD"]).trim(), "0", "rebased, no merge commit");
}

fn commit_with_message(
    wb: &Entity<Workbench>,
    cx: &mut VisualTestContext,
    message: &str,
    f: impl FnOnce(&mut crate::scm::ScmPanel, &mut gpui::Context<crate::scm::ScmPanel>),
) {
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    scm.update(cx, |s, cx| {
        s.set_message(message, cx);
        f(s, cx);
    });
}

/// *Git: Add Co-author…* lists the other authors of the repository; the one picked goes into the message as a trailer, and the
/// commit carries it.
#[gpui::test]
fn a_picked_coauthor_is_added_to_the_message_and_committed(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-coauthor");
    std::fs::write(f.dir.join("ada.txt"), "a\n").unwrap();
    git_in(&f.dir, &["add", "ada.txt"]);
    git_in(&f.dir, &["commit", "-q", "-m", "by ada", "--author", "Ada Lovelace <ada@example.com>"]);
    let (wb, cx) = opened(cx, &f, quiet());
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
    git_in(&f.dir, &["add", "b.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
    scm.update(cx, |s, cx| s.set_message("Pair on the parser", cx));
    run(&wb, cx, "Git: Add Co-author…");
    wait_ticking(cx, "author list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_query(cx).is_some()));
    cx.simulate_input("ada");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(scm.read_with(cx, |s, cx| s.message_text(cx)), "Pair on the parser\n\nCo-authored-by: Ada Lovelace <ada@example.com>");
    scm.update(cx, |s, cx| s.commit(cx));
    wait_ticking(cx, "committed", |cx| head_subject(&f.dir) == "Pair on the parser" && !scm.read_with(cx, |s, _| s.is_busy()));
    assert!(git_in(&f.dir, &["log", "-1", "--format=%(trailers:key=Co-authored-by,valueonly)"]).contains("Ada Lovelace <ada@example.com>"));
}

#[gpui::test]
fn commit_variants_add_the_trailer_skip_hooks_and_follow_smart_commit(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-commit");
    let (wb, cx) = opened(cx, &f, quiet());
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    wait_ticking(cx, "status in the panel", |cx| wb.read_with(cx, |wb, _| wb.git_status().is_some()));

    std::fs::write(f.dir.join("a.txt"), "a\n").unwrap();
    git_in(&f.dir, &["add", "a.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
    commit_with_message(&wb, cx, "signed", |s, cx| s.commit_signed_off(cx));
    wait_ticking(cx, "committed", |cx| head_subject(&f.dir) == "signed" && !scm.read_with(cx, |s, _| s.is_busy()));
    assert!(git_in(&f.dir, &["log", "-1", "--format=%B"]).contains("Signed-off-by: Test <t@example.com>"));

    // A refusing hook: a plain commit fails, "No Verify" gets through.
    #[cfg(unix)]
    {
        let hook = f.dir.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho no >&2\nexit 1\n").unwrap();
        crate::test_files::make_executable(&hook);
        std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
        git_in(&f.dir, &["add", "b.txt"]);
        refresh(&wb, cx);
        wait_ticking(cx, "staged b", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
        commit_with_message(&wb, cx, "hooked", |s, cx| s.commit(cx));
        wait_ticking(cx, "refused", |cx| scm.read_with(cx, |s, _| s.result_text()).is_some_and(|r| r.contains("no")) && !scm.read_with(cx, |s, _| s.is_busy()));
        assert_eq!(head_subject(&f.dir), "signed");
        commit_with_message(&wb, cx, "hooked", |s, cx| s.commit_no_verify(cx));
        wait_ticking(cx, "skipped the hook", |_| head_subject(&f.dir) == "hooked");
    }

    #[cfg(unix)]
    std::fs::remove_file(f.dir.join(".git/hooks/pre-commit")).unwrap();

    // Smart commit off: nothing staged means nothing is committed, and the button says so.
    wb.update(cx, |_, cx| cx.set_global(Settings { git_smart_commit: false, ..quiet() }));
    std::fs::write(f.dir.join("README.md"), "changed\n").unwrap();
    refresh(&wb, cx);
    wait_ticking(cx, "a change", |cx| status(&wb, cx).is_some_and(|s| !s.changes.is_empty()));
    let before = head_subject(&f.dir);
    commit_with_message(&wb, cx, "should not happen", |s, cx| s.commit(cx));
    assert!(scm.read_with(cx, |s, _| s.result_text()).unwrap().starts_with("Nothing is staged"));
    assert_eq!(head_subject(&f.dir), before);
    // With it on, the same press commits the tracked change.
    wb.update(cx, |_, cx| cx.set_global(quiet()));
    commit_with_message(&wb, cx, "smart", |s, cx| s.commit(cx));
    wait_ticking(cx, "smart commit", |_| head_subject(&f.dir) == "smart");
}

/// ↑ / ↓ in the commit message box bring back the messages committed earlier, and ↓ past the newest gives back what was
/// being typed; a commit a hook refuses is not remembered.
#[gpui::test]
fn up_and_down_in_the_message_box_recall_earlier_commit_messages(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-message-history");
    let (wb, cx) = opened(cx, &f, quiet());
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    for (file, message) in [("a.txt", "İlk değişiklik"), ("b.txt", "İkinci\n\nGövde: ğüşıöç")] {
        std::fs::write(f.dir.join(file), "x\n").unwrap();
        git_in(&f.dir, &["add", file]);
        refresh(&wb, cx);
        wait_ticking(cx, "staged", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
        commit_with_message(&wb, cx, message, |s, cx| s.commit(cx));
        wait_ticking(cx, "committed", |cx| scm.read_with(cx, |s, cx| s.message_text(cx).is_empty() && !s.is_busy()));
    }
    #[cfg(unix)]
    {
        let hook = f.dir.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        crate::test_files::make_executable(&hook);
        std::fs::write(f.dir.join("c.txt"), "c\n").unwrap();
        git_in(&f.dir, &["add", "c.txt"]);
        refresh(&wb, cx);
        wait_ticking(cx, "staged c", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
        commit_with_message(&wb, cx, "refused", |s, cx| s.commit(cx));
        wait_ticking(cx, "refused", |cx| scm.read_with(cx, |s, _| s.result_text().is_some_and(|r| !r.starts_with("Committed")) && !s.is_busy()));
        assert_eq!(head_subject(&f.dir), "İkinci");
    }
    scm.update(cx, |s, cx| s.set_message("taslak", cx));
    run(&wb, cx, "View: Source Control");
    cx.run_until_parked();
    cx.update(|window, cx| scm.read(cx).focus_message(window, cx));
    let message = |cx: &mut VisualTestContext| scm.read_with(cx, |s, cx| s.message_text(cx));
    cx.simulate_keystrokes("up");
    assert_eq!(message(cx), "İkinci\n\nGövde: ğüşıöç", "the hook-refused message is not in the history");
    cx.simulate_keystrokes("up");
    assert_eq!(message(cx), "İlk değişiklik");
    cx.simulate_keystrokes("up");
    assert_eq!(message(cx), "İlk değişiklik", "the oldest stays");
    cx.simulate_keystrokes("down down");
    assert_eq!(message(cx), "taslak", "the unsent text comes back");
    // The recalled message is edited in place: typing goes after it, not over a selection.
    cx.simulate_keystrokes("up");
    cx.simulate_input("!");
    assert_eq!(message(cx), "İkinci\n\nGövde: ğüşıöç!");
}

/// *Git: Stage All Changes* and *Git: Unstage All Changes* do what the Changes and Staged Changes headers' buttons do,
/// from the palette or a key: tracked and untracked files alike, names with Turkish letters and spaces included.
#[gpui::test]
fn stage_all_and_unstage_all_commands_move_every_change(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-stage-all");
    let (wb, cx) = opened(cx, &f, quiet());
    std::fs::write(f.dir.join("README.md"), "changed\n").unwrap();
    std::fs::write(f.dir.join("yeni dosya ğüş.txt"), "x\n").unwrap();
    std::fs::create_dir_all(f.dir.join("alt")).unwrap();
    std::fs::write(f.dir.join("alt/çok.txt"), "y\n").unwrap();
    refresh(&wb, cx);
    wait_ticking(cx, "three changes", |cx| status(&wb, cx).is_some_and(|s| s.unstaged().count() >= 3));
    run(&wb, cx, "Git: Stage All Changes");
    wait_ticking(cx, "all staged", |cx| status(&wb, cx).is_some_and(|s| s.unstaged().count() == 0 && s.staged().count() == 3));
    run(&wb, cx, "Git: Unstage All Changes");
    wait_ticking(cx, "all unstaged", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 0 && s.unstaged().count() >= 3));
    // Nothing to stage: the command does nothing and says nothing went wrong.
    run(&wb, cx, "Git: Unstage All Changes");
    cx.run_until_parked();
    assert_eq!(status(&wb, cx).map(|s| s.staged().count()), Some(0));
}

#[gpui::test]
fn post_commit_command_and_commit_and_push_publish_the_commit(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-postcommit");
    let (wb, cx) = opened(cx, &f, Settings { git_post_commit: "push".into(), ..quiet() });
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    std::fs::write(f.dir.join("a.txt"), "a\n").unwrap();
    git_in(&f.dir, &["add", "a.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
    commit_with_message(&wb, cx, "via setting", |s, cx| s.commit(cx));
    wait_ticking(cx, "pushed", |_| head_subject(&f.bare) == "via setting");

    // The setting off: a plain commit stays local, "Commit & Sync" still goes out (and pulls first).
    wb.update(cx, |_, cx| cx.set_global(quiet()));
    f.push_elsewhere("r.txt", "r\n");
    std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
    git_in(&f.dir, &["add", "b.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged b", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
    commit_with_message(&wb, cx, "plain", |s, cx| s.commit(cx));
    wait_ticking(cx, "committed", |cx| head_subject(&f.dir) == "plain" && !scm.read_with(cx, |s, _| s.is_busy()));
    assert_eq!(head_subject(&f.bare), "remote r.txt", "not pushed");
    std::fs::write(f.dir.join("c.txt"), "c\n").unwrap();
    git_in(&f.dir, &["add", "c.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged c", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
    commit_with_message(&wb, cx, "and sync", |s, cx| s.commit_and(crate::git::PostCommit::Sync, cx));
    wait_ticking(cx, "synced", |_| git_in(&f.bare, &["log", "--format=%s"]).contains("and sync") && f.dir.join("r.txt").exists());
}

fn tick(cx: &mut VisualTestContext, seconds: u64) {
    for _ in 0..seconds.div_ceil(5) {
        cx.executor().advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
    }
}

fn autofetched(f: &Fixture) -> bool {
    git_in(&f.dir, &["rev-list", "--count", "HEAD..origin/main"]).trim() == "1"
}

#[gpui::test]
fn background_fetch_waits_for_its_period_and_for_a_front_trusted_idle_window(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-autofetch");
    let on = Settings { git_autofetch: true, git_autofetch_period: 60, ..quiet() };
    let (wb, cx) = opened(cx, &f, on.clone());
    // The first look at the repository fetches at once; after that the period applies.
    tick(cx, 10);
    wait_ticking(cx, "the first fetch", |cx| !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
    f.push_elsewhere("r.txt", "r\n");
    // Not yet due.
    tick(cx, 30);
    assert!(!autofetched(&f), "before the period");
    tick(cx, 40);
    wait_ticking(cx, "the fetch", |cx| autofetched(&f) && !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
    wait_ticking(cx, "status shows it", |cx| status(&wb, cx).is_some_and(|s| s.behind == 1));
    let said = notice(&wb, cx);
    assert!(said.is_empty() || said.starts_with("Pull automatically when others push?"), "a background fetch is silent, but for the one-time question: {said}");

    // The gates, one at a time.
    let attempt = |wb: &Entity<Workbench>, cx: &mut VisualTestContext, active: bool| wb.update(cx, |wb, cx| wb.autofetch_for_test(active, cx));
    assert!(!attempt(&wb, cx, false), "the window is not in front");
    wb.update(cx, |_, cx| cx.set_global(quiet()));
    assert!(!attempt(&wb, cx, true), "the setting is off");
    wb.update(cx, |_, cx| cx.set_global(Settings { workspace_trust: true, ..on.clone() }));
    assert!(!attempt(&wb, cx, true), "the folder is not trusted");
    wb.update(cx, |_, cx| cx.set_global(on.clone()));
    wb.update(cx, |wb, cx| wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx));
    assert!(!attempt(&wb, cx, true), "a sync holds the guard");
    wait_ticking(cx, "the sync ends", |cx| !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
    assert!(attempt(&wb, cx, true), "everything allows it");
    wait_ticking(cx, "ends", |cx| !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
}

#[gpui::test]
fn a_failing_background_fetch_only_sets_the_tooltip(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-autofetch-error");
    let (wb, cx) = opened(cx, &f, Settings { git_autofetch: true, ..quiet() });
    git_in(&f.dir, &["remote", "set-url", "origin", f.dir.join("nowhere.git").to_str().unwrap()]);
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "the failure", |cx| wb.read_with(cx, |wb, _| wb.autofetch_error_for_test()).is_some());
    assert_eq!(notice(&wb, cx), "", "no notice, no toast");
    let tip = wb.read_with(cx, |wb, _| wb.sync_tooltip_for_test());
    assert!(tip.contains("The last background fetch failed"), "{tip}");
    // A good fetch clears it.
    git_in(&f.dir, &["remote", "set-url", "origin", f.bare.to_str().unwrap()]);
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "cleared", |cx| {
        wb.read_with(cx, |wb, _| wb.autofetch_error_for_test()).is_none() && !wb.read_with(cx, |wb, _| wb.sync_running_for_test())
    });
}

/// A pull request's remote comes from the repository's own config: one named like an option must not run as one.
#[cfg(unix)]
#[gpui::test]
fn checking_out_a_pull_request_never_runs_a_command_named_by_the_repository(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-pr-evil");
    let (wb, cx) = opened(cx, &f, quiet());
    let marker = std::env::temp_dir().join(format!("codeyard-pr-marker-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let evil = format!("--upload-pack=touch${{IFS}}{}", marker.display());
    git_in(&f.dir, &["config", &format!("remote.{evil}.url"), "https://github.com/someone/repo.git"]);
    wb.update(cx, |wb, cx| wb.checkout_pull_for_test(evil, 7, cx));
    wait_ticking(cx, "the refusal", |cx| notice(&wb, cx).contains("not a usable"));
    assert!(!marker.exists(), "the command in the remote's name ran");
}

/// Right click on a changed file in Source Control: Copy Path, Copy Relative Path and Add to .gitignore, the last one writing the file's path.
#[gpui::test]
fn a_changed_file_has_a_context_menu_in_source_control(cx: &mut TestAppContext) {
    let f = Fixture::new("scm-row-menu");
    std::fs::write(f.dir.join("scratch.log"), "noise\n").unwrap();
    let (wb, cx) = opened(cx, &f, quiet());
    refresh(&wb, cx);
    wait_ticking(cx, "the change shows up", |cx| status(&wb, cx).is_some_and(|s| s.changes.iter().any(|c| c.path == "scratch.log")));
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    let at = gpui::point(gpui::px(60.), gpui::px(60.));
    scm.update(cx, |_, cx| cx.emit(crate::scm::ScmEvent::FileMenu("scratch.log".into(), false, at)));
    cx.run_until_parked();
    let labels = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).expect("the menu opened");
    assert!(labels.iter().any(|l| l == "Stage"), "file actions must be available without hover: {labels:?}");
    assert!(labels.iter().any(|l| l == "Discard changes"));
    assert!(!labels.iter().any(|l| l == "Unstage"));
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Add to .gitignore", cx));
    cx.run_until_parked();
    let ignore = std::fs::read_to_string(f.dir.join(".gitignore")).unwrap_or_default();
    assert!(ignore.lines().any(|l| l == "/scratch.log"), "{ignore:?}");
}

#[gpui::test]
fn file_menu_stages_and_unstages_the_selected_file(cx: &mut TestAppContext) {
    let f = Fixture::new("scm-menu-staging");
    std::fs::write(f.dir.join("README.md"), "changed\n").unwrap();
    let (wb, cx) = opened(cx, &f, quiet());
    refresh(&wb, cx);
    wait_ticking(cx, "modified file", |cx| status(&wb, cx).is_some_and(|s| s.changes.iter().any(|c| c.path == "README.md")));
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    let at = gpui::point(gpui::px(60.), gpui::px(60.));
    scm.update(cx, |_, cx| cx.emit(crate::scm::ScmEvent::FileMenu("README.md".into(), false, at)));
    cx.run_until_parked();
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Stage", cx));
    wait_ticking(cx, "staged through the file menu", |cx| {
        status(&wb, cx).is_some_and(|s| s.changes.iter().any(|c| c.path == "README.md" && c.staged.is_some() && c.unstaged.is_none()))
    });
    assert_eq!(git_in(&f.dir, &["diff", "--cached", "--name-only"]).trim(), "README.md");
    std::fs::write(f.dir.join("README.md"), "changed again\n").unwrap();
    refresh(&wb, cx);
    wait_ticking(cx, "mixed staged and unstaged file", |cx| {
        status(&wb, cx).is_some_and(|s| s.changes.iter().any(|c| c.path == "README.md" && c.staged.is_some() && c.unstaged.is_some()))
    });
    scm.update(cx, |_, cx| cx.emit(crate::scm::ScmEvent::FileMenu("README.md".into(), true, at)));
    cx.run_until_parked();
    let labels = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).unwrap();
    assert!(labels.iter().any(|l| l == "Unstage"));
    assert!(!labels.iter().any(|l| l == "Discard changes" || l == "Stage"), "staged rows must keep their own actions: {labels:?}");
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Unstage", cx));
    wait_ticking(cx, "unstaged through the file menu", |cx| {
        status(&wb, cx).is_some_and(|s| s.changes.iter().any(|c| c.path == "README.md" && c.staged.is_none() && c.unstaged.is_some()))
    });
    assert!(git_in(&f.dir, &["diff", "--cached", "--name-only"]).trim().is_empty());
    assert_eq!(std::fs::read_to_string(f.dir.join("README.md")).unwrap(), "changed again\n");
}

/// Copy Permalink names the commit and marks the selected lines; a remote that is a local path has no web page.
#[gpui::test]
fn a_permalink_names_the_commit_and_the_selected_lines(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-permalink");
    f.commit_here("notes.txt", "one\ntwo\nthree\n");
    let (wb, cx) = opened(cx, &f, quiet());
    crate::qa_workbench_tests::open_in(&wb, &f.dir.join("notes.txt"), cx);
    wait_ticking(cx, "file open", |cx| wb.read_with(cx, |wb, _| wb.active_editor_entity().is_some()));
    let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|c| c.text());

    run(&wb, cx, "Git: Copy Permalink");
    wait_ticking(cx, "the answer", |cx| !notice(&wb, cx).is_empty());
    assert!(notice(&wb, cx).contains("not on a hosting service"), "{}", notice(&wb, cx));

    git_in(&f.dir, &["remote", "set-url", "origin", "git@github.com:doancan/codeyard.git"]);
    let sha = git_in(&f.dir, &["rev-parse", "HEAD"]).trim().to_string();
    wb.update_in(cx, |wb, window, cx| wb.active_editor_entity().unwrap().update(cx, |e, cx| e.go_to_line(2, window, cx)));
    run(&wb, cx, "Git: Copy Permalink");
    wait_ticking(cx, "the link", |cx| clipboard(cx).is_some_and(|c| c.contains("github.com")));
    assert_eq!(clipboard(cx), Some(format!("https://github.com/doancan/codeyard/blob/{sha}/notes.txt#L2")));
}

/// Copy Changes as Patch and Apply Patch from Clipboard go through the palette: the patch of one checkout applies in another.
#[gpui::test]
fn a_patch_copied_from_the_changes_applies_from_the_clipboard(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-patch");
    f.commit_here("p.txt", "one\ntwo\n");
    let (wb, cx) = opened(cx, &f, quiet());
    std::fs::write(f.dir.join("p.txt"), "one\nTWO\n").unwrap();
    run(&wb, cx, "Git: Copy Changes as Patch");
    wait_ticking(cx, "the patch", |cx| cx.read_from_clipboard().and_then(|c| c.text()).is_some_and(|t| t.contains("+TWO")));
    git_in(&f.dir, &["checkout", "--", "p.txt"]);
    assert_eq!(std::fs::read_to_string(f.dir.join("p.txt")).unwrap(), "one\ntwo\n");
    run(&wb, cx, "Git: Apply Patch from Clipboard");
    wait_ticking(cx, "applied", |cx| notice(&wb, cx).contains("Patch applied"));
    assert_eq!(std::fs::read_to_string(f.dir.join("p.txt")).unwrap(), "one\nTWO\n");
    run(&wb, cx, "Git: Apply Patch from Clipboard");
    wait_ticking(cx, "the refusal", |cx| notice(&wb, cx).contains("was not applied"));
}

#[gpui::test]
fn a_rejected_push_says_to_pull_first_and_a_force_push_replaces_the_remote(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-rejected");
    let (wb, cx) = opened(cx, &f, quiet());
    f.push_elsewhere("theirs.txt", "t\n");
    f.commit_here("mine.txt", "m\n");
    refresh(&wb, cx);
    run(&wb, cx, "Git: Push");
    wait_ticking(cx, "rejected", |cx| notice(&wb, cx).contains("Push failed: The remote has commits you do not have: pull first"));
    assert!(notice(&wb, cx).contains("Git: Push (Force)"), "the way out is named: {}", notice(&wb, cx));

    // Without a fetch the lease is stale: git refuses instead of overwriting a commit nobody has seen.
    run(&wb, cx, "Git: Push (Force)…");
    wait_ticking(cx, "the question", |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Force Push");
    wait_ticking(cx, "lease refuses", |cx| notice(&wb, cx).contains("Push failed"));
    assert!(git_in(&f.bare, &["log", "--format=%s", "main"]).contains("remote theirs.txt"), "their commit is still there");

    git_in(&f.dir, &["fetch", "-q"]);
    refresh(&wb, cx);
    run(&wb, cx, "Git: Push (Force)…");
    wait_ticking(cx, "the question", |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Force Push");
    wait_ticking(cx, "forced", |cx| notice(&wb, cx) == "Pushed");
    assert_eq!(git_in(&f.bare, &["rev-parse", "main"]), git_in(&f.dir, &["rev-parse", "HEAD"]), "the remote has my commit now");
}

#[gpui::test]
fn a_switch_blocked_by_local_changes_offers_to_stash_them(cx: &mut TestAppContext) {
    let f = Fixture::new("switch-stash");
    let (wb, cx) = opened(cx, &f, quiet());
    git_in(&f.dir, &["checkout", "-q", "-b", "other"]);
    std::fs::write(f.dir.join("README.md"), "other\n").unwrap();
    git_in(&f.dir, &["commit", "-qam", "other"]);
    git_in(&f.dir, &["checkout", "-q", "main"]);
    std::fs::write(f.dir.join("README.md"), "unsaved\n").unwrap();
    std::fs::write(f.dir.join("new.txt"), "untracked\n").unwrap();
    refresh(&wb, cx);

    let root = f.dir.to_string_lossy().into_owned();
    wb.update_in(cx, |wb, window, cx| wb.checkout_for_test(root.clone(), "other", window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Stash & Switch");
    wait_ticking(cx, "switched", |cx| notice(&wb, cx).starts_with("Switched to other. Your changes are in the stash"));
    assert_eq!(git_in(&f.dir, &["branch", "--show-current"]).trim(), "other");
    assert_eq!(std::fs::read_to_string(f.dir.join("README.md")).unwrap(), "other\n");
    assert!(!f.dir.join("new.txt").exists(), "untracked files went into the stash too");
    assert!(git_in(&f.dir, &["stash", "list"]).contains("Before switching to other"));
}

#[gpui::test]
fn declining_the_stash_leaves_the_changes_and_the_branch_alone(cx: &mut TestAppContext) {
    let f = Fixture::new("switch-decline");
    let (wb, cx) = opened(cx, &f, quiet());
    git_in(&f.dir, &["checkout", "-q", "-b", "other"]);
    std::fs::write(f.dir.join("README.md"), "other\n").unwrap();
    git_in(&f.dir, &["commit", "-qam", "other"]);
    git_in(&f.dir, &["checkout", "-q", "main"]);
    std::fs::write(f.dir.join("README.md"), "unsaved\n").unwrap();
    refresh(&wb, cx);

    let root = f.dir.to_string_lossy().into_owned();
    wb.update_in(cx, |wb, window, cx| wb.checkout_for_test(root, "other", window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(git_in(&f.dir, &["branch", "--show-current"]).trim(), "main");
    assert_eq!(std::fs::read_to_string(f.dir.join("README.md")).unwrap(), "unsaved\n");
    assert!(git_in(&f.dir, &["stash", "list"]).trim().is_empty());
}

#[gpui::test]
fn initialize_repository_turns_a_plain_folder_into_a_repository(cx: &mut TestAppContext) {
    let dir = crate::qa_integration_tests::qa_dir("git-init-plain");
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    let (wb, cx) = setup_with(cx, quiet());
    open(&wb, &dir, cx);
    cx.run_until_parked();
    assert!(status(&wb, cx).is_none(), "a plain folder has no repository");

    run(&wb, cx, "Git: Initialize Repository");
    wait_ticking(cx, "initialized", |cx| status(&wb, cx).is_some());
    assert!(dir.join(".git").is_dir());
    assert_eq!(notice(&wb, cx), "Initialized an empty Git repository");
    assert_eq!(status(&wb, cx).unwrap().changes.len(), 1, "the file shows up as a change");

    run(&wb, cx, "Git: Initialize Repository");
    cx.run_until_parked();
    assert_eq!(notice(&wb, cx), "This folder is already a git repository.", "never initializes twice");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_half_done_merge_blocks_the_commit_until_resolved_and_then_needs_no_message(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-merge");
    let (wb, cx) = opened(cx, &f, quiet());
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    git_in(&f.dir, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(f.dir.join("README.md"), "feature\n").unwrap();
    git_in(&f.dir, &["commit", "-qam", "feature"]);
    git_in(&f.dir, &["checkout", "-q", "main"]);
    std::fs::write(f.dir.join("README.md"), "main\n").unwrap();
    git_in(&f.dir, &["commit", "-qam", "main"]);
    assert!(!crate::test_git::git().args(["merge", "feature"]).current_dir(&f.dir).output().unwrap().status.success(), "the merge conflicts");
    refresh(&wb, cx);
    wait_ticking(cx, "merging", |cx| status(&wb, cx).is_some_and(|s| s.op == crate::repos::OpState::Merging));

    assert_eq!(
        scm.read_with(cx, |s, cx| s.commit_button_for_test(cx)),
        Some(("Resolve Conflicts".into(), false)),
        "the button does not offer a commit git would refuse"
    );
    // Committing with the conflict still there says what is missing instead of failing inside git.
    commit_with_message(&wb, cx, "", |s, cx| s.commit(cx));
    cx.run_until_parked();
    let result = scm.read_with(cx, |s, _| s.result_for_test()).unwrap_or_default();
    assert!(result.starts_with("1 file still has conflicts"), "{result}");

    // Resolved and staged: the box may stay empty, git's own "Merge branch" message is used.
    std::fs::write(f.dir.join("README.md"), "resolved\n").unwrap();
    git_in(&f.dir, &["add", "README.md"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged", |cx| status(&wb, cx).is_some_and(|s| s.staged().count() == 1));
    commit_with_message(&wb, cx, "", |s, cx| s.commit(cx));
    wait_ticking(cx, "merge committed", |cx| head_subject(&f.dir) == "Merge branch 'feature'" && !scm.read_with(cx, |s, _| s.is_busy()));
    assert_eq!(git_in(&f.dir, &["rev-list", "--parents", "-n1", "HEAD"]).split_whitespace().count(), 3, "a merge commit with two parents");
    wait_ticking(cx, "idle again", |cx| status(&wb, cx).is_some_and(|s| s.op == crate::repos::OpState::Idle));
}

fn auto_pull(mode: &str) -> Settings {
    Settings { git_autofetch: false, git_auto_pull: mode.into(), ..quiet() }
}

/// The automatic pull needs no `git.autofetch`: it fetches by itself, brings in what others pushed when the branch has nothing of
/// its own, says so once, and leaves everything else alone.
#[gpui::test]
fn auto_pull_brings_in_what_others_pushed_and_nothing_else(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-autopull");
    let (wb, cx) = opened(cx, &f, auto_pull("always"));
    let idle = |cx: &mut VisualTestContext| !wb.read_with(cx, |wb, _| wb.sync_running_for_test());
    tick(cx, 10);
    wait_ticking(cx, "the first fetch", idle);
    f.push_elsewhere("r.txt", "r\n");
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "the file arrives", |cx| f.dir.join("r.txt").exists() && idle(cx));
    assert_eq!(head_subject(&f.dir), "remote r.txt");
    assert_eq!(git_in(&f.dir, &["rev-list", "--count", "HEAD..origin/main"]).trim(), "0");
    wait_ticking(cx, "the status follows", |cx| status(&wb, cx).is_some_and(|s| s.behind == 0));
    assert_eq!(notice(&wb, cx), "Pulled 1 new commit.");

    // Tracked changes: it waits, says why in the tooltip, and does not touch them.
    f.push_elsewhere("s.txt", "s\n");
    std::fs::write(f.dir.join("r.txt"), "mine\n").unwrap();
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "the note", |cx| wb.read_with(cx, |wb, _| wb.sync_tooltip_for_test()).contains("Automatic pull is waiting"));
    assert!(!f.dir.join("s.txt").exists());
    assert_eq!(std::fs::read_to_string(f.dir.join("r.txt")).unwrap(), "mine\n");
    // Said once as a notice too, not after every fetch while the reason stays.
    assert_eq!(notice(&wb, cx), "Automatic pull is waiting: tracked files have changes");
    wb.update(cx, |wb, _| wb.dismiss_notice());
    wait_ticking(cx, "idle", idle);
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "fetched again", idle);
    assert_eq!(notice(&wb, cx), "", "the same reason is not told twice");
    // Once the tree is clean it goes on, and the note goes.
    git_in(&f.dir, &["checkout", "--", "r.txt"]);
    wait_ticking(cx, "idle", idle);
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "the second file", |cx| f.dir.join("s.txt").exists() && idle(cx));
    assert!(!wb.read_with(cx, |wb, _| wb.sync_tooltip_for_test()).contains("Automatic pull is waiting"));

    // Commits of its own: never merged behind the user's back.
    f.commit_here("mine.txt", "m\n");
    f.push_elsewhere("t.txt", "t\n");
    let before = git_in(&f.dir, &["rev-parse", "HEAD"]);
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "the note again", |cx| wb.read_with(cx, |wb, _| wb.sync_tooltip_for_test()).contains("has commits the upstream does not"));
    assert_eq!(git_in(&f.dir, &["rev-parse", "HEAD"]), before);
}

/// With automatic pull off, a notice asks once a session when commits to pull show up, with three buttons on its card. "Not Now"
/// changes nothing and it is not asked again on the next fetch; "Pull Automatically" writes the setting and pulls at once; the
/// "…" menu's toggle turns it off again; "Don't Ask Again" is kept for the next start.
#[gpui::test]
fn a_notice_offers_automatic_pull_once_and_the_menu_toggles_it(cx: &mut TestAppContext) {
    const QUESTION: &str = "Pull automatically when others push? Only a branch with no commits or changes of its own is moved.";
    let f = Fixture::new("sync-autopull-offer");
    let (wb, cx) = opened(cx, &f, auto_pull("off"));
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    let config = f.dir.with_extension("config");
    let _ = std::fs::remove_dir_all(&config);
    std::fs::create_dir_all(&config).unwrap();
    wb.update(cx, |wb, _| wb.set_config_dir_for_test(config.clone()));
    let question = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.history_for_test().into_iter().find(|e| e.message == QUESTION).map(|e| e.serial));
    let fetch = |cx: &mut VisualTestContext| {
        wb.update(cx, |wb, cx| wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx));
        wait_ticking(cx, "fetched", |cx| !wb.read_with(cx, |wb, _| wb.sync_running_for_test()) && status(&wb, cx).is_some_and(|s| s.behind > 0));
    };
    let press = |cx: &mut VisualTestContext, serial: u64, index: usize| {
        wb.update_in(cx, |wb, window, cx| wb.press_notification_button_for_test(serial, index, window, cx));
        cx.run_until_parked();
    };
    assert_eq!(question(cx), None, "nothing to pull: nothing to ask");
    f.push_elsewhere("a.txt", "a\n");
    fetch(cx);
    let serial = question(cx).expect("asked");
    // It waits for whatever was on screen (the fetch's own message), then its card shows.
    wb.update(cx, |wb, cx| {
        if wb.notice_text().as_deref() != Some(QUESTION) {
            wb.dismiss_notice();
        }
        wb.track_notice(cx);
        cx.notify();
    });
    assert_eq!(notice(&wb, cx), QUESTION);
    // Its card carries the three answers, each a control named by its label.
    cx.run_until_parked();
    let painted = |cx: &mut VisualTestContext, key: &str| {
        let key = key.to_string();
        wb.update_in(cx, move |_, window, cx| crate::a11y_controls::bounds_of(cx, window, "Information", &key).is_some())
    };
    assert!(painted(cx, "toast-action") && painted(cx, "toast-action-1") && painted(cx, "toast-action-2"), "three buttons on the card");

    // "Not Now": gone, nothing written or remembered, and the next fetch does not ask again.
    press(cx, serial, 1);
    assert_eq!(question(cx), None);
    assert_eq!(wb.read_with(cx, |wb, _| wb.state_value_for_test("git.autoPull.offer")), None);
    refresh(&wb, cx);
    cx.run_until_parked();
    assert_eq!(question(cx), None, "not on every fetch");

    // Asked again (as on the next start): "Pull Automatically" writes the setting and pulls without another fetch period.
    wb.update(cx, |wb, cx| wb.ask_auto_pull_again_for_test(cx));
    let serial = question(cx).expect("asked again");
    press(cx, serial, 0);
    wait_ticking(cx, "pulled at once", |cx| f.dir.join("a.txt").exists() && !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
    let written = std::fs::read_to_string(config.join("settings.jsonc")).unwrap_or_default();
    assert!(written.contains("\"git.autoPull\": \"always\""), "{written}");

    // The "…" menu shows it checked, and turns it off again.
    let point = gpui::point(gpui::px(80.), gpui::px(80.));
    scm.update(cx, |_, cx| cx.emit(crate::scm::ScmEvent::MoreActions(point)));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_checked_for_test("Pull Automatically", cx)), Some(true));
    wb.update(cx, |wb, cx| wb.select_menu_for_test("Pull Automatically", cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<Settings>().git_auto_pull.clone()), "off");

    // "Don't Ask Again" is kept in the state: a new session does not ask.
    f.push_elsewhere("b.txt", "b\n");
    fetch(cx);
    wb.update(cx, |wb, cx| wb.ask_auto_pull_again_for_test(cx));
    let serial = question(cx).expect("asked in the new session");
    press(cx, serial, 2);
    assert_eq!(wb.read_with(cx, |wb, _| wb.state_value_for_test("git.autoPull.offer")).as_deref(), Some("never"));
    wb.update(cx, |wb, cx| wb.ask_auto_pull_again_for_test(cx));
    assert_eq!(question(cx), None, "never again");
    let _ = std::fs::remove_dir_all(&config);
}

/// "open" pulls once per repository and session; "off" never does, however many fetches.
#[gpui::test]
fn auto_pull_on_open_pulls_once_and_off_never(cx: &mut TestAppContext) {
    let f = Fixture::new("sync-autopull-open");
    let (wb, cx) = opened(cx, &f, auto_pull("off"));
    f.push_elsewhere("a.txt", "a\n");
    // Fetching on its own (autofetch is off, autopull is off: nothing runs by itself, and a fetch by hand only fetches).
    wb.update(cx, |wb, cx| wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx));
    wait_ticking(cx, "the fetch", |cx| {
        !wb.read_with(cx, |wb, _| wb.sync_running_for_test()) && git_in(&f.dir, &["rev-list", "--count", "HEAD..origin/main"]).trim() == "1"
    });
    assert!(!wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)), "nothing is on, nothing runs");
    assert!(!f.dir.join("a.txt").exists());

    wb.update(cx, |_, cx| cx.set_global(auto_pull("open")));
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "pulled on open", |cx| f.dir.join("a.txt").exists() && !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
    f.push_elsewhere("b.txt", "b\n");
    assert!(wb.update(cx, |wb, cx| wb.autofetch_for_test(true, cx)));
    wait_ticking(cx, "fetched, not pulled", |cx| {
        !wb.read_with(cx, |wb, _| wb.sync_running_for_test()) && git_in(&f.dir, &["rev-list", "--count", "HEAD..origin/main"]).trim() == "1"
    });
    assert!(!f.dir.join("b.txt").exists(), "the session's one automatic pull is spent");
}

/// A sync rewrites the working tree and a checkout or a stash rewrites the index: neither starts under the other, and the one
/// that was refused says so.
#[gpui::test]
fn a_sync_and_a_local_git_command_never_run_at_once(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let f = Fixture::new("sync-vs-local");
    let (wb, cx) = opened(cx, &f, quiet());
    // A local command that is still running: the sync does not start.
    let (release, held) = std::sync::mpsc::channel::<()>();
    wb.update(cx, |wb, cx| {
        wb.git_task_for_test(
            move |_| {
                let _ = held.recv_timeout(std::time::Duration::from_secs(20));
                Ok("done".into())
            },
            cx,
        )
    });
    wb.update(cx, |wb, cx| wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx));
    assert!(!wb.read_with(cx, |wb, _| wb.sync_running_for_test()), "the sync did not start");
    assert_eq!(notice(&wb, cx), "Another Git command is still running: try again when it is done.");
    release.send(()).unwrap();
    wait_ticking(cx, "the command ends", |cx| notice(&wb, cx) == "done");
    wb.update(cx, |wb, cx| wb.sync_for_test(vec![crate::git::SyncOp::Fetch], cx));
    assert!(wb.read_with(cx, |wb, _| wb.sync_running_for_test()), "nothing in the way: it starts");
    // A sync that is running: the local command does not start, and its closure never runs.
    let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = ran.clone();
    wb.update(cx, |wb, cx| {
        wb.git_task_for_test(
            move |_| {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok("x".into())
            },
            cx,
        )
    });
    assert_eq!(notice(&wb, cx), "A sync is running: try again when it is done.");
    wait_ticking(cx, "the sync ends", |cx| !wb.read_with(cx, |wb, _| wb.sync_running_for_test()));
    assert!(!ran.load(std::sync::atomic::Ordering::SeqCst));
}
