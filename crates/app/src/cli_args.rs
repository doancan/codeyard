//! Startup arguments and command-line help.

use crate::{update_restart, workbench};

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
    };
    let mut it = argv;
    while let Some(a) = it.next() {
        match a.as_str() {
            "-g" | "--goto" => {
                if let Some(target) = it.next() {
                    (args.path, args.goto) = split_goto(&target);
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
                    "usage: codeyard [FOLDER | FILE] [-g|--goto FILE[:LINE[:COLUMN]]] [--connect HOST] [--theme ID] [--terminal] [--search TEXT] [--panel explorer|search|scm|debug|testing|remote|welcome|settings] [--no-extensions] [--extension-dev FOLDER] [--install-extension FILE.cyx|FOLDER|ID[@VERSION] [--accept-permissions]] [--update-extensions]"
                );
                println!("       codeyard {} [--state-dir ABSOLUTE_PATH] [--config-dir ABSOLUTE_PATH]", workbench::BACKGROUND_BACKUPS_ARG);
                std::process::exit(0);
            }
            _ if a.trim().is_empty() => {} // a launcher's "" is no folder (it showed "not found:" and a trust question)
            _ => args.path = Some(a),
        }
    }
    args
}

/// `FILE:LINE:COLUMN` as `code -g` takes it: the position is a trailing run of `:number` parts (at most two); a colon that
/// belongs to the path (a Windows drive, `C:\x.rs`) is not one, and neither is a name that merely ends in digits.
fn split_goto(target: &str) -> (Option<String>, Option<(usize, usize)>) {
    let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n > 0);
    let mut path = target;
    let mut numbers = Vec::new();
    while numbers.len() < 2 {
        match path.rsplit_once(':').and_then(|(head, tail)| number(tail).map(|n| (head, n))) {
            Some((head, n)) if !head.is_empty() && !(head.len() == 1 && head.as_bytes()[0].is_ascii_alphabetic()) => {
                numbers.push(n);
                path = head;
            }
            _ => break,
        }
    }
    let goto = match numbers.as_slice() {
        [] => None,
        [line] => Some((*line, 1)),
        [col, line] => Some((*line, *col)),
        _ => None,
    };
    (Some(path.to_string()), goto)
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
    fn goto_takes_a_line_and_a_column_after_the_path() {
        use super::split_goto;
        let at = |s: &str| split_goto(s);
        assert_eq!(at("src/a.rs"), (Some("src/a.rs".into()), None));
        assert_eq!(at("src/a.rs:12"), (Some("src/a.rs".into()), Some((12, 1))));
        assert_eq!(at("src/a.rs:12:5"), (Some("src/a.rs".into()), Some((12, 5))));
        assert_eq!(at(r"C:\work\a.rs:3:4"), (Some(r"C:\work\a.rs".into()), Some((3, 4))), "the drive's colon is part of the path");
        assert_eq!(at(r"C:\a.rs"), (Some(r"C:\a.rs".into()), None));
        assert_eq!(at("C:7"), (Some("C:7".into()), None), "a drive letter alone is no file name");
        assert_eq!(at("a.rs:0"), (Some("a.rs:0".into()), None), "lines count from 1");
        assert_eq!(at("a:1:2:3"), (Some("a:1".into()), Some((2, 3))), "at most two numbers: line 2, column 3");
        assert_eq!(parse(false, &["-g", "a.rs:9:2", "--theme", "dark"]).goto, Some((9, 2)));
        assert_eq!(parse(false, &["--goto", "a.rs"]).path.as_deref(), Some("a.rs"));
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
