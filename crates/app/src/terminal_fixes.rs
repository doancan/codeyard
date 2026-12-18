//! Quick fixes for a command that failed in the terminal: the usual way out of a failure that has a usual cause. Like
//! `git/explain.rs`, a rule fires only on what it is sure about (a wrong fix is worse than none), and it matches what the
//! tools print as commands and names rather than their sentences where it can, since those are translated.
//!
//! A fix is typed at the prompt for the person to read and run with Enter, or shows the Ports view; nothing runs on its own.
//! The text of a fix is one line by construction (`FixText`).

use crate::i18n::t;

/// A command that ended with a failure: as typed, its exit code and the end of its output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub command: String,
    pub code: i32,
    pub tail: String,
}

/// The system the shell runs on: the commands a fix types differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    /// Linux and the other Unix systems.
    Linux,
    Windows,
}

impl Platform {
    /// From the agent's `HostInfo::os` (`std::env::consts::OS`).
    pub fn from_os(os: &str) -> Self {
        match os {
            "macos" => Platform::MacOs,
            "windows" => Platform::Windows,
            _ => Platform::Linux,
        }
    }
}

/// What the rules know besides the failure.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub platform: Platform,
    /// The Ports view lists the ports listening on the host only over SSH.
    pub remote: bool,
    /// Program names in the host's `PATH` (empty while unknown).
    pub programs: &'a [String],
}

/// Text to type at the prompt: one line with something in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixText(String);

