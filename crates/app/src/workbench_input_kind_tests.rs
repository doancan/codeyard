//! Each text field checks its answer by what it asks for: a repository address is not held to the rule of a file or
//! remote name. The forms are driven as the user drives them (typed, then Enter on the picker's row), against real git.

use super::*;
use crate::git;
use crate::qa_integration_tests::{git_in, repo, repo_with_remote, wait_ticking};
use crate::workbench::git_glue::BranchOp;
use gpui::{TestAppContext, VisualTestContext};
use std::sync::Arc;

/// Address forms git takes: URLs, scp-like, local paths (Windows ones too).
const ADDRESSES: [&str; 8] = [
    "https://github.com/org/repo.git",
    "git@github.com:org/repo.git",
    "ssh://git@host.example:2222/org/repo.git",
    "file:///srv/git/repo.git",
    r"C:\Users\me\repos\my repo.git",
    "C:/Users/me/repos/repo.git",
    "../sibling/repo.git",
    "~/src/çalışma.git",
];

fn in_repo<'a>(cx: &'a mut TestAppContext, root: &std::path::Path) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update(cx, |wb, _| wb.vcs.status = Some(Arc::new(git::Status { root: crate::ui::local_path(root), ..Default::default() })));
    (wb, cx)
}

fn typed(wb: &Entity<Workbench>, cx: &mut VisualTestContext, text: &str) -> Vec<String> {
    wb.update(cx, |wb, cx| wb.set_overlay_query_for_test(text.into(), cx));
    wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).expect("the form is open")
}

#[gpui::test]
fn a_remote_is_added_from_any_address_and_keeps_the_name_rule(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let root = repo("add-remote-address");
    let bare = root.with_extension("upstream.git");
    let _ = std::fs::remove_dir_all(&bare);
    git_in(root.parent().unwrap(), &["init", "-q", "--bare", &crate::ui::local_path(&bare)]);
    let (wb, cx) = in_repo(cx, &root);
    wb.update_in(cx, |wb, window, cx| wb.git_add_remote(window, cx));
    for url in ADDRESSES {
        assert_eq!(typed(&wb, cx, &format!("upstream {url}")), [format!("Add remote “upstream {url}”")]);
    }
    assert_eq!(typed(&wb, cx, "up/stream https://host/r.git"), ["Names can't contain / or be . or .."]);
    assert_eq!(typed(&wb, cx, "https://github.com/org/repo.git"), ["Enter the remote as: name url"]);
    assert_eq!(typed(&wb, cx, "upstream --upload-pack=touch"), ["“--upload-pack=touch” is not a usable remote URL"]);
    let path = crate::ui::local_path(&bare);
    typed(&wb, cx, &format!("upstream {path}"));
    cx.simulate_keystrokes("enter");
    wait_ticking(cx, "the remote", |_| git_in(&root, &["remote"]).lines().any(|r| r == "upstream"));
    assert_eq!(git_in(&root, &["remote", "get-url", "upstream"]).trim(), path);
    git_in(&root, &["push", "-q", "upstream", "HEAD:refs/heads/main"]);
    assert_eq!(git_in(&bare, &["rev-parse", "main"]), git_in(&root, &["rev-parse", "HEAD"]));
}

#[gpui::test]
fn a_remote_url_is_edited_to_any_address(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (root, bare, _) = repo_with_remote("set-remote-address");
    git_in(&root, &["remote", "set-url", "origin", "https://example.invalid/org/original.git"]);
    let (wb, cx) = in_repo(cx, &root);
    wb.update_in(cx, |wb, window, cx| wb.run_ref_op(crate::ui::local_path(&root), BranchOp::SetRemoteUrl, "origin".into(), window, cx));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).unwrap(), ["Set URL “https://example.invalid/org/original.git”"]);
    for url in ADDRESSES {
        assert_eq!(typed(&wb, cx, url), [format!("Set URL “{url}”")]);
    }
    let path = crate::ui::local_path(&bare);
    typed(&wb, cx, &path);
    cx.simulate_keystrokes("enter");
    wait_ticking(cx, "the new URL", |_| git_in(&root, &["remote", "get-url", "origin"]).trim() == path);
    git_in(&root, &["fetch", "-q", "origin"]);
}

#[gpui::test]
fn a_repository_is_cloned_from_any_address(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (root, bare, _) = repo_with_remote("clone-address");
    let target = root.with_extension("cloned");
    let _ = std::fs::remove_dir_all(&target);
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update_in(cx, |wb, window, cx| wb.clone_repository(&CloneRepository, window, cx));
    for url in ADDRESSES {
        assert_eq!(typed(&wb, cx, url), [format!("Next “{url}”")]);
    }
    let url = format!("file://{}", crate::ui::local_path(&bare).replace('\\', "/"));
    typed(&wb, cx, &url);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.overlay_query(cx)), Some(format!("~/{}", bare.file_stem().unwrap().to_string_lossy())), "the folder is asked next");
    let folder = crate::ui::local_path(&target);
    assert_eq!(typed(&wb, cx, &folder), [format!("Clone “{folder}”")]);
    cx.simulate_keystrokes("enter");
    wait_ticking(cx, "the clone", |_| target.join(".git/HEAD").exists() && target.join("README.md").exists());
    assert_eq!(git_in(&target, &["rev-parse", "HEAD"]), git_in(&root, &["rev-parse", "HEAD"]));
}

#[test]
fn every_text_field_checks_what_it_asks_for() {
    use crate::picker::InputKind;
    let kind = |purpose: InputPurpose| input_kind(&purpose);
    let root = || String::from("/repo");
    assert!(kind(InputPurpose::CloneUrl) == InputKind::Url);
    assert!(kind(InputPurpose::SetRemoteUrl { root: root(), name: "origin".into(), original: String::new() }) == InputKind::Url);
    assert!(kind(InputPurpose::AddRemote { root: root() }) == InputKind::Remote);
    assert!(kind(InputPurpose::RenameRemote { root: root(), old: "origin".into() }) == InputKind::Name);
    // Branch names hold slashes (`feature/x`), as a new branch already did.
    assert!(kind(InputPurpose::RenameBranch { root: root(), old: "main".into() }) == InputKind::Path);
    assert!(kind(InputPurpose::CreateBranchFrom { root: root(), start: "main".into() }) == InputKind::Path);
    // Free text: paths, expressions, patterns, messages, values.
    for purpose in [
        InputPurpose::AddWorktree { root: root() },
        InputPurpose::CompareFolder { first: None },
        InputPurpose::AddWatch,
        InputPurpose::FilterLog { path: "/log".into() },
        InputPurpose::StashNamed { repo: None },
        InputPurpose::Setting { key: "terminal.shell" },
        InputPurpose::SaveCommand,
        InputPurpose::SaveLocalCopy { from: "/remote/notes.txt".into() },
    ] {
        assert!(kind(purpose) == InputKind::Value);
    }
}
