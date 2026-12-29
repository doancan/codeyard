//! The Amend and Stash buttons under Commit: they act on the real repository, ask before rewriting a commit that is already
//! pushed, and stay out of the way when there is nothing to do.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::git::{Change, Mark};
use crate::qa_integration_tests::{git_in, repo, repo_with_remote, setup_with, wait_ticking};
use crate::settings::Settings;
use crate::workbench::Workbench;

fn open<'a>(cx: &'a mut TestAppContext, dir: &std::path::Path) -> (Entity<Workbench>, Entity<ScmPanel>, &'a mut VisualTestContext) {
    let (wb, cx) = setup_with(cx, Settings { lsp_enabled: false, hot_exit: false, git_autofetch: false, ..Default::default() });
    wb.update_in(cx, |wb, window, cx| {
        wb.open_path(dir.to_str().unwrap(), window, cx);
        wb.run_command_for_test("View: Source Control", window, cx);
    });
    let scm = wb.read_with(cx, |wb, _| wb.scm_panel());
    cx.simulate_resize(gpui::size(px(1000.), px(900.)));
    wait_ticking(cx, "the graph", |cx| scm.read_with(cx, |s, _| s.graph.is_some() && s.status.is_some()));
    (wb, scm, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str, modifiers: Modifiers) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not drawn")).center();
    cx.simulate_click(at, modifiers);
}

fn stash_count(dir: &std::path::Path) -> usize {
    git_in(dir, &["stash", "list"]).lines().count()
}

fn commit_count(dir: &std::path::Path) -> usize {
    git_in(dir, &["rev-list", "--count", "HEAD"]).trim().parse().unwrap()
}

fn refresh(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update(cx, |wb, cx| wb.refresh_git(0, cx));
}

#[gpui::test]
fn stash_puts_tracked_changes_aside_and_shift_takes_new_files_too(cx: &mut TestAppContext) {
    let dir = repo("quick-stash");
    let (wb, scm, cx) = open(cx, &dir);
    // Nothing to stash: the button is there and does nothing.
    assert!(cx.debug_bounds("scm-quick-stash").is_some());
    click(cx, "scm-quick-stash", Modifiers::none());
    cx.run_until_parked();
    assert_eq!(stash_count(&dir), 0);
    // A change to a tracked file, and a new file beside it.
    std::fs::write(dir.join("README.md"), "changed\n").unwrap();
    std::fs::write(dir.join("new.txt"), "new\n").unwrap();
    refresh(&wb, cx);
    wait_ticking(cx, "both changes", |cx| scm.read_with(cx, |s, _| s.status.as_ref().is_some_and(|st| st.changes.len() == 2)));
    click(cx, "scm-quick-stash", Modifiers::none());
    wait_ticking(cx, "stashed", |_| stash_count(&dir) == 1);
    assert_ne!(std::fs::read_to_string(dir.join("README.md")).unwrap(), "changed\n", "the tracked change is parked");
    assert!(dir.join("new.txt").exists(), "a new file stays unless asked for");
    wait_ticking(cx, "the stash is listed", |cx| scm.read_with(cx, |s, _| s.stash_count() == 1));
    // With Shift the new file goes too.
    refresh(&wb, cx);
    wait_ticking(cx, "only the new file is left", |cx| scm.read_with(cx, |s, _| s.status.as_ref().is_some_and(|st| st.changes.len() == 1)));
    std::fs::write(dir.join("README.md"), "again\n").unwrap();
    refresh(&wb, cx);
    wait_ticking(cx, "two changes again", |cx| scm.read_with(cx, |s, _| s.status.as_ref().is_some_and(|st| st.changes.len() == 2)));
    click(cx, "scm-quick-stash", Modifiers::shift());
    wait_ticking(cx, "second stash", |_| stash_count(&dir) == 2);
    assert!(!dir.join("new.txt").exists(), "Shift takes the new file along");
}

