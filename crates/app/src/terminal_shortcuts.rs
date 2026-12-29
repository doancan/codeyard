//! Which of the app's shortcuts a focused terminal leaves to its program. A shortcut without a context works everywhere, so
//! it used to take F10 from htop, Ctrl+B from tmux and Ctrl+W from the shell. The keys programs are known to use go to
//! them; `terminal.commandsToSkipShell` lists the commands that keep theirs.

use std::rc::Rc;

use gpui::{KeyBinding, KeyBindingContextPredicate, Keystroke};

/// Shortcuts bound so far that a program in the terminal needs work everywhere else.
pub(crate) fn leave_keys_to_terminal(cx: &mut gpui::App) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut kept = Vec::new();
    for id in cx.try_global::<crate::settings::Settings>().map(|s| s.terminal_commands_to_skip_shell.clone()).unwrap_or_default() {
        match crate::commands::action_by_id(&id) {
            Some(action) => kept.push(action),
            None => warnings.push(format!("terminal.commandsToSkipShell: {}", crate::i18n::tf("unknown command “{}”", &[&id]))),
        }
    }
    let bindings = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.clear_key_bindings();
    cx.bind_keys(leave_to_program(bindings, &kept));
    warnings
}

/// `bindings` with the ones that belong to the program limited to everywhere but the terminal. `kept`: actions that keep
/// their shortcuts there.
pub fn leave_to_program(bindings: Vec<KeyBinding>, kept: &[Box<dyn gpui::Action>]) -> Vec<KeyBinding> {
    let Ok(elsewhere) = KeyBindingContextPredicate::parse("!Terminal").map(Rc::new) else { return bindings };
    let limited = |binding: KeyBinding| {
        let program_key = binding.predicate().is_none()
            && !gpui::is_no_action(binding.action())
            && binding.keystrokes().first().is_some_and(|first| is_program_key(first.inner(), binding.keystrokes().len() > 1));
        if !program_key || kept.iter().any(|action| action.partial_eq(binding.action())) {
            return binding;
        }
        let keys = binding.keystrokes().iter().map(|key| key.inner().unparse()).collect::<Vec<_>>().join(" ");
        let (action, input) = (binding.action().boxed_clone(), binding.action_input());
        KeyBinding::load(&keys, action, Some(elsewhere.clone()), false, input, &gpui::DummyKeyboardMapper).unwrap_or(binding)
    };
    bindings.into_iter().map(limited).collect()
}

