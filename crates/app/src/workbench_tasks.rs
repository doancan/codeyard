//! Tasks: find the project's scripts and run them in a terminal (VS Code "Run Task").
//!
//! Sources: `.codeyard/tasks.jsonc` and `.vscode/tasks.json` (label + command),
//! `package.json` scripts (npm/pnpm/yarn/bun, by lock file), Makefile
//! targets, Cargo and Go. Files are read through the host: on the server over SSH.

use gpui::{AppContext as _, Context, Window};
use serde_json::Value;

use super::{Notice, NoticeSource, OverlayKind, Workbench};
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::ui;

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub label: String,
    pub command: String,
    /// Where it came from ("npm", "make", "cargo", "tasks.jsonc"…).
    pub source: &'static str,
    /// The task file it was read from: the run is planned from it (dependencies, inputs, matchers, options). Detected
    /// tasks have none and run their command in the shell.
    pub file: Option<std::sync::Arc<str>>,
    /// The group a task file puts it in (`"group": "build"` or `{ "kind": "test", "isDefault": true }`).
    pub group: Option<Grouping>,
}

/// The groups the build and test commands run from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskGroup {
    Build,
    Test,
}

impl TaskGroup {
    /// The group's name in a task file, also the word a task of no group is found by.
    pub(crate) fn name(self) -> &'static str {
        match self {
            TaskGroup::Build => "build",
            TaskGroup::Test => "test",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grouping {
    pub kind: TaskGroup,
    /// The group's default task: the build or test command runs it without asking.
    pub is_default: bool,
}

/// `group` of a task file entry; another kind or shape puts the task in no group. This only sorts the list: when the
/// task runs, the task engine reads the same field and reports a wrong one (`task_engine::model`).
pub(crate) fn grouping(value: &Value) -> Option<Grouping> {
    let kind = value.as_str().or_else(|| value["kind"].as_str())?;
    let kind = [TaskGroup::Build, TaskGroup::Test].into_iter().find(|g| g.name() == kind)?;
    Some(Grouping { kind, is_default: value["isDefault"].as_bool().unwrap_or(false) })
}

/// The label has the group's name as a word of its own (`npm: test`, `Build: release`; not `pretest` or `rebuild`).
fn names_group(label: &str, kind: TaskGroup) -> bool {
    label.split(|c: char| !c.is_alphanumeric()).any(|word| word.eq_ignore_ascii_case(kind.name()))
}

/// What the build or test command does with the tasks found.
pub enum GroupPick<'a> {
    Run(&'a Task),
    Choose(Vec<&'a Task>),
    /// Nothing belongs to the group: the whole task list is shown.
    All,
}

/// The group's default task, else the group's only task or a choice among its tasks, else the first task with the
/// group's name in its label (detected tasks such as `npm: build` or `cargo test` have no group).
pub fn pick_in_group(tasks: &[Task], kind: TaskGroup) -> GroupPick<'_> {
    let members: Vec<&Task> = tasks.iter().filter(|t| t.group.is_some_and(|g| g.kind == kind)).collect();
    if let Some(default) = members.iter().find(|t| t.group.is_some_and(|g| g.is_default)) {
        return GroupPick::Run(default);
    }
    match members.as_slice() {
        [only] => GroupPick::Run(only),
        [] => tasks.iter().find(|t| names_group(&t.label, kind)).map_or(GroupPick::All, GroupPick::Run),
        _ => GroupPick::Choose(members),
    }
}

impl Task {
    /// A detected task: one shell command.
    pub fn shell(label: String, command: String, source: &'static str) -> Self {
        Self { label, command, source, file: None, group: None }
    }
}

/// `Task::source` of a task a code extension provides; its `command` is `<extension>\n<task id>\n<detail>`.
const EXTENSION_SOURCE: &str = "extension";

impl Task {
    /// A task a code extension provided (`request.provide-tasks`).
    pub fn from_extension(extension: &str, id: &str, label: &str, detail: Option<&str>) -> Task {
        let detail = detail.unwrap_or_default().replace('\n', " ");
        Task { label: label.to_string(), command: format!("{extension}\n{id}\n{detail}"), source: EXTENSION_SOURCE, file: None, group: None }
    }

    /// (extension, task id) of a task a code extension provided.
    pub fn extension(&self) -> Option<(&str, &str)> {
        let mut parts = self.command.splitn(3, '\n');
        match (self.source == EXTENSION_SOURCE, parts.next(), parts.next()) {
            (true, Some(extension), Some(id)) => Some((extension, id)),
            _ => None,
        }
    }

    /// The line under the label in the task list: the command and where it came from, or the extension's detail and
    /// its id (every extension surface names the extension).
    pub fn detail(&self) -> String {
        match (self.extension(), self.command.splitn(3, '\n').nth(2).filter(|d| !d.is_empty())) {
            (Some((extension, _)), Some(detail)) => format!("{detail} · {extension}"),
            (Some((extension, _)), None) => extension.to_string(),
            (None, _) => format!("{} · {}", self.command, self.source),
        }
    }
}

const TASKS_FILE: &str = ".codeyard/tasks.jsonc";
/// Source shown for the tasks of a workspace file.
pub(crate) const WORKSPACE_SOURCE: &str = "workspace";
/// Task file left under the old name (codeapp): read if the new one is missing.
const LEGACY_TASKS_FILE: &str = ".codeapp/tasks.jsonc";
const TASKS_TEMPLATE: &str = "// Tasks for this project (Tasks: Run Task). ⇧⌘B runs the default task of the \"build\" group, Tasks: Run Test Task\n// the one of the \"test\" group.\n[\n  // { \"label\": \"build\", \"command\": \"make build\", \"group\": { \"kind\": \"build\", \"isDefault\": true } },\n  // { \"label\": \"test\", \"command\": \"make test\", \"group\": \"test\" },\n]\n";

/// One entry of a task file: its label, its own command line and the labels it depends on; `None` when it is no task.
fn entry(t: &Value) -> Option<(String, String, Vec<String>)> {
    let depends: Vec<String> = match &t["dependsOn"] {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let args: Vec<String> = t["args"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(shell_quote)).collect()).unwrap_or_default();
    let command = match (t["command"].as_str(), args.is_empty()) {
        (Some(c), true) => c.to_string(),
        (Some(c), false) => format!("{c} {}", args.join(" ")),
        // A combined task made only of dependencies.
        (None, _) if !depends.is_empty() => String::new(),
        (None, _) => return None,
    };
    // `options.cwd`: the command runs in that folder (variables are expanded at run time).
    let command = match (t["options"]["cwd"].as_str(), command.is_empty()) {
        (Some(cwd), false) => format!("cd {} && {command}", shell_quote(cwd)),
        _ => command,
    };
    let label = t["label"].as_str().map(str::to_string).unwrap_or_else(|| command.clone());
    Some((label, command, depends))
}

/// The label the task list shows for an entry of a task file; `None` when the entry is no task.
pub(crate) fn entry_label(t: &Value) -> Option<String> {
    entry(t).map(|(label, ..)| label)
}

/// `[ { label, command } ]` (ours) or `{ "tasks": [ { label, command, args } ] }` (VS Code).
///
/// `dependsOn` (a label or list of labels) refers to tasks in the same file and runs their commands
/// first: `(dep) && (dep) && command`. VS Code defaults to parallel,
/// but one terminal runs them in order so a failure stops the chain; each dependency gets its own subshell
/// so a `cd` can't leak into the next. Cycles and unknown labels are skipped.
pub fn parse_task_file(text: &str, source: &'static str) -> Vec<Task> {
    let Ok(v) = serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)) else { return Vec::new() };
    let file: std::sync::Arc<str> = text.into();
    let items = match &v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.get("tasks").and_then(Value::as_array).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    // (label, command, dependency labels, group)
    let raw: Vec<(String, String, Vec<String>, Option<Grouping>)> = items
        .iter()
        .filter_map(|t| {
            let (label, command, depends) = entry(t)?;
            Some((label, command, depends, grouping(&t["group"])))
        })
        .collect();

