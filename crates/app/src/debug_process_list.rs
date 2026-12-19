//! The processes of the workspace host for "Debug: Attach to Process…" and `${command:pickProcess}`: read from `ps`
//! (macOS, Linux) or `tasklist` (Windows) output, and what choosing one does to a launch configuration. Pure text handling.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::LaunchConfig;

/// More than this many rows is no list to pick from, and a picker would crawl.
pub const MAX_PROCESSES: usize = 5000;

/// The variable of a launch configuration that is replaced by the pid of a process the user picks.
pub const PICK_PROCESS: &str = "${command:pickProcess}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub user: String,
    /// The program's own name (no folders).
    pub name: String,
    /// The command line, as the program was started.
    pub command: String,
}

/// `users_args` is the output of `ps -A -ww -o pid= -o user= -o args=` and `commands` that of `ps -A -ww -o pid= -o comm=`.
/// Two commands because only the last column of a line is never cut: macOS cuts a `comm=` in the middle to 16 characters.
pub fn parse_ps(users_args: &str, commands: &str) -> Vec<Process> {
    let comms: HashMap<u32, &str> = commands.lines().filter_map(pid_and_rest).filter(|(_, comm)| !comm.is_empty()).collect();
    users_args
        .lines()
        .filter_map(|line| {
            let (pid, rest) = pid_and_rest(line)?;
            let (user, command) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(user, command)| (user, command.trim()));
            // Started after the first listing was made: the first word of its command line is all there is to go by.
            let comm = comms.get(&pid).copied().unwrap_or_else(|| command.split_whitespace().next().unwrap_or(user));
            let name = program_name(comm, command);
            let command = if command.is_empty() { name.clone() } else { command.to_string() };
            Some(Process { pid, user: user.to_string(), name, command })
        })
        .collect()
}

/// `pid` and the rest of a `ps` line, which a row of nothing but a pid does not have.
fn pid_and_rest(line: &str) -> Option<(u32, &str)> {
    let (pid, rest) = line.trim().split_once(char::is_whitespace)?;
    Some((pid.parse().ok()?, rest.trim()))
}

/// A `comm` that is a path (macOS gives the executable's, absolute or as it was started) is cut to its last part; on Linux
/// it is the name itself, which can hold a slash (`kworker/0:1`) and which no command line starts with.
fn program_name(comm: &str, command: &str) -> String {
    let is_path = comm.starts_with('/') || command.starts_with(comm);
    let name = if is_path { comm.rsplit('/').next().unwrap_or(comm) } else { comm };
    if name.is_empty() { comm } else { name }.to_string()
}

/// The arguments for `cmd` that list the processes as UTF-8: `tasklist` prints in the console's OEM code page (Turkish names
/// garble in 857, and the host decodes UTF-8), `chcp 65001` makes it print UTF-8. Without `/d` cmd would run AutoRun commands.
pub const TASKLIST_UTF8: &[&str] = &["/d", "/s", "/c", "chcp 65001 >nul & tasklist /fo csv /nh /v"];

/// `tasklist /fo csv /nh /v`: Image Name, PID, Session Name, Session#, Mem Usage, Status, User Name, CPU Time, Window Title.
/// Windows does not tell the command line, so the program's name stands for it.
pub fn parse_tasklist_csv(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let fields = csv_fields(line);
            let (name, pid) = (fields.first()?, fields.get(1)?.parse().ok()?);
            let user = fields.get(6).filter(|user| user.as_str() != "N/A").cloned().unwrap_or_default();
            Some(Process { pid, user, name: name.clone(), command: name.clone() })
        })
        .collect()
}

/// The fields of a CSV line whose every field is quoted (`""` is a quote inside one).
fn csv_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.trim_end().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    fields.push(field);
    fields
}

/// The list to pick from: the app's own process (`own_pid`) is left out, then the programs started from `workspace_target` (the
/// workspace's build folder: what the user most likely means to attach to), each group newest pid first, at most `MAX_PROCESSES`.
pub fn listed(mut processes: Vec<Process>, own_pid: Option<u32>, workspace_target: Option<&str>) -> Vec<Process> {
    processes.retain(|process| Some(process.pid) != own_pid);
    let folder = workspace_target.map(|target| format!("{}/", target.trim_end_matches('/')));
    let built_here = |process: &Process| folder.as_ref().is_some_and(|folder| process.command.starts_with(folder.as_str()));
    processes.sort_by_cached_key(|process| (!built_here(process), std::cmp::Reverse(process.pid)));
    processes.truncate(MAX_PROCESSES);
    processes
}