impl FixText {
    pub fn new(text: &str) -> Option<Self> {
        let one_line = !text.chars().any(char::is_control);
        let text = text.trim();
        (one_line && !text.is_empty()).then(|| Self(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixAction {
    /// Type this at the prompt.
    Type(FixText),
    /// Show the Ports view (what listens on the host).
    ShowPorts,
}

/// Why a fix is offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    SetUpstream,
    ShowListeners,
    FindPortUser,
    SimilarCommand,
    NpmSuggestion,
    CargoSuggestion,
}

impl Reason {
    /// In the person's language.
    pub fn text(self) -> &'static str {
        match self {
            Reason::SetUpstream => t("Push and set the upstream branch"),
            Reason::ShowListeners => t("See what listens on the host"),
            Reason::FindPortUser => t("Find the program using the port"),
            Reason::SimilarCommand => t("Run the command with a similar name"),
            Reason::NpmSuggestion => t("Run what npm suggests"),
            Reason::CargoSuggestion => t("Run what cargo suggests"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub action: FixAction,
    pub reason: Reason,
}

impl Fix {
    fn typed(text: &str, reason: Reason) -> Option<Self> {
        FixText::new(text).map(|text| Fix { action: FixAction::Type(text), reason })
    }

    /// The row's text in the quick fix list.
    pub fn label(&self) -> String {
        match &self.action {
            FixAction::Type(text) => text.as_str().to_string(),
            FixAction::ShowPorts => t("Show Ports").to_string(),
        }
    }
}

/// Most program names kept from `PATH`.
const MAX_PROGRAMS: usize = 20_000;

/// Program names from a listing of the `PATH` folders, one file per line: sorted, without repeats or names a shell would
/// read as more than a plain word (a fix types the name into a command); on Windows without the extensions that make a file a program (and others left out).
pub fn program_names(listing: &str, windows: bool) -> Vec<String> {
    const RUNNABLE: [&str; 5] = [".exe", ".cmd", ".bat", ".com", ".ps1"];
    let mut names: Vec<String> = listing
        .lines()
        .map(str::trim)
        .filter_map(|name| {
            if !windows {
                return Some(name.to_string());
            }
            let lower = name.to_lowercase();
            RUNNABLE.iter().find(|ext| lower.ends_with(*ext)).map(|ext| lower[..lower.len() - ext.len()].to_string())
        })
        .filter(|name| is_plain_name(name))
        .collect();
    names.sort_unstable();
    names.dedup();
    names.truncate(MAX_PROGRAMS);
    names
}

/// Letters, digits and `._+-@`, not starting with `-` (an option): no quoting, expansion or second command.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_alphanumeric() || "._+-@".contains(c))
}

/// Letters, digits and `._+-/:`, starting with a letter, digit, `_` or `.`: a git remote or branch, an npm script or a cargo
/// command, which a fix types into a command from output the person did not write. Not an option, no quoting or expansion.
fn is_fix_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphanumeric() || "_.".contains(c)) && word.chars().all(|c| c.is_alphanumeric() || "._+-/:".contains(c))
}

/// A cargo option (`--release`, `-p`): one or two dashes and a fix word.
fn is_fix_option(word: &str) -> bool {
    let dashes = word.chars().take_while(|c| *c == '-').count();
    (1..=2).contains(&dashes) && is_fix_word(&word[dashes..])
}

/// Exit codes of a command the person stopped (Ctrl+C, a kill): nothing to fix.
const INTERRUPTED: [i32; 2] = [130, 143];
/// Most "did you mean" names offered for a command that was not found.
const MAX_NAME_FIXES: usize = 3;

/// The fixes for a failed command, best first. Nothing for a success or an interrupted command.
pub fn fixes(failure: &Failure, cx: Context) -> Vec<Fix> {
    if failure.code == 0 || INTERRUPTED.contains(&failure.code) {
        return Vec::new();
    }
    let rules: [fn(&Failure, Context) -> Vec<Fix>; 5] = [git_push_upstream, port_in_use, command_not_found, npm_did_you_mean, cargo_did_you_mean];
    let mut out: Vec<Fix> = Vec::new();
    for fix in rules.iter().flat_map(|rule| rule(failure, cx)) {
        if !out.contains(&fix) {
            out.push(fix);
        }
    }
    out
}

/// The command's words.
fn words(command: &str) -> Vec<&str> {
    command.split_whitespace().collect()
}

/// Git names the command to run, in every language: `git push --set-upstream origin feature`.
fn git_push_upstream(f: &Failure, _: Context) -> Vec<Fix> {
    let words = words(&f.command);
    if words.first() != Some(&"git") || !words.contains(&"push") {
        return Vec::new();
    }
    f.tail
        .lines()
        .map(str::trim)
        .find(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            l.starts_with("git push --set-upstream ") && words.len() == 5 && words[3..].iter().all(|w| is_fix_word(w))
        })
        .and_then(|l| Fix::typed(l, Reason::SetUpstream))
        .into_iter()
        .collect()
}

/// The port of an "address already in use" line: the last number after a `:` (`listen EADDRINUSE: address already in use
/// :::3000`, `listen tcp :8080: bind: …`, `127.0.0.1:5000`).
fn port_of(line: &str) -> Option<u16> {
    line.match_indices(':').rev().find_map(|(at, _)| {
        let digits: String = line[at + 1..].chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u16>().ok().filter(|port| *port > 0)
    })
}

/// A server could not listen because something else does: show what listens.
fn port_in_use(f: &Failure, cx: Context) -> Vec<Fix> {
    let Some(line) = f.tail.lines().rev().find(|l| {
        let l = l.to_lowercase();
        l.contains("eaddrinuse") || l.contains("address already in use") || l.contains("only one usage of each socket address")
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if cx.remote {
        out.push(Fix { action: FixAction::ShowPorts, reason: Reason::ShowListeners });
    }
    if let Some(port) = port_of(line) {
        let find = match cx.platform {
            Platform::MacOs => format!("lsof -nP -iTCP:{port} -sTCP:LISTEN"),
            Platform::Linux => format!("ss -ltnp 'sport = :{port}'"),
            Platform::Windows => format!("Get-NetTCPConnection -LocalPort {port} -State Listen"),
        };
        out.extend(Fix::typed(&find, Reason::FindPortUser));
    }
    out
}

/// The name a shell could not find, from its message, if it is the command's first word.
fn missing_command<'a>(f: &Failure, first: &'a str) -> Option<&'a str> {
    // The name stands alone: `bash: ti: command not found` is not about `i`.
    let says = |line: &str, message: String| line == message || line.ends_with(&format!(" {message}"));
    let said = f.tail.lines().map(str::trim).any(|l| {
        // bash, dash, zsh, fish, PowerShell.
        says(l, format!("{first}: command not found"))
            || says(l, format!("{first}: not found"))
            || l.ends_with(&format!("command not found: {first}"))
            || l.ends_with(&format!("Unknown command: {first}"))
            || l.contains(&format!("The term '{first}' is not recognized"))
    });
    said.then_some(first)
}

/// "command not found" for a name close to one in `PATH`: the command with that name.
fn command_not_found(f: &Failure, cx: Context) -> Vec<Fix> {
    let Some(first) = words(&f.command).first().copied() else { return Vec::new() };
    let Some(typo) = missing_command(f, first) else { return Vec::new() };
    let rest = &f.command.trim_start()[first.len()..];
    close_names(typo, cx.programs).into_iter().filter_map(|name| Fix::typed(&format!("{name}{rest}"), Reason::SimilarCommand)).collect()
}

/// Names within a small edit distance of `typo` (one edit for short names, two for longer), closest first.
fn close_names<'a>(typo: &str, names: &'a [String]) -> Vec<&'a str> {
    let typo_len = typo.chars().count();
    let limit = if typo_len <= 4 { 1 } else { 2 };
    let mut close: Vec<(usize, &str)> = names
        .iter()
        .map(String::as_str)
        .filter(|n| *n != typo && n.chars().count().abs_diff(typo_len) <= limit)
        .filter_map(|n| {
            let d = distance(typo, n);
            (d <= limit).then_some((d, n))
        })
        .collect();
    close.sort();
    close.dedup();
    close.into_iter().take(MAX_NAME_FIXES).map(|(_, n)| n).collect()
}

