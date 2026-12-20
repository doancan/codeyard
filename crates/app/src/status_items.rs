//! Status bar entries the user can hide from the bar's context menu, remembered by a stable id in
//! `workbench.statusBar.hidden`. Extension entries are hidden by their contributed id (`publisher.name.item`).

/// A built-in status bar entry that can be hidden. Entries that ask for attention (Restricted Mode, merge conflicts,
/// unsaved changes, file transfers and operations, updates, notifications) cannot be hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusItem {
    Remote,
    Branch,
    Sync,
    Problems,
    Ports,
    Profile,
    LanguageServer,
    Rust,
    RustFeatures,
    ContinuousTests,
    WebPreview,
    Terminal,
    DataPath,
    Position,
    Indentation,
    Encoding,
    LineEnding,
    Language,
}

impl StatusItem {
    /// In the order the bar shows them, left to right.
    pub const ALL: [StatusItem; 18] = [
        Self::Remote,
        Self::Branch,
        Self::Sync,
        Self::Problems,
        Self::Ports,
        Self::Profile,
        Self::LanguageServer,
        Self::Rust,
        Self::RustFeatures,
        Self::ContinuousTests,
        Self::WebPreview,
        Self::Terminal,
        Self::DataPath,
        Self::Position,
        Self::Indentation,
        Self::Encoding,
        Self::LineEnding,
        Self::Language,
    ];

    /// The id written to the settings file; never changes once released.
    pub fn id(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::Branch => "git.branch",
            Self::Sync => "git.sync",
            Self::Problems => "problems",
            Self::Ports => "ports",
            Self::Profile => "profile",
            Self::LanguageServer => "languageServer.progress",
            Self::Rust => "rust",
            Self::RustFeatures => "rust.features",
            Self::ContinuousTests => "testing.continuous",
            Self::WebPreview => "webPreview",
            Self::Terminal => "terminal",
            Self::DataPath => "data.path",
            Self::Position => "editor.position",
            Self::Indentation => "editor.indentation",
            Self::Encoding => "editor.encoding",
            Self::LineEnding => "editor.eol",
            Self::Language => "editor.language",
        }
    }

    /// The entry's name in the context menu.
    pub fn label(self) -> &'static str {
        use crate::i18n::t;
        match self {
            Self::Remote => t("Remote Host"),
            Self::Branch => t("Git Branch"),
            Self::Sync => t("Git Sync"),
            Self::Problems => t("Problems"),
            Self::Ports => t("Forwarded Ports"),
            Self::Profile => t("Settings Profile"),
            Self::LanguageServer => t("Language Server Progress"),
            // A name, the same in every language.
            Self::Rust => "Rust",
            Self::RustFeatures => t("Rust Features"),
            Self::ContinuousTests => t("Continuous Tests"),
            Self::WebPreview => t("Web Preview"),
            Self::Terminal => t("Terminal"),
            Self::DataPath => t("Data Path"),
            Self::Position => t("Cursor Position"),
            Self::Indentation => t("Indentation"),
            Self::Encoding => t("Encoding"),
            Self::LineEnding => t("Line Ending"),
            Self::Language => t("Language Mode"),
        }
    }

    /// Whether this platform's bar has the entry at all (the terminal button is in the bar only where the panel has no
    /// title-bar button for it).
    pub fn on_this_platform(self) -> bool {
        self != Self::Terminal || !cfg!(target_os = "macos")
    }
}

/// `hidden` with `id` added, or removed when it was there (each id once, in the order they were hidden).
pub fn toggled(hidden: &[String], id: &str) -> Vec<String> {
    if hidden.iter().any(|h| h == id) {
        hidden.iter().filter(|h| *h != id).cloned().collect()
    } else {
        hidden.iter().cloned().chain(std::iter::once(id.to_string())).collect()
    }
}

/// The entries of the context menu: every built-in entry of this platform, then the extension entries shown now, then
/// ids hidden earlier that are neither (an extension that is off now), so each can be shown again. (id, label, shown)
pub fn menu_rows(hidden: &[String], extension_items: &[String]) -> Vec<(String, String, bool)> {
    let shown = |id: &str| !hidden.iter().any(|h| h == id);
    let mut rows: Vec<(String, String, bool)> =
        StatusItem::ALL.into_iter().filter(|i| i.on_this_platform()).map(|i| (i.id().to_string(), i.label().to_string(), shown(i.id()))).collect();
    for id in extension_items.iter().chain(hidden) {
        if !rows.iter().any(|(known, ..)| known == id) {
            rows.push((id.clone(), id.clone(), shown(id)));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_toggling_twice_restores() {
        let ids: std::collections::HashSet<_> = StatusItem::ALL.iter().map(|i| i.id()).collect();
        assert_eq!(ids.len(), StatusItem::ALL.len());
        let hidden = toggled(&[], "git.branch");
        assert_eq!(hidden, ["git.branch"]);
        assert_eq!(toggled(&toggled(&hidden, "problems"), "git.branch"), ["problems"]);
        assert!(toggled(&hidden, "git.branch").is_empty());
    }

    #[test]
    fn menu_lists_builtin_extension_and_stale_hidden_entries_once() {
        let _en = crate::i18n::LangGuard::set("en");
        let hidden = vec!["acme.tools.clock".to_string(), "editor.eol".to_string(), "gone.ext.item".to_string()];
        let rows = menu_rows(&hidden, &["acme.tools.clock".to_string(), "acme.tools.weather".to_string()]);
        let row = |id: &str| rows.iter().find(|(i, ..)| i == id).cloned().unwrap_or_else(|| panic!("{id}"));
        assert_eq!(row("editor.eol"), ("editor.eol".into(), "Line Ending".into(), false));
        assert!(row("git.branch").2);
        assert!(!row("acme.tools.clock").2);
        assert!(row("acme.tools.weather").2);
        assert!(!row("gone.ext.item").2, "an entry that is gone can still be shown again");
        assert_eq!(rows.iter().filter(|(i, ..)| i == "acme.tools.clock").count(), 1);
        assert_eq!(rows.iter().any(|(i, ..)| i == "terminal"), !cfg!(target_os = "macos"));
    }
}
