//! The Output panel's Git channel: the git commands run on the window's host, with their exit code, duration and error
//! output, credentials taken out; opened from the palette and Source Control's "…" menu, locally and over SSH.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_integration_tests::wait_secs;
use crate::qa_workbench_tests::{fresh, open, setup};

fn run(wb: &Entity<Workbench>, command: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

fn repo(name: &str) -> PathBuf {
    let dir = fresh(name);
    crate::test_git::init_by_copy(&dir);
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    dir
}

fn shown(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |wb, _| wb.output_channel_lines())
}

/// This computer under a label of the test's own: the log keeps the last commands of each machine, and the other tests
/// run git on this computer at the same time, enough to push this test's commands out.
fn this_computer(test: &str) -> Arc<dyn Host> {
    Arc::new(host::local().with_label(format!("Local · {test}")))
}

/// The shown commands run in `root`, each with the lines of error output under it.
fn ours(lines: &[String], root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut mine = false;
    for line in lines {
        if !line.starts_with("    ") {
            mine = line.ends_with(&format!(" · {root}"));
        }
        if mine {
            out.push(line.clone());
        }
    }
    out
}

/// "Git: Show Output" opens the Output panel on the Git channel; it lists the commands run on this window's host, a
/// failed one with its error output, and never a credential from a URL. Clear empties this channel only.
#[gpui::test]
fn git_show_output_lists_the_commands_without_credentials(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("git-output-local");
    let (wb, cx) = setup(cx);
    wb.update(cx, |wb, _| wb.remote.host = this_computer("git-output-local"));
    open(&wb, &dir, cx);
    wait_secs(cx, 30, "the repository's status", |cx| wb.read_with(cx, |wb, _| wb.git_status().is_some()));
    let host = wb.read_with(cx, |wb, _| wb.remote.host.clone());
    let root = crate::ui::local_path(&dir);
    crate::git::git_ok(&*host, &root, &["remote", "add", "origin", "https://dogan:ghp_s3cretT0ken4567@example.invalid/o/r.git"]).unwrap();
    assert!(crate::git::git_ok(&*host, &root, &["checkout", "no-such-branch"]).is_err());
    wb.update(cx, |wb, _| wb.log_output("rust-analyzer: ready".into()));

    run(&wb, "Git: Show Output", cx);
    assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_open && wb.chrome.bottom == Bottom::Output && wb.chrome.output_channel == OutputChannel::Git));
    let all_shown = shown(&wb, cx);
    assert!(!all_shown.join("\n").contains("ghp_s3cretT0ken4567"), "no window shows the token");
    let lines = ours(&all_shown, &root);
    let all = lines.join("\n");
    assert!(!all.contains("dogan:"), "{all}");
    assert!(lines.iter().any(|l| l.contains("  git remote add origin https://***@example.invalid/o/r.git  exit 0 · ")), "{all}");
    let failed = lines.iter().position(|l| l.contains("git checkout no-such-branch  exit 1 · ")).unwrap_or_else(|| panic!("{all}"));
    assert!(lines[failed + 1].starts_with("    error: pathspec 'no-such-branch'"), "{all}");
    assert!(lines.iter().any(|l| l.contains(" status ")), "the app's own status command is there: {all}");
    assert!(!all_shown.iter().any(|l| l == "rust-analyzer: ready"), "the general log is another channel");

    wb.update(cx, |wb, cx| wb.clear_output(cx));
    assert!(ours(&shown(&wb, cx), &root).iter().all(|l| !l.contains("remote add")), "the Git channel was emptied");
    wb.update(cx, |wb, _| wb.chrome.output_channel = OutputChannel::General);
    assert_eq!(shown(&wb, cx), ["rust-analyzer: ready"], "the general log was left alone");
}