/// "Attach to Process…" without a launch configuration: `lldb` attaches to the process.
pub fn attach_config(process: &Process) -> LaunchConfig {
    LaunchConfig {
        name: crate::i18n::tf("Attach to {0} ({1})", &[&process.name, &process.pid]),
        adapter: super::adapter_for("lldb"),
        request: "attach".into(),
        args: json!({ "pid": process.pid }),
        pre_launch: None,
        pre_launch_task: None,
        cargo_target: None,
        post_debug: None,
        no_debug: false,
        inputs: Vec::new(),
    }
}

/// Whether the configuration has a `${command:pickProcess}` to fill in.
pub fn asks_for_process(config: &LaunchConfig) -> bool {
    fn has_variable(value: &Value) -> bool {
        match value {
            Value::String(text) => text.contains(PICK_PROCESS),
            Value::Array(items) => items.iter().any(has_variable),
            Value::Object(fields) => fields.values().any(has_variable),
            _ => false,
        }
    }
    has_variable(&config.args)
}

/// Fills `${command:pickProcess}` in: a value that is the variable alone becomes a JSON number (as `pid` must be), one
/// that only has it inside gets the digits.
pub fn substitute_pid(config: &mut LaunchConfig, pid: u32) {
    fn fill(value: &mut Value, pid: u32) {
        match value {
            Value::String(text) if text == PICK_PROCESS => *value = Value::from(pid),
            Value::String(text) => *text = text.replace(PICK_PROCESS, &pid.to_string()),
            Value::Array(items) => items.iter_mut().for_each(|item| fill(item, pid)),
            Value::Object(fields) => fields.values_mut().for_each(|field| fill(field, pid)),
            _ => {}
        }
    }
    fill(&mut config.args, pid);
}

/// What to try when an attach was refused, for the host's OS (`std::env::consts::OS` names).
pub fn permission_hint(os: &str) -> Option<&'static str> {
    match os {
        "macos" => Some(crate::i18n::t(
            "macOS only lets a debugger attach with permission: allow the app under System Settings > Privacy & Security > Developer Tools. A program with the hardened runtime cannot be attached to at all.",
        )),
        "linux" => Some(crate::i18n::t(
            "Linux may forbid attaching to a process that is not a child of the debugger: see /proc/sys/kernel/yama/ptrace_scope (0 allows it), or run the editor with more privileges.",
        )),
        _ => None,
    }
}

