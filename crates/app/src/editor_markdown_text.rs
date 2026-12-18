//! Markdown authoring on plain text, no editor state: what Enter writes in a list item, whether a line sits inside a
//! fenced code block, and the link a pasted URL makes of the selected text.

/// Longest run of fence characters that is told apart (longer ones count as this long).
const FENCE_RUN_CAP: usize = 32;
/// Longest URL that is pasted as a link target.
const MAX_URL_CHARS: usize = 2048;
const URL_SCHEMES: [&str; 4] = ["http://", "https://", "ftp://", "mailto:"];

/// What Enter does at a cursor inside a list item.
#[derive(Debug, PartialEq, Eq)]
pub enum ListEnter {
    /// Write a line break and this text (indentation, marker, task box) at the cursor.
    Continue(String),
    /// The item is empty: the line becomes just this indentation.
    Clear(String),
}

/// The list marker of a line: indentation, the marker with the spacing after it, and the item's text.
struct Item<'a> {
    indent: &'a str,
    marker: Marker,
    /// Chars from the line start up to the item's text (indentation, marker, spacing, task box).
    prefix_chars: usize,
    spacing: &'a str,
    task: bool,
    text: &'a str,
}

enum Marker {
    Bullet(char),
    Number { value: u64, width: usize, delimiter: char },
}

/// What Enter does with the cursor at char column `column` of `line` (the line without its line ending); `None` when
/// the line is not a list item or the cursor is not in its text, so Enter stays an ordinary line break.
pub fn list_enter(line: &str, column: usize) -> Option<ListEnter> {
    let item = parse_item(line)?;
    if column < item.prefix_chars {
        return None;
    }
    if item.text.trim().is_empty() {
        return Some(ListEnter::Clear(item.indent.to_string()));
    }
    let marker = match item.marker {
        Marker::Bullet(c) => c.to_string(),
        Marker::Number { value, width, delimiter } => format!("{:0width$}{delimiter}", value.saturating_add(1)),
    };
    let task = if item.task { "[ ] " } else { "" };
    Some(ListEnter::Continue(format!("{}{marker}{}{task}", item.indent, item.spacing)))
}

fn parse_item(line: &str) -> Option<Item<'_>> {
    let body = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - body.len()];
    let first = body.chars().next()?;
    let (marker, marker_len) = if matches!(first, '-' | '*' | '+') {
        (Marker::Bullet(first), 1)
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let delimiter = body[digits..].chars().next().filter(|c| matches!(c, '.' | ')'))?;
        let number = body.get(..digits).filter(|d| (1..=9).contains(&d.len()))?;
        let width = if number.starts_with('0') { digits } else { 0 };
        (Marker::Number { value: number.parse().ok()?, width, delimiter }, digits + 1)
    };
    let after = &body[marker_len..];
    let rest = after.trim_start_matches([' ', '\t']);
    let spacing = &after[..after.len() - rest.len()];
    if spacing.is_empty() || is_thematic_break(first, rest) {
        return None;
    }
    let (task, text) = split_task_box(rest);
    let prefix = indent.len() + marker_len + spacing.len() + (rest.len() - text.len());
    Some(Item { indent, marker, prefix_chars: line[..prefix].chars().count(), spacing, task, text })
}

/// `[ ] ` or `[x] ` at the start of an item's text, and what follows it.
fn split_task_box(rest: &str) -> (bool, &str) {
    let Some(inner) = rest.strip_prefix('[') else { return (false, rest) };
    let mut chars = inner.chars();
    let (Some(state), Some(']')) = (chars.next(), chars.next()) else { return (false, rest) };
    let tail = chars.as_str();
    if !matches!(state, ' ' | 'x' | 'X') {
        return (false, rest);
    }
    match tail.chars().next() {
        None => (true, tail),
        Some(' ' | '\t') => (true, tail.trim_start_matches([' ', '\t'])),
        Some(_) => (false, rest),
    }
}

/// `* * *` and `- - -` are rules, not items.
fn is_thematic_break(marker: char, rest: &str) -> bool {
    matches!(marker, '-' | '*') && rest.chars().all(|c| c == marker || c == ' ' || c == '\t') && rest.chars().filter(|&c| c == marker).count() >= 2
}

/// Tracks whether the lines fed so far leave a fenced code block (``` or ~~~) open.
#[derive(Default)]
pub struct FenceTracker {
    open: Option<(char, usize)>,
}

