//! Startup arguments and command-line help.

use agent::open_target::{named, split_goto};

use crate::update_restart;

pub(super) struct Args {
    pub(super) path: Option<String>,
    /// `-g FILE:LINE:COL`: the position to put the cursor at in `path`, counted from 1.
    pub(super) goto: Option<(usize, usize)>,
    pub(super) connect: Option<String>,
    pub(super) theme: Option<String>,
    pub(super) terminal: bool,
    pub(super) search: Option<String>,
    /// Sidebar to show on startup (explorer, search, scm, remote).
    pub(super) panel: Option<String>,
    /// Hidden developer flag: `;`-separated command names, run in order after startup.
    pub(super) run: Vec<String>,
    /// Started by the relaunch after an update: reopen the windows the old version left (`update_restart.rs`).
    pub(super) after_update: bool,
    /// `--no-extensions`: start with no extension loaded (safe mode).
    pub(super) no_extensions: bool,
    /// `--extension-dev FOLDER` (`cyx dev`): load that folder as an extension and reload it on every save.
    pub(super) extension_dev: Option<String>,
    /// `--install-extension FILE.cyx` or `FOLDER` (repeatable): install these packages and exit, without a window.
    pub(super) install: Vec<String>,
    /// `--update-extensions`: check the registries of installed extensions now, act as the update check does, and exit.
    pub(super) update_extensions: bool,
    /// `--accept-permissions`: with `--install-extension`, grant what the packages ask for (their sheets are printed).
    pub(super) accept_permissions: bool,
    /// `-w`, `--wait`: return only when the file's tab is closed (`core.editor "codeyard --wait"`).
    pub(super) wait: bool,
    /// `-n`, `--new-window`: start a window of its own, even while Codeyard runs.
    pub(super) new_window: bool,
    /// Options the parser does not know: refused with the usage rather than opened as a file named `--something`.
    pub(super) unknown: Vec<String>,
}

/// The first-run question and the daily check belong to a real session: not to debug builds (unless a developer asked for a
/// scripted update with `CODEYARD_DEV_UPDATE`), and not to a window that a script drives (`--do`, `--panel`).
pub(super) fn update_checks_enabled(args: &Args) -> bool {
    let scripted_update = cfg!(debug_assertions) && std::env::var_os("CODEYARD_DEV_UPDATE").is_some();
    (!cfg!(debug_assertions) || scripted_update) && args.run.is_empty() && args.panel.is_none()
}

/// What `codeyard --version` prints (also what a bug report should quote).
fn version_line() -> String {
    format!("codeyard {}", env!("CARGO_PKG_VERSION"))
}

/// Developer commands (`--do`) are for debug builds, or a release build started with `CODEYARD_DEV` set.
fn developer_mode() -> bool {
    cfg!(debug_assertions) || std::env::var_os("CODEYARD_DEV").is_some()
}

pub(super) fn parse_args() -> Args {
    parse_args_from(std::env::args().skip(1), developer_mode())
}