#[gpui::test]
fn stash_with_only_new_files_takes_them(cx: &mut TestAppContext) {
    let dir = repo("quick-stash-new");
    let (wb, scm, cx) = open(cx, &dir);
    std::fs::write(dir.join("only-new.txt"), "x\n").unwrap();
    refresh(&wb, cx);
    wait_ticking(cx, "the new file", |cx| scm.read_with(cx, |s, _| s.status.as_ref().is_some_and(|st| st.changes.len() == 1)));
    click(cx, "scm-quick-stash", Modifiers::none());
    wait_ticking(cx, "stashed", |_| stash_count(&dir) == 1);
    assert!(!dir.join("only-new.txt").exists(), "nothing else to stash: the new file is what is stashed");
}

#[gpui::test]
fn amend_adds_the_staged_changes_to_a_commit_that_is_only_here_without_asking(cx: &mut TestAppContext) {
    let dir = repo("quick-amend");
    let (wb, scm, cx) = open(cx, &dir);
    let before = commit_count(&dir);
    std::fs::write(dir.join("extra.txt"), "extra\n").unwrap();
    git_in(&dir, &["add", "extra.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged", |cx| scm.read_with(cx, |s, _| s.status.as_ref().is_some_and(|st| st.staged().count() == 1)));
    click(cx, "scm-quick-amend", Modifiers::none());
    wait_ticking(cx, "amended", |_| git_in(&dir, &["show", "--name-only", "--format=", "HEAD"]).contains("extra.txt"));
    assert_eq!(commit_count(&dir), before, "the commit was replaced, not added to");
    assert!(!cx.has_pending_prompt(), "nobody else has this commit: no question");
}

#[gpui::test]
fn amend_asks_before_it_rewrites_a_commit_that_is_already_pushed(cx: &mut TestAppContext) {
    let (dir, bare, other) = repo_with_remote("quick-amend-pushed");
    let (wb, scm, cx) = open(cx, &dir);
    let head = git_in(&dir, &["rev-parse", "HEAD"]);
    std::fs::write(dir.join("extra.txt"), "extra\n").unwrap();
    git_in(&dir, &["add", "extra.txt"]);
    refresh(&wb, cx);
    wait_ticking(cx, "staged", |cx| scm.read_with(cx, |s, _| s.status.as_ref().is_some_and(|st| st.staged().count() == 1)));
    click(cx, "scm-quick-amend", Modifiers::none());
    wait_ticking(cx, "the question", |cx| cx.has_pending_prompt());
    assert_eq!(git_in(&dir, &["rev-parse", "HEAD"]), head, "nothing happens before the answer");
    // No: it stays as it was.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(git_in(&dir, &["rev-parse", "HEAD"]), head);
    // Yes: it is amended.
    click(cx, "scm-quick-amend", Modifiers::none());
    wait_ticking(cx, "the question again", |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Amend");
    wait_ticking(cx, "amended", |_| git_in(&dir, &["rev-parse", "HEAD"]) != head);
    for p in [&dir, &bare, &other] {
        let _ = std::fs::remove_dir_all(p);
    }
}

#[gpui::test]
fn the_buttons_do_nothing_while_conflicts_wait(cx: &mut TestAppContext) {
    let dir = repo("quick-conflict");
    let (wb, scm, cx) = open(cx, &dir);
    let st = scm.read_with(cx, |s, _| s.status.clone().unwrap());
    let conflicted = Status { changes: vec![Change { path: "f.txt".into(), orig: None, staged: None, unstaged: Some(Mark::Conflict) }], ..(*st).clone() };
    scm.update(cx, |s, cx| {
        s.status = Some(std::sync::Arc::new(conflicted));
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "scm-quick-stash", Modifiers::none());
    click(cx, "scm-quick-amend", Modifiers::none());
    cx.run_until_parked();
    assert_eq!(stash_count(&dir), 0);
    assert!(!cx.has_pending_prompt());
    let _ = wb;
}

/// Undo and amend count first whether others have the commit. Without an answer nothing is asked and nothing is changed.
#[cfg(unix)]
#[gpui::test]
fn undo_and_amend_stop_when_the_commit_cannot_be_checked(cx: &mut TestAppContext) {
    let (dir, _, _) = repo_with_remote("quick-unknown");
    let (_, scm, cx) = open(cx, &dir);
    let head = git_in(&dir, &["rev-parse", "HEAD"]);
    type Press = fn(&mut ScmPanel, &mut gpui::Window, &mut Context<ScmPanel>);
    let actions: [(Press, &'static str); 3] =
        [(ScmPanel::undo_last_commit, "rev-parse"), (ScmPanel::undo_last_commit, "for-each-ref"), (ScmPanel::commit_amend, "for-each-ref")];
    for (press, question) in actions {
        let host = std::sync::Arc::new(crate::git::unknown_tests::Dropping::new().before(&[question]));
        scm.update_in(cx, |s, window, cx| {
            s.host = host.clone();
            s.result = None;
            press(s, window, cx);
        });
        wait_ticking(cx, "the answer", |cx| scm.read_with(cx, |s, _| s.result.is_some()));
        assert!(host.dropped(), "{question}");
        assert!(scm.read_with(cx, |s, _| s.result.as_ref().is_some_and(|(_, failed)| *failed)), "{question}");
        assert_eq!(git_in(&dir, &["rev-parse", "HEAD"]), head, "{question}");
    }
}

/// Staging marks a conflict as resolved, so a file whose markers cannot be looked for stays as it is.
#[cfg(unix)]
#[gpui::test]
fn a_conflicted_file_that_cannot_be_read_is_not_staged(cx: &mut TestAppContext) {
    let (dir, _, _) = repo_with_remote("quick-unreadable");
    let (_, scm, cx) = open(cx, &dir);
    git_in(&dir, &["checkout", "-q", "-b", "other"]);
    std::fs::write(dir.join("README.md"), "theirs\n").unwrap();
    git_in(&dir, &["commit", "-q", "-am", "theirs"]);
    git_in(&dir, &["checkout", "-q", "-"]);
    std::fs::write(dir.join("README.md"), "ours\n").unwrap();
    git_in(&dir, &["commit", "-q", "-am", "ours"]);
    let root = dir.to_string_lossy().into_owned();
    assert_eq!(crate::git::merge(&host::local(), &root, "other"), Ok(true));
    let st = std::sync::Arc::new(crate::git::status_for(&host::local(), &root, true).unwrap().unwrap());
    let stage = |cx: &mut VisualTestContext, host: std::sync::Arc<dyn host::Host>| {
        scm.update(cx, |s, cx| {
            s.host = host;
            s.status = Some(st.clone());
            s.result = None;
            s.stage(vec!["README.md".into()], cx);
        });
    };
    let unmerged = || git_in(&dir, &["ls-files", "-u"]);
    let before = unmerged();
    stage(cx, std::sync::Arc::new(crate::git::unknown_tests::Dropping::new().before(&["Read"])));
    wait_ticking(cx, "the answer", |cx| scm.read_with(cx, |s, _| s.result.is_some()) || unmerged() != before);
    let result = scm.read_with(cx, |s, _| s.result.clone());
    assert_eq!(unmerged(), before, "{result:?}");
    assert!(result.is_some_and(|(why, failed)| failed && why.contains("README.md")));
    // Deleting the file is a way to resolve the conflict.
    std::fs::remove_file(dir.join("README.md")).unwrap();
    stage(cx, std::sync::Arc::new(host::local()));
    wait_ticking(cx, "the file is staged", |_| unmerged().is_empty());
}

fn merge_other(dir: &std::path::Path) {
    assert_eq!(crate::git::merge(&host::local(), &crate::ui::local_path(dir), "other"), Ok(true));
}

/// Press Stage on `rel`, which a merge left in conflict. `None`: the index has no conflict afterwards; otherwise the message.
fn stage_conflicted(scm: &Entity<ScmPanel>, cx: &mut VisualTestContext, dir: &std::path::Path, rel: &str) -> Option<String> {
    let root = crate::ui::local_path(dir);
    let st = std::sync::Arc::new(crate::git::status_for(&host::local(), &root, true).unwrap().unwrap());
    assert!(st.changes.iter().any(|c| c.path == rel && c.unstaged == Some(Mark::Conflict)), "{:?}", st.changes);
    scm.update(cx, |s, cx| {
        s.status = Some(st);
        s.result = None;
        s.stage(vec![rel.into()], cx);
    });
    let unmerged = || !git_in(dir, &["ls-files", "-u"]).is_empty();
    wait_ticking(cx, "the answer", |cx| scm.read_with(cx, |s, _| s.result.as_ref().is_some_and(|(_, failed)| *failed)) || !unmerged());
    unmerged().then(|| scm.read_with(cx, |s, _| s.result.as_ref().map(|(why, _)| why.to_string())).unwrap_or_default())
}

/// A submodule is a folder: it has no text and no markers, and staging it is the only way to resolve it.
#[gpui::test]
fn a_conflicted_submodule_can_be_marked_as_resolved(cx: &mut TestAppContext) {
    let (library, dir) = (repo("quick-library"), repo("quick-submodule"));
    git_in(&dir, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &crate::ui::local_path(&library), "lib"]);
    git_in(&dir, &["commit", "-q", "-m", "lib"]);
    let lib = dir.join("lib");
    let base = git_in(&lib, &["rev-parse", "HEAD"]);
    // Two commits of the library, neither of them after the other.
    let move_to_new_commit = |message: &str| {
        git_in(&lib, &["checkout", "-q", "--detach", base.trim()]);
        git_in(&lib, &["-c", "user.name=QA", "-c", "user.email=qa@example.com", "commit", "-q", "--allow-empty", "-m", message]);
        git_in(&dir, &["commit", "-q", "-am", message]);
    };
    git_in(&dir, &["checkout", "-q", "-b", "other"]);
    move_to_new_commit("theirs");
    git_in(&dir, &["checkout", "-q", "-"]);
    move_to_new_commit("ours");
    let (_, scm, cx) = open(cx, &dir);
    merge_other(&dir);
    assert_eq!(stage_conflicted(&scm, cx, &dir, "lib"), None);
    assert!(git_in(&dir, &["ls-files", "-s", "lib"]).starts_with("160000 "));
}

/// Git keeps where a link leads, not what is there: a folder or a file that is too large is no reason to refuse it.
#[cfg(unix)]
#[gpui::test]
fn a_conflicted_link_to_a_folder_can_be_marked_as_resolved(cx: &mut TestAppContext) {
    let dir = repo("quick-link");
    let link_to = |target: &str| {
        let _ = std::fs::remove_file(dir.join("link"));
        std::os::unix::fs::symlink(target, dir.join("link")).unwrap();
        git_in(&dir, &["add", "link"]);
        git_in(&dir, &["commit", "-q", "-m", target]);
    };
    link_to("nowhere");
    git_in(&dir, &["checkout", "-q", "-b", "other"]);
    link_to(".");
    git_in(&dir, &["checkout", "-q", "-"]);
    link_to("src");
    let (_, scm, cx) = open(cx, &dir);
    merge_other(&dir);
    assert_eq!(stage_conflicted(&scm, cx, &dir, "link"), None);
    assert!(git_in(&dir, &["ls-files", "-s", "link"]).starts_with("120000 "));
}

/// Above the read limit the markers cannot be looked for here; the message names the way that is left.
#[gpui::test]
fn a_conflicted_file_above_the_read_limit_names_the_way_on(cx: &mut TestAppContext) {
    let dir = repo("quick-large");
    let write = |text: &str| {
        std::fs::write(dir.join("README.md"), text).unwrap();
        git_in(&dir, &["commit", "-q", "-am", text]);
    };
    git_in(&dir, &["checkout", "-q", "-b", "other"]);
    write("theirs");
    git_in(&dir, &["checkout", "-q", "-"]);
    write("ours");
    let (_, scm, cx) = open(cx, &dir);
    merge_other(&dir);
    std::fs::File::options().write(true).open(dir.join("README.md")).unwrap().set_len(proto::MAX_FILE + 1).unwrap();
    let why = stage_conflicted(&scm, cx, &dir, "README.md").expect("it is not staged");
    assert!(why.contains("README.md") && why.contains("32 MB") && why.contains("git add"), "{why}");
}
