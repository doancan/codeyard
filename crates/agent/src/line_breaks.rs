//! A regex that spans lines runs on text whose line breaks are all `\n` (see `Text` in search.rs), while its author may have
//! written `\r\n`, `\r?\n` or `\r\n?`. `for_folded_text` rewrites the parsed pattern so that a `\r` in front of a line break is
//! part of that break, as it is in a CRLF file, whatever repeats or groups the two.
//!
//! A form it does not know keeps its `\r`, which then only matches a `\r` that is not part of a line break: the search can
//! find less than was meant there, never more.

use std::ops::Range;

use regex_syntax::ast::{self, AssertionKind, Ast, ClassSetItem, LiteralKind, RepetitionKind, RepetitionOp, RepetitionRange, SpecialLiteralKind};

/// `pattern` for text whose line breaks are all `\n`; `None` for one that names no line break (matched line by line) or does
/// not parse (compiling it says why).
pub(crate) fn for_folded_text(pattern: &str) -> Option<String> {
    let ast = ast::parse::Parser::new().parse(pattern).ok()?;
    if !ast::visit(&ast, NamesBreak(false)).ok()? {
        return None;
    }
    let mut edits = Vec::new();
    fold(&ast, false, &mut edits);
    edits.sort_by_key(|(range, _)| range.start);
    let (mut out, mut done) = (String::with_capacity(pattern.len()), 0);
    for (range, new) in edits {
        out.push_str(&pattern[done..range.start]);
        out.push_str(&new);
        done = range.end;
    }
    out.push_str(&pattern[done..]);
    Some(out)
}

/// Whether a line break is written in the pattern: `\n` or a typed one, also in a class (`[^\n]`).
struct NamesBreak(bool);

impl NamesBreak {
    fn look(&mut self, literal: &ast::Literal) {
        self.0 |= literal.c == '\n' && matches!(literal.kind, LiteralKind::Verbatim | LiteralKind::Special(SpecialLiteralKind::LineFeed));
    }
}

impl ast::Visitor for NamesBreak {
    type Output = bool;
    type Err = std::convert::Infallible;

    fn finish(self) -> Result<bool, Self::Err> {
        Ok(self.0)
    }

    fn visit_pre(&mut self, ast: &Ast) -> Result<(), Self::Err> {
        if let Ast::Literal(literal) = ast {
            self.look(literal);
        }
        Ok(())
    }

    fn visit_class_set_item_pre(&mut self, item: &ClassSetItem) -> Result<(), Self::Err> {
        match item {
            ClassSetItem::Literal(literal) => self.look(literal),
            ClassSetItem::Range(range) => {
                self.look(&range.start);
                self.look(&range.end);
            }
            _ => {}
        }
        Ok(())
    }
}

type Edits = Vec<(Range<usize>, String)>;

fn range(span: &ast::Span) -> Range<usize> {
    span.start.offset..span.end.offset
}

/// Collect the edits of `ast`. `before_break`: whatever it matches is followed by a line break.
fn fold(ast: &Ast, before_break: bool, edits: &mut Edits) {
    match ast {
        // `\r\n`: one break.
        Ast::Literal(literal) if literal.c == '\r' && before_break => edits.push((range(&literal.span), String::new())),
        // `\r+\n`: the last one belongs to the break.
        Ast::Repetition(repetition) if before_break && is_cr(&repetition.ast) => {
            let (min, max) = bounds(&repetition.op);
            if min > 0 {
                edits.push((range(&repetition.op.span), operator(min - 1, max.map(|max| max - 1), repetition.greedy)));
            }
        }
        Ast::Repetition(repetition) => fold(&repetition.ast, false, edits),
        Ast::Group(group) => fold(&group.ast, before_break, edits),
        Ast::Alternation(alternation) => alternation.asts.iter().for_each(|branch| fold(branch, before_break, edits)),
        Ast::Concat(concat) => {
            for (i, item) in concat.asts.iter().enumerate() {
                let rest = &concat.asts[i + 1..];
                let breaks = match start_of(rest) {
                    Start::Break => true,
                    Start::Nothing | Start::MaybeBreak => before_break,
                    Start::Other => false,
                };
                let next = rest.iter().find(|item| start_of_one(item) != Start::Nothing);
                if let (Ast::Literal(cr), false, Some((next, optional))) = (item, breaks, next.and_then(|next| Some((next, optional_break(next)?))))
                    && cr.c == '\r'
                {
                    // `\r\n?`: a line break (and what repeats it), or a `\r` of its own; the order keeps which one is preferred.
                    let (_, max) = bounds(&optional.op);
                    let after = range(next.span()).end;
                    let (before, behind) = if optional.greedy { ("(?:", r"|\r)") } else { (r"(?:\r|", ")") };
                    edits.push((range(&cr.span), before.into()));
                    edits.push((range(&optional.op.span), operator(1, max, optional.greedy)));
                    edits.push((after..after, behind.into()));
                } else {
                    fold(item, breaks, edits);
                }
            }
        }
        _ => {}
    }
}

