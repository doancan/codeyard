//! Decode the generated test command back to argv without evaluating shell syntax.

use crate::task_run::Family;

/// The Cargo options of a `cargo test` command line written for `family` (as `testrun` plans it for the host's shell).
pub fn selection(command: &str, family: Family) -> Result<Vec<String>, String> {
    let words = words_in(command, family).ok_or_else(|| crate::i18n::t("Unterminated quote in the Cargo test command").to_string())?;
    if words.first().map(String::as_str) != Some("cargo") || words.get(1).map(String::as_str) != Some("test") {
        return Err(crate::i18n::t("Expected a cargo test command").to_string());
    }
    let mut words = words.into_iter().skip(2);
    let mut args = Vec::new();
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        }
        let (flag, inline) = word.split_once('=').map_or((word.as_str(), None), |(f, v)| (f, Some(v)));
        if matches!(
            flag,
            "-p" | "--package"
                | "--test"
                | "--bin"
                | "--example"
                | "--bench"
                | "--manifest-path"
                | "--features"
                | "-F"
                | "--target"
                | "--target-dir"
                | "--profile"
        ) {
            let value = inline.map(str::to_string).or_else(|| words.next()).ok_or_else(|| crate::i18n::tf("Missing value for Cargo option {}", &[&flag]))?;
            args.extend([flag.to_string(), value]);
        } else if matches!(
            flag,
            "--lib"
                | "--bins"
                | "--tests"
                | "--examples"
                | "--benches"
                | "--workspace"
                | "--all-features"
                | "--no-default-features"
                | "--release"
                | "--locked"
                | "--offline"
                | "--frozen"
        ) {
            args.push(flag.to_string());
        }
    }
    Ok(args)
}

/// The words of a command line written for `family`, as `task_run::shell_word` writes them; `None` when a quote is left open.
pub(crate) fn words_in(text: &str, family: Family) -> Option<Vec<String>> {
    match family {
        Family::Posix => words(text),
        Family::Cmd => cmd_words(text),
        Family::PowerShell => powershell_words(text),
    }
}

/// cmd.exe and the Windows argument rules: `"` groups and `""` inside a group is a quote; backslashes are plain unless they
/// come before a quote; outside a group `^` makes the next character plain.
fn cmd_words(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut started, mut slashes) = (false, false, 0);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            slashes += 1;
            started = true;
            continue;
        }
        if c == '"' {
            word.extend(std::iter::repeat_n('\\', slashes / 2));
            if slashes % 2 == 1 {
                word.push('"');
            } else if quoted && chars.peek() == Some(&'"') {
                chars.next();
                word.push('"');
            } else {
                quoted = !quoted;
            }
            (slashes, started) = (0, true);
            continue;
        }
        word.extend(std::iter::repeat_n('\\', std::mem::take(&mut slashes)));
        match c {
            '^' if !quoted => {
                word.push(chars.next()?);
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if std::mem::take(&mut started) {
                    out.push(std::mem::take(&mut word));
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return None;
    }
    word.extend(std::iter::repeat_n('\\', slashes));
    if started {
        out.push(word);
    }
    Some(out)
}

/// PowerShell: a single-quoted string doubles its quotes; elsewhere the backtick makes the next character plain.
fn powershell_words(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut quote, mut started) = (None, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), q) if crate::task_run::is_powershell_single_quote(q) => {
                if chars.peek() == Some(&q) {
                    chars.next();
                    word.push(q);
                } else {
                    quote = None;
                }
            }
            (Some('\''), c) => word.push(c),
            (Some('"'), '"') => quote = None,
            (_, '`') => word.push(chars.next()?),
            (None, q) if q == '"' || crate::task_run::is_powershell_single_quote(q) => {
                quote = Some(if q == '"' { '"' } else { '\'' });
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if std::mem::take(&mut started) {
                    out.push(std::mem::take(&mut word));
                }
            }
            (_, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        out.push(word);
    }
    Some(out)
}

/// The words of a POSIX shell command line.
pub(crate) fn words(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), c) => word.push(c),
            (_, '\\') => {
                let next = chars.next()?;
                if quote == Some('"') && !matches!(next, '$' | '`' | '"' | '\\' | '\n') {
                    word.push('\\');
                }
                if next != '\n' {
                    word.push(next);
                }
                started = true;
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (_, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        out.push(word);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `task_run::shell_word` writes for cmd and PowerShell comes back as the words it was given.
    #[test]
    fn windows_command_lines_read_back_as_written() {
        for family in [Family::Cmd, Family::PowerShell] {
            for word in [r"C:\work\my tool\Cargo.toml", r"C:\plain\path", r"ends in\", "a\"b", "100% done", "it's", "tab\tthere", "x"] {
                let line = format!("cargo test {} --exact", crate::task_run::shell_word(word, family));
                assert_eq!(words_in(&line, family).unwrap(), ["cargo", "test", word, "--exact"], "{family:?}: {line}");
            }
            assert_eq!(words_in("cargo \"open", family), None, "{family:?}: a quote left open");
        }
    }
}