impl FenceTracker {
    /// Feed the first chars of the next line (a fence and its info string fit in them; nothing is copied).
    pub fn feed(&mut self, line: impl Iterator<Item = char> + Clone) {
        let Some((fence, run)) = fence_of(line.clone()) else { return };
        match self.open {
            None => self.open = Some((fence, run)),
            Some((open, len)) if open == fence && run >= len && is_bare_fence(line) => self.open = None,
            Some(_) => {}
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

/// The fence character and run length when the line starts a fence. Any indentation counts: a fence in a list item is indented by the item.
fn fence_of(line: impl Iterator<Item = char>) -> Option<(char, usize)> {
    let mut body = line.skip_while(|&c| c == ' ' || c == '\t');
    let fence = body.next().filter(|c| matches!(c, '`' | '~'))?;
    let run = 1 + body.take(FENCE_RUN_CAP - 1).take_while(|&c| c == fence).count();
    (run >= 3).then_some((fence, run))
}

/// A closing fence has nothing after the fence characters but spaces.
fn is_bare_fence(line: impl Iterator<Item = char>) -> bool {
    line.filter(|c| !c.is_whitespace()).all(|c| matches!(c, '`' | '~'))
}

/// Whether the `column`-th char of `line` sits between an odd and the next backtick (inline code).
pub fn in_inline_code(line: &str, column: usize) -> bool {
    line.chars().take(column).filter(|&c| c == '`').count() % 2 == 1
}

/// The pasted text as a link target: one URL with a known scheme, no whitespace.
pub fn as_url(clipboard: &str) -> Option<&str> {
    let url = clipboard.trim();
    let has_scheme = URL_SCHEMES.iter().any(|s| url.len() > s.len() && url.as_bytes()[..s.len()].eq_ignore_ascii_case(s.as_bytes()));
    (has_scheme && url.chars().count() <= MAX_URL_CHARS && !url.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(url)
}

/// `[selected](url)`; `None` when the selection cannot be link text (several lines, unbalanced brackets).
pub fn link_over(selected: &str, url: &str) -> Option<String> {
    if selected.contains('\n') || !is_balanced(selected, '[', ']') {
        return None;
    }
    let target = if is_balanced(url, '(', ')') { url.to_string() } else { url.replace('(', "%28").replace(')', "%29") };
    Some(format!("[{selected}]({target})"))
}

fn is_balanced(text: &str, open: char, close: char) -> bool {
    let mut depth = 0usize;
    for c in text.chars() {
        if c == open {
            depth += 1;
        } else if c == close {
            let Some(next) = depth.checked_sub(1) else { return false };
            depth = next;
        }
    }
    depth == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(line: &str) -> Option<ListEnter> {
        list_enter(line, line.chars().count())
    }

    fn continues_with(line: &str) -> Option<String> {
        match enter(line)? {
            ListEnter::Continue(text) => Some(text),
            ListEnter::Clear(_) => None,
        }
    }

    #[test]
    fn bullets_keep_their_marker_and_indentation() {
        assert_eq!(continues_with("- a").as_deref(), Some("- "));
        assert_eq!(continues_with("* a").as_deref(), Some("* "));
        assert_eq!(continues_with("    + çay").as_deref(), Some("    + "));
        assert_eq!(continues_with("\t- tab").as_deref(), Some("\t- "));
        assert_eq!(continues_with("-   wide").as_deref(), Some("-   "));
    }

    #[test]
    fn numbers_count_up_and_keep_the_delimiter() {
        assert_eq!(continues_with("1. a").as_deref(), Some("2. "));
        assert_eq!(continues_with("9) a").as_deref(), Some("10) "));
        assert_eq!(continues_with("  41. a").as_deref(), Some("  42. "));
        assert_eq!(continues_with("007. a").as_deref(), Some("008. "));
        assert_eq!(continues_with("1234567890. a"), None, "ten digits is not a list number");
    }

    #[test]
    fn task_items_continue_with_an_empty_box() {
        assert_eq!(continues_with("- [ ] todo").as_deref(), Some("- [ ] "));
        assert_eq!(continues_with("- [x] done").as_deref(), Some("- [ ] "));
        assert_eq!(continues_with("2. [X] done").as_deref(), Some("3. [ ] "));
        assert_eq!(continues_with("- [y] not a box").as_deref(), Some("- "));
        assert_eq!(continues_with("- [x]nope").as_deref(), Some("- "));
    }

    #[test]
    fn an_empty_item_loses_its_marker_and_keeps_the_indentation() {
        assert_eq!(enter("- "), Some(ListEnter::Clear(String::new())));
        assert_eq!(enter("  1. "), Some(ListEnter::Clear("  ".into())));
        assert_eq!(enter("\t- [ ] "), Some(ListEnter::Clear("\t".into())));
        assert_eq!(enter("- [ ]"), Some(ListEnter::Clear(String::new())));
        assert_eq!(enter("- \r"), Some(ListEnter::Clear(String::new())), "a stray carriage return is whitespace");
    }

    #[test]
    fn crlf_does_not_leak_into_the_new_item() {
        assert_eq!(continues_with("- a\r").as_deref(), Some("- "));
    }

    #[test]
    fn other_lines_are_left_alone() {
        for line in ["", "text", "-", "-text", "1.", "1.x", "---", "- - -", "* * *", "# - head", "1 . a", "a. b"] {
            assert_eq!(enter(line), None, "{line:?}");
        }
    }

    #[test]
    fn the_cursor_must_be_in_the_text() {
        assert_eq!(list_enter("- abc", 0), None);
        assert_eq!(list_enter("- abc", 1), None);
        assert_eq!(list_enter("- abc", 2), Some(ListEnter::Continue("- ".into())));
        assert_eq!(list_enter("- [ ] abc", 4), None, "inside the box");
        assert_eq!(list_enter("- [ ] abc", 6), Some(ListEnter::Continue("- [ ] ".into())));
        assert_eq!(list_enter("- çay", 3), Some(ListEnter::Continue("- ".into())), "columns count chars, not bytes");
    }

    #[test]
    fn fences_open_and_close_by_kind_and_length() {
        let state = |lines: &[&str]| {
            let mut t = FenceTracker::default();
            lines.iter().for_each(|l| t.feed(l.chars()));
            t.is_open()
        };
        assert!(!state(&["text", "- a"]));
        assert!(state(&["```rust", "- a"]));
        assert!(!state(&["```", "x", "```"]));
        assert!(state(&["````", "```", "x"]), "a shorter fence does not close");
        assert!(state(&["~~~", "```"]), "another kind does not close");
        assert!(!state(&["~~~", "~~~~"]));
        assert!(state(&["```", "``` not closing"]), "closing fences carry no text");
        assert!(state(&["   ```", "x"]));
        assert!(state(&["    ```", "- a"]), "a fence inside a list item is indented by the item");
        assert!(!state(&["\t```", "x", "\t```"]));
    }

    #[test]
    fn inline_code_is_between_backticks() {
        assert!(in_inline_code("a `b c` d", 4));
        assert!(!in_inline_code("a `b c` d", 8));
        assert!(!in_inline_code("a b", 2));
        assert!(in_inline_code("`çay`", 3));
    }

    #[test]
    fn only_a_plain_url_is_a_link_target() {
        assert_eq!(as_url("https://example.com/a?b=1#c"), Some("https://example.com/a?b=1#c"));
        assert_eq!(as_url("  HTTP://Example.com\n"), Some("HTTP://Example.com"));
        assert_eq!(as_url("mailto:a@b.co"), Some("mailto:a@b.co"));
        for text in ["", "example.com", "https://", "https://a b", "see https://a.com", "https://a.com\nhttps://b.com", "ç", "javascript:alert(1)"] {
            assert_eq!(as_url(text), None, "{text:?}");
        }
        assert_eq!(as_url(&format!("https://a.com/{}", "x".repeat(2100))), None);
    }

    #[test]
    fn the_selection_becomes_the_link_text() {
        assert_eq!(link_over("çay evi", "https://a.com").as_deref(), Some("[çay evi](https://a.com)"));
        assert_eq!(link_over("a [b] c", "https://a.com").as_deref(), Some("[a [b] c](https://a.com)"));
        assert_eq!(link_over("a ] b", "https://a.com"), None);
        assert_eq!(link_over("two\nlines", "https://a.com"), None);
        assert_eq!(link_over("x", "https://a.com/f(1)").as_deref(), Some("[x](https://a.com/f(1))"));
        assert_eq!(link_over("x", "https://a.com/f(1").as_deref(), Some("[x](https://a.com/f%281)"));
    }
}