/// How the text matched by a pattern starts.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// Always with a line break.
    Break,
    /// With a line break, or it is empty.
    MaybeBreak,
    /// It is always empty.
    Nothing,
    Other,
}

fn start_of(items: &[Ast]) -> Start {
    let mut start = Start::Nothing;
    for item in items {
        match start_of_one(item) {
            Start::Nothing => {}
            Start::MaybeBreak => start = Start::MaybeBreak,
            end => return end,
        }
    }
    start
}

fn start_of_one(ast: &Ast) -> Start {
    match ast {
        Ast::Literal(literal) if literal.c == '\n' => Start::Break,
        Ast::Empty(_) | Ast::Flags(_) => Start::Nothing,
        // True in front of a line break, so it can stand between the two characters of one.
        Ast::Assertion(assertion) if assertion.kind == AssertionKind::EndLine => Start::Nothing,
        Ast::Group(group) => start_of_one(&group.ast),
        Ast::Concat(concat) => start_of(&concat.asts),
        Ast::Repetition(repetition) => match (bounds(&repetition.op), start_of_one(&repetition.ast)) {
            ((_, Some(0)), _) => Start::Nothing,
            ((0, _), Start::Break) => Start::MaybeBreak,
            (_, start) => start,
        },
        Ast::Alternation(alternation) => {
            let mut starts = alternation.asts.iter().map(start_of_one);
            let first = starts.next().unwrap_or(Start::Nothing);
            starts.fold(first, |all, one| match (all, one) {
                (Start::Other, _) | (_, Start::Other) => Start::Other,
                (all, one) if all == one => all,
                _ => Start::MaybeBreak,
            })
        }
        _ => Start::Other,
    }
}

/// The repetition of a line break that may be absent (`\n?`, `(\n*)`), if `ast` is one and nothing else.
fn optional_break(ast: &Ast) -> Option<&ast::Repetition> {
    match ast {
        Ast::Group(group) => optional_break(&group.ast),
        Ast::Repetition(repetition) => {
            let (min, max) = bounds(&repetition.op);
            (min == 0 && max != Some(0) && start_of_one(&repetition.ast) == Start::Break).then_some(repetition)
        }
        _ => None,
    }
}

/// Only a `\r`, however it is grouped.
fn is_cr(ast: &Ast) -> bool {
    match ast {
        Ast::Literal(literal) => literal.c == '\r',
        Ast::Group(group) => is_cr(&group.ast),
        _ => false,
    }
}

fn bounds(op: &RepetitionOp) -> (u32, Option<u32>) {
    match &op.kind {
        RepetitionKind::ZeroOrOne => (0, Some(1)),
        RepetitionKind::ZeroOrMore => (0, None),
        RepetitionKind::OneOrMore => (1, None),
        RepetitionKind::Range(RepetitionRange::Exactly(n)) => (*n, Some(*n)),
        RepetitionKind::Range(RepetitionRange::AtLeast(n)) => (*n, None),
        RepetitionKind::Range(RepetitionRange::Bounded(min, max)) => (*min, Some(*max)),
    }
}

fn operator(min: u32, max: Option<u32>, greedy: bool) -> String {
    let max = max.map_or(String::new(), |max| max.to_string());
    format!("{{{min},{max}}}{}", if greedy { "" } else { "?" })
}

#[cfg(test)]
mod tests {
    use regex::bytes::Regex;

    use super::*;

    /// Every text of up to five of these, a line break being either kind. A `\r` right before a break is left out: with an LF
    /// break it would be a CRLF one.
    fn texts() -> Vec<Vec<char>> {
        let mut all = vec![vec![]];
        let mut last = all.clone();
        for _ in 0..5 {
            last = last.iter().flat_map(|t: &Vec<char>| ['a', '\r', '\n'].map(|c| [t.as_slice(), &[c]].concat())).collect();
            all.extend(last.iter().filter(|t| !t.windows(2).any(|w| w == ['\r', '\n'])).cloned());
        }
        all
    }

    /// Whether `pattern` as written matches the whole text with each line break as LF or CRLF, in any combination.
    fn as_written(whole: &Regex, text: &[char]) -> bool {
        let breaks = text.iter().filter(|c| **c == '\n').count();
        (0..1 << breaks).any(|crlf: u32| {
            let mut nth = 0;
            let mut raw = String::from("<");
            for c in text {
                if *c == '\n' {
                    raw.push_str(if crlf >> nth & 1 == 1 { "\r\n" } else { "\n" });
                    nth += 1;
                } else {
                    raw.push(*c);
                }
            }
            raw.push('>');
            whole.is_match(raw.as_bytes())
        })
    }

