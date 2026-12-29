//! The language id of a file, as settings name it (`"[rust]"`): the language server's id where the server table has one,
//! otherwise the id other editors use for the grammar the file is highlighted with.

/// Languages that only have a grammar: (its name, language id).
const GRAMMARS: &[(&str, &str)] = &[
    ("Markdown", "markdown"),
    ("SQL", "sql"),
    ("Dockerfile", "dockerfile"),
    ("Makefile", "makefile"),
    // Files the server table knows by extension only (`.bashrc`, `Cargo.lock`, `a.ipp`).
    ("Shell", "shellscript"),
    ("TOML", "toml"),
    ("C++", "cpp"),
    ("Ruby", "ruby"),
];

/// A file no language claims.
pub const PLAIN: &str = "plaintext";

/// The language of `path`; an entry of `files.associations` decides before the file's own name.
pub fn of_path(path: &str) -> &'static str {
    match crate::editor::associated_path(path) {
        Some(associated) => of_name(&associated),
        None => of_name(path),
    }
}

/// The language of a file with this name, whatever `files.associations` says.
pub fn of_name(path: &str) -> &'static str {
    if let Some((id, _)) = crate::lsp::language_of(path) {
        return id;
    }
    syntax::language_for_path(path).and_then(|grammar| GRAMMARS.iter().find(|(name, _)| *name == grammar.name)).map_or(PLAIN, |(_, id)| id)
}

/// Every id a file can have, sorted: the built-in languages and those installed extensions add.
pub fn all() -> Vec<String> {
    let mut ids: Vec<String> = crate::lsp::builtin_language_ids().chain(GRAMMARS.iter().map(|(_, id)| *id)).chain([PLAIN]).map(str::to_string).collect();
    ids.extend(crate::ext::language_ids());
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub fn is_known(id: &str) -> bool {
    all().iter().any(|known| known == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_the_picker_offers_has_an_id_settings_can_name() {
        let mut seen = std::collections::HashSet::new();
        for (name, ext) in crate::editor::LANGUAGES {
            let id = of_name(&format!("x.{ext}"));
            assert_ne!(id, PLAIN, "{name}");
            assert!(seen.insert(id), "{name} shares the id {id}");
            assert!(is_known(id), "{name}");
        }
    }

    #[test]
    fn files_named_without_an_extension_have_their_language() {
        for (path, id) in [
            ("/p/Makefile", "makefile"),
            ("/p/Dockerfile.dev", "dockerfile"),
            ("/p/.zshrc", "shellscript"),
            ("/p/Cargo.lock", "toml"),
            ("/p/Gemfile", "ruby"),
            ("/p/README.md", "markdown"),
            ("/p/App.tsx", "typescriptreact"),
            ("/p/tsconfig.jsonc", "jsonc"),
            ("/p/LICENSE", PLAIN),
            ("/p/şema.sql", "sql"),
        ] {
            assert_eq!(of_name(path), id, "{path}");
        }
        assert!(!is_known("rs") && !is_known("Rust"), "ids, not extensions or names");
    }
}
