use super::*;
use crate::workbench::tasks::{Task, parse_task_file};

fn defaults(text: &str) -> Vec<(String, Option<Grouping>)> {
    parse_task_file(text, "tasks.jsonc").into_iter().map(|t: Task| (t.label, t.group)).collect()
}

fn group(text: &str, label: &str) -> Option<Grouping> {
    defaults(text).into_iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("{label} in {text}")).1
}

const BUILD_DEFAULT: Option<Grouping> = Some(Grouping { kind: TaskGroup::Build, is_default: true });
const BUILD: Option<Grouping> = Some(Grouping { kind: TaskGroup::Build, is_default: false });

/// The chosen entry gets `"group": { "kind": …, "isDefault": true }`; the earlier default of that group stays in the
/// group without being its default; comments, trailing commas and the other lines are kept byte for byte.
#[test]
fn makes_one_entry_the_default_and_keeps_the_rest_of_the_file() {
    let text = "// Görevler\n[\n  // derleme\n  { \"label\": \"derle\", \"command\": \"make\", \"group\": { \"kind\": \"build\", \"isDefault\": true } },\n  {\n    // sürüm derlemesi\n    \"label\": \"sürüm\",\n    \"command\": \"make release\", // yavaş\n  },\n  { \"label\": \"sına\", \"command\": \"make check\", \"group\": \"test\" },\n]\n";
    let out = make_default(text, "sürüm", TaskGroup::Build).unwrap();
    assert_eq!(group(&out, "sürüm"), BUILD_DEFAULT);
    assert_eq!(group(&out, "derle"), BUILD, "the earlier default stays a build task");
    assert_eq!(group(&out, "sına"), Some(Grouping { kind: TaskGroup::Test, is_default: false }), "other groups are untouched");
    assert_eq!(
        out,
        "// Görevler\n[\n  // derleme\n  { \"label\": \"derle\", \"command\": \"make\", \"group\": \"build\" },\n  {\n    // sürüm derlemesi\n    \"group\": { \"kind\": \"build\", \"isDefault\": true },\n    \"label\": \"sürüm\",\n    \"command\": \"make release\", // yavaş\n  },\n  { \"label\": \"sına\", \"command\": \"make check\", \"group\": \"test\" },\n]\n"
    );
    assert_eq!(make_default(&out, "sürüm", TaskGroup::Build).unwrap(), out, "choosing the default again changes nothing");
}

/// The `{ "tasks": [ … ] }` shape, a single-line entry without a group, a group given by name, CRLF line ends and a
/// byte order mark.
#[test]
fn reads_both_file_shapes_and_keeps_line_ends() {
    let text = "\u{feff}{\r\n  \"version\": \"2.0.0\",\r\n  \"tasks\": [\r\n    { \"label\": \"unit\", \"command\": \"cargo test\" },\r\n    {\r\n      \"label\": \"e2e\",\r\n      \"command\": \"npm run e2e\",\r\n      \"group\": \"test\"\r\n    }\r\n  ]\r\n}\r\n";
    let unit = make_default(text, "unit", TaskGroup::Test).unwrap();
    assert!(unit.contains("{ \"group\": { \"kind\": \"test\", \"isDefault\": true }, \"label\": \"unit\""), "{unit}");
    assert_eq!(group(&unit, "unit"), Some(Grouping { kind: TaskGroup::Test, is_default: true }));
    let e2e = make_default(&unit, "e2e", TaskGroup::Test).unwrap();
    assert!(e2e.contains("      \"group\": { \"kind\": \"test\", \"isDefault\": true }\r\n"), "{e2e}");
    assert_eq!(group(&e2e, "unit"), Some(Grouping { kind: TaskGroup::Test, is_default: false }));
    assert!(e2e.starts_with('\u{feff}') && !e2e.replace("\r\n", "").contains('\n'), "CRLF and the BOM stay");
}

/// A task in the test group can become the default build task: it moves to the build group.
#[test]
fn moving_a_task_to_the_other_group() {
    let text = "[{ \"label\": \"all\", \"command\": \"make\", \"group\": { \"kind\": \"test\", \"isDefault\": true } }]";
    let out = make_default(text, "all", TaskGroup::Build).unwrap();
    assert_eq!(group(&out, "all"), BUILD_DEFAULT);
}

/// A label taken from the command (no `label`), and labels with Turkish letters, match the task list.
#[test]
fn finds_entries_by_the_label_the_task_list_shows() {
    let text = "[ { \"command\": \"go\", \"args\": [\"build\", \"./...\"] }, { \"label\": \"İzle\", \"command\": \"watch\" } ]";
    let label = defaults(text)[0].0.clone();
    let out = make_default(text, &label, TaskGroup::Build).unwrap();
    assert_eq!(group(&out, &label), BUILD_DEFAULT);
    assert_eq!(make_default(text, "izle", TaskGroup::Build), Err(DefaultError::Missing), "labels match exactly");
    assert!(make_default(text, "İzle", TaskGroup::Build).is_ok());
}

/// Clearing the default of a group (in another task file than the chosen task's).
#[test]
fn clears_the_default_of_one_group_only() {
    let text = "[ { \"label\": \"b\", \"command\": \"make\", \"group\": { \"isDefault\": true, \"kind\": \"build\" } }, { \"label\": \"t\", \"command\": \"make check\", \"group\": { \"kind\": \"test\", \"isDefault\": true } } ]";
    let out = clear_default(text, TaskGroup::Build).unwrap();
    assert_eq!(group(&out, "b"), BUILD);
    assert_eq!(group(&out, "t"), Some(Grouping { kind: TaskGroup::Test, is_default: true }));
    assert_eq!(clear_default(&out, TaskGroup::Build).unwrap(), out);
}

/// Files that cannot be read as a task list are never rewritten.
#[test]
fn refuses_broken_or_foreign_files() {
    for text in [
        "",
        "// only a comment\n",
        "[ { \"label\": \"a\", \"command\": \"x\" ",
        "{ \"label\": \"a\" }",
        "\"tasks\"",
        "[ { \"label\": \"a\", \"command\": \"x\" } ] trailing",
    ] {
        assert!(make_default(text, "a", TaskGroup::Build).is_err(), "{text:?}");
    }
    assert_eq!(make_default("[ { \"label\": \"a\", \"command\": \"x\" } ]", "b", TaskGroup::Build), Err(DefaultError::Missing));
    assert_eq!(clear_default("{ \"version\": \"2.0.0\" }", TaskGroup::Build), Err(DefaultError::Unreadable));
}

/// Two entries with the chosen label: which one was picked cannot be told, so nothing is changed.
#[test]
fn refuses_a_label_two_entries_share() {
    let text = "[ { \"label\": \"derle\", \"command\": \"make\" }, { \"label\": \"derle\", \"command\": \"make all\", \"group\": { \"kind\": \"build\", \"isDefault\": true } } ]";
    assert_eq!(make_default(text, "derle", TaskGroup::Build), Err(DefaultError::Ambiguous));
    let cleared = clear_default(text, TaskGroup::Build).expect("clearing does not need a unique label");
    assert_eq!(cleared, text.replace("{ \"kind\": \"build\", \"isDefault\": true }", "\"build\""));
}