    /// A break in the pattern matches what it matches as written, in a file with either kind of break.
    #[test]
    fn every_way_to_write_a_line_break_matches_what_it_says() {
        let whole = |pattern: &str| Regex::new(&format!(r"(?m)\A<(?:{pattern})>\z")).unwrap();
        let patterns = [
            r"a\r\na",
            r"a\r\n?a",
            r"a\r\n??a",
            r"a\r\n*a",
            r"a\r\n*?a",
            r"a\r\n+a",
            r"a\r\n+?a",
            r"a\r\n{2}a",
            r"a\r\n{0,2}a",
            r"a\r\n{0,2}?a",
            r"a\r\n{0,}a",
            r"a\r\n{1,2}a",
            r"a\r\n{0}\n?a",
            r"a\r?\na",
            r"a\r??\na",
            r"a\r*\na",
            r"a\r+\na",
            r"a\r{1}\na",
            r"a\r{2}\na",
            r"a\r{1,2}?\na",
            r"(?:a\r\n)+",
            r"(a\r\n?)+",
            r"(?:\r\n)*a",
            r"(?:\r\n?|\n)+",
            r"(\r\n|\r|\n)*",
            r"(?:\r|\n)+",
            r"(a\r)\na",
            r"(?:a|\r)\na",
            r"(\r)\n",
            r"(\r)+\n",
            r"\r(\n)",
            r"\r(\n?)a",
            r"\r(?:\n)?a",
            r"\r(?:\n|\na)",
            r"\r\n?\n",
            r"\r(?:\n?)\n",
            r"(\r\n?)\n",
            r"\r$\n",
            r"[\r\n]+",
            r"[^\r\n]*\r\n",
            r"a\r[^\n]",
            r"\r\r\n",
            r"\x0D\n?a|\n",
            r"(?x) \r  \n ? a",
            r"(?i:A\r)\n",
        ];
        for pattern in patterns {
            let folded = for_folded_text(pattern).unwrap();
            let (written, ours) = (whole(pattern), whole(&folded));
            for text in texts() {
                let read: String = std::iter::once('<').chain(text.iter().copied()).chain(['>']).collect();
                assert_eq!(ours.is_match(read.as_bytes()), as_written(&written, &text), "{pattern:?} as {folded:?} in {text:?}");
            }
        }
    }

    /// Where a `\r` and a break are not next to each other in the pattern itself, nothing is found that was not asked for.
    #[test]
    fn a_form_that_is_not_known_never_matches_more() {
        let whole = |pattern: &str| Regex::new(&format!(r"(?m)\A<(?:{pattern})>\z")).unwrap();
        for pattern in [r"\r(?:\n|a)", r"\r[\n]", r"(a\r)\n?", r"\r+\n?a", r"\ra*\n", r"(?:\n\r)+a?"] {
            let (written, ours) = (whole(pattern), whole(&for_folded_text(pattern).unwrap()));
            for text in texts() {
                let read: String = std::iter::once('<').chain(text.iter().copied()).chain(['>']).collect();
                assert!(!ours.is_match(read.as_bytes()) || as_written(&written, &text), "{pattern:?} in {text:?}");
            }
        }
    }

    #[test]
    fn escapes_and_classes_are_read_as_the_regex_engine_reads_them() {
        assert_eq!(for_folded_text(r"\\r\n").as_deref(), Some(r"\\r\n"), "a backslash, an r and a line break");
        assert_eq!(for_folded_text(r"\\\r\n").as_deref(), Some(r"\\\n"));
        assert_eq!(for_folded_text(r"[\r\n]\r\n").as_deref(), Some(r"[\r\n]\n"));
        assert_eq!(for_folded_text(r"[]\r\n[^\]]]\r\n").as_deref(), Some(r"[]\r\n[^\]]]\n"), "classes nest, and a `]` can come first");
        assert_eq!(for_folded_text("a\r\nb").as_deref(), Some("a\nb"), "typed line breaks");
        for no_break in [r"\r", r"\\n", r"[\\n]", "(?x)a\nb", r"a\s+b", "(\\n"] {
            assert_eq!(for_folded_text(no_break), None, "{no_break:?}");
        }
        for class in [r"[^\n]", r"[a\n]", r"[\t-\n]", r"[a[\n]]", r"[\s&&[^\n]]"] {
            assert_eq!(for_folded_text(class).as_deref(), Some(class));
        }
    }
}