    fn chain(label: &str, raw: &[(String, String, Vec<String>, Option<Grouping>)], stack: &mut Vec<String>) -> Vec<String> {
        let Some((_, command, depends, _)) = raw.iter().find(|(l, ..)| l == label) else { return Vec::new() };
        if stack.iter().any(|s| s == label) {
            return Vec::new();
        }
        stack.push(label.to_string());
        let mut parts: Vec<String> = Vec::new();
        for d in depends {
            for part in chain(d, raw, stack) {
                if !parts.contains(&part) {
                    parts.push(part);
                }
            }
        }
        stack.pop();
        if !command.is_empty() {
            parts.push(command.clone());
        }
        parts
    }

    raw.iter()
        .filter_map(|(label, own, depends, group)| {
            let mut parts: Vec<String> = Vec::new();
            for d in depends {
                for part in chain(d, &raw, &mut vec![label.clone()]) {
                    if !parts.contains(&part) {
                        parts.push(format!("({part})"));
                    }
                }
            }
            if !own.is_empty() {
                parts.push(own.clone());
            }
            (!parts.is_empty()).then(|| Task { label: label.clone(), command: parts.join(" && "), source, file: Some(file.clone()), group: *group })
        })
        .collect()
}

/// Expand VS Code task variables: `${workspaceFolder}`, `${workspaceFolderBasename}`, `${file}`,
/// `${fileBasename}`, `${fileBasenameNoExtension}`, `${fileExtname}`, `${fileDirname}`,
/// `${relativeFile}`, `${env:AD}`. With no active file, `${file…}` and unknown variables stay
/// as written (the shell won't expand them either, and the user sees it).
pub fn expand_variables(command: &str, root: &str, file: Option<&str>) -> String {
    expand(command, root, file, &[])
}

/// `expand_variables` in a workspace with several folders: `${workspaceFolder:name}` and
/// `${workspaceFolderBasename:name}` name one of `folders` (name, path).
pub fn expand_variables_in(command: &str, root: &str, file: Option<&str>, folders: &[(String, String)]) -> String {
    expand(command, root, file, folders)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Quote {
    Bare,
    Single,
    Double,
}

/// Where the next character of `text` would be, as a POSIX shell reads it.
pub(crate) fn quote_at_end(text: &str) -> Quote {
    let (mut state, mut escaped) = (Quote::Bare, false);
    for c in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (state, c) {
            (Quote::Single, '\'') => state = Quote::Bare,
            (Quote::Single, _) => {}
            (_, '\\') => escaped = true,
            (Quote::Bare, '\'') => state = Quote::Single,
            (Quote::Bare, '"') => state = Quote::Double,
            (Quote::Double, '"') => state = Quote::Bare,
            _ => {}
        }
    }
    state
}

pub(crate) fn for_shell(value: &str, at: Quote) -> String {
    match at {
        Quote::Bare => shell_quote(value),
        Quote::Single => crate::shell_quote::in_single(value),
        Quote::Double => value.chars().fold(String::with_capacity(value.len()), |mut s, c| {
            if matches!(c, '\\' | '"' | '$' | '`') {
                s.push('\\');
            }
            s.push(c);
            s
        }),
    }
}

