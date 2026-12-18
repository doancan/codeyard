//! Settings for the workbench's trust, panel and save behaviour: read here so `settings.rs` stays within its size budget.

use super::{Reader, Settings};

/// Settings read here that are not in the main list of known keys.
pub(super) const KEYS: &[&str] = &[
    "explorer.fileNesting.enabled",
    "explorer.fileNesting.patterns",
    "diagnostics.logLevel",
    "git.autoPull",
    "workbench.iconTheme",
    "screencast.mode",
    "screencast.duration",
    "testing.coverageFiles",
];

pub(super) fn parse(s: &mut Settings, r: &mut Reader<'_>) {
    if let Some(v) = r.bool("files.trimFinalNewlines") {
        s.trim_final_newlines = v;
    }
    if let Some(v) = r.choice("security.workspaceTrust.startupPrompt", &["once", "always", "never"]) {
        s.workspace_trust_prompt = v;
    }
    if let Some(v) = r.bool("workbench.panel.firstTerminalMaximized") {
        s.panel_first_terminal_maximized = v;
    }
    if let Some(v) = r.choice("workbench.panel.openFromMaximized", &["half", "restore", "tab"]) {
        s.panel_open_from_maximized = v;
    }
    // The values of the icon sets that were replaced are still accepted, and mean the default theme.
    if let Some(v) = r.choice("workbench.iconTheme", crate::icon_theme::ACCEPTED) {
        s.icon_theme = crate::icon_theme::IconTheme::from_setting(&v).id().into();
    }
    // "off", "open" (a repository's first fetch of the session) or "always": fast-forward a branch that is only behind its upstream.
    if let Some(v) = r.choice("git.autoPull", &["off", "open", "always"]) {
        s.git_auto_pull = v;
    }
    if let Some(v) = r.choice("diagnostics.logLevel", &crate::diagnostics::log::Level::NAMES) {
        s.log_level = crate::diagnostics::log::Level::parse(&v).unwrap_or(s.log_level);
    }
    if let Some(v) = r.choice("screencast.mode", &crate::screencast::Mode::CHOICES) {
        s.screencast_mode = crate::screencast::Mode::parse(&v).unwrap_or_default();
    }
    // A value outside the range is held to it, not refused: a duration is never wrong, only too short or too long.
    if let Some(ms) = r.number("screencast.duration", 0., f64::from(u32::MAX)) {
        s.screencast_duration = crate::screencast::clamp_duration(ms);
    }
    // Reports are read inside the folder only: an entry that leaves it is reported and skipped.
    if let Some(entries) = r.strings("testing.coverageFiles") {
        let (kept, outside): (Vec<String>, Vec<String>) = entries.into_iter().partition(|e| crate::coverage::Pattern::parse(e).is_some());
        for entry in outside {
            r.warn(crate::i18n::tf("testing.coverageFiles: {} is not a path inside the folder", &[&format!("\"{entry}\"")]));
        }
        s.testing_coverage_files = kept;
    }
    parse_nesting(s, r);
}

/// `explorer.fileNesting.enabled` and `.patterns`: files shown under the file they belong to.
pub(super) fn parse_nesting(s: &mut Settings, r: &mut Reader<'_>) {
    let enabled = r.bool("explorer.fileNesting.enabled");
    let patterns = r.get("explorer.fileNesting.patterns").cloned();
    if enabled.is_none() && patterns.is_none() {
        return;
    }
    let enabled = enabled.unwrap_or(crate::tree::nesting::ENABLED_BY_DEFAULT);
    s.explorer_nesting = match patterns {
        None => crate::tree::nesting::Nesting::default().with_enabled(enabled),
        Some(value) => {
            let (nesting, warnings) = crate::tree::nesting::Nesting::from_setting(enabled, &value);
            for w in warnings {
                r.warn(format!("explorer.fileNesting.patterns: {w}"));
            }
            nesting
        }
    };
}
