//! What a key sends to the program in the terminal: the bytes of a keystroke in the xterm and readline conventions, the
//! macOS line-editing keys, and the escape codes of the kitty keyboard protocol for a program that asked for them.

use alacritty_terminal::term::TermMode;

use crate::terminal_keyboard::{ALTERNATE_KEYS, DISAMBIGUATE, EVENT_TYPES};

/// What happened to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    Repeat,
    Release,
}

/// macOS line editing, as in Terminal.app: ⌘← / ⌘→ go to the start / end of the line, ⌥← / ⌥→ move by word,
/// ⌘⌫ deletes to the start of the line, ⌘⌦ to its end, ⌥⌦ deletes the next word. They are the readline / zle keys
/// (Ctrl+A, Ctrl+E, Esc b, Esc f, Ctrl+U, Ctrl+K, Esc d), so they work in bash, zsh, fish and most REPLs. Full-screen programs
/// (vim, less) get the plain xterm keys instead: Ctrl+A there would mean something else.
pub fn macos_line_editing(k: &gpui::Keystroke, mode: TermMode) -> Option<&'static [u8]> {
    let m = &k.modifiers;
    if m.shift || m.control {
        return None;
    }
    // Full-screen programs get Home / End instead of readline's Ctrl+A / Ctrl+E.
    if mode.contains(TermMode::ALT_SCREEN) {
        let app = mode.contains(TermMode::APP_CURSOR);
        return match (k.key.as_str(), m.platform, m.alt) {
            ("left", true, false) => Some(if app { b"\x1bOH" } else { b"\x1b[H" }),
            ("right", true, false) => Some(if app { b"\x1bOF" } else { b"\x1b[F" }),
            _ => None,
        };
    }
    Some(match (k.key.as_str(), m.platform, m.alt) {
        ("left", true, false) => b"\x01",
        ("right", true, false) => b"\x05",
        ("backspace", true, false) => b"\x15",
        ("delete", true, false) => b"\x0b",
        ("left", false, true) => b"\x1bb",
        ("right", false, true) => b"\x1bf",
        ("delete", false, true) => b"\x1bd",
        _ => return None,
    })
}

/// xterm's modifier number, also the kitty protocol's: 1 + shift + 2·alt + 4·ctrl.
fn modifier_code(m: &gpui::Modifiers) -> u8 {
    1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8
}

/// The character AltGr typed, for a keyboard layout whose AltGr arrives as Ctrl+Alt: a shortcut has none.
fn altgr_text(k: &gpui::Keystroke) -> Option<&str> {
    let typed = k.key_char.as_deref().filter(|typed| k.modifiers.control && k.modifiers.alt && !typed.chars().any(char::is_control))?;
    (typed.to_lowercase() != k.key && typed != " ").then_some(typed)
}

/// Whether Alt is the meta key here: not when it composed another character (⌥ on macOS), which is typed as it is.
fn alt_is_meta(k: &gpui::Keystroke) -> bool {
    k.modifiers.alt && k.key_char.as_ref().is_none_or(|typed| typed.to_lowercase() == k.key)
}

/// What a key sends to a program that switched `flags` of the kitty keyboard protocol on. Text stays text; the keys that
/// have no byte of their own, or share one, get an escape code. `None` for what is not reported.
pub fn kitty_key(k: &gpui::Keystroke, action: KeyAction, mode: TermMode, flags: u8) -> Option<Vec<u8>> {
    let m = &k.modifiers;
    let released = action == KeyAction::Release;
    if released && flags & EVENT_TYPES == 0 {
        return None;
    }
    if flags & (DISAMBIGUATE | EVENT_TYPES) == 0 {
        return key_to_bytes(k, mode);
    }
    let line_editing = cfg!(target_os = "macos") && macos_line_editing(k, mode).is_some();
    if line_editing || m.platform || altgr_text(k).is_some() {
        // They stand for another key: their release would be the release of a key that was never pressed.
        return if released { None } else { key_to_bytes(k, mode) };
    }
    let code = modifier_code(m);
    // `modifiers:event`, as short as it can be said.
    let how = match action {
        KeyAction::Repeat if flags & EVENT_TYPES != 0 => format!("{code}:2"),
        KeyAction::Release => format!("{code}:3"),
        _ if code > 1 => code.to_string(),
        _ => String::new(),
    };
    let numbered = |number: &str, last: char| {
        let how = if how.is_empty() { String::new() } else { format!(";{how}") };
        Some(format!("\x1b[{number}{how}{last}").into_bytes())
    };
    let lettered = |last: char| if how.is_empty() { Some(format!("\x1b[{last}").into_bytes()) } else { Some(format!("\x1b[1;{how}{last}").into_bytes()) };
    let disambiguate = flags & DISAMBIGUATE != 0;
    match k.key.as_str() {
        // Alone they keep their byte, so that a shell under a program that crashed can still be used, and their release is
        // never told.
        "enter" | "tab" | "backspace" if released => None,
        "enter" | "tab" | "backspace" if code == 1 || !disambiguate => key_to_bytes(k, mode),
        "enter" => numbered("13", 'u'),
        "tab" => numbered("9", 'u'),
        "backspace" => numbered("127", 'u'),
        "escape" if disambiguate => numbered("27", 'u'),
        "up" => lettered('A'),
        "down" => lettered('B'),
        "right" => lettered('C'),
        "left" => lettered('D'),
        "home" => lettered('H'),
        "end" => lettered('F'),
        "insert" => numbered("2", '~'),
        "delete" => numbered("3", '~'),
        "pageup" => numbered("5", '~'),
        "pagedown" => numbered("6", '~'),
        "f1" => lettered('P'),
        "f2" => lettered('Q'),
        "f3" => numbered("13", '~'),
        "f4" => lettered('S'),
        key => {
            if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
                return match n {
                    5..=12 => numbered(&function_key(n)?.to_string(), '~'),
                    13..=35 => numbered(&(57376 + n - 13).to_string(), 'u'),
                    _ => None,
                };
            }
            let mut characters = key.chars();
            let character = if key == "space" { ' ' } else { characters.next().filter(|_| characters.next().is_none())? };
            let shortcut = m.control || (alt_is_meta(k) && !(key == "space" && cfg!(target_os = "macos")));
            if !shortcut || !disambiguate {
                // Text has no escape code, so no release either.
                return if released { None } else { key_to_bytes(k, mode) };
            }
            let mut number = u32::from(character).to_string();
            if flags & ALTERNATE_KEYS != 0 && m.shift {
                let mut upper = character.to_uppercase();
                if let Some(shifted) = upper.next().filter(|shifted| upper.next().is_none() && *shifted != character) {
                    number = format!("{number}:{}", u32::from(shifted));
                }
            }
            numbered(&number, 'u')
        }
    }
}

