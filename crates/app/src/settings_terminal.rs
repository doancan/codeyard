//! The `terminal.*` settings: read here so `settings.rs` stays within its size budget.

use serde_json::{Map, Value};

use super::{Reader, Settings};

/// The `terminal.*` keys a settings file may hold.
pub(super) const KEYS: &[&str] = &[
    "terminal.shell",
    "terminal.fontSize",
    "terminal.fontFamily",
    "terminal.lineHeight",
    "terminal.scrollback",
    "terminal.persistentScrollback",
    "terminal.persistentSessionTimeout",
    "terminal.disconnectedSessionTimeout",
    "terminal.scrollSensitivity",
    "terminal.sanitizePaste",
    "terminal.warnMultilinePaste",
    "terminal.confirmOnClose",
    "terminal.shellIntegration",
    "terminal.notifications",
    "terminal.history.persist",
    "terminal.quickFixes.enabled",
    "terminal.notificationSound",
    "terminal.systemNotifications",
    "terminal.commands",
    "terminal.copyOnSelection",
    "terminal.defaultProfile",
    "terminal.profiles.macos",
    "terminal.profiles.linux",
    "terminal.profiles.windows",
    "terminal.allowClipboardWrite",
    "terminal.rightClick",
    "terminal.mouseHover",
    "terminal.allowClearHistory",
    "terminal.images",
    "terminal.stickyScroll.enabled",
    "terminal.commandsToSkipShell",
];

impl Settings {
    /// The terminal's font: `terminal.fontFamily`, else the editor's `editor.fontFamily`, else the built-in monospace font.
    pub fn terminal_font(&self) -> gpui::SharedString {
        self.terminal_font_family.as_ref().or(self.editor_font_family.as_ref()).map_or(crate::ui::MONO_FONT.into(), |family| family.clone().into())
    }
}

pub(super) fn parse(s: &mut Settings, r: &mut Reader<'_>, obj: &Map<String, Value>) {
    s.terminal_shell = r.string("terminal.shell");
    s.terminal_font_family = r.string("terminal.fontFamily");
    if let Some(v) = r.number("terminal.fontSize", 6., 48.) {
        s.terminal_font_size = v as f32;
    }
    if let Some(v) = r.number("terminal.lineHeight", 1., 2.) {
        s.terminal_line_height = v as f32;
    }
    s.terminal_persistent_scrollback = r.integer("terminal.persistentScrollback", 0, crate::terminal_session::MAX_HISTORY_LINES as u64).map_or(0, |v| v as _);
    if let Some(v) = r.integer("terminal.persistentSessionTimeout", 0, crate::terminal_session::MAX_SESSION_MINUTES) {
        s.terminal_persistent_session_timeout = v;
    }
    if let Some(v) = r.integer("terminal.disconnectedSessionTimeout", 0, crate::terminal_session::MAX_SESSION_MINUTES) {
        s.terminal_disconnected_session_timeout = v;
    }
    if let Some(v) = r.number("terminal.scrollback", 0., crate::terminal::SCROLLBACK_MAX as f64) {
        s.terminal_scrollback = v as usize;
        if s.terminal_scrollback > crate::terminal::SCROLLBACK_COMFORT {
            r.warn(crate::i18n::tf(
                "terminal.scrollback: {} lines can use hundreds of megabytes per terminal and slow down scrolling and search (up to {} is comfortable); applied as set",
                &[&s.terminal_scrollback, &crate::terminal::SCROLLBACK_COMFORT],
            ));
        }
    }
    if let Some(v) = r.number("terminal.scrollSensitivity", 0.1, 10.) {
        s.terminal_scroll_sensitivity = v as f32;
    }
    if let Some(v) = r.bool("terminal.allowClearHistory") {
        s.terminal_allow_clear_history = v;
    }
    if let Some(v) = r.bool("terminal.images") {
        s.terminal_images = v;
    }
    if let Some(v) = r.strings("terminal.commandsToSkipShell") {
        s.terminal_commands_to_skip_shell = v;
    }
    if let Some(v) = r.bool("terminal.stickyScroll.enabled") {
        s.terminal_sticky_scroll = v;
    }
    // Before "copy" existed this was true / false.
    match obj.get("terminal.allowClipboardWrite") {
        Some(Value::Bool(b)) => s.terminal_allow_clipboard_write = if *b { "always" } else { "off" }.into(),
        Some(_) => {
            if let Some(v) = r.choice("terminal.allowClipboardWrite", &["copy", "always", "off"]) {
                s.terminal_allow_clipboard_write = v;
            }
        }
        None => {}
    }
    if let Some(v) = r.choice("terminal.rightClick", &["menu", "program"]) {
        s.terminal_right_click = v;
    }
    if let Some(v) = r.bool("terminal.mouseHover") {
        s.terminal_mouse_hover = v;
    }
    if let Some(v) = r.bool("terminal.shellIntegration") {
        s.terminal_shell_integration = v;
    }
    if let Some(v) = r.bool("terminal.notifications") {
        s.terminal_notifications = v;
    }
    if let Some(v) = r.bool("terminal.history.persist") {
        s.terminal_history_persist = v;
    }
    if let Some(v) = r.bool("terminal.quickFixes.enabled") {
        s.terminal_quick_fixes = v;
    }
    if let Some(v) = r.bool("terminal.notificationSound") {
        s.terminal_notification_sound = v;
    }
    if let Some(mode) =
        r.choice("terminal.systemNotifications", &crate::workbench::rail_notify::NotifyMode::NAMES).and_then(|v| serde_json::from_value(Value::String(v)).ok())
    {
        s.terminal_system_notifications = mode;
    }
    if let Some(v) = r.strings("terminal.commands") {
        // One line each (it is typed into the shell with Enter), no duplicates, in the order written.
        let mut seen = std::collections::HashSet::new();
        s.terminal_commands = v
            .into_iter()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty() && !c.contains(['\n', '\r', '\0']) && seen.insert(c.clone()))
            .take(crate::workbench::MAX_SAVED_COMMANDS)
            .collect();
    }
    if let Some(v) = r.choice("terminal.copyOnSelection", &["agents", "always", "off"]) {
        s.terminal_copy_on_selection = v;
    }
    if let Some(v) = r.choice("terminal.confirmOnClose", &["agent", "running", "always", "never"]) {
        s.terminal_confirm_close = v;
    }
    s.terminal_default_profile = r.string("terminal.defaultProfile").filter(|p| !p.trim().is_empty());
    for os in ["macos", "linux", "windows"] {
        let key = format!("terminal.profiles.{os}");
        match obj.get(&key) {
            None | Some(Value::Null) => {}
            Some(Value::Object(m)) => {
                let mut w = Vec::new();
                s.terminal_profiles.insert(os.to_string(), crate::terminal_profiles::parse_profiles(&key, m, &mut w));
                for w in w {
                    r.warn(w);
                }
            }
            Some(_) => r.warn(crate::i18n::tf("{0}: expected an object {1}", &[&key, &"{ \"zsh\": { \"path\": \"/bin/zsh\" } }"])),
        }
    }
    if let Some(v) = r.choice("terminal.sanitizePaste", &["auto", "always", "off"]) {
        s.terminal_sanitize_paste = crate::terminal_paste::Sanitize::parse(&v).unwrap_or_default();
    }
    if let Some(v) = r.choice("terminal.warnMultilinePaste", &["unbracketed", "always", "never"]) {
        s.terminal_warn_multiline = crate::terminal_paste::WarnMultiline::parse(&v).unwrap_or_default();
    }
}