fn expand(command: &str, root: &str, file: Option<&str>, folders: &[(String, String)]) -> String {
    let root = root.trim_end_matches('/');
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            // Unterminated variable: leave the rest as it is (the prefix was already written).
            out.push_str(&rest[start..]);
            return out;
        };
        let var = &rest[start + 2..start + end];
        let value = match var {
            "workspaceFolder" => Some(root.to_string()),
            "workspaceFolderBasename" => Some(name(root)),
            "file" => file.map(str::to_string),
            "fileBasename" => file.map(name),
            "fileBasenameNoExtension" => file.map(|f| name(f).rsplit_once('.').map_or_else(|| name(f), |(s, _)| s.to_string())),
            "fileExtname" => file.map(|f| name(f).rsplit_once('.').map_or(String::new(), |(_, e)| format!(".{e}"))),
            "fileDirname" => file.map(|f| f.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string())),
            "relativeFile" => file.map(|f| f.strip_prefix(&format!("{root}/")).unwrap_or(f).to_string()),
            v if v.starts_with("workspaceFolder:") || v.starts_with("workspaceFolderBasename:") => {
                let (kind, wanted) = v.split_once(':').unwrap_or((v, ""));
                let path = folders.iter().find(|(n, _)| n == wanted).map(|(_, p)| p.trim_end_matches('/'));
                path.map(|p| if kind == "workspaceFolder" { p.to_string() } else { name(p) })
            }
            v => v.strip_prefix("env:").map(|n| std::env::var(n).unwrap_or_default()),
        };
        match value {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[start..=start + end]),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn shell_quote(s: &str) -> String {
    // A task's own arguments (`--fix`) stay bare; anything a shell could read differently is quoted.
    if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "-_./=:@%+,".contains(c)) { s.to_string() } else { crate::shell_quote::quote(s) }
}

/// The `package.json` scripts as `<runner> run <name>` tasks, each name quoted for `shell`, the shell the task runs in.
pub fn npm_tasks(package_json: &str, runner: &str, shell: crate::task_run::Family) -> Vec<Task> {
    let Ok(v) = serde_json::from_str::<Value>(package_json) else { return Vec::new() };
    let name = |k: &str| match shell {
        crate::task_run::Family::Posix => shell_quote(k),
        _ => crate::task_run::shell_word(k, shell),
    };
    v["scripts"]
        .as_object()
        .map(|o| o.keys().map(|k| Task::shell(format!("{runner}: {k}"), format!("{runner} run {}", name(k)), "package.json")).collect())
        .unwrap_or_default()
}

/// Makefile targets: lines starting with `name:` (excluding variable assignments, pattern and special targets).
pub fn make_tasks(makefile: &str) -> Vec<Task> {
    let mut out: Vec<Task> = Vec::new();
    for line in makefile.lines() {
        let Some((name, rest)) = line.split_once(':') else { continue };
        if rest.starts_with('=') || name.is_empty() || name.starts_with(['.', '\t', ' ', '#']) {
            continue;
        }
        if !name.chars().all(|c| c.is_alphanumeric() || "_-./".contains(c)) {
            continue;
        }
        if !out.iter().any(|t| t.label == format!("make: {name}")) {
            out.push(Task::shell(format!("make: {name}"), format!("make {name}"), "Makefile"));
        }
    }
    out
}

fn fixed(source: &'static str, cmds: &[&str]) -> Vec<Task> {
    cmds.iter().map(|c| Task::shell(format!("{source}: {}", c.split_whitespace().nth(1).unwrap_or(c)), c.to_string(), source)).collect()
}

/// The Cargo tasks of the folder. With `build` (the folder is trusted and the list is being shown) every member's binaries and
/// examples and the workspace-wide tasks come from `cargo metadata`; otherwise, or when Cargo cannot answer (the plain tasks
/// still list, and running one explains what is missing), the five plain ones. The number is that of listed tasks left out
/// because a setting holds `${` (a task line would expand it).
fn cargo_tasks(host: &std::sync::Arc<dyn host::Host>, root: &str, build: Option<&crate::cargo_project::BuildOptions>) -> (Vec<Task>, usize) {
    let plain = |run: bool| {
        let all = ["cargo build", "cargo check", "cargo test", "cargo run", "cargo clippy"];
        fixed("cargo", &all.into_iter().filter(|c| run || *c != "cargo run").collect::<Vec<_>>())
    };
    let Some(build) = build else { return (plain(true), 0) };
    // The list must open even when Cargo waits (a toolchain being installed, a lock): after the limit the plain tasks stand in.
    let windows = host.info().os == "windows";
    let (host, root) = (host.clone(), root.to_string());
    let read = crate::rust_toolchain::probe::within(crate::rust_toolchain::probe::LIMIT, move |cancel| {
        let text = crate::cargo_project::read_metadata(host.as_ref(), &root, cancel)?;
        Ok::<_, String>((crate::cargo_project::parse_metadata(&text)?, crate::cargo_project::parse_features(&text)?))
    });
    let Some(Ok((targets, packages))) = read else { return (plain(true), 0) };
    // A detected task names no shell: its values are quoted for the one the host runs.
    let family = crate::task_run::Family::of(None, windows);
    let crate::rust_toolchain::tasks::CargoTasks { tasks: extra, left_out } = crate::rust_toolchain::tasks::tasks(&targets, &packages, build, family);
    let mut tasks = plain(!extra.iter().any(|t| t.label.starts_with("cargo: run")));
    tasks.extend(extra.into_iter().map(|t| Task::shell(t.label, t.command, "cargo")));
    (tasks, left_out)
}

/// The task file a task was read from, relative to its folder: the names it may have, the first existing one being the
/// file read. Detected tasks, extension tasks and the workspace file's tasks have none.
fn task_file_paths(task: &Task) -> Vec<&'static str> {
    match task.source {
        _ if task.file.is_none() => Vec::new(),
        "tasks.jsonc" => vec![TASKS_FILE, LEGACY_TASKS_FILE],
        WORKSPACE_SOURCE => Vec::new(),
        // The other task file is read under its path, which is also its source name.
        other => vec![other],
    }
}

