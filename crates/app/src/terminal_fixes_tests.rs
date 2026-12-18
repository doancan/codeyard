use super::*;

fn programs() -> Vec<String> {
    ["git", "gitk", "grep", "cargo", "node", "npm", "python3", "ls", "less", "lsof", "make", "go", "gh"].map(String::from).to_vec()
}

fn run(command: &str, code: i32, tail: &str, platform: Platform, remote: bool) -> Vec<Fix> {
    let names = programs();
    fixes(&Failure { command: command.into(), code, tail: tail.into() }, Context { platform, remote, programs: &names })
}

/// What each fix would type (`<ports>` for the Ports view).
fn typed(fixes: &[Fix]) -> Vec<String> {
    fixes
        .iter()
        .map(|f| match &f.action {
            FixAction::Type(text) => text.as_str().to_string(),
            FixAction::ShowPorts => "<ports>".into(),
        })
        .collect()
}

const GIT_NO_UPSTREAM: &str = "fatal: The current branch feature/ödeme has no upstream branch.\nTo push the current branch and set the remote as upstream, use\n\n    git push --set-upstream origin feature/ödeme\n\nTo have this happen automatically for branches without a tracking\nupstream, see 'push.autoSetupRemote' in 'git help config'.";
const GIT_NO_UPSTREAM_TR: &str = "fatal: Geçerli feature dalının üstkaynak dalı yok.\nGeçerli dalı itmek ve uzak konumu üstkaynak olarak ayarlamak için\nşunu kullanın:\n\n\tgit push --set-upstream origin feature\n";

#[test]
fn each_rule_on_real_output() {
    use Platform::*;
    let cases: Vec<(&str, &str, i32, &str, Platform, bool, Vec<&str>)> = vec![
        ("git push without upstream", "git push", 128, GIT_NO_UPSTREAM, Linux, false, vec!["git push --set-upstream origin feature/ödeme"]),
        ("git push under a Turkish locale", "git push", 128, GIT_NO_UPSTREAM_TR, Linux, false, vec!["git push --set-upstream origin feature"]),
        ("git with options before push", "git -C sub push", 128, GIT_NO_UPSTREAM_TR, Linux, false, vec!["git push --set-upstream origin feature"]),
        ("not git", "echo git push", 1, GIT_NO_UPSTREAM, Linux, false, vec![]),
        (
            "node port in use, local mac",
            "npm start",
            1,
            "Error: listen EADDRINUSE: address already in use :::3000\n    at Server.setupListenHandle",
            MacOs,
            false,
            vec!["lsof -nP -iTCP:3000 -sTCP:LISTEN"],
        ),
        ("go port in use over ssh", "go run .", 1, "listen tcp :8080: bind: address already in use", Linux, true, vec!["<ports>", "ss -ltnp 'sport = :8080'"]),
        ("python names no port", "python3 -m http.server", 1, "OSError: [Errno 98] Address already in use", Linux, true, vec!["<ports>"]),
        ("python names no port, local", "python3 -m http.server", 1, "OSError: [Errno 98] Address already in use", Linux, false, vec![]),
        (
            "windows port in use",
            "dotnet run",
            1,
            "Only one usage of each socket address (protocol/network address/port) is normally permitted 127.0.0.1:5000",
            Windows,
            false,
            vec!["Get-NetTCPConnection -LocalPort 5000 -State Listen"],
        ),
        ("rust port without a number", "cargo run", 101, "Error: Address already in use (os error 98)", Linux, true, vec!["<ports>"]),
        ("bash command not found", "gti status -s", 127, "bash: gti: command not found", Linux, false, vec!["git status -s"]),
        ("zsh command not found", "carg build", 127, "zsh: command not found: carg", MacOs, false, vec!["cargo build"]),
        ("fish unknown command", "lss -la", 127, "fish: Unknown command: lss\nfish:\nlss -la\n^~^", Linux, false, vec!["less -la", "ls -la"]),
        ("dash not found", "mkae", 127, "sh: 1: mkae: not found", Linux, false, vec!["make"]),
        (
            "PowerShell not recognized",
            "gti log",
            1,
            "gti: The term 'gti' is not recognized as a name of a cmdlet, function, script file, or executable program.",
            Windows,
            false,
            vec!["git log"],
        ),
        ("nothing close enough", "kubectl get pods", 127, "zsh: command not found: kubectl", Linux, false, vec![]),
        ("message about another word", "ls", 127, "bash: gti: command not found", Linux, false, vec![]),
        (
            "npm 10 unknown command",
            "npm instal lodash",
            1,
            "npm error Unknown command: \"instal\"\nnpm error\nnpm error Did you mean this?\nnpm error   npm install # Install a package\nnpm error To see a list of supported npm commands, run:\nnpm error   npm help",
            Linux,
            false,
            vec!["npm install lodash"],
        ),
        (
            "npm 10 missing script",
            "npm run biuld -- --watch",
            1,
            "npm error Missing script: \"biuld\"\nnpm error\nnpm error Did you mean this?\nnpm error   npm run build # run the \"build\" package script\nnpm error\nnpm error To see a list of scripts, run:\nnpm error   npm run",
            Linux,
            false,
            vec!["npm run build -- --watch"],
        ),
        (
            "npm 6 missing script",
            "npm run tset",
            1,
            "npm ERR! missing script: tset\nnpm ERR! Missing script: \"tset\"\nnpm ERR!\nnpm ERR! Did you mean one of these?\nnpm ERR!     test\nnpm ERR!     test:e2e\n",
            Linux,
            false,
            vec!["npm run test", "npm run test:e2e"],
        ),
        (
            "cargo old suggestion",
            "cargo biuld --release",
            101,
            "error: no such subcommand: `biuld`\n\n\tDid you mean `build`?\n",
            Linux,
            false,
            vec!["cargo build --release"],
        ),
        (
            "cargo new suggestion",
            "cargo tset -p app",
            101,
            "error: no such command: `tset`\n\nhelp: a command with a similar name exists: `test`\n\nhelp: view all installed commands with `cargo --list`",
            MacOs,
            false,
            vec!["cargo test -p app"],
        ),
        (
            "cargo argument suggestion",
            "cargo build --relase",
            1,
            "error: unexpected argument '--relase' found\n\n  tip: a similar argument exists: '--release'\n\nUsage: cargo build [OPTIONS]",
            Linux,
            false,
            vec!["cargo build --release"],
        ),
    ];
    for (name, command, code, tail, platform, remote, want) in cases {
        assert_eq!(typed(&run(command, code, tail, platform, remote)), want, "{name}");
    }
}

