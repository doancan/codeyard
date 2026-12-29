use super::*;

fn ran(host: &str, args: &[&str], code: i32, stderr: &str) {
    record(host, "/work/proj", args, Ok((Some(code), stderr.as_bytes())), UNIX_EPOCH + Duration::from_secs(50_602), Duration::from_millis(1200));
}

/// Each test its own host: the log is shared by the process.
fn host(name: &str) -> String {
    format!("test-{name}-{:?}", std::thread::current().id())
}

#[test]
fn a_command_is_kept_with_its_outcome_duration_and_error_output() {
    let h = host("kept");
    ran(&h, &["fetch", "--prune", "origin"], 128, "fatal: could not read from remote repository.\n");
    let got = entries(&h);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].command, "git fetch --prune origin");
    assert_eq!(got[0].outcome, Outcome::Exited(Some(128)));
    assert_eq!(got[0].stderr, "fatal: could not read from remote repository.");
    let _en = crate::i18n::LangGuard::set("en");
    let when = clock(50_602, crate::datalens_decode::local_offset(50_602));
    assert_eq!(
        lines(&got),
        [format!("{when}  git fetch --prune origin  exit 128 · 1.2 s · /work/proj"), "    fatal: could not read from remote repository.".into()]
    );
}

#[test]
fn credentials_in_urls_and_tokens_are_never_kept() {
    let h = host("secrets");
    ran(
        &h,
        &[
            "push",
            "https://dogan:ghp_abcdefghijklmnopqrstuvwxyz0123456789@github.com/o/r.git",
            "-c",
            "http.extraHeader=Authorization: Bearer s3cr3tT0k3nValue1234567890abcdef",
        ],
        1,
        "remote: Invalid username or password for 'https://dogan:hunter2@github.com/o/r.git'\n",
    );
    let e = &entries(&h)[0];
    let all = format!("{} {}", e.command, e.stderr);
    for secret in ["ghp_abcdefghijklmnopqrstuvwxyz0123456789", "hunter2", "s3cr3tT0k3nValue1234567890abcdef", "dogan:"] {
        assert!(!all.contains(secret), "{secret} leaked: {all}");
    }
    assert!(e.command.contains("github.com/o/r.git"), "the host and path stay: {}", e.command);
}

#[test]
fn commit_ids_ranges_and_refs_are_kept_as_written() {
    let h = host("refs");
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let range = format!("{sha}..fedcba9876543210fedcba9876543210fedcba98");
    ran(&h, &["log", &range, "HEAD..@{upstream}", "stash@{0}", "--format=%H"], 0, "");
    assert_eq!(entries(&h)[0].command, format!("git log {range} HEAD..@{{upstream}} stash@{{0}} --format=%H"));
}

#[test]
fn long_branch_and_file_names_are_not_mistaken_for_secrets() {
    let h = host("names");
    let branch = "feature/2024-q3-payment-provider-migration-cleanup";
    ran(
        &h,
        &["push", "origin", "fix/token-refresh:main", branch, "--", "src/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2.rs"],
        1,
        &format!("error: failed to push some refs to {branch}\n"),
    );
    let e = &entries(&h)[0];
    assert_eq!(e.command, format!("git push origin fix/token-refresh:main {branch} -- src/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2.rs"));
    assert_eq!(e.stderr, format!("error: failed to push some refs to {branch}"));
    ran(&h, &["clone", "ghp_abcdefghijklmnopqrstuvwxyz0123456789"], 0, "");
    assert_eq!(entries(&h)[1].command, "git clone [redacted]", "a known token alone is still taken out");
}

#[test]
fn a_long_command_line_is_cut() {
    let h = host("long-command");
    let paths: Vec<String> = (0..2000).map(|i| format!("src/dosya-{i}-ğüş.rs")).collect();
    let args: Vec<&str> = ["add", "--"].into_iter().chain(paths.iter().map(String::as_str)).collect();
    ran(&h, &args, 0, "");
    let command = &entries(&h)[0].command;
    assert!(command.starts_with("git add -- src/dosya-0-ğüş.rs src/dosya-1-ğüş.rs"), "{command}");
    assert!(command.ends_with('…') && command.chars().count() == 2001, "{}", command.chars().count());
}