/// `--do` can press keys, click and run any palette command, "Workspace: Trust This Folder" and tasks among them: whoever builds the
/// command line (a launcher, a `codeyard://`-style handler, a document's "open with") must not get that from a release build.
fn parse_args_from(argv: impl Iterator<Item = String>, dev: bool) -> Args {
    let mut args = Args {
        path: None,
        goto: None,
        connect: None,
        theme: None,
        terminal: false,
        search: None,
        panel: None,
        run: Vec::new(),
        after_update: false,
        no_extensions: false,
        extension_dev: None,
        install: Vec::new(),
        update_extensions: false,
        accept_permissions: false,
        wait: false,
        new_window: false,
        unknown: Vec::new(),
    };
    let mut it = argv;
    while let Some(a) = it.next() {
        match a.as_str() {
            "-g" | "--goto" => {
                if let Some(target) = it.next() {
                    let (path, goto) = split_goto(&target);
                    (args.path, args.goto) = (Some(path.to_string()), goto);
                }
            }
            "--connect" => args.connect = it.next(),
            "--theme" => args.theme = it.next(),
            "--terminal" => args.terminal = true,
            "--no-extensions" => args.no_extensions = true,
            "--extension-dev" => args.extension_dev = it.next(),
            "--install-extension" => args.install.extend(it.next()),
            "--update-extensions" => args.update_extensions = true,
            "--accept-permissions" => args.accept_permissions = true,
            "-w" | "--wait" => args.wait = true,
            "-n" | "--new-window" => args.new_window = true,
            // Everything after `--` is a path, even one that starts with a dash.
            "--" => {
                if let Some(path) = it.by_ref().find(|p| !p.trim().is_empty()) {
                    args.path = Some(path);
                }
            }
            update_restart::FLAG => args.after_update = true,
            "--search" => args.search = it.next(),
            "--panel" => args.panel = it.next(),
            // The value is consumed either way, so it is not mistaken for a folder to open.
            "--do" => {
                let steps = it.next().map(|v| v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
                if dev {
                    args.run = steps;
                } else {
                    eprintln!("--do is ignored: it is for developer builds (set CODEYARD_DEV=1)");
                }
            }
            "-V" | "--version" => {
                println!("{}", version_line());
                std::process::exit(0);
            }
            "-h" | "--help" => {
                println!(
                    "usage: codeyard [FOLDER | FILE] [-w|--wait] [-n|--new-window] [-g|--goto FILE[:LINE[:COLUMN]]] [--connect HOST] [--theme ID] [--terminal] [--search TEXT] [--panel explorer|search|scm|debug|testing|remote|welcome|settings] [--no-extensions] [--extension-dev FOLDER] [--install-extension FILE.cyx|FOLDER|ID[@VERSION] [--accept-permissions]] [--update-extensions]"
                );
                std::process::exit(0);
            }
            _ if a.trim().is_empty() => {} // a launcher's "" is no folder (it showed "not found:" and a trust question)
            // What macOS adds when it starts an app from Finder (old systems) or Xcode: not the user's.
            _ if a.starts_with("-psn_") => {}
            _ if a.starts_with("-NS") || a.starts_with("-Apple") => {
                it.next();
            }
            _ if a.starts_with('-') && a.len() > 1 => args.unknown.push(a),
            _ => args.path = Some(a),
        }
    }
    // `FILE:LINE` without `-g`, as in a terminal on a server. A link and a folder on another machine are taken as they are.
    if args.goto.is_none()
        && args.connect.is_none()
        && let Some(path) = args.path.take()
    {
        let (name, goto) = if path.starts_with("codeyard://") { (path.as_str(), None) } else { named(&path, false, std::path::Path::new("")) };
        (args.path, args.goto) = (Some(name.to_string()), goto);
    }
    args
}

/// An option the parser does not know, or `--wait` with nothing to wait for: refused with the usage (exit code 2).
pub(super) fn option_misuse(args: &Args) -> Option<String> {
    if let Some(option) = args.unknown.first() {
        return Some(format!("codeyard: unknown option {option} (codeyard --help lists them; a file named like an option goes after --)"));
    }
    (args.wait && args.path.is_none()).then(|| "codeyard: --wait needs a file to wait for".to_string())
}

/// Only a plain "open this" goes to a running Codeyard: anything that sets up the window (a host, a theme, a panel, safe mode,
/// extension work) starts one of its own, as before. (Forwarding goes through a Unix socket: not on Windows yet.)
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn opens_in_running_app(args: &Args) -> bool {
    args.path.as_deref().is_some_and(|p| !p.starts_with("codeyard://"))
        && !args.new_window
        && args.connect.is_none()
        && args.theme.is_none()
        && !args.terminal
        && args.search.is_none()
        && args.panel.is_none()
        && args.run.is_empty()
        && !args.after_update
        && !args.no_extensions
        && args.extension_dev.is_none()
        && args.install.is_empty()
        && !args.update_extensions
}

/// `codeyard FILE` while Codeyard runs: the running one opens it, and this command ends (with `--wait`, when the tab is closed).
/// `None`: nothing runs, this process becomes the app. With `--wait` and nothing running, an app is started first, because this
/// command has to return when the file is closed, not when that app quits.
#[cfg(unix)]
pub(super) fn forward_to_running_app(args: &Args) -> Option<i32> {
    use agent::open_target::absolute;

    use crate::cli_open::{self, ForwardError, OpenRequest};
    if !opens_in_running_app(args) {
        return None;
    }
    let socket = crate::workbench::state_path().and_then(|p| p.parent().and_then(cli_open::socket_path))?;
    let cwd = std::env::current_dir().ok()?;
    let request = OpenRequest { path: absolute(args.path.as_deref()?, &cwd), goto: args.goto, wait: args.wait };
    let mut result = cli_open::forward(&socket, &request);
    if result == Err(ForwardError::NotRunning) && args.wait {
        if let Err(e) = start_app_in_background() {
            eprintln!("codeyard: could not start Codeyard: {e}");
            return Some(1);
        }
        let started = std::time::Instant::now();
        while result == Err(ForwardError::NotRunning) && started.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(200));
            result = cli_open::forward(&socket, &request);
        }
    }
    match result {
        Ok(true) => Some(0),
        Ok(false) => {
            eprintln!("codeyard: the file was not closed in Codeyard (it quit, or could not open it)");
            Some(1)
        }
        Err(ForwardError::NotRunning) if args.wait => {
            eprintln!("codeyard: Codeyard did not start in time");
            Some(1)
        }
        Err(ForwardError::NotRunning) => None,
        Err(ForwardError::Lost(e)) => {
            eprintln!("codeyard: {e}");
            Some(1)
        }
    }
}