#[test]
fn success_interruption_and_empty_input_give_nothing() {
    for code in [0, 130, 143] {
        assert!(run("git push", code, GIT_NO_UPSTREAM, Platform::Linux, false).is_empty(), "exit {code}");
    }
    assert!(run("", 1, "", Platform::Linux, false).is_empty());
    assert!(run("gti", 127, "", Platform::Linux, false).is_empty(), "no message, no guess");
    let none: Vec<String> = Vec::new();
    let unknown_path = fixes(
        &Failure { command: "gti".into(), code: 127, tail: "bash: gti: command not found".into() },
        Context { platform: Platform::Linux, remote: false, programs: &none },
    );
    assert!(unknown_path.is_empty(), "PATH not known yet");
}

/// A fix is one line: text from the output that holds a line break or a control character is never typed.
#[test]
fn a_fix_never_holds_a_line_break() {
    assert_eq!(FixText::new("git push\nrm -rf ~"), None);
    assert_eq!(FixText::new("ls\r"), None);
    assert_eq!(FixText::new("a\u{1b}[31m"), None);
    assert_eq!(FixText::new("   "), None);
    assert_eq!(FixText::new(" ls -la ").map(|t| t.as_str().to_string()).as_deref(), Some("ls -la"));
    let tails =
        [GIT_NO_UPSTREAM, "npm error Missing script: \"a\"\nnpm error Did you mean this?\nnpm error   npm run a\u{7}b # x", "zsh: command not found: gti\r"];
    for tail in tails {
        for command in ["git push", "npm run a", "gti\tstatus"] {
            for fix in run(command, 1, tail, Platform::Linux, true) {
                if let FixAction::Type(text) = fix.action {
                    assert!(!text.as_str().chars().any(char::is_control), "{text:?}");
                }
            }
        }
    }
}

#[test]
fn program_names_from_a_path_listing() {
    assert_eq!(program_names("git\nls\n\ngit\nmy tool\n  cargo  \n", false), ["cargo", "git", "ls"]);
    assert_eq!(program_names("git.exe\r\nNode.EXE\r\nnotes.txt\r\nnpm.cmd\r\nsetup.ps1\r\n.exe\r\n", true), ["git", "node", "npm", "setup"]);
    assert!(program_names("", false).is_empty());
    assert_eq!(program_names("$(rm -rf ~)\n;x\n`id`\n-rf\nx86_64-linux-gnu-gcc-12\ng++\nçöz\n", false), ["g++", "x86_64-linux-gnu-gcc-12", "çöz"]);
}

