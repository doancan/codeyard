//! "Clone Git Repository…": the address, then the folder; `git clone` then runs as the program of a new terminal (no
//! shell, nothing typed into it), so credential, passphrase and host-key prompts, progress and Ctrl+C work as in any
//! terminal, on this computer and over SSH alike, with no time limit. A clean exit opens the folder as a project of its own.

use gpui::{Context, Window};
use host::Host;

use super::{CloneRepository, InputPurpose, Notice, NoticeSource, Workbench};
use crate::i18n::{t, tf};
use crate::terminal::Launch;
use state::RecentWorkspace;

/// Folder name from a repo URL: "https://x/y/repo.git" → "repo", "git@h:u/r" → "r".
pub fn repo_name(url: &str) -> String {
    let t = url.trim().trim_end_matches('/').trim_end_matches(".git");
    t.rsplit(['/', ':']).next().unwrap_or("").to_string()
}

/// The clone's program and arguments, run as they are (no shell): `--` keeps an address that starts with `-` from being
/// read as an option.
pub(crate) fn clone_argv(url: &str, target: &str) -> Vec<String> {
    ["git", "clone", "--progress", "--", url, target].map(str::to_owned).to_vec()
}

/// `url` as it may be shown: a password or token in it (`https://user:token@host/…`) is left out.
pub(crate) fn display_url(url: &str) -> String {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        let authority = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        if let Some(at) = rest[..authority].rfind('@') {
            return format!("{scheme}://{}", &rest[at + 1..]);
        }
    }
    url.to_owned()
}

/// The folder `typed` names: `~` is the home folder and a relative path is taken from it (`home` is asked only then).
pub(crate) fn resolve_target(typed: &str, home: impl FnOnce() -> Option<String>) -> Result<String, String> {
    let typed = typed.trim();
    let trimmed = typed.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Err(t("Type the folder to clone into.").to_owned());
    }
    if typed.starts_with('/') || std::path::Path::new(typed).is_absolute() {
        return Ok(trimmed.to_owned());
    }
    let home = home().ok_or_else(|| t("Could not find the home folder; type an absolute path.").to_owned())?;
    let home = home.trim_end_matches('/');
    Ok(match trimmed.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        Some(_) => return Err(t("Only your own home folder can be written as ~; type the full path.").to_owned()),
        None => format!("{home}/{trimmed}"),
    })
}

/// The clone may go into `target`: it does not exist yet, or it is an empty folder.
pub(crate) fn validate_target(host: &dyn Host, target: &str) -> Result<(), String> {
    let meta = match host.stat(target) {
        Err(host::HostError::Op(proto::Error::NotFound(_))) => return Ok(()),
        other => other.map_err(|e| e.to_string())?,
    };
    if meta.kind != proto::Kind::Dir {
        return Err(tf("{} already exists and is not a folder.", &[&target]));
    }
    match host.read_dir(target) {
        Ok(entries) if entries.is_empty() => Ok(()),
        Ok(_) => Err(tf("{} is not empty: choose a new or an empty folder.", &[&target])),
        Err(e) => Err(e.to_string()),
    }
}

/// How the clone ended, once it has: only a reported exit code 0 is a success (a missing code, a signal, or a program
/// that could not start is a failure). `None` while it runs.
pub(crate) fn clone_outcome(exited: bool, code: Option<i32>, launch_failed: bool) -> Option<bool> {
    (exited || launch_failed).then_some(!launch_failed && code == Some(0))
}

/// The home folder on `host` (the SSH server's for a remote project).
fn home_on(host: &dyn Host) -> Option<String> {
    if host.is_remote() {
        let out = host.exec("printenv", &["HOME"], None, None).ok().filter(|o| o.ok())?;
        Some(out.stdout_str().trim().to_owned()).filter(|h| !h.is_empty())
    } else {
        dirs::home_dir().map(|h| h.to_string_lossy().into_owned())
    }
}

impl Workbench {
    /// "Clone Git Repository…": URL, then target folder; the folder opens once cloned.
    pub(super) fn clone_repository(&mut self, _: &CloneRepository, window: &mut Window, cx: &mut Context<Self>) {
        self.show_input(InputPurpose::CloneUrl, t("Next"), t("Repository URL (https://… or git@host:owner/repo)"), "", window, cx);
    }

    pub(super) fn ask_clone_target(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let url = url.trim().to_string();
        if url.is_empty() {
            return;
        }
        let name = repo_name(&url);
        if name.is_empty() {
            self.notify(NoticeSource::App, Notice::Error(t("That does not look like a repository address.").into()));
            cx.notify();
            return;
        }
        let initial = format!("~/{name}");
        self.show_input(InputPurpose::CloneTarget { url }, t("Clone"), t("Folder to clone into"), &initial, window, cx);
    }

