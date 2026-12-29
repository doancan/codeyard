//! Results of a search that spans lines: how they read on one row, and what opening one selects.

use std::ops::Range;

/// What to select at the place a result opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Extent {
    /// This many characters, within the line.
    Chars(u32),
    /// The match of this query that starts there. A result carries only a preview, which can be shorter than the match, so the
    /// end is looked up in the opened text. `chars`: what to select when the match is no longer there.
    Match { query: Box<proto::SearchQuery>, chars: u32 },
}

impl From<u32> for Extent {
    fn from(chars: u32) -> Self {
        Extent::Chars(chars)
    }
}

impl Extent {
    /// A result of `query` whose preview shows `chars` characters of the match.
    pub fn of(query: Option<proto::SearchQuery>, chars: u32) -> Self {
        match query.filter(agent::search::spans_lines) {
            Some(query) => Extent::Match { query: Box::new(query), chars },
            None => Extent::Chars(chars),
        }
    }
}

/// Text shown on one row: its line breaks (a match or a change over several lines) become "↵", and the ranges follow.
pub(crate) fn visible_breaks(text: &str, ranges: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    named_breaks(text, ranges, false)
}

/// Whether the breaks of these texts are not all of one kind: then a row has to say which is which.
pub(crate) fn mixes_line_ends(texts: [&str; 2]) -> bool {
    let crlf: usize = texts.iter().map(|t| t.matches("\r\n").count()).sum();
    let all: usize = texts.iter().map(|t| t.matches('\n').count()).sum();
    crlf > 0 && crlf < all
}

/// `visible_breaks`; with `name_crlf` a CRLF reads "␍↵", so that it differs from an LF.
pub(crate) fn named_breaks(text: &str, ranges: &[Range<usize>], name_crlf: bool) -> (String, Vec<Range<usize>>) {
    if !text.contains(['\n', '\r']) {
        return (text.to_string(), ranges.to_vec());
    }
    let mut out = String::with_capacity(text.len());
    let mut moved = ranges.to_vec();
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if ch != '\r' && ch != '\n' {
            out.push(ch);
            continue;
        }
        // "\r\n" is one break.
        let width = if ch == '\r' && chars.next_if(|(_, n)| *n == '\n').is_some() { 2 } else { 1 };
        let sign = if name_crlf && width == 2 { "␍↵" } else { "↵" };
        out.push_str(sign);
        for (range, new) in ranges.iter().zip(&mut moved) {
            for (old, new) in [(range.start, &mut new.start), (range.end, &mut new.end)] {
                if at < old {
                    *new = *new + sign.len() - width;
                }
            }
        }
    }
    // A range that began or ended inside "\r\n" (only an agent that is not ours sends one) takes the whole "↵".
    let whole = |r: Range<usize>| out.floor_char_boundary(r.start)..out.ceil_char_boundary(r.end);
    let moved = moved.into_iter().map(whole).collect();
    (out, moved)
}

/// `text` on one row, without ranges to follow.
pub(crate) fn on_one_row(text: &str) -> String {
    visible_breaks(text, &[]).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_visible_and_the_ranges_follow() {
        let (text, ranges) = visible_breaks("şa\r\nbç\nd", &[1..2, 2..8, 8..10]);
        assert_eq!(text, "şa↵bç↵d");
        assert_eq!(ranges.iter().skip(1).map(|r| &text[r.clone()]).collect::<Vec<_>>(), ["a↵bç", "↵d"]);
        assert_eq!(visible_breaks("plain", &[1..3]), ("plain".to_string(), vec![1..3]));
        // Edges inside "\r\n" never cut the sign in two.
        let (text, ranges) = visible_breaks("a\r\nb", &[2..4, 0..2]);
        assert_eq!(ranges.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(), ["↵b", "a↵"]);
    }

    #[test]
    fn a_crlf_is_named_only_next_to_an_lf() {
        assert!(mixes_line_ends(["a\r\nb", "b\na"]) && mixes_line_ends(["a\r\nb\n", ""]));
        assert!(!mixes_line_ends(["a\r\nb", "b\r\na"]) && !mixes_line_ends(["a\n", "b"]) && !mixes_line_ends(["a", "b"]));
        let (text, ranges) = named_breaks("a\r\nb\nc", &[3..4], true);
        assert_eq!((text.as_str(), &text[ranges[0].clone()]), ("a␍↵b↵c", "b"));
    }

    #[test]
    fn only_a_query_that_spans_lines_is_looked_up_again() {
        let query = |pattern: &str| proto::SearchQuery {
            root: String::new(),
            pattern: pattern.into(),
            regex: false,
            case_sensitive: false,
            whole_word: false,
            include: vec![],
            exclude: vec![],
            max_results: 1,
        };
        assert_eq!(Extent::of(Some(query("a")), 1), Extent::Chars(1));
        assert_eq!(Extent::of(None, 1), 1.into());
        assert_eq!(Extent::of(Some(query("a\nb")), 3), Extent::Match { query: Box::new(query("a\nb")), chars: 3 });
    }
}
