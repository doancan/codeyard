use super::super::{Scope, ScopedLayer, Settings, parse_layers, parse_layers_trusted, parse_scoped};
use super::*;

fn layer<'a>(name: &'a str, text: &'a str, scope: Scope) -> ScopedLayer<'a> {
    ScopedLayer { name, text, warn: scope == Scope::Folder, trusted: true, scope }
}

fn rust(s: &Settings) -> Overrides {
    s.languages.get("rust").cloned().unwrap_or_default()
}

/// Language (folder, workspace, user) over plain (folder, workspace, user), one step at a time.
#[test]
fn a_language_value_beats_every_plain_one_and_the_nearer_file_wins() {
    let plain = |n: u8| format!(r#""editor.tabSize": {n}"#);
    let block = |n: u8| format!(r#""[rust]": {{ "editor.tabSize": {n} }}"#);
    let file = |parts: &[String]| format!("{{ {} }}", parts.join(", "));
    // (user, workspace, folder, what a Rust file gets, what any other file gets)
    let table = [
        (file(&[plain(1)]), file(&[]), file(&[]), 1, 1),
        (file(&[plain(1)]), file(&[plain(2)]), file(&[]), 2, 2),
        (file(&[plain(1)]), file(&[plain(2)]), file(&[plain(3)]), 3, 3),
        (file(&[plain(1), block(4)]), file(&[plain(2)]), file(&[plain(3)]), 4, 3),
        (file(&[block(4)]), file(&[block(5)]), file(&[plain(3)]), 5, 3),
        (file(&[block(4)]), file(&[block(5)]), file(&[plain(3), block(6)]), 6, 3),
    ];
    for (user, workspace, folder, for_rust, for_others) in table {
        let layers = [layer("a.code-workspace", &workspace, Scope::Workspace), layer(".codeyard/settings.jsonc", &folder, Scope::Folder)];
        let (s, warnings, _) = parse_scoped(&user, &layers).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(rust(&s).tab_size.or(s.tab_size), Some(for_rust), "rust: {user} {workspace} {folder}");
        assert_eq!(s.tab_size, Some(for_others), "others: {user} {workspace} {folder}");
    }
}

#[test]
fn blocks_are_read_without_a_project_too() {
    let (s, w) = parse_layers(r#"{ "[rust]": { "editor.tabSize": 4, "editor.rulers": [100] } }"#, &[]).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!((rust(&s).tab_size, rust(&s).rulers), (Some(4), Some(vec![100])));
    assert_eq!(s.tab_size, None);
}

#[test]
fn a_block_can_name_several_languages_and_one_of_its_own_says_more() {
    let text = r#"{ "[rust]": { "editor.tabSize": 4 }, "[rust][go]": { "editor.tabSize": 8, "editor.insertSpaces": false } }"#;
    let (s, w) = parse_layers(text, &[]).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!((rust(&s).tab_size, rust(&s).insert_spaces), (Some(4), Some(false)));
    assert_eq!(s.languages.get("go").unwrap().tab_size, Some(8));
    assert_eq!(block_languages("[a][b]"), Some(vec!["a", "b"]));
    for other in ["[]", "[a", "a]", "[a][]", "[a]b[c]", "[[a]]", "editor.tabSize", "[ ]"] {
        assert_eq!(block_languages(other), None, "{other}");
    }
}

#[test]
fn unknown_languages_and_settings_are_reported_with_their_file() {
    let user = r#"{ "[rust]": { "editor.fontSize": 9, "editor.tabSize": "four", "editor.formatOnSave": true }, "[rsut]": {}, "[go]": 4, "[css]": null }"#;
    let (s, w) = parse_layers(user, &[]).unwrap();
    assert_eq!(rust(&s), Overrides { format_on_save: Some(true), ..Default::default() }, "the rest of the block applies");
    assert_eq!(
        w,
        [
            "settings.jsonc: [rust]: “editor.fontSize” cannot be set for one language",
            "settings.jsonc: [rust]: editor.tabSize: expected a number",
            "settings.jsonc: unknown language \"[rsut]\"",
            "settings.jsonc: [go]: expected an object",
        ]
    );
    // Our project file warns under its own name; one that other editors share stays quiet about what is theirs.
    let block = r#"{ "[rsut]": { "editor.wordWrap": "on" } }"#;
    let (_, w) = parse_layers("{}", &[(".codeyard/settings.jsonc", block, true)]).unwrap();
    assert!(w.len() == 2 && w.iter().all(|w| w.starts_with(".codeyard/settings.jsonc: ")), "{w:?}");
    let (_, w) = parse_layers("{}", &[(".vscode/settings.json", block, false)]).unwrap();
    assert!(w.is_empty(), "{w:?}");
}

/// A project cannot put what it may not set into a block, trusted or not.
#[test]
fn a_block_gives_a_project_no_way_around_restricted_mode() {
    let project = r#"{ "[rust]": { "terminal.shell": "/bin/evil", "lsp.servers": { "rust": { "command": "evil" } }, "ui.scale": 2, "editor.tabSize": 2 } }"#;
    for trusted in [false, true] {
        let (s, w) = parse_layers_trusted("{}", &[(".codeyard/settings.jsonc", project, true)], trusted).unwrap();
        assert_eq!((s.terminal_shell.clone(), s.lsp_servers.len(), s.ui_scale), (None, 0, Settings::default().ui_scale), "trusted={trusted}");
        assert_eq!(rust(&s).tab_size, Some(2), "indentation is a project's to set, as it is outside a block");
        assert_eq!(w.iter().filter(|w| w.contains("cannot be set for one language")).count(), 3, "{w:?}");
    }
}
