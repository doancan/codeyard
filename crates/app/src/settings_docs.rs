//! Single source of the settings reference: `workbench_settings::CATALOG` (changeable from the UI) and `FILE_ONLY` (set only
//! in the file). `docs/settings.md` is generated from them; if a setting is added to neither, a test fails.

use crate::settings::Settings;
use crate::settings_file_only::FILE_ONLY;
use crate::workbench::settings_ui::{CATALOG, Kind, current};

fn kind_text(k: &Kind) -> String {
    match k {
        Kind::Bool => "`true` / `false`".into(),
        Kind::Choice(o) => o.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", "),
        Kind::Number { min, max } => format!("number {min}–{max}"),
        Kind::Text => "text".into(),
    }
}

/// Settings whose default depends on the platform: (key, macOS value, Windows and Linux value). The reference lists both,
/// so it reads the same whichever platform generates it.
pub(crate) const PLATFORM_DEFAULTS: &[(&str, f32, f32)] = &[
    ("editor.fontSize", theme::text::CODE_MACOS.0, theme::text::CODE_OTHER.0),
    ("editor.lineHeight", theme::text::CODE_MACOS.1, theme::text::CODE_OTHER.1),
    ("terminal.fontSize", theme::text::CODE_MACOS.0, theme::text::CODE_OTHER.0),
];

fn default_text(key: &str) -> String {
    if let Some((_, mac, other)) = PLATFORM_DEFAULTS.iter().find(|(k, ..)| *k == key) {
        return format!("`{mac}` on macOS, `{other}` on Windows and Linux");
    }
    // Tests run with the trust check and language servers off and the language forced to `en`; the shipped defaults are
    // on and `auto`.
    let s = Settings { workspace_trust: true, workspace_trust_prompt: "once".into(), lsp_enabled: true, ui_language: "auto".into(), ..Settings::default() };
    match current(&s, key) {
        serde_json::Value::Null => "detected".into(),
        serde_json::Value::String(t) if t.is_empty() => "empty".into(),
        serde_json::Value::String(t) => format!("`{t}`"),
        // A whole number reads as the template writes it (`900`, not `900.0`).
        serde_json::Value::Number(n) if n.as_f64().is_some_and(|f| f.fract() == 0. && f.abs() < 1e15) => format!("`{}`", n.as_f64().unwrap_or_default() as i64),
        v => format!("`{v}`"),
    }
}