/// Edit distance counting a swap of two neighbours as one edit (optimal string alignment).
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (rows[i - 1][j] + 1).min(rows[i][j - 1] + 1).min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = d;
        }
    }
    rows[a.len()][b.len()]
}

/// `command` with the word `from` replaced by `to` (the first time it stands alone), if it has it.
fn replace_word(command: &str, from: &str, to: &str) -> Option<String> {
    let mut words: Vec<&str> = command.split(' ').collect();
    let at = words.iter().position(|w| *w == from)?;
    words[at] = to;
    Some(words.join(" "))
}

/// The text between the first pair of `open`/`close` after `marker` on a line.
fn quoted_after<'a>(line: &'a str, marker: &str, open: char, close: char) -> Option<&'a str> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let start = rest.find(open)? + open.len_utf8();
    let len = rest[start..].find(close)?;
    Some(&rest[start..start + len]).filter(|s| !s.is_empty())
}

/// npm's "Did you mean this?" after an unknown command or a missing script. npm 7 and later list the whole command
/// (`npm error   npm run build # run the "build" package script`), npm 6 the name alone (`npm ERR!     build`).
fn npm_did_you_mean(f: &Failure, _: Context) -> Vec<Fix> {
    if words(&f.command).first() != Some(&"npm") {
        return Vec::new();
    }
    // The lines without npm's prefix; the suggestions are the indented ones under "Did you mean".
    let lines: Vec<&str> = f.tail.lines().map(|l| l.strip_prefix("npm error ").or_else(|| l.strip_prefix("npm ERR! ")).unwrap_or(l)).collect();
    let Some(typo) = lines.iter().find_map(|l| quoted_after(l, "Unknown command:", '"', '"').or_else(|| quoted_after(l, "Missing script:", '"', '"'))) else {
        return Vec::new();
    };
    let Some(at) = lines.iter().position(|l| l.trim_start().starts_with("Did you mean")) else { return Vec::new() };
    lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with([' ', '\t']) && !l.trim().is_empty())
        .filter_map(|l| {
            let suggestion = l.split(" #").next()?.trim();
            let name = suggestion.split_whitespace().last().filter(|n| is_fix_word(n))?;
            replace_word(&f.command, typo, name)
        })
        .take(MAX_NAME_FIXES)
        .filter_map(|c| Fix::typed(&c, Reason::NpmSuggestion))
        .collect()
}

/// Cargo's suggestion for a mistyped command (`no such command: `biuld`` with `Did you mean `build`?` or, in newer
/// versions, `a command with a similar name exists: `build``) or argument (`unexpected argument '--relase'` with `a similar
/// argument exists: '--release'`).
fn cargo_did_you_mean(f: &Failure, _: Context) -> Vec<Fix> {
    if words(&f.command).first() != Some(&"cargo") {
        return Vec::new();
    }
    let find = |pick: &dyn Fn(&str) -> Option<String>| f.tail.lines().find_map(pick);
    let command_typo =
        find(&|l| quoted_after(l, "no such command:", '`', '`').or_else(|| quoted_after(l, "no such subcommand:", '`', '`')).map(str::to_string));
    let command_fix = find(&|l| quoted_after(l, "Did you mean", '`', '`').or_else(|| quoted_after(l, "similar name exists:", '`', '`')).map(str::to_string));
    let argument_typo = find(&|l| quoted_after(l, "unexpected argument", '\'', '\'').map(str::to_string));
    let argument_fix = find(&|l| quoted_after(l, "similar argument exists:", '\'', '\'').map(str::to_string));
    let pairs: [(_, _, fn(&str) -> bool); 2] = [(command_typo, command_fix, is_fix_word), (argument_typo, argument_fix, is_fix_option)];
    pairs
        .into_iter()
        .filter_map(|pair| match pair {
            (Some(typo), Some(fix), is_safe) if is_safe(&fix) => replace_word(&f.command, &typo, &fix),
            _ => None,
        })
        .filter_map(|c| Fix::typed(&c, Reason::CargoSuggestion))
        .collect()
}

#[cfg(test)]
#[path = "terminal_fixes_tests.rs"]
mod tests;