/// Why "Configure Default … Task" left the task files alone.
enum DefaultTaskFailure {
    Host(&'static str, String),
    NotUtf8(&'static str),
    Edit(&'static str, crate::task_default::DefaultError),
}

impl DefaultTaskFailure {
    fn message(&self, label: &str) -> String {
        match self {
            Self::Host(file, e) => crate::i18n::tf("Could not change {0}: {1}", &[file, e]),
            Self::NotUtf8(file) => crate::i18n::tf("{0} is not UTF-8 text, so it was left unchanged.", &[file]),
            Self::Edit(file, crate::task_default::DefaultError::Missing) => {
                crate::i18n::tf("{0} no longer has the task “{1}”; run the command again.", &[file, &label])
            }
            Self::Edit(file, crate::task_default::DefaultError::Ambiguous) => {
                crate::i18n::tf("{0} has several tasks named “{1}”; give them different labels first.", &[file, &label])
            }
            Self::Edit(file, crate::task_default::DefaultError::Unreadable) => {
                crate::i18n::tf("{0} could not be read as a task list, so it was left unchanged.", &[file])
            }
        }
    }
}

impl Workbench {
    /// Find the project's tasks (in the background), then continue with `then`.
    pub(super) fn detect_tasks(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Vec<Task>, &mut Window, &mut Context<Self>) + 'static) {
        self.detect_tasks_in(false, cx, then);
    }

    /// `detect_tasks`; with `members`, a Cargo folder lists a task per member binary and example (it asks Cargo, which takes a
    /// moment, so the build shortcut does not).
    fn detect_tasks_in(&mut self, members: bool, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Vec<Task>, &mut Window, &mut Context<Self>) + 'static) {
        let Some(root) = self.active_root(cx) else {
            self.notify(
                NoticeSource::Tasks,
                Notice::Info(crate::i18n::t("Open a folder first: tasks come from its package.json, Makefile, Cargo.toml or tasks.jsonc.").into()),
            );
            cx.notify();
            return;
        };
        let host = self.remote.host.clone();
        let asked = root.clone();
        // Cargo reads the folder's configuration: it is asked only in a folder the user trusts.
        let cargo_build = (members && self.is_trusted_root(&root, cx)).then(|| cx.global::<crate::settings::Settings>().rust_build.clone());
        // Shared tasks of the workspace file: they run in the active file's folder like the folder's own.
        let shared = self.workspace_tasks_and_launch().0;
        let task = cx.background_executor().spawn(async move {
            let read = |rel: &str| host.read(&ui::join(&root, rel)).ok().map(|(d, _)| String::from_utf8_lossy(&d).into_owned());
            let exists = |rel: &str| host.stat(&ui::join(&root, rel)).is_ok();
            let mut tasks = Vec::new();
            let mut left_out = 0;
            if let Some(t) = &shared {
                tasks.extend(parse_task_file(t, WORKSPACE_SOURCE));
            }
            if let Some(t) = read(TASKS_FILE).or_else(|| read(LEGACY_TASKS_FILE)) {
                tasks.extend(parse_task_file(&t, "tasks.jsonc"));
            }
            if let Some(t) = read(".vscode/tasks.json") {
                tasks.extend(parse_task_file(&t, ".vscode/tasks.json"));
            }
            if let Some(p) = read("package.json") {
                let runner = if exists("pnpm-lock.yaml") {
                    "pnpm"
                } else if exists("yarn.lock") {
                    "yarn"
                } else if exists("bun.lockb") || exists("bun.lock") {
                    "bun"
                } else {
                    "npm"
                };
                // A detected task names no shell: the host's own runs it.
                tasks.extend(npm_tasks(&p, runner, crate::task_run::Family::of(None, host.info().os == "windows")));
            }
            if let Some(m) = read("Makefile").or_else(|| read("makefile")) {
                tasks.extend(make_tasks(&m));
            }
            if exists("Cargo.toml") {
                let (cargo, skipped) = cargo_tasks(&host, &root, cargo_build.as_ref());
                tasks.extend(cargo);
                left_out = skipped;
            }
            if exists("go.mod") {
                tasks.extend(fixed("go", &["go build ./...", "go test ./...", "go vet ./..."]));
            }
            (tasks, left_out)
        });
        cx.spawn(async move |this, cx| {
            let (tasks, left_out) = task.await;
            let handle = this.update(cx, |this, _| this.window_handle).ok();
            if let Some(handle) = handle {
                cx.update_window(handle, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        // Tasks run in (and trust is asked for) the active file's folder: if that changed while they were read,
                        // they belong to another folder and are dropped.
                        if this.active_root(cx).as_deref() == Some(asked.as_str()) {
                            if left_out > 0 {
                                this.notify(
                                    NoticeSource::Tasks,
                                    Notice::Info(
                                        crate::i18n::t(
                                            "Some Cargo tasks are not listed: a Rust setting holds “${”, which a task line would expand as a variable.",
                                        )
                                        .into(),
                                    ),
                                );
                            }
                            then(this, tasks, window, cx);
                        }
                    })
                    .ok();
                })
                .ok();
            }
        })
        .detach();
    }

    /// "Tasks: Run Task…"
    pub(super) fn show_tasks(&mut self, cx: &mut Context<Self>) {
        self.detect_tasks_in(true, cx, |this, tasks, window, cx| this.with_extension_tasks(tasks, window, cx, Self::pick_task));
    }

    /// The task list: the folder's tasks and those code extensions provide.
    fn pick_task(&mut self, tasks: Vec<Task>, window: &mut Window, cx: &mut Context<Self>) {
        if tasks.is_empty() {
            self.notify(NoticeSource::Tasks, Notice::Info(crate::i18n::t("No tasks found. “Tasks: Configure Tasks” creates .codeyard/tasks.jsonc.").into()));
            cx.notify();
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let items = tasks.iter().map(|t| PickItem { label: t.label.clone().into(), detail: Some(t.detail().into()), keys: None }).collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Run task"), "", None, cx));
        self.show_overlay(picker, OverlayKind::Tasks(tasks), window, cx);
    }

    /// ⇧⌘B ("Tasks: Run Build Task") and "Tasks: Run Test Task": the group's task as `pick_in_group` chooses it.
    pub(super) fn run_group_task(&mut self, kind: TaskGroup, cx: &mut Context<Self>) {
        self.detect_tasks(cx, move |this, tasks, window, cx| match pick_in_group(&tasks, kind) {
            GroupPick::Run(task) => this.run_task(task.clone(), window, cx),
            GroupPick::Choose(members) => {
                let members = members.into_iter().cloned().collect();
                this.pick_task(members, window, cx);
            }
            GroupPick::All => this.show_tasks(cx),
        });
    }

    /// "Test: Run Test at Cursor" / "Run Tests in File": the project's own test command runs in the task
    /// terminal ("Rerun Last Task" repeats the same test, errors land in Problems).
    pub(super) fn run_test(&mut self, whole_file: bool, cx: &mut Context<Self>) {
        let (Some(ed), Some(root)) = (self.active_editor().cloned(), self.active_root(cx)) else {
            self.notify(NoticeSource::Tasks, Notice::Info(crate::i18n::t("Open a file inside a folder to run its tests.").into()));
            cx.notify();
            return;
        };
        let (path, text, line) = {
            let e = ed.read(cx);
            (e.path.clone(), e.text_lines().join("\n"), e.cursor_position().0 - 1)
        };
        let Some(rel) = path.strip_prefix(&format!("{}/", root.trim_end_matches('/'))).map(str::to_string) else {
            self.notify(NoticeSource::Tasks, Notice::Info(crate::i18n::t("This file is outside the open folder.").into()));
            cx.notify();
            return;
        };
        let host = self.remote.host.clone();
        let pj_path = ui::join(&root, "package.json");
        let (lookup_root, lookup_rel) = (root.clone(), rel.clone());
        let generation = self.lsp.generation;
        let read = cx.background_executor().spawn(async move {
            let package = host.read(&pj_path).ok().map(|(d, _)| String::from_utf8_lossy(&d).into_owned());
            let context = lookup_rel.ends_with(".rs").then(|| crate::cargo_project::context_on_host(host.as_ref(), &lookup_root, &lookup_rel)).flatten();
            let python = lookup_rel.ends_with(".py").then(|| super::tests_glue::host_python(host.as_ref()));
            (package, context, python)
        });
        cx.spawn(async move |this, cx| {
            let (package_json, context, python) = read.await;
            let handle = this.update(cx, |this, _| this.window_handle).ok();
            let Some(handle) = handle else { return };
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    if this.active_root(cx).as_deref() != Some(root.as_str()) || this.lsp.generation != generation {
                        return;
                    }
                    // `Task::shell` names no shell: the command is quoted for the one the host runs.
                    let family = crate::task_run::Family::of(None, this.remote.host.info().os == "windows");
                    match crate::testrun::plan_in_crate(&rel, &text, line, whole_file, package_json.as_deref(), context.as_ref(), family) {
                        Some(run) if run.command.starts_with("cargo test") => {
                            // Through cargo-nextest when `rust.testRunner` and the machine allow it.
                            this.with_nextest_choice(root.clone(), window, cx, move |this, nextest, window, cx| {
                                let windows = this.remote.host.info().os == "windows";
                                let command = if nextest {
                                    crate::rust_toolchain::nextest::convert(&run.command, windows, false).unwrap_or(run.command)
                                } else {
                                    run.command
                                };
                                if command.starts_with("cargo nextest ") {
                                    this.notify(NoticeSource::Tasks, Notice::Info(crate::rust_toolchain::nextest::notice().into()));
                                }
                                this.run_task(Task::shell(run.label, command, "test"), window, cx);
                            });
                        }
                        Some(run) => {
                            let command = python.map_or_else(|| run.command.clone(), |python| crate::testrun::with_python(&run.command, python));
                            this.run_task(Task::shell(run.label, command, "test"), window, cx)
                        }
                        None => {
                            this.notify(
                                NoticeSource::Tasks,
                                Notice::Info(
                                    if whole_file {
                                        crate::i18n::t("No tests found for this file type.")
                                    } else {
                                        crate::i18n::t("No test at the cursor: put it inside a test function.")
                                    }
                                    .into(),
                                ),
                            );
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn rerun_last_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.jobs.last.clone() {
            Some(t) => self.run_task(t, window, cx),
            None => self.show_tasks(cx),
        }
    }

    /// Run the task in a new terminal (tab name is the task's name).
    pub(super) fn run_task(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((extension, id)) = task.extension() {
            self.jobs.last = Some(task.clone());
            return self.run_extension_task(extension, id, window, cx);
        }
        self.require_trust(window, cx, move |this, window, cx| this.run_task_trusted(task, window, cx));
    }

    /// The task runs at the active file's root (in a multi-folder workspace, the file's folder), planned from its file.
    fn run_task_trusted(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        self.start_task_run(task, super::task_run_glue::After::Nothing, window, cx);
    }

    /// Watch the active terminal (the task terminal just opened): problems are rescanned as output arrives.
    /// A new task clears the old task's problems (like VS Code).
    pub(super) fn watch_task_output(&mut self, cx: &mut Context<Self>) {
        let Some(term) = self.terminals.get(self.active_terminal).cloned() else { return };
        let id = term.entity_id();
        self.jobs.terminal = Some(id);
        self.set_task_problems(Vec::new(), cx);
        cx.observe(&term, move |this, term, cx| this.schedule_problem_scan(id, term, cx)).detach();
    }

    /// While output continues, scan at most every half second (not on every output chunk).
    fn schedule_problem_scan(&mut self, id: gpui::EntityId, term: gpui::Entity<crate::terminal::TerminalView>, cx: &mut Context<Self>) {
        if self.jobs.terminal != Some(id) || self.jobs.scan_pending {
            return;
        }
        self.jobs.scan_pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            this.update(cx, |this, cx| {
                this.jobs.scan_pending = false;
                if this.jobs.terminal != Some(id) {
                    return;
                }
                let (text, root) = (term.read(cx).scrollback_text(), this.jobs.root.clone().or_else(|| this.root(cx)).unwrap_or_default());
                let parse = cx.background_executor().spawn(async move { crate::problems::parse_output(&text, &root) });
                cx.spawn(async move |this, cx| {
                    let found = parse.await;
                    this.update(cx, |this, cx| {
                        if this.jobs.terminal == Some(id) {
                            this.set_task_problems(found, cx);
                        }
                    })
                    .ok();
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    /// Replace task problems; squiggles in the affected open editors are updated.
    pub(super) fn set_task_problems(&mut self, mut new: Vec<(String, crate::lsp::Diagnostic)>, cx: &mut Context<Self>) {
        // The same line can be scanned twice (terminal line wrap, command echo): counted once.
        let mut seen = std::collections::HashSet::new();
        new.retain(|(p, d)| seen.insert((p.clone(), d.start, d.end, d.severity, d.message.clone())));
        if new == self.jobs.problems {
            return;
        }
        let touched: std::collections::BTreeSet<String> = self.jobs.problems.iter().chain(new.iter()).map(|(p, _)| p.clone()).collect();
        self.jobs.problems = new;
        self.refresh_diagnostics_in(&touched, cx);
    }

    /// The open editors of `paths` show their files' current diagnostics.
    pub(super) fn refresh_diagnostics_in(&mut self, paths: &std::collections::BTreeSet<String>, cx: &mut Context<Self>) {
        for ed in self.all_editors() {
            let path = ed.read(cx).path.clone();
            if paths.contains(&path) {
                let d = self.diagnostics_for(&path);
                ed.update(cx, |e, cx| e.set_diagnostics(d, cx));
            }
        }
        cx.notify();
    }

    /// Language server diagnostics and task problems together, per file.
    pub(super) fn all_problems(&self) -> std::collections::BTreeMap<String, Vec<crate::lsp::Diagnostic>> {
        let mut all = self.lsp.diagnostics.clone();
        for (p, d) in self.jobs.problems.iter().chain(&self.jobs.audit) {
            all.entry(p.clone()).or_default().push(d.clone());
        }
        for (p, d) in self.extension_problems() {
            all.entry(p.clone()).or_default().extend(d);
        }
        for (p, d) in self.lsp.cargo.all_problems() {
            all.entry(p.clone()).or_default().extend(d.iter().cloned());
        }
        all
    }

    /// Language server, task and extension diagnostics of one file.
    pub(super) fn diagnostics_for(&self, path: &str) -> Vec<crate::lsp::Diagnostic> {
        let mut d = self.lsp.diagnostics.get(path).cloned().unwrap_or_default();
        d.extend(self.jobs.problems.iter().chain(&self.jobs.audit).filter(|(p, _)| p == path).map(|(_, x)| x.clone()));
        d.extend(self.extension_diagnostics_for(path));
        d.extend(self.lsp.cargo.problems_of(path));
        d
    }

    /// Give a newly opened editor this file's task problems (server diagnostics come through their own path).
    pub(super) fn apply_task_problems(&mut self, ed: &gpui::Entity<crate::editor::EditorView>, cx: &mut Context<Self>) {
        if self.jobs.problems.is_empty() && self.jobs.audit.is_empty() {
            return;
        }
        let d = self.diagnostics_for(&ed.read(cx).path);
        if !d.is_empty() {
            ed.update(cx, |e, cx| e.set_diagnostics(d, cx));
        }
    }

    /// "Tasks: Configure Default Build Task" / "… Test Task": the tasks of the folder's task files to choose from. A
    /// default the workspace file sets wins over the folder's, so it is pointed at instead of shadowed.
    pub(super) fn configure_default_task(&mut self, kind: TaskGroup, cx: &mut Context<Self>) {
        // With no folder, `detect_tasks` says where tasks come from.
        let asked = self.active_root(cx);
        self.detect_tasks(cx, move |this, tasks, window, cx| {
            // Another folder became active while the tasks were read: they belong to the earlier one.
            let Some(root) = this.active_root(cx).filter(|now| asked.as_ref() == Some(now)) else { return };
            let default = Some(Grouping { kind, is_default: true });
            if let Some(shared) = tasks.iter().find(|t| t.source == WORKSPACE_SOURCE && t.group == default) {
                let message = match kind {
                    TaskGroup::Build => crate::i18n::tf("The workspace file makes “{0}” the default build task; change it there.", &[&shared.label]),
                    TaskGroup::Test => crate::i18n::tf("The workspace file makes “{0}” the default test task; change it there.", &[&shared.label]),
                };
                this.notify(NoticeSource::Tasks, Notice::Info(message.into()));
                cx.notify();
                return;
            }
            let tasks: Vec<Task> = tasks.into_iter().filter(|t| !task_file_paths(t).is_empty()).collect();
            if tasks.is_empty() {
                let message = crate::i18n::t("No task file lists a task to make the default. “Tasks: Configure Tasks” creates .codeyard/tasks.jsonc.");
                this.notify(NoticeSource::Tasks, Notice::Info(message.into()));
                cx.notify();
                return;
            }
            if this.overlay.is_some() {
                this.close_overlay(window, cx);
            }
            let current = crate::i18n::t("current default");
            let items = tasks
                .iter()
                .map(|t| {
                    let detail = if t.group == default { format!("{} · {current}", t.detail()) } else { t.detail() };
                    PickItem { label: t.label.clone().into(), detail: Some(detail.into()), keys: None }
                })
                .collect();
            let title = match kind {
                TaskGroup::Build => crate::i18n::t("Default build task"),
                TaskGroup::Test => crate::i18n::t("Default test task"),
            };
            let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], title, "", None, cx));
            this.show_overlay(picker, OverlayKind::DefaultTask { kind, root, tasks }, window, cx);
        });
    }

    /// Makes `chosen` the default of `kind` in its task file and clears that group's default in the folder's other task
    /// file, each edited in place. Every edit is made before anything is written, so a file that cannot be read or edited
    /// changes nothing; the chosen task's file is written last, so if a write fails the error names that file and the
    /// earlier default is gone rather than winning over the new one. Then the file opens to show the change.
    pub(super) fn set_default_task(&mut self, kind: TaskGroup, root: String, chosen: Task, tasks: Vec<Task>, window: &mut Window, cx: &mut Context<Self>) {
        let chosen_paths = task_file_paths(&chosen);
        if chosen_paths.is_empty() {
            return;
        }
        let mut sources: Vec<Vec<&'static str>> = Vec::new();
        for paths in std::iter::once(task_file_paths(&chosen)).chain(tasks.iter().map(task_file_paths)) {
            if !paths.is_empty() && !sources.contains(&paths) {
                sources.push(paths);
            }
        }
        let unsaved = self.all_editors().into_iter().find_map(|ed| {
            let ed = ed.read(cx);
            // Separators compared alike: a Windows editor path may use `\` where the joined one has `/`.
            let same = |a: &str, b: &str| a.replace('\\', "/") == b.replace('\\', "/");
            let open = ed.on_same_machine(&self.remote.host) && sources.iter().flat_map(|paths| paths.iter()).any(|rel| same(&ed.path, &ui::join(&root, rel)));
            (open && ed.is_dirty()).then(|| ed.name.to_string())
        });
        if let Some(name) = unsaved {
            self.notify(NoticeSource::Tasks, Notice::Warning(crate::i18n::tf("Save {0} first: it has changes that are not saved.", &[&name]).into()));
            cx.notify();
            return;
        }
        let host = self.remote.host.clone();
        let label = chosen.label.clone();
        let task = cx.background_executor().spawn(async move {
            let mut writes = Vec::new();
            let mut opened = None;
            for paths in &sources {
                // The file the task list was read from: the first of the names that exists.
                let Some(&rel) = paths.iter().find(|rel| host.stat(&ui::join(&root, rel)).is_ok()) else { continue };
                let path = ui::join(&root, rel);
                let (data, hash) = host.read(&path).map_err(|e| DefaultTaskFailure::Host(rel, e.to_string()))?;
                let text = String::from_utf8(data).map_err(|_| DefaultTaskFailure::NotUtf8(rel))?;
                let edited = if *paths == chosen_paths {
                    opened = Some(path.clone());
                    crate::task_default::make_default(&text, &label, kind)
                } else {
                    crate::task_default::clear_default(&text, kind)
                };
                let edited = edited.map_err(|e| DefaultTaskFailure::Edit(rel, e))?;
                if edited != text {
                    writes.push((rel, path, edited, hash));
                }
            }
            let opened = opened.ok_or(DefaultTaskFailure::Edit(chosen_paths[0], crate::task_default::DefaultError::Missing))?;
            // The chosen task's file came first: it is written last.
            for (rel, path, edited, hash) in writes.into_iter().rev() {
                host.write(&path, edited.into_bytes(), Some(hash)).map_err(|e| DefaultTaskFailure::Host(rel, e.to_string()))?;
            }
            Ok::<_, DefaultTaskFailure>(opened)
        });
        let label = chosen.label;
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(path) => {
                        let message = match kind {
                            TaskGroup::Build => crate::i18n::tf("“{0}” is now the default build task.", &[&label]),
                            TaskGroup::Test => crate::i18n::tf("“{0}” is now the default test task.", &[&label]),
                        };
                        this.open_file(path, window, cx);
                        this.notify(NoticeSource::Tasks, Notice::Info(message.into()));
                    }
                    Err(failure) => this.notify(NoticeSource::Tasks, Notice::Error(failure.message(&label).into())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Tasks: Configure Tasks": `.codeyard/tasks.jsonc` (create with an example if missing).
    pub(super) fn configure_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let path = ui::join(&root, TASKS_FILE);
        let host = self.remote.host.clone();
        let p = path.clone();
        let task = cx.background_executor().spawn(async move {
            if host.stat(&p).is_err() {
                host.create_file(&p)?;
                host.write(&p, TASKS_TEMPLATE.as_bytes().to_vec(), None)?;
            }
            Ok::<_, host::HostError>(())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(()) => this.open_file(path, window, cx),
                Err(e) => {
                    this.notify(NoticeSource::Tasks, Notice::Error(crate::i18n::tf("Could not create {0}: {1}", &[&TASKS_FILE, &e]).into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tasks_in_project_files() {
        let ours = parse_task_file(
            r#"[ { "label": "build", "command": "make build" }, // yorum
        ]"#,
            "tasks.jsonc",
        );
        assert_eq!(ours.iter().map(|t| (t.label.as_str(), t.command.as_str(), t.source)).collect::<Vec<_>>(), vec![("build", "make build", "tasks.jsonc")]);
        let vs = parse_task_file(
            r#"{ "version": "2.0.0", "tasks": [ { "label": "lint", "command": "eslint", "args": ["src", "--fix", "a b"] } ] }"#,
            ".vscode/tasks.json",
        );
        assert_eq!(vs[0].command, "eslint src --fix 'a b'");
        let npm = npm_tasks(r#"{ "scripts": { "dev": "vite", "test": "vitest" } }"#, "pnpm", crate::task_run::Family::Posix);
        assert_eq!(npm.iter().map(|t| t.command.as_str()).collect::<Vec<_>>(), vec!["pnpm run dev", "pnpm run test"]);
        // On a Windows host the task runs through cmd, which reads no single quotes: a name with `&` stays one word.
        let npm = npm_tasks(r#"{ "scripts": { "build&deploy": "x", "my test": "y" } }"#, "npm", crate::task_run::Family::of(None, true));
        assert_eq!(npm.iter().map(|t| t.command.as_str()).collect::<Vec<_>>(), vec![r#"npm run "build&deploy""#, r#"npm run "my test""#]);
        let make = make_tasks("CC := gcc\n.PHONY: all\nall: build\nbuild: main.o\n\tcc -o x\n%.o: %.c\nclean:\n");
        assert_eq!(make.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), vec!["make: all", "make: build", "make: clean"]);
    }

    /// A file name is data: in a shell command it stays one argument in every quoting context.
    #[test]
    fn expands_vscode_variables_and_cwd() {
        let f = Some("/p/src/app.test.ts");
        assert_eq!(expand_variables("make -C ${workspaceFolder}/sub ${workspaceFolderBasename}", "/p/", None), "make -C /p/sub p");
        assert_eq!(
            expand_variables("run ${file} ${relativeFile} ${fileBasename} ${fileBasenameNoExtension} ${fileExtname} ${fileDirname}", "/p", f),
            "run /p/src/app.test.ts src/app.test.ts app.test.ts app.test .ts /p/src"
        );
        assert_eq!(
            expand_variables("echo ${file} ${nope} ${env:CODEYARD_NO_SUCH_VAR}x", "/p", None),
            "echo ${file} ${nope} x",
            "unknowns stay, a missing env var is empty"
        );
        assert_eq!(expand_variables("broken ${workspaceFolder", "/p", None), "broken ${workspaceFolder", "unterminated variable stays as is");
        let tasks = parse_task_file(
            r#"{ "tasks": [ { "label": "t", "command": "ls", "args": ["-l"], "options": { "cwd": "${workspaceFolder}/my dir" } } ] }"#,
            "tasks.json",
        );
        assert_eq!(tasks[0].command, "cd '${workspaceFolder}/my dir' && ls -l");
    }

    #[test]
    fn depends_on_chains_commands_without_cycles() {
        let tasks = parse_task_file(
            r#"{ "tasks": [
                { "label": "lint", "command": "eslint ." },
                { "label": "gen", "command": "make gen", "options": { "cwd": "api" } },
                { "label": "build", "command": "tsc", "dependsOn": ["lint", "gen"] },
                { "label": "all", "dependsOn": "build" },
                { "label": "loop-a", "command": "a", "dependsOn": "loop-b" },
                { "label": "loop-b", "command": "b", "dependsOn": "loop-a" },
                { "label": "ghost", "command": "g", "dependsOn": "missing" }
            ] }"#,
            "tasks.json",
        );
        let cmd = |l: &str| tasks.iter().find(|t| t.label == l).map(|t| t.command.clone()).unwrap_or_else(|| panic!("{l}"));
        assert_eq!(cmd("build"), "(eslint .) && (cd api && make gen) && tsc");
        assert_eq!(cmd("all"), "(eslint .) && (cd api && make gen) && (tsc)", "a combined task runs only its dependencies");
        assert_eq!(cmd("loop-a"), "(b) && a", "cycles are cut");
        assert_eq!(cmd("ghost"), "g", "unknown dependency is skipped");
    }

    /// `group` in a task file: a name or `{ kind, isDefault }`; anything else puts the task in no group.
    #[test]
    fn reads_the_group_of_each_task() {
        let tasks = parse_task_file(
            r#"[
                { "label": "derle", "command": "make", "group": "build" },
                { "label": "sına", "command": "make check", "group": { "kind": "test", "isDefault": true } },
                { "label": "lint", "command": "eslint", "group": { "kind": "lint", "isDefault": true } },
                { "label": "plain", "command": "ls", "group": 3 }
            ]"#,
            "tasks.jsonc",
        );
        let group = |l: &str| tasks.iter().find(|t| t.label == l).unwrap_or_else(|| panic!("{l}")).group;
        assert_eq!(group("derle"), Some(Grouping { kind: TaskGroup::Build, is_default: false }));
        assert_eq!(group("sına"), Some(Grouping { kind: TaskGroup::Test, is_default: true }));
        assert_eq!(group("lint"), None, "only build and test are groups");
        assert_eq!(group("plain"), None);
        assert_eq!(Task::shell("cargo build".into(), "cargo build".into(), "cargo").group, None, "detected tasks are in no group");
    }

    /// The build and test commands run the group's default task, else let the user choose among the group, else fall
    /// back to the first task named after the group, else show every task.
    #[test]
    fn picks_the_default_task_of_a_group() {
        let grouped = |label: &str, kind: TaskGroup, is_default: bool| Task {
            group: Some(Grouping { kind, is_default }),
            ..Task::shell(label.into(), label.into(), "tasks.jsonc")
        };
        let plain = |label: &str| Task::shell(label.into(), label.into(), "npm");
        let label = |pick: GroupPick| match pick {
            GroupPick::Run(t) => format!("run {}", t.label),
            GroupPick::Choose(ts) => format!("choose {}", ts.iter().map(|t| t.label.as_str()).collect::<Vec<_>>().join(",")),
            GroupPick::All => "all".into(),
        };
        let tasks = vec![
            plain("npm: build"),
            grouped("compile", TaskGroup::Build, false),
            grouped("release", TaskGroup::Build, true),
            grouped("check", TaskGroup::Test, false),
        ];
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Build)), "run release", "the default wins over the order");
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Test)), "run check", "the only task of the group runs");
        let tasks = vec![plain("npm: build"), grouped("compile", TaskGroup::Build, false), grouped("bundle", TaskGroup::Build, false)];
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Build)), "choose compile,bundle", "no default: choose among the group");
        let tasks = vec![plain("lint"), plain("npm: Build"), plain("cargo test")];
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Build)), "run npm: Build", "no group: the first task named after it");
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Test)), "run cargo test");
        assert_eq!(label(pick_in_group(&[plain("lint")], TaskGroup::Test)), "all");
        // The group's name as a word, not inside another one (an npm `pretest` hook is not the test task).
        let tasks = vec![plain("npm: pretest"), plain("npm: latest"), plain("npm: test"), plain("rebuild-docs")];
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Test)), "run npm: test");
        assert_eq!(label(pick_in_group(&tasks, TaskGroup::Build)), "all");
        assert_eq!(label(pick_in_group(&[plain("Build: Sürüm")], TaskGroup::Build)), "run Build: Sürüm");
        assert_eq!(label(pick_in_group(&[], TaskGroup::Build)), "all");
    }
}