/// Whether programs in a terminal use `key`; `starts_chord`: the app waits for a second key after it.
fn is_program_key(key: &Keystroke, starts_chord: bool) -> bool {
    let m = &key.modifiers;
    let name = key.key.as_str();
    if m.platform {
        // ⌘K clears the terminal: a chord on it would hold that back until the wait for the second key is over.
        return starts_chord && name == "k" && !m.control && !m.alt && !m.shift;
    }
    let letter = name.len() == 1 && name.as_bytes()[0].is_ascii_lowercase();
    match (m.control, m.alt, m.shift) {
        // Shift+F10 is the keyboard's way to the context menu.
        (false, false, true) if name == "f10" => false,
        _ if name.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok()) => true,
        // Ctrl with a key that has a control character. Ctrl+` and Ctrl+Tab have none; Ctrl+- goes back or zooms.
        (true, false, false) => letter || ["[", "\\", "]", "^", "_", "@", "/", "space"].contains(&name) || (name == "6" && cfg!(target_os = "macos")),
        // Ctrl+_, undo in readline and emacs.
        (true, false, true) => ["-", "6", "2"].contains(&name) && cfg!(target_os = "macos") || name == "-",
        // The meta key of readline and emacs.
        (false, true, false) => letter,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench as wb;

    /// The commands a terminal's focus leaves of `bindings`, by key.
    fn in_terminal(bindings: Vec<KeyBinding>, keys: &str) -> Option<String> {
        let keymap = gpui::Keymap::new(bindings);
        let keys: Vec<Keystroke> = keys.split(' ').map(|key| Keystroke::parse(key).unwrap()).collect();
        let context = [gpui::KeyContext::parse("Workbench").unwrap(), gpui::KeyContext::parse("Terminal").unwrap()];
        let (found, waits) = keymap.bindings_for_input(&keys, &context);
        found.first().map(|b| b.action().name().to_string()).or(waits.then(|| "waits".into()))
    }

    fn defaults(cx: &mut gpui::TestAppContext, settings: &str) -> Vec<KeyBinding> {
        cx.update(|cx| {
            cx.set_global(crate::settings::parse(settings).0);
            crate::apply_keymap(cx, None);
            cx.key_bindings().borrow().bindings().cloned().collect()
        })
    }

    #[gpui::test]
    fn the_keys_programs_use_reach_them_from_a_terminal(cx: &mut gpui::TestAppContext) {
        let bindings = defaults(cx, "{}");
        for n in 1..=12 {
            for modifier in ["", "shift-", "ctrl-", "ctrl-shift-", "alt-"] {
                let key = format!("{modifier}f{n}");
                // Shift+F10: the context menu. F3 finds again while the terminal's find bar is open, and is passed on without.
                if key != "shift-f10" && !(n == 3 && cfg!(not(target_os = "macos"))) {
                    assert_eq!(in_terminal(bindings.clone(), &key), None, "{key}");
                }
            }
        }
        for letter in 'a'..='z' {
            for modifier in ["ctrl-", "alt-"] {
                let key = format!("{modifier}{letter}");
                assert_eq!(in_terminal(bindings.clone(), &key), None, "{key}");
            }
        }
        for key in ["ctrl-[", "ctrl-\\", "ctrl-]", "ctrl-/", "ctrl-shift--", "ctrl-space"] {
            assert_eq!(in_terminal(bindings.clone(), key), None, "{key}");
        }
    }

    #[gpui::test]
    fn the_apps_own_keys_still_work_in_a_terminal(cx: &mut gpui::TestAppContext) {
        let bindings = defaults(cx, "{}");
        for key in [
            "ctrl-`",
            "ctrl-shift-`",
            "ctrl-tab",
            "ctrl-shift-tab",
            "ctrl-pagedown",
            "secondary-shift-p",
            "secondary--",
            "secondary-0",
            "secondary-1",
            "shift-f10",
        ] {
            assert!(in_terminal(bindings.clone(), key).is_some_and(|found| found != "waits"), "{key}");
        }
        if cfg!(target_os = "macos") {
            assert_eq!(in_terminal(bindings.clone(), "cmd-k").as_deref(), Some("terminal::TermClear"), "at once: no chord waits behind it");
            assert!(in_terminal(bindings.clone(), "cmd-b").is_some() && in_terminal(bindings, "cmd-w").is_some());
        }
    }

    /// Outside a terminal nothing changes.
    #[gpui::test]
    fn the_shortcuts_stay_everywhere_else(cx: &mut gpui::TestAppContext) {
        let bindings = defaults(cx, "{}");
        let keymap = gpui::Keymap::new(bindings);
        let context = [gpui::KeyContext::parse("Workbench").unwrap(), gpui::KeyContext::parse("Editor").unwrap()];
        for (key, action) in [("f5", "StartDebugging"), ("f10", "DebugStepOver"), ("secondary-b", "ToggleSidebar"), ("secondary-w", "CloseEditor")] {
            let (found, _) = keymap.bindings_for_input(&[Keystroke::parse(key).unwrap()], &context);
            assert!(found.first().is_some_and(|b| b.action().name().ends_with(action)), "{key}");
        }
    }

    #[gpui::test]
    fn a_command_named_in_the_setting_keeps_its_shortcut(cx: &mut gpui::TestAppContext) {
        let bindings = defaults(cx, r#"{ "terminal.commandsToSkipShell": ["debug.start", "no.such.command"] }"#);
        assert!(in_terminal(bindings.clone(), "f5").is_some_and(|found| found.ends_with("StartDebugging")));
        assert_eq!(in_terminal(bindings, "f10"), None);
    }

    #[test]
    fn only_shortcuts_without_a_context_are_limited() {
        let bindings = vec![KeyBinding::new("f5", wb::StartDebugging, Some("Terminal")), KeyBinding::new("f6", gpui::NoAction, None)];
        let after = leave_to_program(bindings, &[]);
        assert_eq!(in_terminal(after.clone(), "f5").map(|name| name.ends_with("StartDebugging")), Some(true));
        assert!(after[1].predicate().is_none());
    }
}