/// This binary with no arguments (the last session comes back), in a process group of its own, so the terminal's Ctrl-C to
/// the waiting command does not reach it.
#[cfg(unix)]
fn start_app_in_background() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
}

/// `--accept-permissions` grants what a package being installed asks for. An update that asks for more is reviewed in the
/// Extensions view, so the flag does nothing there: say so rather than ignore it.
pub(super) fn accept_permissions_misuse(args: &Args) -> Option<&'static str> {
    (args.accept_permissions && args.install.is_empty())
        .then_some("--accept-permissions only goes with --install-extension; an update that asks for more permissions is reviewed in the Extensions view")
}

#[cfg(test)]
mod args_tests {
    use super::parse_args_from;

    fn parse(dev: bool, a: &[&str]) -> super::Args {
        parse_args_from(a.iter().map(|s| s.to_string()), dev)
    }

    #[test]
    fn scripted_commands_need_developer_mode() {
        let line = ["/work", "--do", "Workspace: Trust This Folder;Tasks: Run Task", "--theme", "dark"];
        let release = parse(false, &line);
        assert!(release.run.is_empty(), "{:?}", release.run);
        assert_eq!((release.path.as_deref(), release.theme.as_deref()), (Some("/work"), Some("dark")), "the rest of the line still works");
        assert_eq!(parse(true, &line).run, ["Workspace: Trust This Folder", "Tasks: Run Task"]);
        // Its value is not taken for a path, and a trailing --do is harmless.
        assert_eq!(parse(false, &["--do", "key:enter"]).path, None);
        assert_eq!(parse(false, &["", " ", "/work"]).path.as_deref(), Some("/work"), "an empty argument is no folder");
        assert!(parse(false, &["--do"]).run.is_empty());
    }

    #[test]
    fn wait_and_unknown_options() {
        let a = parse(false, &["--wait", ".git/COMMIT_EDITMSG"]);
        assert!(a.wait && a.unknown.is_empty());
        assert_eq!(a.path.as_deref(), Some(".git/COMMIT_EDITMSG"));
        assert!(parse(false, &["-w", "x"]).wait);
        assert!(super::option_misuse(&a).is_none());
        // `code --wait` habits and typos are refused, not opened as a file named `--wiat`.
        let typo = parse(false, &["--wiat", "x"]);
        assert_eq!((typo.unknown.as_slice(), typo.path.as_deref()), (&["--wiat".to_string()][..], Some("x")));
        assert!(super::option_misuse(&typo).unwrap().contains("unknown option --wiat"));
        assert!(super::option_misuse(&parse(false, &["--wait"])).unwrap().contains("needs a file"));
        // A file named like an option goes after `--`.
        let dashed = parse(false, &["--", "-notes.md"]);
        assert_eq!((dashed.path.as_deref(), dashed.unknown.len()), (Some("-notes.md"), 0));
        // What macOS itself puts on the command line is no option of ours.
        let launched = parse(false, &["-psn_0_12345", "-NSDocumentRevisionsDebugMode", "YES", "/work"]);
        assert_eq!((launched.path.as_deref(), launched.unknown.len()), (Some("/work"), 0));
        assert!(parse(false, &["-"]).unknown.is_empty(), "a lone dash is a name");
    }