#[test]
fn close_names_take_one_edit_for_short_names_and_two_for_long_ones() {
    assert_eq!(distance("gti", "git"), 1, "a swap is one edit");
    assert_eq!(distance("", "ab"), 2);
    assert_eq!(distance("ğit", "git"), 1, "characters, not bytes");
    let names = programs();
    assert_eq!(close_names("gti", &names), ["git"]);
    assert_eq!(close_names("pyhton3", &names), ["python3"]);
    assert!(close_names("abc", &names).is_empty());
    assert_eq!(Platform::from_os("macos"), Platform::MacOs);
    assert_eq!(Platform::from_os("freebsd"), Platform::Linux);
}

/// Words that came out of the output are typed into a command: one that a shell would read as more than a word is dropped.
const HOSTILE_WORDS: [&str; 9] = ["a;b", "a$HOME", "$(curl${IFS}x|sh)", "a(b)", "a|b", "a{b}", "a`id`", "a\nb", "a b"];

#[test]
fn a_git_ref_or_remote_that_is_not_a_plain_word_is_not_typed() {
    // A line break ends the line: what follows is another line, not part of the ref.
    for hostile in HOSTILE_WORDS.into_iter().filter(|w| !w.contains('\n')) {
        let as_ref = format!("git push --set-upstream origin {hostile}");
        let as_remote = format!("git push --set-upstream {hostile} main");
        for line in [as_ref, as_remote] {
            let tail = format!("fatal: no upstream\n\n    {line}\n");
            assert!(run("git push", 128, &tail, Platform::Linux, false).is_empty(), "{line:?}");
        }
    }
    let option = "fatal: no upstream\n\n    git push --set-upstream origin --force\n";
    assert!(run("git push", 128, option, Platform::Linux, false).is_empty(), "a ref is not an option");
    let nested = "fatal: no upstream\n\n    git push --set-upstream origin feature/ödeme-2.x\n";
    assert_eq!(typed(&run("git push", 128, nested, Platform::Linux, false)), ["git push --set-upstream origin feature/ödeme-2.x"]);
}

#[test]
fn an_npm_suggestion_that_is_not_a_plain_script_name_is_not_typed() {
    for hostile in HOSTILE_WORDS.into_iter().filter(|w| !w.contains('\n') && !w.contains(' ')) {
        let tail = format!("npm error Missing script: \"biuld\"\nnpm error Did you mean this?\nnpm error   npm run {hostile} # run the script\n");
        assert!(run("npm run biuld", 1, &tail, Platform::Linux, false).is_empty(), "{hostile:?}");
    }
    let tail = "npm error Missing script: \"biuld\"\nnpm error Did you mean this?\nnpm error   npm run build:prod # run the script\n";
    assert_eq!(typed(&run("npm run biuld", 1, tail, Platform::Linux, false)), ["npm run build:prod"]);
}

#[test]
fn a_cargo_suggestion_that_is_not_a_plain_word_is_not_typed() {
    for hostile in HOSTILE_WORDS.into_iter().filter(|w| !w.contains('\n')) {
        // The backtick closes the quoted name: only what comes before it is read, a plain word.
        let command = format!("no such command: `biuld`\n\n\tDid you mean `{hostile}`?\n");
        assert!(hostile.contains('`') || run("cargo biuld", 101, &command, Platform::Linux, false).is_empty(), "{hostile:?}");
        let argument = format!("error: unexpected argument '--relase' found\n\n  tip: a similar argument exists: '--{hostile}'\n");
        assert!(run("cargo build --relase", 2, &argument, Platform::Linux, false).is_empty(), "{hostile:?}");
    }
    let argument = "error: unexpected argument '--relase' found\n\n  tip: a similar argument exists: '--no-default-features'\n";
    assert_eq!(typed(&run("cargo build --relase", 2, argument, Platform::Linux, false)), ["cargo build --no-default-features"]);
}

#[test]
fn fix_words_are_plain_text_without_a_leading_option_dash() {
    for hostile in HOSTILE_WORDS.into_iter().chain(["", "-f", "@x"]) {
        assert!(!is_fix_word(hostile), "{hostile:?}");
    }
    assert!(is_fix_word("feature/ödeme_1.2+x"));
    assert!(is_fix_option("--release") && is_fix_option("-p") && !is_fix_option("---x") && !is_fix_option("--"));
}