/// Full text of `docs/settings.md`.
pub fn reference_markdown() -> String {
    let mut out = String::from(
        "# Settings reference\n\n\
         <!-- Generated from crates/app/src/workbench_settings.rs and settings_docs.rs. Do not edit by hand:\n\
         run `UPDATE_DOCS=1 cargo test -p app docs_reference` after changing a setting. -->\n\n\
         Settings live in `~/.config/codeyard/settings.jsonc` (comments and trailing commas are fine); a folder can override them in\n\
         `.codeyard/settings.jsonc` or `.vscode/settings.json`. Every setting below can also be changed in the Settings page (⌘,)\n\
         unless it is listed under *File-only settings*. A wrong value never breaks the app: that key keeps its default and the\n\
         status bar reports it.\n",
    );
    let mut groups: Vec<&str> = Vec::new();
    for e in CATALOG {
        let g = e.key.split('.').next().unwrap_or(e.key);
        if !groups.contains(&g) {
            groups.push(g);
        }
    }
    groups.sort_unstable();
    for g in groups {
        out.push_str(&format!("\n## `{g}`\n\n| Setting | Values | Default | What it does |\n| --- | --- | --- | --- |\n"));
        let mut rows: Vec<_> = CATALOG.iter().filter(|e| e.key.split('.').next() == Some(g)).collect();
        rows.sort_by_key(|e| e.key);
        for e in rows {
            let about = e.about.replace('|', "\\|");
            let about = if e.beta { format!("**Beta.** {about}") } else { about };
            out.push_str(&format!("| `{}` | {} | {} | {} |\n", e.key, kind_text(&e.kind), default_text(e.key), about));
        }
    }
    let keys: Vec<String> = crate::settings::Overrides::KEYS.iter().map(|k| format!("`{k}`")).collect();
    out.push_str(&format!(
        "\n## Settings for one language\n\n\
         A block named after a language id sets values for the files of that language only: `\"[rust]\": {{ \"editor.tabSize\": 4 }}`, or\n\
         `\"[javascript][typescript]\": {{ … }}` for several. A value in a block wins over every plain value, a project's too. A block can set:\n\
         {}.\n",
        keys.join(", ")
    ));
    out.push_str("\n## File-only settings\n\n| Setting | Values | Default | What it does |\n| --- | --- | --- | --- |\n");
    for (k, v, d, a) in FILE_ONLY {
        out.push_str(&format!("| `{k}` | {v} | {d} | {a} |\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs_path(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs").join(name)
    }

    /// `docs/settings.md` is generated; the file in the repository must equal the generated text.
    #[test]
    fn docs_reference_settings_is_up_to_date() {
        let want = reference_markdown();
        let path = docs_path("settings.md");
        if std::env::var_os("UPDATE_DOCS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        // A Windows checkout may have turned the file's `\n` into `\r\n`.
        let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert!(have == want, "docs/settings.md is out of date: run `UPDATE_DOCS=1 cargo test -p app docs_reference`");
    }

    /// The platform table agrees with the real defaults on this platform, so the reference cannot drift from them.
    #[test]
    fn docs_reference_platform_defaults_match_this_platform() {
        let s = Settings::default();
        for (key, mac, other) in PLATFORM_DEFAULTS {
            let here = if cfg!(target_os = "macos") { mac } else { other };
            assert_eq!(current(&s, key), serde_json::json!(here), "{key}");
        }
    }

    /// Every key the settings parser reads is documented, either in the catalog or in `FILE_ONLY`.
    #[test]
    fn docs_reference_covers_every_parsed_setting() {
        let src = concat!(
            include_str!("settings.rs"),
            include_str!("settings_overrides.rs"),
            include_str!("settings_terminal.rs"),
            include_str!("settings_rust.rs"),
            include_str!("settings_workbench.rs"),
            include_str!("settings_lsp.rs")
        );
        const READERS: [&str; 13] = [
            "bool",
            "bool_or",
            "quick_suggestions",
            "choice",
            "number",
            "integer",
            "numbers",
            "strings",
            "string",
            "code_actions",
            "scale",
            "pull_mode",
            "get",
        ];
        let mut parsed = std::collections::BTreeSet::new();
        for m in READERS {
            let needle = format!("r.{m}(\"");
            let mut rest = src;
            while let Some(i) = rest.find(&needle) {
                rest = &rest[i + needle.len()..];
                if let Some(end) = rest.find('"') {
                    parsed.insert(rest[..end].to_string());
                }
            }
        }
        // A new reader method (`r.something("key")`) that is not in the list above would hide its keys from this test: fail instead.
        let known = READERS;
        let mut unknown_methods = std::collections::BTreeSet::new();
        for (at, _) in src.match_indices("r.") {
            if src[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                continue;
            }
            let rest = &src[at + 2..];
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if rest[name.len()..].starts_with("(\"") && !known.contains(&name.as_str()) {
                unknown_methods.insert(name);
            }
        }
        assert!(
            unknown_methods.is_empty(),
            "settings.rs reads keys through reader methods this test does not scan: {unknown_methods:?} (add them to the list)"
        );
        for k in [
            "files.associations",
            "editor.formatters",
            "workbench.colorCustomizations",
            "lsp.servers",
            "extensions.registries",
            "spelling.languages",
            "json.schemas",
            "yaml.schemas",
        ] {
            parsed.insert(k.to_string());
        }
        assert!(parsed.len() > 80, "the scan found only {} keys; did the parser change shape?", parsed.len());
        let missing: Vec<_> = parsed.iter().filter(|k| !CATALOG.iter().any(|e| e.key == k.as_str()) && !FILE_ONLY.iter().any(|f| f.0 == k.as_str())).collect();
        assert!(missing.is_empty(), "settings parsed but not documented (add to CATALOG or settings_docs::FILE_ONLY): {missing:?}");
        let unknown: Vec<_> = FILE_ONLY.iter().filter(|f| !src.contains(&format!("\"{}\"", f.0))).map(|f| f.0).collect();
        assert!(unknown.is_empty(), "documented as file-only but the parser does not read: {unknown:?}");
    }
}