#[test]
fn the_latest_commands_of_a_host_are_read_without_the_rest() {
    let h = host("latest");
    assert!(is_empty(&h));
    for n in 0..5 {
        ran(&h, &["log", &format!("-{n}")], 0, "");
    }
    ran(&host("latest-other"), &["status"], 0, "");
    let last: Vec<String> = latest(&h, 2).into_iter().map(|e| e.command).collect();
    assert_eq!(last, ["git log -3", "git log -4"]);
    assert!(!is_empty(&h));
    assert_eq!(latest(&h, 99).len(), 5);
}

#[test]
fn arguments_are_quoted_as_a_shell_reads_them() {
    assert_eq!(command_line(&["commit", "-m", "İlk sürüm: \"ışık\" eklendi", ""]), "git commit -m 'İlk sürüm: \"ışık\" eklendi' ''");
    assert_eq!(command_line(&["show", "it's"]), r#"git show 'it'"'"'s'"#);
}

#[test]
fn long_error_output_keeps_only_its_end() {
    let h = host("long");
    let stderr: String = (0..100_000).map(|i| format!("progress line {i}\n")).collect();
    ran(&h, &["clone", "x"], 0, &stderr);
    let kept = &entries(&h)[0].stderr;
    assert!(kept.starts_with('…'), "the cut is marked");
    assert_eq!(kept.lines().count(), STDERR_LINES);
    assert!(kept.ends_with("progress line 99999"));
    assert!(kept.chars().count() <= STDERR_CHARS + 1);

    let wide = "é".repeat(STDERR_CHARS * 2);
    ran(&h, &["status"], 0, &wide);
    let kept = &entries(&h)[1].stderr;
    assert_eq!(kept.chars().count(), STDERR_CHARS + 1, "cut by characters, not bytes");
}

#[test]
fn each_host_keeps_its_last_commands() {
    let (a, b) = (host("cap-a"), host("cap-b"));
    ran(&b, &["status"], 0, "");
    for i in 0..KEEP + 7 {
        ran(&a, &["commit", "-m", &i.to_string()], 0, "");
    }
    for i in 0..KEEP_READS + 3 {
        ran(&a, &["rev-parse", &i.to_string()], 0, "");
    }
    let kept = entries(&a);
    assert_eq!(kept.len(), KEEP + KEEP_READS);
    assert_eq!(kept[0].command, "git commit -m 7", "the oldest went first");
    assert_eq!(kept[KEEP].command, "git rev-parse 3", "the reads keep their own share");
    assert_eq!(entries(&b).len(), 1, "another host's commands stay");
    clear(&a);
    assert!(entries(&a).is_empty());
    assert_eq!(entries(&b).len(), 1);
}

/// The status and ref reads a window runs on every refresh, as `git::status` and the branch list run them.
const REFRESH: [&[&str]; 4] = [
    &["--literal-pathspecs", "--no-optional-locks", "-c", "core.fsmonitor=false", "status", "--porcelain=v1", "-z", "-uall"],
    &["rev-parse", "--abbrev-ref", "HEAD"],
    &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"],
    &["config", "--null", "--get-regexp", r"^remote\..*\."],
];

#[test]
fn background_reads_never_push_out_what_the_user_ran() {
    let h = host("flood");
    ran(&h, &["commit", "-q", "-m", "work"], 0, "");
    ran(&h, &["fetch", "--prune", "origin"], 0, "");
    for _ in 0..KEEP {
        for args in REFRESH {
            ran(&h, args, 0, "");
        }
    }
    let kept = entries(&h);
    let commands: Vec<&str> = kept.iter().map(|e| e.command.as_str()).collect();
    assert!(commands.contains(&"git commit -q -m work") && commands.contains(&"git fetch --prune origin"), "{:?}", &commands[..3]);
    assert!(kept.len() < KEEP, "the reads keep a small share of the log: {}", kept.len());
    assert!(commands.last().unwrap().contains("get-regexp"), "the latest reads are still shown");
}

#[test]
fn reads_are_told_from_operations_by_their_subcommand() {
    for args in REFRESH {
        assert!(reads_only(args), "{args:?}");
    }
    let reads: [&[&str]; 10] = [
        &["--literal-pathspecs", "-c", "core.quotepath=off", "log", "--follow", "-n", "50", "--", "a.rs"],
        &["show", "-s", "--format=%H", "HEAD"],
        &["config", "--get", "diff.algorithm"],
        &["stash", "list", "--format=%H"],
        &["worktree", "list", "--porcelain"],
        &["remote", "get-url", "--", "origin"],
        &["remote", "-v"],
        &["branch", "--show-current"],
        &["symbolic-ref", "-q", "HEAD"],
        &["--version"],
    ];
    for args in reads {
        assert!(reads_only(args), "{args:?}");
    }
    let operations: [&[&str]; 16] = [
        &["tag", "-a", "-m", "-l", "--", "v1"],
        &["branch", "-m", "-l", "renamed"],
        &["commit", "-q", "-m", "status"],
        &["-c", "core.editor=true", "rebase", "--continue"],
        &["fetch", "--prune", "origin"],
        &["ls-remote", "--tags", "origin"],
        &["push", "-u", "origin", "main"],
        &["config", "remote.origin.url", "https://host/r.git"],
        &["config", "--unset", "diff.algorithm"],
        &["stash", "push", "-q"],
        &["worktree", "add", "--", "../wt", "main"],
        &["remote", "add", "--", "upstream", "https://host/r.git"],
        &["remote", "show", "origin"],
        &["branch", "-m", "--", "old", "new"],
        &["symbolic-ref", "HEAD", "refs/heads/main"],
        &["-c", "log.x=y"],
    ];
    for args in operations {
        assert!(!reads_only(args), "{args:?}");
    }
}

#[test]
fn times_are_shown_in_the_users_time_zone() {
    assert_eq!(clock(50_602, Some(0)), "14:03:22");
    assert_eq!(clock(50_602, Some(5 * 3600 + 1800)), "19:33:22");
    assert_eq!(clock(50_602, Some(-15 * 3600)), "23:03:22", "back over midnight");
    assert_eq!(clock(86_000, Some(3 * 3600)), "02:53:20", "on to the next day");
    assert_eq!(clock(50_602, None), "14:03:22 UTC", "a zone the system cannot tell is named");
}

#[test]
fn a_command_that_could_not_start_says_why() {
    let h = host("notrun");
    let mut changes = watch();
    record(&h, "/w", &["status"], Err("connection to agent lost".into()), UNIX_EPOCH, Duration::ZERO);
    assert_eq!(futures::executor::block_on(futures::StreamExt::next(&mut changes)), Some(()), "a watcher is told");
    let _en = crate::i18n::LangGuard::set("en");
    let when = clock(0, crate::datalens_decode::local_offset(0));
    assert_eq!(lines(&entries(&h)), [format!("{when}  git status  not run: connection to agent lost · 0 µs · /w")]);
}

/// Every git command goes through `git::exec`, so none is missing from the log: no other source file runs `git` itself.
/// Two runs are outside on purpose: `cyx` (a separate command-line tool, not the app) and Git: Clone, which runs in a
/// terminal so its progress and prompts are seen there.
#[test]
fn git_runs_only_through_the_logged_runner() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![src.clone()];
    let mut offenders = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let test_only = name.ends_with("_tests.rs") || name.starts_with("test_") || name == "tests.rs";
            if !name.ends_with(".rs") || test_only || path == src.join("git/mod.rs") {
                continue;
            }
            // A Windows checkout has CRLF line ends; the test module marker below is matched on LF.
            let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            // A file's own tests (set up repositories with the system's git) are not the app running git.
            let text = text.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default();
            for call in ["exec(\"git\"", "exec_cancellable(\"git\"", "proc_spawn(\"git\"", "Command::new(\"git\")"] {
                if text.contains(call) {
                    offenders.push(format!("{}: {call}", path.display()));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "git run outside git::exec: {offenders:#?}");
}
