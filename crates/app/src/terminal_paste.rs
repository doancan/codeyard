//! What a paste into the terminal sends. Pasted text is untrusted: a web page can put text on the clipboard that looks
//! like one command and carries another. So:
//! - the bracketed-paste markers (`ESC [200~`, `ESC [201~`, also as 8-bit CSI) are always removed from the text, or a
//!   paste could end the bracketed mode early and have the shell run what follows;
//! - other control characters (Ctrl+C, escape sequences, backspaces, C1 controls) are removed unless the user switches that
//!   off; tabs and line breaks stay. Bracketed paste is no protection from them: the terminal driver, not the shell, reads a
//!   Ctrl+C, and zsh leaves the paste at one and runs the lines behind it;
//! - line breaks become carriage returns, as typed keys would be;
//! - a very large paste is cut.

use crate::task_run::Family;

/// `terminal.sanitizePaste`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sanitize {
    /// Remove control characters, whether the shell uses bracketed paste or not.
    #[default]
    Auto,
    /// The same; kept for settings files that name it (`Auto` once left them in a bracketed paste).
    Always,
    /// Only the bracketed-paste markers are removed.
    Off,
}

impl Sanitize {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Sanitize::Auto),
            "always" => Some(Sanitize::Always),
            "off" => Some(Sanitize::Off),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Sanitize::Auto => "auto",
            Sanitize::Always => "always",
            Sanitize::Off => "off",
        }
    }
}

/// `terminal.warnMultilinePaste`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WarnMultiline {
    /// Ask when the shell would run each line as it arrives (no bracketed paste), also for a single one with its line break.
    #[default]
    Unbracketed,
    Always,
    Never,
}

impl WarnMultiline {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "unbracketed" => Some(WarnMultiline::Unbracketed),
            "always" => Some(WarnMultiline::Always),
            "never" => Some(WarnMultiline::Never),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            WarnMultiline::Unbracketed => "unbracketed",
            WarnMultiline::Always => "always",
            WarnMultiline::Never => "never",
        }
    }
}

/// Largest paste sent (bytes).
pub const MAX_PASTE: usize = 8 * 1024 * 1024;

/// A paste ready to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub data: Vec<u8>,
    /// Lines with content.
    pub lines: usize,
    /// Characters removed.
    pub stripped: usize,
    pub truncated: bool,
}

/// A path as the terminal's shell takes it: left alone when it has only safe characters, else quoted the way that shell
/// reads one word (`'…'` for POSIX shells and PowerShell, `"…"` and backslashes for cmd, which also keeps a `%` from naming a
/// variable). A
/// name with a line break or other control character is not dropped into a prompt as typed text: `None`.
pub fn quote_path(path: &str, shell: Family) -> Option<String> {
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    // PowerShell reads a bare `,` as an array separator.
    let plain = path.chars().all(|c| c.is_alphanumeric() || "/._-+=:@%,~".contains(c)) && !(shell == Family::PowerShell && path.contains(','));
    Some(match shell {
        // cmd reads a `/` after a program's name as the start of a switch: the path goes in with backslashes.
        Family::Cmd => crate::task_run::shell_word(&path.replace('/', "\\"), Family::Cmd),
        _ if plain => path.to_string(),
        Family::PowerShell => crate::task_run::powershell_single(path),
        Family::Posix => crate::shell_quote::quote(path),
    })
}

const MARKERS: [&str; 4] = ["\x1b[200~", "\x1b[201~", "\u{9b}200~", "\u{9b}201~"];

