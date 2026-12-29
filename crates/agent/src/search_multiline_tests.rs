//! Queries that hold a line break: matched against the whole text, the same in LF, CRLF and mixed files.

use super::*;

fn query(pattern: &str, regex: bool) -> SearchQuery {
    SearchQuery {
        root: String::new(),
        pattern: pattern.into(),
        regex,
        case_sensitive: true,
        whole_word: false,
        include: vec![],
        exclude: vec![],
        max_results: 1000,
    }
}

fn found(q: &SearchQuery, data: &[u8]) -> Vec<LineMatch> {
    search_bytes(&Matcher::new(q).unwrap(), data, 1000, &Budget::new(None))
}

/// (line, matched text) of every match, read from the previews.
fn texts(q: &SearchQuery, data: &[u8]) -> Vec<(u32, String)> {
    let one = |m: LineMatch| m.ranges.iter().map(|&(a, b)| (m.line, m.preview[a as usize..b as usize].to_string())).collect::<Vec<_>>();
    found(q, data).into_iter().flat_map(one).collect()
}

/// The bytes of the file each match covers.
fn covered<'a>(q: &SearchQuery, data: &'a [u8]) -> Vec<&'a [u8]> {
    let (matcher, budget) = (Matcher::new(q).unwrap(), Budget::new(None));
    let text = matcher.text(data);
    matcher.matches(&text, &budget).map(|m| &data[m.file]).collect()
}

fn owned(list: &[(u32, &str)]) -> Vec<(u32, String)> {
    list.iter().map(|&(line, text)| (line, text.to_string())).collect()
}

#[test]
fn a_line_break_in_the_query_matches_lf_crlf_and_mixed_files_alike() {
    let lf = "x\nfoo\nbar\ny foo\nbar z\n";
    let crlf = lf.replace('\n', "\r\n");
    let mixed = "x\r\nfoo\nbar\ny foo\r\nbar z\n";
    let want = owned(&[(2, "foo\nbar"), (4, "foo\nbar")]);
    for text in [lf, &crlf, mixed] {
        for q in [
            query("foo\nbar", false),
            query("foo\r\nbar", false),
            query(r"foo\nbar", true),
            query(r"foo\r\nbar", true),
            query(r"foo\r?\nbar", true),
            query(r"foo$\n^bar", true),
            query(r"foo[\r\n]+bar", true),
        ] {
            assert_eq!(texts(&q, text.as_bytes()), want, "{:?} in {text:?}", q.pattern);
        }
    }
    assert_eq!(covered(&query("foo\nbar", false), mixed.as_bytes()), [&b"foo\nbar"[..], b"foo\r\nbar"], "the file's own bytes");
    // The line break at the edge of a match is covered whole.
    assert_eq!(covered(&query("foo\n", false), b"foo\r\nbar"), [b"foo\r\n"]);
    assert_eq!(covered(&query("\nbar", false), b"foo\r\nbar"), [b"\r\nbar"]);
}

#[test]
fn without_a_line_break_in_the_query_matching_stays_per_line() {
    let text = b"a  \r\n\r\n  b\r\nc x\n";
    assert_eq!(texts(&query(r"\s+", true), text), owned(&[(1, "  "), (3, "  "), (4, " ")]));
    assert_eq!(texts(&query(r"[^x]+", true), text), owned(&[(1, "a  "), (3, "  b"), (4, "c ")]));
    assert_eq!(texts(&query(r"^\w|\w$", true), text), owned(&[(1, "a"), (3, "b"), (4, "c"), (4, "x")]));
    assert_eq!(texts(&query(r"(?s)c.*", true), b"a c\nd"), owned(&[(1, "c")]));
    for per_line in [r"\\n", r"a\\nb", r"\r", r"[\\n]", "$", r"\s"] {
        assert!(!spans_lines(&query(per_line, true)), "{per_line}");
    }
    assert!(!spans_lines(&query(r"\n", false)), "plain text: a backslash and an n");
    for across in [r"\n", r"\\\n", r"[^\n]", "a\nb"] {
        assert!(spans_lines(&query(across, true)), "{across}");
    }
}