    #[test]
    fn only_a_plain_open_goes_to_the_running_app() {
        use super::opens_in_running_app;
        assert!(opens_in_running_app(&parse(false, &["a.rs"])));
        assert!(opens_in_running_app(&parse(false, &["--wait", "a.rs"])));
        assert!(opens_in_running_app(&parse(false, &["-g", "a.rs:3"])));
        assert!(!opens_in_running_app(&parse(false, &[])), "no path: a window of its own");
        assert!(!opens_in_running_app(&parse(false, &["-n", "a.rs"])));
        assert!(!opens_in_running_app(&parse(false, &["--connect", "box", "a.rs"])));
        assert!(!opens_in_running_app(&parse(false, &["--no-extensions", "/work"])));
        assert!(!opens_in_running_app(&parse(false, &["--panel", "scm", "/work"])));
        assert!(!opens_in_running_app(&parse(false, &["codeyard://ext/x/callback"])));
    }

    #[test]
    fn goto_takes_a_line_and_a_column_after_the_path() {
        let args = parse(false, &["-g", "a.rs:9:2", "--theme", "dark"]);
        assert_eq!((args.path.as_deref(), args.goto), (Some("a.rs"), Some((9, 2))));
        assert_eq!(parse(false, &["--goto", "a.rs"]).path.as_deref(), Some("a.rs"));
    }

    #[test]
    fn a_position_needs_no_option_unless_a_file_has_that_name() {
        let at = |argv: &[&str]| {
            let args = parse(false, argv);
            (args.path.unwrap_or_default(), args.goto)
        };
        let odd = crate::test_tmp::root().join("odd:12").to_string_lossy().into_owned();
        std::fs::write(&odd, "").unwrap();
        assert_eq!(at(&["no-such.rs:12"]), ("no-such.rs".into(), Some((12, 1))));
        assert_eq!(at(&["--wait", "no-such.rs:12:3"]), ("no-such.rs".into(), Some((12, 3))));
        assert_eq!(at(&[&odd]), (odd.clone(), None), "a file of that whole name is meant");
        assert_eq!(at(&["-g", &odd]), (odd.trim_end_matches(":12").into(), Some((12, 1))), "unless -g says otherwise");
        assert_eq!(at(&["--connect", "box", "/srv/a:12"]), ("/srv/a:12".into(), None));
        assert_eq!(at(&["codeyard://ext/x:12"]), ("codeyard://ext/x:12".into(), None));
    }

    #[test]
    fn safe_mode_turns_extensions_off() {
        let a = parse(false, &["--no-extensions", "/work"]);
        assert!(a.no_extensions);
        assert_eq!(a.path.as_deref(), Some("/work"));
        assert!(!parse(false, &["/work"]).no_extensions);
        let dev = parse(false, &["--extension-dev", "/ext", "/work"]);
        assert_eq!((dev.extension_dev.as_deref(), dev.path.as_deref()), (Some("/ext"), Some("/work")), "its value is not the folder to open");
        let inst = parse(false, &["--install-extension", "a.cyx", "--install-extension", "b.cyx"]);
        assert_eq!((inst.install.as_slice(), inst.path.as_deref()), (&["a.cyx".to_string(), "b.cyx".to_string()][..], None));
        assert!(!inst.accept_permissions, "never without the flag");
        let accepted = parse(false, &["--install-extension", "you.tools", "--accept-permissions"]);
        assert!(accepted.accept_permissions && accepted.path.is_none());
        let up = parse(false, &["--update-extensions"]);
        assert!(up.update_extensions && up.path.is_none());
        // The flag grants installs only: with an update, or alone, it is refused instead of ignored.
        assert!(super::accept_permissions_misuse(&parse(false, &["--update-extensions", "--accept-permissions"])).is_some());
        assert!(super::accept_permissions_misuse(&accepted).is_none());
        assert!(super::accept_permissions_misuse(&up).is_none());
    }
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn version_line_names_the_binary_and_the_cargo_version() {
        let line = super::version_line();
        assert_eq!(line, format!("codeyard {}", env!("CARGO_PKG_VERSION")));
        assert!(line.split(' ').nth(1).is_some_and(|v| v.split('.').count() == 3), "{line}");
    }
}