#[cfg(test)]
mod confirm_close_default_tests {
    use crate::settings::Settings;

    #[test]
    fn closing_a_terminal_asks_for_a_coding_agent_by_default() {
        assert_eq!(Settings::default().terminal_confirm_close, "agent");
        for kept in ["running", "always", "never"] {
            assert_eq!(crate::settings::parse(&format!(r#"{{ "terminal.confirmOnClose": "{kept}" }}"#)).0.terminal_confirm_close, kept);
        }
    }
}

#[cfg(test)]
mod system_notifications_tests {
    use crate::settings::parse;
    use crate::workbench::rail_notify::NotifyMode;

    #[test]
    fn banners_post_while_in_the_background_by_default_and_the_mode_is_read() {
        assert_eq!(parse("{}").0.terminal_system_notifications, NotifyMode::WhenInactive);
        assert_eq!(parse(r#"{ "terminal.systemNotifications": "always" }"#).0.terminal_system_notifications, NotifyMode::Always);
        assert_eq!(parse(r#"{ "terminal.systemNotifications": "off" }"#).0.terminal_system_notifications, NotifyMode::Off);
        let (s, warnings) = parse(r#"{ "terminal.systemNotifications": "loud" }"#);
        assert_eq!(s.terminal_system_notifications, NotifyMode::WhenInactive);
        assert!(warnings.iter().any(|w| w.contains("terminal.systemNotifications")), "{warnings:?}");
    }
}

#[cfg(test)]
mod scrollback_tests {
    use crate::settings::parse;

    #[test]
    fn a_long_history_is_applied_with_a_warning_about_memory() {
        let (s, warnings) = parse(r#"{ "terminal.scrollback": 150000 }"#);
        assert_eq!(s.terminal_scrollback, 150_000);
        assert!(warnings.iter().any(|w| w.contains("terminal.scrollback") && w.contains("150000")), "{warnings:?}");
    }

    #[test]
    fn the_default_and_comfortable_values_do_not_warn() {
        assert_eq!(parse("{}").0.terminal_scrollback, 50_000);
        let (s, warnings) = parse(r#"{ "terminal.scrollback": 50000 }"#);
        assert_eq!(s.terminal_scrollback, 50_000);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn more_than_the_maximum_is_refused() {
        let (s, warnings) = parse(r#"{ "terminal.scrollback": 500000 }"#);
        assert_eq!(s.terminal_scrollback, 50_000, "the default stays");
        assert!(!warnings.is_empty());
    }
}