#[test]
fn a_negated_class_with_a_line_break_reads_each_line_without_its_ending() {
    for text in ["ab\ncd\n", "ab\r\ncd\r\n"] {
        assert_eq!(texts(&query(r"[^\n]+", true), text.as_bytes()), owned(&[(1, "ab"), (2, "cd")]));
    }
    // In a class `\r` still names the character; a `]` right after the opening does not close it.
    assert_eq!(covered(&query(r"[\r\n]+", true), b"a\rb\r\nc"), [&b"\r"[..], b"\r\n"]);
    assert_eq!(covered(&query(r"[]\r\n]+", true), b"a]\rb"), [b"]\r"]);
}

#[test]
fn matches_at_the_edges_of_the_file_and_next_to_each_other() {
    assert_eq!(texts(&query("a\nb", false), b"a\nb"), owned(&[(1, "a\nb")]));
    assert_eq!(texts(&query("\n", false), b"\n\n"), owned(&[(1, "\n"), (2, "\n")]));
    assert_eq!(texts(&query("a\n", false), b"a\r\na\r\na\r\na"), owned(&[(1, "a\n"), (2, "a\n"), (3, "a\n")]));
    assert_eq!(covered(&query("a\n", false), b"a\r\na\r\na\n"), [&b"a\r\n"[..], b"a\r\n", b"a\n"]);
    assert_eq!(texts(&query("a\nb", false), b""), []);
    // Empty matches are not results.
    assert_eq!(texts(&query(r"\n?", true), b"ab\ncd"), owned(&[(1, "\n")]));
    // Several matches that start on one line share a result, as they do line by line.
    let rows = found(&query(r"x\n?", true), b"x x\nx");
    assert_eq!(rows.iter().map(|m| (m.line, m.ranges.len())).collect::<Vec<_>>(), [(1, 2), (2, 1)]);
}

#[test]
fn the_result_names_the_first_line_and_shows_the_lines_the_match_covers() {
    let m = &found(&query("değer\n  İki", false), "bir\r\n    şu değer\r\n  İki üç\r\nson".as_bytes())[0];
    assert_eq!((m.line, m.column, m.preview.as_str()), (2, 7, "şu değer\n  İki üç"));
    let (a, b) = m.ranges[0];
    assert_eq!(&m.preview[a as usize..b as usize], "değer\n  İki");
    // A match that ends with the line break shows nothing of the next line.
    assert_eq!(found(&query("a\n", false), b"xa\nnext\n")[0].preview, "xa\n");
}

#[test]
fn case_whole_word_and_turkish_letters_work_across_lines() {
    let fold = SearchQuery { case_sensitive: false, ..query("IĞNE\nşık", false) };
    assert_eq!(texts(&fold, "iğne\r\nŞIK 😀 İĞNE\nşik".as_bytes()), owned(&[(1, "iğne\nŞIK"), (2, "İĞNE\nşik")]));
    let word = SearchQuery { whole_word: true, ..query("end\nfn", false) };
    assert_eq!(texts(&word, b"bend\nfn\nend\nfnx\nend\r\nfn a"), owned(&[(5, "end\nfn")]));
}

#[test]
fn a_long_match_is_cut_in_the_preview_and_never_dropped() {
    let text = format!("start\n{}end\n", "ğ\n".repeat(5_000));
    let m = &found(&query(r"start\n(?s:.*)end", true), text.as_bytes())[0];
    assert_eq!(m.preview.chars().count(), PREVIEW_CHARS);
    assert_eq!(m.ranges, [(0, m.preview.len() as u32)]);
    assert!(!m.preview.contains('\u{FFFD}'), "the cut is on a character");
    // Four-byte characters after an odd offset, and a long line before the match.
    let text = format!("{}ab{}\nz", "x".repeat(900), "😀".repeat(400));
    let m = &found(&query("ab(?s:.*)\\nz", true), text.as_bytes())[0];
    let (a, b) = m.ranges[0];
    assert!(m.preview[a as usize..b as usize].starts_with("ab😀") && b as usize == m.preview.len());
    assert!(!m.preview.contains('\u{FFFD}'));
    assert_eq!(m.column, 900);
}

#[test]
fn invalid_utf8_around_a_match_that_spans_lines_keeps_the_preview_sliceable() {
    let m = &found(&query("a\nb", false), b"\xff\xe2a\r\nb\xe2\x82 c\n")[0];
    let (a, b) = m.ranges[0];
    assert_eq!(&m.preview[a as usize..b as usize], "a\nb");
}