/// A failed attach of `lldb-dap` with the hint for the OS of the host, which is a Linux server when it is remote.
pub fn attach_failure(message: String, config: &LaunchConfig, remote: bool) -> String {
    let lldb = config.adapter.as_ref().is_ok_and(|adapter| adapter.id == "lldb-dap");
    let hint = (config.request == "attach" && lldb).then(|| permission_hint(if remote { "linux" } else { std::env::consts::OS })).flatten();
    match hint {
        Some(hint) => format!("{message} {hint}"),
        None => message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MACOS_USERS_ARGS: &str = include_str!("../testdata/ps/macos-users-args.txt");
    const MACOS_COMMANDS: &str = include_str!("../testdata/ps/macos-commands.txt");
    const LINUX_USERS_ARGS: &str = include_str!("../testdata/ps/linux-users-args.txt");
    const LINUX_COMMANDS: &str = include_str!("../testdata/ps/linux-commands.txt");

    fn by_pid(list: &[Process], pid: u32) -> &Process {
        list.iter().find(|p| p.pid == pid).unwrap_or_else(|| panic!("no pid {pid} in {list:?}"))
    }

    fn process(pid: u32) -> Process {
        Process { pid, user: "user".into(), name: format!("p{pid}"), command: format!("/bin/p{pid}") }
    }

    fn config(args: Value) -> LaunchConfig {
        LaunchConfig {
            name: "Attach".into(),
            adapter: crate::debug_config::adapter_for("lldb"),
            request: "attach".into(),
            args,
            pre_launch: None,
            pre_launch_task: None,
            cargo_target: None,
            post_debug: None,
            no_debug: false,
            inputs: Vec::new(),
        }
    }

    #[test]
    fn macos_output_gives_the_whole_command_and_the_uncut_name() {
        let list = parse_ps(MACOS_USERS_ARGS, MACOS_COMMANDS);
        assert_eq!(list.len(), 13);
        let launchd = by_pid(&list, 1);
        assert_eq!((launchd.user.as_str(), launchd.name.as_str(), launchd.command.as_str()), ("root", "launchd", "/sbin/launchd"));
        // A name with a space inside a path, which `comm=` in the middle of a line would have cut at 16 characters.
        let updater = by_pid(&list, 746);
        assert_eq!(updater.name, "suhelperd");
        assert_eq!(updater.command, "/System/Library/CoreServices/Software Update.app/Contents/Resources/suhelperd");
        assert_eq!(by_pid(&list, 563).command, "/usr/sbin/systemstats --daemon");
        // Started with a relative path: the name still comes from the executable.
        assert_eq!(by_pid(&list, 30779).name, "MacPocketFanHelper");
        assert_eq!(by_pid(&list, 8890).command, "sleep 30");
        assert_eq!(by_pid(&list, 29294).user, "_softwareupdate");
    }

    #[test]
    fn linux_output_keeps_a_name_with_a_space_and_a_renamed_argv0() {
        let list = parse_ps(LINUX_USERS_ARGS, LINUX_COMMANDS);
        assert_eq!(list.len(), 4);
        let web = by_pid(&list, 7);
        assert_eq!((web.name.as_str(), web.command.as_str()), ("Web Content", "/tmp/Web Content 300"));
        let renamed = by_pid(&list, 8);
        assert_eq!((renamed.name.as_str(), renamed.command.as_str()), ("sleep", "renamed 300"));
    }

    #[test]
    fn empty_output_and_malformed_lines_give_no_rows() {
        assert!(parse_ps("", "").is_empty());
        assert!(parse_ps("\n   \n", "").is_empty());
        let list = parse_ps("garbage\nabc root /bin/x\n42\n -5 root /bin/neg\n  77 root /bin/ok -v\n", "77 ok\n");
        assert_eq!(list, [Process { pid: 77, user: "root".into(), name: "ok".into(), command: "/bin/ok -v".into() }]);
    }

    #[test]
    fn unicode_names_and_a_process_missing_from_the_second_listing() {
        let list = parse_ps("  10 ayşe /usr/bin/Çalışma Günlüğü --dosya=ğüş.txt\n  11 ayşe /opt/tool/tarayıcı -x\n", "10 /usr/bin/Çalışma Günlüğü\n");
        assert_eq!(by_pid(&list, 10).name, "Çalışma Günlüğü");
        assert_eq!(by_pid(&list, 10).command, "/usr/bin/Çalışma Günlüğü --dosya=ğüş.txt");
        // Started between the two listings: the name is taken from the command line.
        assert_eq!(by_pid(&list, 11).name, "tarayıcı");
    }

    #[test]
    fn a_process_without_arguments_shows_its_name_as_the_command() {
        let list = parse_ps("  5 root\n", "5 kworker/0:1\n");
        assert_eq!(list, [Process { pid: 5, user: "root".into(), name: "kworker/0:1".into(), command: "kworker/0:1".into() }]);
    }

    /// Written by hand from the columns Microsoft documents for `tasklist /v`: no Windows machine was at hand.
    #[test]
    fn tasklist_csv_gives_pid_user_and_name() {
        let text = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\",\"Unknown\",\"NT AUTHORITY\\SYSTEM\",\"7:26:10\",\"N/A\"\r\n\
                    \"notepad.exe\",\"4242\",\"Console\",\"1\",\"12.004 K\",\"Running\",\"DESKTOP\\ayşe\",\"0:00:01\",\"a, \"\"b\"\" - Not Defteri\"\r\n\
                    \"odd.exe\",\"x\",\"Console\"\r\n\"\"\r\n";
        let list = parse_tasklist_csv(text);
        assert_eq!(list.len(), 2, "{list:?}");
        assert_eq!(by_pid(&list, 0).user, "NT AUTHORITY\\SYSTEM");
        let notepad = by_pid(&list, 4242);
        assert_eq!((notepad.name.as_str(), notepad.command.as_str(), notepad.user.as_str()), ("notepad.exe", "notepad.exe", "DESKTOP\\ayşe"));
        assert!(parse_tasklist_csv("").is_empty());
    }

    /// Hand-made (see `testdata/README.md`): the output `chcp 65001` gives, with Turkish names.
    #[test]
    fn tasklist_csv_keeps_turkish_names_and_the_listing_asks_for_utf8() {
        let list = parse_tasklist_csv(include_str!("../testdata/ps/windows-tasklist-turkish.csv"));
        assert_eq!(list.len(), 3, "{list:?}");
        assert_eq!((by_pid(&list, 4242).user.as_str(), by_pid(&list, 4242).name.as_str()), ("BİLGİSAYAR\\ayşe", "notepad.exe"));
        assert_eq!((by_pid(&list, 5120).user.as_str(), by_pid(&list, 5120).name.as_str()), ("BİLGİSAYAR\\ğüşöçİ", "Çalışma Günlüğü.exe"));
        let line = TASKLIST_UTF8.last().copied().unwrap_or_default();
        assert!(line.starts_with("chcp 65001") && line.contains("& tasklist /fo csv /nh /v"), "{line}");
        assert_eq!(TASKLIST_UTF8[..3], ["/d", "/s", "/c"]);
    }

    #[test]
    fn the_list_drops_the_apps_own_process_puts_the_newest_first_and_is_capped() {
        let list = listed(vec![process(5), process(900), process(70)], Some(70), None);
        assert_eq!(list.iter().map(|p| p.pid).collect::<Vec<_>>(), [900, 5]);
        let many = listed((1..=6000).map(process).collect(), None, None);
        assert_eq!(many.len(), MAX_PROCESSES);
        assert_eq!((many[0].pid, many[MAX_PROCESSES - 1].pid), (6000, 6000 - MAX_PROCESSES as u32 + 1));
    }

    #[test]
    fn programs_built_in_the_workspace_come_first() {
        let at = |pid: u32, command: &str| Process { pid, user: "u".into(), name: "x".into(), command: command.into() };
        let list = vec![
            at(900, "/usr/sbin/cron"),
            at(40, "/work/app/target/debug/app --serve"),
            at(7, "/work/app/target/debug/deps/app-1f3a"),
            at(950, "/work/app/targets/other"),
            at(60, "/work/app/target"),
        ];
        let pids = |list: Vec<Process>| list.iter().map(|p| p.pid).collect::<Vec<_>>();
        // Inside the build folder first (newest first), the others after, also newest first; a folder with a longer name or the
        // folder itself is not a program built there.
        assert_eq!(pids(listed(list.clone(), None, Some("/work/app/target"))), [40, 7, 950, 900, 60]);
        assert_eq!(pids(listed(list.clone(), None, Some("/work/app/target/"))), [40, 7, 950, 900, 60]);
        assert_eq!(pids(listed(list, None, None)), [950, 900, 60, 40, 7]);
    }

    #[test]
    fn the_picked_pid_is_a_number_where_the_variable_stands_alone() {
        let mut c = config(json!({ "pid": PICK_PROCESS, "args": ["--pid", PICK_PROCESS, "x${command:pickProcess}y"], "nested": { "p": PICK_PROCESS } }));
        assert!(asks_for_process(&c));
        substitute_pid(&mut c, 4242);
        assert_eq!(c.args, json!({ "pid": 4242, "args": ["--pid", 4242, "x4242y"], "nested": { "p": 4242 } }));
        assert!(c.args["pid"].is_u64(), "a string pid would be refused by the adapter");
        assert!(!asks_for_process(&c));
        assert!(!asks_for_process(&config(json!({ "pid": 7, "name": "${command:other}" }))));
    }

    #[test]
    fn attaching_to_a_row_is_an_lldb_attach_with_a_numeric_pid() {
        let c = attach_config(&Process { pid: 4242, user: "user".into(), name: "demo".into(), command: "/bin/demo".into() });
        assert_eq!(c.request, "attach");
        assert_eq!(c.args, json!({ "pid": 4242 }));
        assert_eq!(c.adapter.as_ref().map(|a| a.id.as_str()), Ok("lldb-dap"));
        assert!(c.name.contains("demo") && c.name.contains("4242"), "{}", c.name);
    }

    #[test]
    fn a_refused_attach_names_what_to_try_on_the_hosts_os() {
        assert!(permission_hint("macos").is_some_and(|h| h.contains("Developer Tools") && h.contains("hardened runtime")));
        assert!(permission_hint("linux").is_some_and(|h| h.contains("ptrace_scope")));
        assert_eq!(permission_hint("windows"), None);
        let attach = config(json!({ "pid": 1 }));
        let message = attach_failure("attach: operation not permitted".into(), &attach, true);
        assert!(message.starts_with("attach: operation not permitted") && message.contains("ptrace_scope"), "{message}");
        let launch = LaunchConfig { request: "launch".into(), ..config(json!({})) };
        assert_eq!(attach_failure("boom".into(), &launch, true), "boom", "only an attach gets the hint");
        let python = LaunchConfig { adapter: crate::debug_config::adapter_for("python"), ..config(json!({})) };
        assert_eq!(attach_failure("boom".into(), &python, true), "boom", "the hint is about lldb");
    }

    /// Windows only: the real `cmd` and `tasklist`, run the way the picker runs them, list a program with Turkish letters in
    /// its name whole. (`ping` is copied under that name: it runs without a console, and `timeout` refuses redirected input.)
    #[cfg(windows)]
    #[test]
    fn a_real_tasklist_keeps_a_turkish_program_name() {
        use host::Host;
        struct Stop(std::process::Child);
        impl Drop for Stop {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let name = "Çalışma Günlüğü.exe";
        let program = dir.path().join(name);
        let system = std::env::var_os("SystemRoot").expect("SystemRoot is set on Windows");
        std::fs::copy(std::path::Path::new(&system).join("System32").join("PING.EXE"), &program).unwrap();
        let running = Stop(std::process::Command::new(&program).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap());

        let output = host::local().exec("cmd", TASKLIST_UTF8, None, None).unwrap();
        assert!(output.ok(), "{}", output.stderr_str());
        let list = parse_tasklist_csv(&output.stdout_str());
        assert_eq!(by_pid(&list, running.0.id()).name, name, "{list:?}");
    }
}