/// xterm's number for F5 to F20 (F1 to F4 have letters; later keys have none).
fn function_key(n: u16) -> Option<u8> {
    const NUMBERS: [u8; 16] = [15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34];
    NUMBERS.get(usize::from(n.checked_sub(5)?)).copied()
}

/// Key → terminal bytes (xterm sequences). ⌘ keys are left to the app, except the macOS line editing keys.
pub fn key_to_bytes(k: &gpui::Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = &k.modifiers;
    if cfg!(target_os = "macos")
        && let Some(bytes) = macos_line_editing(k, mode)
    {
        return Some(bytes.to_vec());
    }
    if m.platform {
        return None;
    }
    if let Some(typed) = altgr_text(k) {
        return Some(typed.as_bytes().to_vec());
    }
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let modcode = modifier_code(m);
    let csi = |final_byte: char| -> Vec<u8> {
        if modcode > 1 {
            format!("\x1b[1;{modcode}{final_byte}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    // F1 to F4: `ESC O P`, with a modifier `CSI 1 ; modifier P`.
    let ss3 = |last: char| -> Vec<u8> { if modcode > 1 { csi(last) } else { format!("\x1bO{last}").into_bytes() } };
    let tilde = |n: u8| -> Vec<u8> { if modcode > 1 { format!("\x1b[{n};{modcode}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() } };
    let bytes = match k.key.as_str() {
        "enter" if m.alt => b"\x1b\r".to_vec(),
        "enter" => b"\r".to_vec(),
        "backspace" if m.alt => b"\x1b\x7f".to_vec(),
        "backspace" if m.control => b"\x08".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" if m.alt => b"\x1b\x1b".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => csi('C'),
        "left" => csi('D'),
        "home" => csi('H'),
        "end" => csi('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => ss3('P'),
        "f2" => ss3('Q'),
        "f3" => ss3('R'),
        "f4" => ss3('S'),
        "space" if m.control && m.alt => vec![0x1b, 0],
        "space" if m.control => vec![0],
        // ⌥ is no meta key on macOS.
        "space" if m.alt && !cfg!(target_os = "macos") => b"\x1b ".to_vec(),
        "space" => b" ".to_vec(),
        key if m.control && key.chars().count() == 1 => {
            let ch = key.chars().next()?.to_ascii_lowercase();
            // As xterm: the digits stand for the control characters without a key of their own.
            let control = match ch {
                'a'..='z' => ch as u8 - b'a' + 1,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '/' | '_' | '-' | '7' => 0x1f,
                '?' | '8' => 0x7f,
                '2' | '@' => 0,
                _ => return None,
            };
            if m.alt { vec![0x1b, control] } else { vec![control] }
        }
        key if key.len() > 1 && key.starts_with('f') && key[1..].bytes().all(|b| b.is_ascii_digit()) => tilde(function_key(key[1..].parse().ok()?)?),
        _ => {
            // Typed character (ğ, ş... on a Turkish keyboard; includes ones produced with ⌥ on macOS).
            let typed = k.key_char.clone().or_else(|| (k.key.chars().count() == 1).then(|| k.key.clone()))?;
            // Alt+letter is the meta key of readline, emacs and vim: ESC first.
            let plain = k.key.chars().count() == 1 && alt_is_meta(k);
            let mut bytes = typed.into_bytes();
            if plain {
                bytes.insert(0, 0x1b);
            }
            bytes
        }
    };
    Some(bytes)
}