/// Source Control's "…" menu opens the same channel.
#[gpui::test]
fn the_source_control_menu_shows_git_output(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("git-output-menu");
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    wait_secs(cx, 30, "the repository's status", |cx| wb.read_with(cx, |wb, _| wb.git_status().is_some()));
    wb.update_in(cx, |wb, window, cx| wb.open_scm_menu(gpui::point(gpui::px(10.), gpui::px(10.)), window, cx));
    cx.run_until_parked();
    let labels = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).expect("the menu is open");
    assert_eq!(labels.last().map(String::as_str), Some("Show Git Output"), "{labels:?}");
    wb.update(cx, |wb, cx| wb.select_menu_item_for_test("Show Git Output", cx));
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.chrome.bottom == Bottom::Output && wb.chrome.output_channel == OutputChannel::Git));
}

/// On an SSH host the commands run there are listed in that window, apart from this computer's.
#[gpui::test]
fn git_output_on_an_ssh_host(cx: &mut TestAppContext) {
    let Some(_sshd) = crate::test_sshd::start("git-output-ssh") else { return };
    let _en = crate::i18n::LangGuard::set("en");
    let dir = repo("git-output-ssh");
    let (wb, cx) = setup(cx);
    let wait = |cx: &mut VisualTestContext, what: &str, mut done: Box<dyn FnMut(&mut VisualTestContext) -> bool>| {
        wait_secs(cx, 30, what, |cx| {
            cx.executor().advance_clock(Duration::from_millis(300));
            done(cx)
        });
    };
    wb.update_in(cx, |wb, window, cx| wb.connect(crate::test_sshd::ALIAS.into(), window, cx));
    let ready = wb.clone();
    wait(cx, "connected", Box::new(move |cx| ready.read_with(cx, |wb, _| wb.ports_ready())));
    let path = crate::ui::local_path(&dir);
    wb.update_in(cx, |wb, window, cx| wb.open_path(&path, window, cx));
    let status = wb.clone();
    wait(cx, "the repository's status over SSH", Box::new(move |cx| status.read_with(cx, |wb, _| wb.git_status().is_some())));
    let label = format!("ssh://{}", crate::test_sshd::ALIAS);
    assert_eq!(wb.read_with(cx, |wb, _| wb.remote_host_label_for_test()), Some(label));
    // A command on this computer, in a folder of its own: not this window's machine.
    let local = repo("git-output-ssh-local");
    let local_root = crate::ui::local_path(&local);
    let other = this_computer("git-output-ssh");
    crate::git::git_ok(&*other, &local_root, &["status"]).unwrap();
    run(&wb, "Git: Show Output", cx);
    let lines = shown(&wb, cx);
    assert!(ours(&lines, &path).iter().any(|l| l.contains(" status ")), "{lines:#?}");
    assert!(ours(&lines, &local_root).is_empty(), "this computer's commands are not listed: {lines:#?}");
    let kept = crate::git_log::lines(&crate::git_log::entries(&other.label()));
    assert!(ours(&kept, &local_root).iter().any(|l| l.contains(" status ")), "they are kept for this computer");
}

/// What a window runs on its own (opening a repository, Source Control, refreshes) only reads: none of it takes the
/// share of the commands the user runs.
#[gpui::test]
fn the_background_reads_of_a_window_are_kept_as_reads(cx: &mut TestAppContext) {
    let dir = repo("git-output-background");
    let (wb, cx) = setup(cx);
    wb.update(cx, |wb, _| wb.remote.host = this_computer("git-output-background"));
    open(&wb, &dir, cx);
    wait_secs(cx, 30, "the repository's status", |cx| wb.read_with(cx, |wb, _| wb.git_status().is_some()));
    run(&wb, "View: Source Control", cx);
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    for _ in 0..20 {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    }
    let label = wb.read_with(cx, |wb, _| wb.remote.host.label());
    let kept = crate::git_log::entries(&label);
    assert!(kept.len() > 3, "the window read the repository: {kept:#?}");
    let operations: Vec<&str> = kept.iter().filter(|e| !e.read).map(|e| e.command.as_str()).collect();
    assert!(operations.is_empty(), "{operations:#?}");
}
