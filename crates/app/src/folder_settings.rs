//! Own settings of the workspace's extra folders (`.vscode/settings.json`,
//! `.codeyard/settings.jsonc`): VS Code's "resource-scoped" settings, i.e. the ones that
//! vary by the file's folder. The first folder's settings are already layered over the global ones;
//! extra folders affect only their own files.
//!
//! Scope: the settings in `Overrides` (indentation, saving, formatting while pasting and typing, rulers), plain and in
//! language blocks. `None`: the folder doesn't set it, the global setting applies.

use crate::settings::{Languages, Overrides, read_overrides};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderSettings {
    pub plain: Overrides,
    /// What the language blocks set: over `plain`, whichever file each comes from.
    pub languages: Languages,
    /// Resolved from the user file and the workspace file as well (`resolve`): nothing falls back to the global
    /// settings, which carry the first folder's own values.
    pub isolated: bool,
}

impl FolderSettings {
    /// The settings of a folder that is not the first one: user < workspace file < this folder's own files. Every plain value
    /// is filled in, so the first folder's settings never leak into this folder's files.
    pub fn resolve(user: &str, workspace: Option<&str>, folder: &[&str]) -> Self {
        let mut layers = vec![user];
        layers.extend(workspace);
        layers.extend_from_slice(folder);
        let FolderSettings { plain, languages, .. } = FolderSettings::parse(&layers);
        let d = crate::settings::Settings::default();
        let defaults = Overrides {
            // `tab_size` / `insert_spaces` stay `None` when nobody sets them: the file's own indentation is guessed.
            tab_size: d.tab_size,
            insert_spaces: d.insert_spaces,
            format_on_save: Some(d.format_on_save),
            format_on_save_mode: Some(d.format_on_save_mode),
            code_actions_on_save: Some(d.code_actions_on_save),
            format_on_paste: Some(d.format_on_paste),
            format_on_type: Some(d.format_on_type),
            trim_trailing_whitespace: Some(d.trim_trailing_whitespace),
            insert_final_newline: Some(d.insert_final_newline),
            trim_final_newlines: Some(d.trim_final_newlines),
            rulers: Some(d.rulers),
        };
        FolderSettings { plain: plain.or(defaults), languages, isolated: true }
    }

    /// Layers in order (later overrides earlier): `.vscode/settings.json`, then `.codeyard/settings.jsonc`.
    /// A broken layer is skipped; values of the wrong type are ignored (the global setting stays).
    pub fn parse(layers: &[&str]) -> Self {
        let mut s = FolderSettings::default();
        for (plain, languages) in layers.iter().filter_map(|text| read_overrides(text)) {
            s.plain = plain.or(s.plain);
            s.languages.put_over(languages);
        }
        s
    }

    pub fn is_empty(&self) -> bool {
        *self == FolderSettings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_layers_override_and_wrong_types_are_ignored() {
        let vscode = r#"{ "editor.tabSize": 2, "editor.insertSpaces": true, "editor.formatOnSave": true, "files.trimTrailingWhitespace": true, "editor.rulers": [100, 80] }"#;
        let ours = r#"{ // yorum
            "editor.tabSize": 8, "editor.formatOnSave": "yes", "editor.codeActionsOnSave": { "source.organizeImports": "explicit", "source.fixAll": false } }"#;
        let s = FolderSettings::parse(&[vscode, ours]).plain;
        assert_eq!(s.tab_size, Some(8), "later layer overrides");
        assert_eq!(s.insert_spaces, Some(true));
        assert_eq!(s.format_on_save, Some(true), "a wrongly typed value is ignored, the earlier one stays");
        assert_eq!(s.trim_trailing_whitespace, Some(true));
        assert_eq!(s.rulers, Some(vec![80, 100]));
        assert_eq!(s.code_actions_on_save, Some(vec!["source.organizeImports".to_string()]));
        assert_eq!(s.insert_final_newline, None);
    }

    #[test]
    fn format_on_save_mode_is_a_folder_setting() {
        use crate::save_format::FormatOnSaveMode;
        let first = r#"{ "editor.formatOnSaveMode": "modifications" }"#;
        assert_eq!(FolderSettings::parse(&[first]).plain.format_on_save_mode, Some(FormatOnSaveMode::Modifications));
        let unknown = r#"{ "editor.formatOnSaveMode": "lines" }"#;
        assert_eq!(FolderSettings::parse(&[first, unknown]).plain.format_on_save_mode, Some(FormatOnSaveMode::Modifications), "an unknown value is ignored");
        assert_eq!(FolderSettings::resolve("{}", None, &[]).plain.format_on_save_mode, Some(FormatOnSaveMode::File), "the default fills in");
    }

    #[test]
    fn broken_or_empty_input_gives_no_overrides() {
        assert!(FolderSettings::parse(&[]).is_empty());
        assert!(FolderSettings::parse(&["{ not json", "[1]", "{}"]).is_empty());
        let s = FolderSettings::parse(&[r#"{ "editor.tabSize": 99, "editor.rulers": [0, 5] }"#]).plain;
        assert_eq!((s.tab_size, s.rulers), (None, None), "out-of-range values are dropped");
    }

    /// Two layers each with a part of a block: setting by setting, and a language's value stays over every plain one.
    #[test]
    fn language_blocks_merge_across_layers() {
        let user = r#"{ "[rust]": { "editor.tabSize": 3, "editor.formatOnSave": true } }"#;
        let folder = r#"{ "editor.tabSize": 8, "[rust]": { "editor.formatOnSave": false }, "[go]": { "editor.insertSpaces": false } }"#;
        let s = FolderSettings::resolve(user, None, &[folder]);
        let rust = s.languages.get("rust").unwrap();
        assert_eq!((rust.tab_size, rust.format_on_save), (Some(3), Some(false)));
        assert_eq!(rust.rulers, None, "defaults fill in below the blocks, never inside one");
        assert_eq!(s.languages.get("go").unwrap().insert_spaces, Some(false));
        assert_eq!(s.plain.tab_size, Some(8));
        assert!(!FolderSettings::parse(&[user]).is_empty(), "a folder with only a block has settings");
    }
}