#[test]
fn the_result_limit_holds_across_lines() {
    let text = "a\nb\n".repeat(50);
    let matcher = Matcher::new(&query("a\nb", false)).unwrap();
    assert_eq!(search_bytes(&matcher, text.as_bytes(), 7, &Budget::new(None)).len(), 7);
    let dir = std::env::temp_dir().join(format!("codeyard-search-multi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..8 {
        std::fs::write(dir.join(format!("f{i}.txt")), &text).unwrap();
    }
    for (max, want, cut) in [(75, 75, true), (1000, 400, false)] {
        let mut emitted = 0;
        let q = SearchQuery { max_results: max, ..query("a\nb", false) };
        let sum = run(&q, &dir, &AtomicBool::new(false), |f| emitted += f.matches.iter().map(|m| m.ranges.len() as u32).sum::<u32>()).unwrap();
        assert_eq!((emitted, sum.matches, sum.truncated), (want, want, cut));
    }
    // One file is searched line by line (the big-file view), which is an error here, not "no results".
    let one = run(&query("a\nb", false), &dir.join("f0.txt"), &AtomicBool::new(false), |_| {});
    assert!(matches!(one, Err(Error::InvalidPattern(_))));
}

/// This pattern reads to the end of the file for every single-character match, so its cost grows with the square of the file.
#[test]
fn a_file_that_takes_too_long_is_given_up_and_a_cancel_is_seen_between_matches() {
    let text = "a\n".repeat(2_000_000);
    let q = query(r"(?s:.*\nZZZ)|a", true);
    let matcher = Matcher::new(&q).unwrap();
    let budget = Budget::within(Duration::from_millis(50), None);
    let some = search_bytes(&matcher, text.as_bytes(), usize::MAX, &budget).len();
    assert!(budget.is_spent() && some < 1_000_000, "{some}");
    let cancelled = AtomicBool::new(true);
    let budget = Budget::new(Some(&cancelled));
    assert!(search_bytes(&matcher, text.as_bytes(), usize::MAX, &budget).is_empty() && budget.is_spent());
    // An ordinary search is never cut short.
    let budget = Budget::new(None);
    assert_eq!(search_bytes(&matcher, b"a\na", usize::MAX, &budget).len(), 2);
    assert!(!budget.is_spent());
}

#[test]
fn the_end_of_a_match_is_found_again_from_its_start() {
    let matcher = Matcher::new(&query(r"b\n(?s:.*)d", true)).unwrap();
    let text = "aşb\nc\nd e";
    let at = text.find('b').unwrap();
    assert_eq!(matcher.match_end(text, at).map(|end| &text[at..end]), Some("b\nc\nd"));
    for elsewhere in [0, at + 1, text.len(), text.len() + 9] {
        assert_eq!(matcher.match_end(text, elsewhere), None);
    }
}

/// `compile` is shared with find in the editor, whose text has LF line ends only: it knows nothing of files.
#[test]
fn compile_leaves_line_breaks_as_they_are() {
    assert_eq!(compile(&query("a\nb", false)).unwrap().as_str(), "a\nb");
    assert_eq!(compile(&query(r"a\r\nb", true)).unwrap().as_str(), r"a\r\nb");
    let q = SearchQuery { case_sensitive: false, whole_word: true, ..query("ai(", false) };
    assert_eq!(compile(&q).unwrap().as_str(), r"\b(?:a[iIıİ]\()");
}

/// `\r\n?` is a CRLF or a lone `\r`: it must not become an optional line break, which matches nothing at all.
#[test]
fn a_repeated_line_feed_after_a_carriage_return_still_needs_a_break() {
    let text = b"ab a\r\nb a\rb a\nb";
    let crlf = &b"a\r\nb"[..];
    let (cr, lf) = (&b"a\rb"[..], &b"a\nb"[..]);
    for pattern in [r"a\r\n?b", r"a\r\n??b", r"a\r\n*b", r"a\r\n{0,3}b", r"a(\r\n?)b"] {
        assert_eq!(covered(&query(pattern, true), text), [crlf, cr, lf], "{pattern}");
    }
    for pattern in [r"a\r\n+b", r"a\r+\nb", r"a(?:\r\n)+b", r"a\r?\nb"] {
        assert_eq!(covered(&query(pattern, true), text), [crlf, lf], "{pattern}");
    }
}