    /// Resolve and check the folder on the project's host (off the UI thread: it may be an SSH round trip), then start
    /// the clone.
    pub(super) fn run_clone(&mut self, url: String, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        let checked = cx.background_executor().spawn(async move {
            let target = resolve_target(&target, || home_on(host.as_ref()))?;
            validate_target(host.as_ref(), &target).map(|()| target)
        });
        cx.spawn_in(window, async move |this, cx| {
            let checked = checked.await;
            this.update_in(cx, |this, window, cx| match checked {
                Ok(target) => this.start_clone(url, target, window, cx),
                Err(e) => {
                    this.notify(NoticeSource::App, Notice::Error(tf("Can't clone into that folder: {}", &[&e]).into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Run `git clone` in a new terminal of this project; it opens the folder as a project of its own when it succeeds.
    pub(super) fn start_clone(&mut self, url: String, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let mut argv = clone_argv(&url, &target).into_iter();
        let launch = Launch { shell: argv.next(), args: Some(argv.collect()), ..Launch::default() };
        // Not kept on a daemon session: its token would never be saved (see below), so a clone left running when the app quits
        // would go on unseen, perhaps waiting at a password prompt. On the project's own host it ends with the app.
        let Some(term) = self.spawn_terminal_on(self.remote.host.clone(), false, None, launch, window, cx) else { return };
        // Transient before it is listed anywhere: no save of the session may ever hold the clone.
        term.update(cx, |t, _| {
            t.mark_transient();
            t.set_fixed_title(format!("git clone {}", repo_name(&url)));
        });
        // Once: the observer hears every later redraw of the finished terminal too. It goes with the terminal.
        let mut target = Some(target);
        cx.observe_in(&term, window, move |this, term, window, cx| {
            let view = term.read(cx);
            if let Some(success) = clone_outcome(view.has_exited(), view.exit_code(), view.launch_failed())
                && let Some(target) = target.take()
            {
                this.clone_finished(target, success, window, cx);
            }
        })
        .detach();
        self.terminals.push(term);
        self.active_terminal = self.terminals.len() - 1;
        self.chrome.panel_open = true;
        self.chrome.bottom = super::Bottom::Terminal;
        self.focus_terminal(window, cx);
        self.notify(NoticeSource::App, Notice::Info(tf("Cloning {}…", &[&display_url(&url)]).into()));
        cx.notify();
    }

    /// The clone's terminal has ended: open the folder as a project (a new one beside this, or here in an empty window,
    /// over the same SSH host), or leave the terminal with git's own message.
    fn clone_finished(&mut self, target: String, success: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !success {
            self.notify(NoticeSource::App, Notice::Error(t("Clone failed — see the terminal").into()));
            cx.notify();
            return;
        }
        self.notify(NoticeSource::App, Notice::Info(tf("Cloned into {}.", &[&target]).into()));
        let recent = RecentWorkspace { host: self.folder_alias(), path: target, last_opened_at: 0 };
        self.open_recent(recent, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qa_integration_tests::wait_ticking;

    #[test]
    fn repo_names_come_from_the_address() {
        assert_eq!(repo_name("https://github.com/doancan/codeyard.git"), "codeyard");
        assert_eq!(repo_name("git@github.com:owner/repo"), "repo");
        assert_eq!(repo_name("https://host/a/b/"), "b");
        assert_eq!(repo_name("  /tmp/local.git "), "local");
    }

    #[test]
    fn clone_argv_never_goes_through_a_shell() {
        let url = "https://host/o/r.git; rm -rf ~";
        let argv = clone_argv(url, "/tmp/my repo");
        assert_eq!(argv, ["git", "clone", "--progress", "--", url, "/tmp/my repo"]);
        // An address that looks like an option stays an address.
        assert_eq!(clone_argv("--upload-pack=x", "/t")[4], "--upload-pack=x");
    }

    #[test]
    fn the_target_is_resolved_from_home() {
        let home = || Some("/home/me/".to_string());
        assert_eq!(resolve_target("~/src/r", home).unwrap(), "/home/me/src/r");
        assert_eq!(resolve_target("~", home).unwrap(), "/home/me");
        assert_eq!(resolve_target("src/r", home).unwrap(), "/home/me/src/r");
        assert_eq!(resolve_target("  /abs/r/ ", || panic!("home is not needed")).unwrap(), "/abs/r");
        assert!(resolve_target("~/r", || None).is_err());
        let other = resolve_target("~bob/r", home).unwrap_err();
        assert!(other.contains("full path"), "another user's home is refused, not taken as a folder named ~bob: {other}");
        assert!(resolve_target("   ", home).is_err());
    }

    #[test]
    fn a_token_in_the_address_is_never_shown() {
        assert_eq!(display_url("https://user:ghp_secret@github.com/o/r.git"), "https://github.com/o/r.git");
        assert_eq!(display_url(" https://token@host/a@b "), "https://host/a@b");
        assert_eq!(display_url("git@github.com:o/r.git"), "git@github.com:o/r.git", "an scp-style user is no secret");
        assert_eq!(display_url("https://host/o/r"), "https://host/o/r");
    }

    #[test]
    fn a_non_empty_target_is_refused() {
        let host = host::local();
        let dir = crate::qa_workbench_tests::fresh("clone-target");
        let path = |p: &str| dir.join(p).to_string_lossy().into_owned();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::create_dir_all(dir.join("full")).unwrap();
        std::fs::write(dir.join("full/README"), "x").unwrap();
        std::fs::write(dir.join("file"), "x").unwrap();
        assert_eq!(validate_target(&host, &path("missing")), Ok(()));
        assert_eq!(validate_target(&host, &path("empty")), Ok(()));
        let full = validate_target(&host, &path("full")).unwrap_err();
        assert!(full.contains("not empty"), "{full}");
        let file = validate_target(&host, &path("file")).unwrap_err();
        assert!(file.contains("not a folder"), "{file}");
    }

    #[test]
    fn a_missing_exit_code_is_a_failure() {
        assert_eq!(clone_outcome(false, None, false), None, "still running");
        assert_eq!(clone_outcome(true, Some(0), false), Some(true));
        assert_eq!(clone_outcome(true, None, false), Some(false), "killed by a signal, or the code was lost");
        assert_eq!(clone_outcome(true, Some(128), false), Some(false));
        assert_eq!(clone_outcome(false, None, true), Some(false), "git could not start");
    }

    /// The clone runs as a terminal of the project that a restart never saves (it would run the clone again); a failed
    /// clone leaves the terminal with git's message and says so.
    #[gpui::test]
    fn clone_terminals_are_not_persisted(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("clone-persist-home");
        let dir = crate::qa_workbench_tests::project("clone-persist");
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        cx.update(|_, cx| {
            let mut s = cx.global::<crate::settings::Settings>().clone();
            s.restore_session = true;
            cx.set_global(s);
        });
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        let source = dir.join("no-such-repo").to_string_lossy().into_owned();
        let target = dir.join("cloned").to_string_lossy().into_owned();
        wb.update_in(cx, |wb, window, cx| wb.start_clone(source, target, window, cx));
        let transient = wb.read_with(cx, |wb, cx| wb.terminals.iter().map(|t| t.read(cx).is_transient()).collect::<Vec<_>>());
        assert_eq!(transient, [true], "the clone runs in one new terminal");
        wait_ticking(cx, "the clone fails", |cx| crate::qa_integration_tests::notice(&wb, cx).contains("see the terminal"));
        wb.update(cx, |wb, cx| wb.persist_session(cx));
        let saved = wb
            .read_with(cx, |wb, _| {
                wb.persist.state.as_ref().and_then(|s| s.get(&super::super::term_daemon_glue::saved_terminals_key(wb.persist.workspace_id.unwrap())))
            })
            .unwrap();
        let parsed = crate::terminal_session::SavedTerminals::parse(&saved, 0).unwrap();
        assert!(parsed.terminals.is_empty(), "{saved}");
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.len()), 1, "the terminal stays with git's error");
    }

    /// A clone that succeeds opens as a project of its own; the project it was started from keeps its folder.
    #[gpui::test]
    fn a_finished_clone_opens_as_a_new_project(cx: &mut gpui::TestAppContext) {
        let base = crate::qa_workbench_tests::fresh("clone-success");
        let source = base.join("source");
        std::fs::create_dir_all(&source).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&source).output().unwrap().status.success(), "git {args:?}");
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "first"]);
        let dir = crate::qa_workbench_tests::project("clone-success-project");
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        // In the form a project's folder is shown in (forward slashes on Windows), which the opened project is compared to.
        let target = crate::ui::local_path(&base.join("cloned"));
        let url = source.to_string_lossy().into_owned();
        wb.update_in(cx, |wb, window, cx| wb.start_clone(url, target.clone(), window, cx));
        let windows =
            |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect::<Vec<_>>();
        wait_ticking(cx, "the clone opens", |cx| windows(cx).len() == 2);
        assert!(std::path::Path::new(&target).join(".git").is_dir());
        let opened = windows(cx).iter().map(|w| w.read_with(cx, |wb, cx| wb.root(cx)).unwrap()).collect::<Vec<_>>();
        assert!(opened.contains(&Some(target.clone())), "{opened:?}");
        assert_eq!(wb.read_with(cx, |wb, cx| wb.root(cx)), Some(dir.to_string_lossy().into_owned()), "the first project keeps its folder");
    }
}
