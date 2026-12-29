//! Language blocks in settings (`"[rust]": { … }`) on open files: at once when the settings change, after a change of
//! language, over a project's plain values, and never from one folder into another.

use std::path::Path;

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::editor::EditorView;
use crate::qa_integration_tests::{wait_secs, wait_ticking};
use crate::qa_workbench_tests::{fresh, open, setup_with_config};
use crate::workbench::Workbench;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn open_file(wb: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) -> Entity<EditorView> {
    let path = crate::ui::local_path(path);
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(path.clone(), window, cx));
    wait_secs(cx, 15, "the file", |cx| {
        cx.run_until_parked();
        wb.read_with(cx, |wb, cx| wb.editor_for_path_for_test(&path, cx).is_some())
    });
    wb.read_with(cx, |wb, cx| wb.editor_for_path_for_test(&path, cx)).unwrap()
}

fn indent(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    ed.read_with(cx, |e, _| e.indent_key())
}

#[gpui::test]
fn a_language_block_applies_to_open_files_at_once_and_follows_the_language(cx: &mut TestAppContext) {
    let config = fresh("lang-settings-config");
    write(&config.join("settings.jsonc"), r#"{ "editor.insertSpaces": true, "editor.tabSize": 2, "[rust]": { "editor.tabSize": 3 } }"#);
    let root = crate::ui::canonical_for_test(fresh("lang-settings-project"));
    write(&root.join("a.rs"), "fn a() {}\n");
    write(&root.join("n.txt"), "plain\n");
    // A project's plain value is under the user's block, over the user's plain one.
    write(&root.join(".codeyard/settings.jsonc"), r#"{ "editor.tabSize": 6 }"#);
    let (wb, cx) = setup_with_config(cx, &config);
    open(&wb, &root, cx);
    let (rust, plain) = (open_file(&wb, &root.join("a.rs"), cx), open_file(&wb, &root.join("n.txt"), cx));
    wait_secs(cx, 15, "the project's settings", |cx| indent(&plain, cx) == "6 spaces");
    assert_eq!(indent(&rust, cx), "3 spaces");

    plain.update(cx, |e, cx| e.set_language(Some("rs"), cx));
    assert_eq!(indent(&plain, cx), "3 spaces", "the block of the language chosen");
    plain.update(cx, |e, cx| e.set_indent(Some(5), cx));
    plain.update(cx, |e, cx| e.set_language(Some("rs"), cx));
    assert_eq!(indent(&plain, cx), "5 spaces", "nothing changed for the settings: what was picked for the file stays");
    plain.update(cx, |e, cx| e.set_language(None, cx));
    assert_eq!(indent(&plain, cx), "6 spaces");

    write(
        &config.join("settings.jsonc"),
        r#"{ "editor.insertSpaces": true, "[rust]": { "editor.insertSpaces": false }, "[plaintext]": { "editor.tabSize": 8 } }"#,
    );
    wb.update_in(cx, |wb, window, cx| wb.reload_config_for_test(window, cx));
    assert_eq!((indent(&rust, cx), indent(&plain, cx)), ("Tabs".into(), "8 spaces".into()), "open files follow the file");
}

/// Saving reads the block too: only the file of that language is trimmed.
#[gpui::test]
fn saving_follows_the_language_block(cx: &mut TestAppContext) {
    let config = fresh("lang-settings-save-config");
    write(&config.join("settings.jsonc"), r#"{ "files.trimTrailingWhitespace": true, "[markdown]": { "files.trimTrailingWhitespace": false } }"#);
    let root = crate::ui::canonical_for_test(fresh("lang-settings-save"));
    let (md, txt) = (root.join("a.md"), root.join("a.txt"));
    write(&md, "one\n");
    write(&txt, "one\n");
    let (wb, cx) = setup_with_config(cx, &config);
    open(&wb, &root, cx);
    for path in [&md, &txt] {
        open_file(&wb, path, cx).update(cx, |e, cx| {
            e.apply_buffer_edits(|b| vec![(b.len_chars()..b.len_chars(), "two  \n".to_string())], cx);
            e.save_now(cx);
        });
        wait_secs(cx, 15, "the save", |cx| {
            cx.run_until_parked();
            std::fs::read_to_string(path).unwrap().contains("two")
        });
    }
    assert_eq!(std::fs::read_to_string(&md).unwrap(), "one\ntwo  \n");
    assert_eq!(std::fs::read_to_string(&txt).unwrap(), "one\ntwo\n");
}

/// The first folder's block is for its own files: an extra folder gets the user's and its own.
#[gpui::test]
fn the_first_folders_block_stays_out_of_extra_folders(cx: &mut TestAppContext) {
    let config = fresh("lang-settings-roots-config");
    write(&config.join("settings.jsonc"), r#"{ "[go]": { "editor.insertSpaces": true, "editor.tabSize": 7 } }"#);
    let first = crate::ui::canonical_for_test(fresh("lang-settings-first"));
    let extra = crate::ui::canonical_for_test(fresh("lang-settings-extra"));
    write(&first.join(".codeyard/settings.jsonc"), r#"{ "[rust]": { "editor.insertSpaces": true, "editor.tabSize": 3 } }"#);
    write(&extra.join(".codeyard/settings.jsonc"), r#"{ "[python]": { "editor.insertSpaces": true, "editor.tabSize": 5 } }"#);
    for file in ["a.rs", "a.go", "a.py"] {
        write(&first.join(file), "x\n\ty\n");
        write(&extra.join(file), "x\n\ty\n");
    }
    let (wb, cx) = setup_with_config(cx, &config);
    open(&wb, &first, cx);
    let root = crate::ui::local_path(&extra);
    wb.update_in(cx, |wb, window, cx| wb.add_workspace_folder_now(root.clone(), window, cx));
    wait_secs(cx, 15, "the extra folder's settings", |cx| {
        cx.run_until_parked();
        wb.read_with(cx, |wb, _| wb.folder_settings_for_test(&root)).is_some_and(|f| f.languages.get("python").is_some())
    });
    let mut indents = |dir: &Path| ["a.rs", "a.go", "a.py"].map(|file| indent(&open_file(&wb, &dir.join(file), cx), cx));
    assert_eq!(indents(&first), ["3 spaces", "7 spaces", "Tabs"]);
    assert_eq!(indents(&extra), ["Tabs", "7 spaces", "5 spaces"]);
}

/// Configure Language Settings… puts the block into the user's file and the cursor into the block; a second time it only opens it.
#[gpui::test]
fn configuring_a_language_opens_its_block(cx: &mut TestAppContext) {
    let config = fresh("lang-settings-command");
    let file = config.join("settings.jsonc");
    write(&file, "{\n  // mine\n  \"theme\": \"auto\"\n}\n");
    let (wb, cx) = setup_with_config(cx, &config);
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Preferences: Configure Language Settings…", window, cx));
    cx.run_until_parked();
    cx.simulate_input("rust");
    cx.simulate_keystrokes("enter");
    wait_secs(cx, 15, "the block", |cx| {
        cx.run_until_parked();
        wb.read_with(cx, |wb, cx| wb.active_editor_entity().is_some_and(|e| e.read(cx).cursor_position() == (2, 14)))
    });
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, "{\n  \"[rust]\": {},\n  // mine\n  \"theme\": \"auto\"\n}\n");
    cx.simulate_input("\"");
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wait_ticking(cx, "the settings schema", |cx| ed.read_with(cx, |e, _| e.has_schema()));
}

/// `files.associations` decides the language; changing it is a settings change too.
#[gpui::test]
fn a_new_association_applies_to_the_open_file_at_once(cx: &mut TestAppContext) {
    let config = fresh("lang-settings-assoc-config");
    let block = r#""editor.insertSpaces": true, "editor.tabSize": 2, "[rust]": { "editor.tabSize": 3 }"#;
    write(&config.join("settings.jsonc"), &format!("{{ {block} }}"));
    let root = crate::ui::canonical_for_test(fresh("lang-settings-assoc"));
    write(&root.join("a.rvx"), "x\n");
    let (wb, cx) = setup_with_config(cx, &config);
    open(&wb, &root, cx);
    let ed = open_file(&wb, &root.join("a.rvx"), cx);
    assert_eq!(indent(&ed, cx), "2 spaces");
    write(&config.join("settings.jsonc"), &format!(r#"{{ {block}, "files.associations": {{ "*.rvx": "rust" }} }}"#));
    wb.update_in(cx, |wb, window, cx| wb.reload_config_for_test(window, cx));
    cx.run_until_parked();
    let (id, got) = (ed.read_with(cx, |e, _| e.language_id()), indent(&ed, cx));
    crate::editor::set_associations(Vec::new());
    assert_eq!((id, got.as_str()), ("rust", "3 spaces"));
}

/// A mistake in an added folder's block is named with that folder, and is not named any more once it is corrected.
#[gpui::test]
fn a_wrong_block_in_an_added_folder_is_reported(cx: &mut TestAppContext) {
    let config = fresh("lang-settings-warn-config");
    write(&config.join("settings.jsonc"), "{}");
    let first = crate::ui::canonical_for_test(fresh("lang-settings-warn-first"));
    let extra = crate::ui::canonical_for_test(fresh("lang-settings-warn-extra"));
    let file = extra.join(".codeyard/settings.jsonc");
    write(&file, r#"{ "[rsut]": { "editor.tabSize": 3 } }"#);
    let (wb, cx) = setup_with_config(cx, &config);
    open(&wb, &first, cx);
    let root = crate::ui::local_path(&extra);
    wb.update_in(cx, |wb, window, cx| wb.add_workspace_folder_now(root.clone(), window, cx));
    let notice = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.notice_text()).unwrap_or_default();
    wait_ticking(cx, "the warning", |cx| notice(cx).contains("[rsut]"));
    let folder = extra.file_name().unwrap().to_string_lossy().into_owned();
    assert!(notice(cx).starts_with(&format!("{folder}/.codeyard/settings.jsonc: ")), "{}", notice(cx));
    write(&file, r#"{ "[rust]": { "editor.tabSize": 3 } }"#);
    wb.update(cx, |wb, cx| wb.load_folder_settings_for_test(root.clone(), cx));
    wait_ticking(cx, "the warning gone", |cx| !notice(cx).contains("[rsut]"));
}
