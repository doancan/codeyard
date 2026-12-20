//! "Tasks: Configure Default Build Task" / "… Test Task" from the palette: the chosen task becomes the group's default in
//! its task file, written in place, locally and on an SSH host.

use std::path::Path;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::Workbench;
use super::tasks::{GroupPick, TaskGroup, parse_task_file, pick_in_group};
use crate::qa_workbench_tests::{fresh, open, open_in, setup};

const TASKS: &str = "// Görevler\n[\n  // hızlı\n  { \"label\": \"derle\", \"command\": \"make\", \"group\": { \"kind\": \"build\", \"isDefault\": true } },\n  {\n    \"label\": \"sürüm derle\",\n    \"command\": \"make release\", // yavaş\n  },\n]\n";

fn run(wb: &Entity<Workbench>, command: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

fn notice(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |wb, _| wb.notice_for_test()).unwrap_or_default().1
}

/// Picks the row labelled `label` in the open picker.
fn choose(wb: &Entity<Workbench>, label: &str, cx: &mut VisualTestContext) {
    let picker = wb.read_with(cx, |wb, _| wb.overlay.as_ref().map(|o| o.picker.clone()));
    let picker = picker.unwrap_or_else(|| panic!("the task picker; notice: {:?}", wb.read_with(cx, |wb, _| wb.notice_for_test())));
    picker.update(cx, |p, cx| p.set_query(label.into(), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

fn tasks_file(dir: &Path) -> std::path::PathBuf {
    dir.join(".codeyard/tasks.jsonc")
}

fn folder(name: &str, tasks: &[u8]) -> std::path::PathBuf {
    let dir = fresh(name);
    std::fs::create_dir_all(dir.join(".codeyard")).unwrap();
    std::fs::write(tasks_file(&dir), tasks).unwrap();
    dir
}

fn default_of(text: &str, kind: TaskGroup) -> Option<String> {
    match pick_in_group(&parse_task_file(text, "tasks.jsonc"), kind) {
        GroupPick::Run(task) => Some(task.label.clone()),
        _ => None,
    }
}

/// The chosen task becomes the default build task; the earlier one stays in the group; comments and layout are kept and
/// the file opens to show the change.
#[gpui::test]
fn configure_default_build_task_writes_the_task_file_in_place(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = folder("default-task", TASKS.as_bytes());
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    run(&wb, "Tasks: Configure Default Build Task", cx);
    choose(&wb, "sürüm derle", cx);
    let text = std::fs::read_to_string(tasks_file(&dir)).unwrap();
    assert_eq!(
        text,
        "// Görevler\n[\n  // hızlı\n  { \"label\": \"derle\", \"command\": \"make\", \"group\": \"build\" },\n  {\n    \"group\": { \"kind\": \"build\", \"isDefault\": true },\n    \"label\": \"sürüm derle\",\n    \"command\": \"make release\", // yavaş\n  },\n]\n"
    );
    assert_eq!(default_of(&text, TaskGroup::Build).as_deref(), Some("sürüm derle"));
    assert_eq!(notice(&wb, cx), "“sürüm derle” is now the default build task.");
    let opened = wb.read_with(cx, |wb, cx| wb.active_editor().map(|e| e.read(cx).path.clone()));
    assert_eq!(opened, Some(crate::ui::local_path(&tasks_file(&dir))));

    // The test group: the same file, another group, the build default untouched.
    run(&wb, "Tasks: Configure Default Test Task", cx);
    choose(&wb, "derle", cx);
    let text = std::fs::read_to_string(tasks_file(&dir)).unwrap();
    assert_eq!(default_of(&text, TaskGroup::Test).as_deref(), Some("derle"));
    assert_eq!(default_of(&text, TaskGroup::Build).as_deref(), Some("sürüm derle"));
}

/// Nothing to choose from: a folder whose tasks are all detected (a Makefile) says how to make a task file.
#[gpui::test]
fn configure_default_task_without_a_task_file_explains(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("default-task-none");
    std::fs::write(dir.join("Makefile"), "build:\n\tcc main.c\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    run(&wb, "Tasks: Configure Default Test Task", cx);
    assert!(wb.read_with(cx, |wb, _| wb.overlay.is_none()), "no picker");
    assert_eq!(notice(&wb, cx), "No task file lists a task to make the default. “Tasks: Configure Tasks” creates .codeyard/tasks.jsonc.");
    assert!(!dir.join(".codeyard").exists(), "nothing is created");
}

/// With no folder open the command says where tasks come from, as running a task does.
#[gpui::test]
fn configure_default_task_without_a_folder_explains(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    run(&wb, "Tasks: Configure Default Build Task", cx);
    assert!(wb.read_with(cx, |wb, _| wb.overlay.is_none()), "no picker");
    assert_eq!(notice(&wb, cx), "Open a folder first: tasks come from its package.json, Makefile, Cargo.toml or tasks.jsonc.");
}

/// The task file open with unsaved changes is left as it is, and the message says why.
#[gpui::test]
fn configure_default_task_leaves_an_unsaved_task_file_alone(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = folder("default-task-unsaved", TASKS.as_bytes());
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open_in(&wb, &tasks_file(&dir), cx);
    cx.simulate_input(" ");
    run(&wb, "Tasks: Configure Default Build Task", cx);
    choose(&wb, "sürüm derle", cx);
    assert_eq!(notice(&wb, cx), "Save tasks.jsonc first: it has changes that are not saved.");
    assert_eq!(std::fs::read_to_string(tasks_file(&dir)).unwrap(), TASKS);
}

/// A task file that is not UTF-8 text is never rewritten (it was listed through a lossy read).
#[gpui::test]
fn configure_default_task_leaves_a_file_that_is_not_utf8_alone(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let mut latin1 = TASKS.replace("// hızlı", "// h\u{0}zl\u{0}").into_bytes();
    for byte in latin1.iter_mut().filter(|b| **b == 0) {
        *byte = 0xFD; // "ı" in ISO-8859-9: not UTF-8
    }
    let dir = folder("default-task-latin1", &latin1);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    run(&wb, "Tasks: Configure Default Build Task", cx);
    choose(&wb, "sürüm derle", cx);
    assert_eq!(notice(&wb, cx), ".codeyard/tasks.jsonc is not UTF-8 text, so it was left unchanged.");
    assert_eq!(std::fs::read(tasks_file(&dir)).unwrap(), latin1);
}

/// On an SSH host the task file is read and written there.
#[gpui::test]
fn configure_default_task_on_an_ssh_host(cx: &mut TestAppContext) {
    let Some(_sshd) = crate::test_sshd::start("default-task-ssh") else { return };
    let _en = crate::i18n::LangGuard::set("en");
    let dir = folder("default-task-ssh", TASKS.as_bytes());
    let (wb, cx) = setup(cx);
    let wait = |cx: &mut VisualTestContext, what: &str, mut done: Box<dyn FnMut(&mut VisualTestContext) -> bool>| {
        crate::qa_integration_tests::wait_secs(cx, 30, what, |cx| {
            cx.executor().advance_clock(Duration::from_millis(300));
            done(cx)
        });
    };
    wb.update_in(cx, |wb, window, cx| wb.connect(crate::test_sshd::ALIAS.into(), window, cx));
    let ready = wb.clone();
    wait(cx, "connected", Box::new(move |cx| ready.read_with(cx, |wb, _| wb.ports_ready())));
    let path = crate::ui::local_path(&dir);
    wb.update_in(cx, |wb, window, cx| wb.open_path(&path, window, cx));
    let listed = wb.clone();
    wait(cx, "the folder over SSH", Box::new(move |cx| !listed.read_with(cx, |wb, cx| wb.tree_names(cx)).is_empty()));
    assert_eq!(wb.read_with(cx, |wb, _| wb.remote_host_label_for_test()), Some(format!("ssh://{}", crate::test_sshd::ALIAS)));
    run(&wb, "Tasks: Configure Default Build Task", cx);
    let picker = wb.clone();
    wait(cx, "the task picker", Box::new(move |cx| picker.read_with(cx, |wb, _| wb.overlay.is_some())));
    choose(&wb, "sürüm derle", cx);
    let file = tasks_file(&dir);
    wait(cx, "the edit", Box::new(move |_| std::fs::read_to_string(&file).is_ok_and(|t| t.contains("\"isDefault\": true },\n    \"label\": \"sürüm derle\""))));
    let text = std::fs::read_to_string(tasks_file(&dir)).unwrap();
    assert_eq!(default_of(&text, TaskGroup::Build).as_deref(), Some("sürüm derle"));
}

/// Two tasks with the same label: the message asks for different labels and the file is left as it is.
#[gpui::test]
fn configure_default_task_refuses_a_label_two_tasks_share(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let text = "[\n  { \"label\": \"derle\", \"command\": \"make\" },\n  { \"label\": \"derle\", \"command\": \"make all\" },\n]\n";
    let dir = folder("default-task-twins", text.as_bytes());
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    run(&wb, "Tasks: Configure Default Build Task", cx);
    let picker = wb.read_with(cx, |wb, _| wb.overlay.as_ref().map(|o| o.picker.clone())).expect("the task picker");
    picker.update(cx, |p, cx| p.set_query("derle".into(), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(notice(&wb, cx), ".codeyard/tasks.jsonc has several tasks named “derle”; give them different labels first.");
    assert_eq!(std::fs::read_to_string(tasks_file(&dir)).unwrap(), text);
}