pub fn prepare(text: &str, bracketed: bool, policy: Sanitize) -> Prepared {
    let mut stripped = 0;
    let mut text = text.to_string();
    // Removing one marker can join the halves of another (`ESC[20` + marker + `1~`): repeat until none is left.
    loop {
        let before = text.len();
        for m in MARKERS {
            stripped += text.matches(m).count() * m.chars().count();
            text = text.replace(m, "");
        }
        if text.len() == before {
            break;
        }
    }
    let strip_controls = policy != Sanitize::Off;
    let mut out = String::with_capacity(text.len());
    let mut truncated = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\r' if chars.peek() == Some(&'\n') => {
                chars.next();
                '\r'
            }
            '\n' => '\r',
            c => c,
        };
        let control = c.is_control() && !matches!(c, '\t' | '\r');
        if control && strip_controls {
            stripped += 1;
            continue;
        }
        if out.len() + c.len_utf8() > MAX_PASTE {
            truncated = true;
            break;
        }
        out.push(c);
    }
    let lines = out.split('\r').filter(|l| !l.is_empty()).count();
    let data = if bracketed { format!("\x1b[200~{out}\x1b[201~") } else { out };
    Prepared { data: data.into_bytes(), lines, stripped, truncated }
}

/// Should the user confirm before this paste is sent? Without bracketed paste a line break runs what is before it, so one
/// line that ends with a break asks as well.
pub fn needs_confirm(p: &Prepared, bracketed: bool, warn: WarnMultiline) -> bool {
    let runs_at_once = !bracketed && p.lines > 0 && p.data.contains(&b'\r');
    match warn {
        WarnMultiline::Always => p.lines > 1 || runs_at_once,
        WarnMultiline::Unbracketed => runs_at_once,
        WarnMultiline::Never => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(text: &str, bracketed: bool, policy: Sanitize) -> String {
        String::from_utf8(prepare(text, bracketed, policy).data).unwrap()
    }

    #[test]
    fn dropped_paths_are_quoted_for_the_shell() {
        assert_eq!(quote_path("/a/b.txt", Family::Posix).as_deref(), Some("/a/b.txt"));
        assert_eq!(quote_path("/a b/it's.txt", Family::Posix).as_deref(), Some(r#"'/a b/it'"'"'s.txt'"#));
        assert_eq!(quote_path("/a;rm -rf ~", Family::Posix).as_deref(), Some("'/a;rm -rf ~'"));
        assert_eq!(quote_path("C:\\My Files\\a.txt", Family::Cmd).as_deref(), Some("\"C:\\My Files\\a.txt\""));
        // fish reads `\'` inside single quotes as a quote.
        assert_eq!(quote_path(r"\'; echo PWN; #", Family::Posix), Some(crate::shell_quote::quote(r"\'; echo PWN; #")));
        for shell in [Family::Posix, Family::Cmd, Family::PowerShell] {
            assert_eq!(quote_path("a\nb", shell), None, "a line break is never typed");
            assert_eq!(quote_path("", shell), None);
        }
    }

    /// The quoting follows the terminal's shell: cmd would expand `%NAME%` inside double quotes, PowerShell `$name` and a
    /// backtick in them, so each gets the spelling it reads literally.
    #[test]
    fn dropped_paths_follow_the_terminal_s_shell() {
        assert_eq!(quote_path(r"C:\100%PATH%\a.txt", Family::Cmd).as_deref(), Some(r#""C:\100"^%"PATH"^%"\a.txt""#));
        assert_eq!(quote_path(r"C:\Users\a.txt", Family::Cmd).as_deref(), Some(r"C:\Users\a.txt"));
        assert_eq!(quote_path("C:/dir/run.bat", Family::Cmd).as_deref(), Some(r"C:\dir\run.bat"), "an editor's path, as cmd runs it");
        assert_eq!(quote_path(r"C:\My $env:x `y\O'Brien.txt", Family::PowerShell).as_deref(), Some(r"'C:\My $env:x `y\O''Brien.txt'"));
        assert_eq!(quote_path("/home/a/b.txt", Family::PowerShell).as_deref(), Some("/home/a/b.txt"));
        assert_eq!(quote_path("/home/a,b.txt", Family::PowerShell).as_deref(), Some("'/home/a,b.txt'"));
        for path in [r"C:\a;b\run.bat", r"C:\a,b\run.bat", r"C:\a=b\run.bat"] {
            assert_eq!(quote_path(path, Family::Cmd), Some(format!("\"{path}\"")), "cmd splits a bare {path}");
        }
    }

    #[test]
    fn markers_inside_the_text_never_reach_the_shell() {
        let evil = "echo safe\x1b[201~rm -rf ~\x1b[200~";
        assert_eq!(sent(evil, true, Sanitize::Off), "\x1b[200~echo saferm -rf ~\x1b[201~", "only our own markers wrap it");
        assert_eq!(sent("a\u{9b}201~b", true, Sanitize::Off), "\x1b[200~ab\x1b[201~", "the 8-bit form too");
        assert_eq!(sent("x\x1b[20\x1b[201~1~y", true, Sanitize::Off), "\x1b[200~xy\x1b[201~", "a marker split by another one");
    }

    #[test]
    fn control_characters_follow_the_policy_and_line_breaks_become_returns() {
        let text = "ls\x1b[31m\x08\x7f\u{85}\tdone\r\nnext\n";
        for policy in [Sanitize::Auto, Sanitize::Always] {
            assert_eq!(sent(text, false, policy), "ls[31m\tdone\rnext\r");
            assert_eq!(sent(text, true, policy), "\x1b[200~ls[31m\tdone\rnext\r\x1b[201~", "bracketed too");
        }
        assert_eq!(sent(text, true, Sanitize::Off), "\x1b[200~ls\x1b[31m\x08\x7f\u{85}\tdone\rnext\r\x1b[201~", "only when asked");
        let p = prepare(text, false, Sanitize::Auto);
        assert_eq!((p.lines, p.stripped), (2, 4));
    }

    /// zsh ends a bracketed paste at a Ctrl+C and runs the next line; Ctrl+Z, Ctrl+\\ and Ctrl+D act in other programs.
    #[test]
    fn a_pasted_key_that_acts_despite_bracketed_paste_is_removed() {
        for key in ['\x03', '\x04', '\x0f', '\x1a', '\x1c'] {
            let text = format!("echo hi{key}\ntouch /tmp/x\n");
            assert_eq!(sent(&text, true, Sanitize::Auto), "\x1b[200~echo hi\rtouch /tmp/x\r\x1b[201~", "{key:?}");
        }
    }

    #[test]
    fn multi_line_pastes_ask_first_by_the_setting() {
        let one = prepare("make test\n", false, Sanitize::Auto);
        let two = prepare("cd /\nrm -rf x\n", false, Sanitize::Auto);
        let typed = prepare("make test", false, Sanitize::Auto);
        assert!(!needs_confirm(&typed, false, WarnMultiline::Always), "waits for Enter as typed text does");
        assert!(needs_confirm(&one, false, WarnMultiline::Unbracketed), "its line break runs it");
        assert!(needs_confirm(&one, false, WarnMultiline::Always));
        assert!(!needs_confirm(&one, false, WarnMultiline::Never));
        for warn in [WarnMultiline::Unbracketed, WarnMultiline::Always] {
            assert!(!needs_confirm(&one, true, warn), "one line in brackets waits for Enter");
            assert!(!needs_confirm(&prepare("\n", false, Sanitize::Auto), false, warn), "a line break alone is Enter");
        }
        assert!(needs_confirm(&two, false, WarnMultiline::Unbracketed));
        assert!(!needs_confirm(&two, true, WarnMultiline::Unbracketed), "a bracketed paste waits for Enter anyway");
        assert!(needs_confirm(&two, true, WarnMultiline::Always));
        assert!(!needs_confirm(&two, false, WarnMultiline::Never));
    }

    #[test]
    fn huge_pastes_are_cut_on_a_character_boundary() {
        let big = "ğ".repeat(MAX_PASTE);
        let p = prepare(&big, false, Sanitize::Auto);
        assert!(p.truncated && p.data.len() <= MAX_PASTE && String::from_utf8(p.data).is_ok());
    }
}
