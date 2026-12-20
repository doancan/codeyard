//! The Debug Console's text filter: which output lines it shows. A line is shown when it holds the filter's text,
//! ignoring case and the Turkish dotted/dotless i (as the other filters do, see `fuzzy::fold`). Pure text; the
//! console (workbench_debug_console.rs) draws the field and the lines.

use std::collections::VecDeque;

fn fold(text: &str) -> String {
    text.chars().map(crate::fuzzy::fold).collect()
}

/// The filter's text as it is matched; `None` when it is blank and filters nothing.
pub fn query(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| fold(text))
}

/// Whether `line` holds `query` (from [`query`]).
pub fn admits(line: &str, query: &str) -> bool {
    // ASCII text (most program output) is compared in place; folding copies the line.
    if line.is_ascii() {
        let (line, query) = (line.as_bytes(), query.as_bytes());
        return query.is_ascii() && (query.is_empty() || line.windows(query.len()).any(|w| w.eq_ignore_ascii_case(query)));
    }
    fold(line).contains(query)
}

/// The console's lines that match one query, kept up to date as lines arrive: a line is looked at once, not at every
/// frame. Lines are known by their number since the console began (`pushed` counts every line it was given; the
/// console keeps the last ones).
#[derive(Default)]
pub struct Matches {
    query: String,
    /// Lines numbered below this were looked at.
    scanned: u64,
    /// The numbers of the matching lines still in the console, oldest first.
    found: VecDeque<u64>,
}

impl Matches {
    /// Brings the matches of `query` up to date with `lines` (their text: `text`), the console's last lines of the
    /// `pushed` it was given; returns the numbers of the matching lines still in the console.
    pub fn update<L>(&mut self, query: &str, lines: &[L], text: impl Fn(&L) -> &str, pushed: u64) -> &VecDeque<u64> {
        let first = pushed - lines.len() as u64;
        if self.query != query || self.scanned > pushed {
            *self = Matches { query: query.to_string(), scanned: first, found: VecDeque::new() };
        }
        while self.found.front().is_some_and(|&n| n < first) {
            self.found.pop_front();
        }
        for n in self.scanned.max(first)..pushed {
            if admits(text(&lines[(n - first) as usize]), query) {
                self.found.push_back(n);
            }
        }
        self.scanned = pushed;
        &self.found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_follow_the_console_as_lines_arrive_and_go() {
        let q = query("err").unwrap();
        let mut m = Matches::default();
        let lines = ["ok", "error 1", "ok", "ERR 2"];
        assert_eq!(m.update(&q, &lines, |l| *l, 4), &[1, 3]);
        // Two lines arrive and the console drops its first three.
        let lines = ["ERR 2", "fine", "err 3"];
        assert_eq!(m.update(&q, &lines, |l| *l, 6), &[3, 5]);
        // Another query starts over.
        assert_eq!(m.update(&query("fine").unwrap(), &lines, |l| *l, 6), &[4]);
        // A console that began again (a new session reusing the cache) is read from the start.
        assert_eq!(m.update(&query("fine").unwrap(), &["fine"], |l| *l, 1), &[0]);
    }

    #[test]
    fn ascii_and_other_text_match_alike() {
        let q = query("Istanbul").unwrap();
        assert!(admits("to ISTANBUL now", &q));
        assert!(admits("to İSTANBUL now", &q));
        assert!(!admits("to Ankara", &q));
        assert!(!admits("plain ascii", &query("é").unwrap()), "a folded query with other letters never matches ASCII text");
        assert!(admits("café", &query("CAFÉ").unwrap()));
    }

    #[test]
    fn blank_text_filters_nothing() {
        assert_eq!(query(""), None);
        assert_eq!(query(" \t "), None);
    }

    #[test]
    fn a_line_holding_the_text_is_shown_whatever_its_case() {
        let q = query("  Slow Disk ").unwrap();
        assert!(admits("warning: SLOW DISK at /dev/sda", &q));
        assert!(!admits("warning: slow  disk", &q), "the text is matched as written, spaces included");
        assert!(!admits("fast disk", &q));
    }

    #[test]
    fn turkish_letters_match_their_other_case() {
        let q = query("ışık İzmir").unwrap();
        assert!(admits("IŞIK izmir", &q));
        assert!(admits("isik IZMIR", &q));
        assert!(admits("ŞEHİR: ışık İzmir'de", &q));
    }

    #[test]
    fn symbols_and_other_scripts_match_literally() {
        assert!(admits("result = [1, 2] → ok", &query("[1, 2] →").unwrap()));
        assert!(admits("Ошибка: файл", &query("ошибка").unwrap()));
    }
}
