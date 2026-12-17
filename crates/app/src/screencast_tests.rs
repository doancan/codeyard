use std::time::{Duration, Instant};

use gpui::Keystroke;

use super::*;

fn key(spec: &str) -> Keystroke {
    Keystroke::parse(spec).unwrap()
}

fn typed(key_name: &str, typed_char: &str, alt: bool) -> Keystroke {
    let mut k = key(key_name);
    k.modifiers.alt = alt;
    k.key_char = Some(typed_char.into());
    k
}

fn shown(mode: Mode, focus: Focus, spec: &str) -> bool {
    is_shown(mode, focus, &key(spec))
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn shortcuts_mode_shows_combinations_and_named_keys_but_not_typing() {
    for spec in ["cmd-k", "ctrl-c", "alt-left", "cmd-shift-p", "escape", "enter", "tab", "backspace", "f5", "f12", "up", "pagedown"] {
        assert!(shown(Mode::Shortcuts, Focus::Other, spec), "{spec}");
    }
    for spec in ["a", "shift-a", "1", "space", "ö", "shift-1", ";"] {
        assert!(!shown(Mode::Shortcuts, Focus::Other, spec), "{spec}");
    }
}

#[test]
fn all_mode_shows_every_key_outside_secrets_and_terminals() {
    for spec in ["a", "shift-a", "space", "ş", "cmd-k", "enter"] {
        assert!(shown(Mode::All, Focus::Other, spec), "{spec}");
    }
}

#[test]
fn a_secret_input_shows_nothing_in_any_mode() {
    for mode in [Mode::Shortcuts, Mode::All] {
        for spec in ["a", "cmd-k", "enter", "escape", "backspace", "f5", "ctrl-c"] {
            assert!(!shown(mode, Focus::Secret, spec), "{mode:?} {spec}");
        }
    }
}

#[test]
fn a_terminal_shows_shortcuts_only_even_in_all_mode() {
    for mode in [Mode::Shortcuts, Mode::All] {
        for spec in ["cmd-k", "ctrl-c", "ctrl-r", "escape", "f5", "up", "alt-b"] {
            assert!(shown(mode, Focus::Terminal, spec), "{mode:?} {spec}");
        }
        for spec in ["a", "shift-a", "space", "1", "ğ"] {
            assert!(!shown(mode, Focus::Terminal, spec), "{mode:?} {spec}");
        }
    }
}

#[test]
fn a_terminal_does_not_reveal_how_long_a_password_is() {
    for mode in [Mode::Shortcuts, Mode::All] {
        for spec in ["enter", "backspace", "delete"] {
            assert!(!shown(mode, Focus::Terminal, spec), "{mode:?} {spec}");
        }
    }
    assert!(shown(Mode::All, Focus::Terminal, "cmd-backspace"), "with a modifier it is a shortcut");
}

#[test]
fn a_terminal_hides_the_control_keys_that_edit_like_enter_and_backspace() {
    for mode in [Mode::Shortcuts, Mode::All] {
        for spec in ["ctrl-h", "ctrl-m", "ctrl-j", "ctrl-w", "ctrl-shift-w"] {
            assert!(!shown(mode, Focus::Terminal, spec), "{mode:?} {spec}");
        }
        for spec in ["ctrl-c", "ctrl-r", "alt-w", "cmd-h"] {
            assert!(shown(mode, Focus::Terminal, spec), "{mode:?} {spec} stays a shortcut");
        }
    }
    assert!(shown(Mode::Shortcuts, Focus::Other, "ctrl-h"), "outside a terminal it is an ordinary shortcut");
}

#[test]
fn alt_that_types_a_character_is_text_not_a_shortcut() {
    // ⌥Q is "@" on a Turkish keyboard, ⌥E gives a dead key.
    assert!(!is_shown(Mode::Shortcuts, Focus::Other, &typed("q", "@", true)));
    assert!(!is_shown(Mode::Shortcuts, Focus::Terminal, &typed("q", "@", true)));
    // The same key that types itself (Alt+B) stays a shortcut.
    assert!(is_shown(Mode::Shortcuts, Focus::Other, &typed("b", "b", true)));
    // With Cmd it is a shortcut whatever it would type.
    let mut cmd = typed("q", "@", true);
    cmd.modifiers.platform = true;
    assert!(is_shown(Mode::Shortcuts, Focus::Other, &cmd));
}

#[test]
fn modifier_keys_alone_are_never_shown() {
    for spec in ["shift", "control", "alt", "platform", "function"] {
        let k = Keystroke { modifiers: Default::default(), key: spec.into(), key_char: None };
        assert!(!is_shown(Mode::All, Focus::Other, &k), "{spec}");
    }
}

#[test]
fn f_keys_are_named_keys_but_a_key_named_f_is_not() {
    assert!(is_named_key("f1") && is_named_key("f24"));
    assert!(!is_named_key("f") && !is_named_key("fn") && !is_named_key("f1x"));
}

#[test]
fn modes_round_trip_through_their_setting_names() {
    for name in Mode::CHOICES {
        assert_eq!(Mode::parse(name).unwrap().as_str(), name);
    }
    assert_eq!(Mode::parse("everything"), None);
    assert_eq!(Mode::default(), Mode::Shortcuts, "the conservative mode is the default");
}

#[test]
fn duration_is_held_to_its_range() {
    assert_eq!(clamp_duration(0.), MIN_DURATION_MS);
    assert_eq!(clamp_duration(-40.), MIN_DURATION_MS);
    assert_eq!(clamp_duration(499.), 500);
    assert_eq!(clamp_duration(500.), 500);
    assert_eq!(clamp_duration(1500.), DEFAULT_DURATION_MS);
    assert_eq!(clamp_duration(10_000.), 10_000);
    assert_eq!(clamp_duration(1e12), MAX_DURATION_MS);
    assert_eq!(clamp_duration(1234.9), 1234);
}

#[test]
fn keys_within_the_duration_are_appended_in_order() {
    let t0 = Instant::now();
    let mut tape = KeyTape::default();
    tape.push("⌘K".into(), t0, SECOND);
    tape.push("⌘S".into(), t0 + Duration::from_millis(900), SECOND);
    assert_eq!(tape.labels().collect::<Vec<_>>(), ["⌘K", "⌘S"]);
}

#[test]
fn a_key_after_the_duration_starts_a_new_line() {
    let t0 = Instant::now();
    let mut tape = KeyTape::default();
    tape.push("⌘K".into(), t0, SECOND);
    tape.push("⌘S".into(), t0 + SECOND, SECOND);
    assert_eq!(tape.labels().collect::<Vec<_>>(), ["⌘S"], "the pause was exactly the duration");
}

#[test]
fn each_key_renews_the_time_the_line_stays() {
    let t0 = Instant::now();
    let mut tape = KeyTape::default();
    for i in 0..5u32 {
        tape.push(format!("k{i}"), t0 + Duration::from_millis(800 * u64::from(i)), SECOND);
    }
    assert_eq!(tape.labels().count(), 5, "no gap reached a second");
    assert!(!tape.is_expired(t0 + Duration::from_millis(3200 + 999), SECOND));
    assert!(tape.is_expired(t0 + Duration::from_millis(3200 + 1000), SECOND));
}

#[test]
fn the_tape_keeps_the_last_eight_keys() {
    let t0 = Instant::now();
    let mut tape = KeyTape::default();
    for i in 0..(MAX_KEYS + 3) {
        tape.push(i.to_string(), t0, SECOND);
    }
    let kept: Vec<_> = tape.labels().collect();
    assert_eq!(kept.len(), MAX_KEYS);
    assert_eq!((kept[0], kept[MAX_KEYS - 1]), ("3", "10"), "the oldest leave first");
}

#[test]
fn an_empty_or_cleared_tape_counts_as_expired() {
    let t0 = Instant::now();
    let mut tape = KeyTape::default();
    assert!(tape.is_empty() && tape.is_expired(t0, SECOND));
    tape.push("⌘K".into(), t0, SECOND);
    assert!(!tape.is_expired(t0, SECOND));
    tape.clear();
    assert!(tape.is_empty() && tape.is_expired(t0, SECOND));
}

#[test]
fn a_clock_that_runs_backwards_does_not_expire_the_line() {
    let t0 = Instant::now() + SECOND;
    let mut tape = KeyTape::default();
    tape.push("⌘K".into(), t0, SECOND);
    assert!(!tape.is_expired(t0 - Duration::from_millis(500), SECOND));
}
