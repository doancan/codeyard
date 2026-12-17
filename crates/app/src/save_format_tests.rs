use super::*;

fn lines(original: &str, current: &str) -> Vec<Range<usize>> {
    let Baseline::Marks(marks) = Baseline::compare(original, current) else { unreachable!() };
    modified_lines(&marks)
}

#[test]
fn mode_parses_its_three_values_and_nothing_else() {
    for name in FormatOnSaveMode::CHOICES {
        assert_eq!(FormatOnSaveMode::parse(name).map(FormatOnSaveMode::as_str), Some(name));
    }
    assert_eq!(FormatOnSaveMode::default(), FormatOnSaveMode::File);
    assert_eq!(FormatOnSaveMode::parse("Modifications"), None, "values are case-sensitive");
    assert_eq!(FormatOnSaveMode::parse(""), None);
}

#[test]
fn added_lines_are_one_range() {
    assert_eq!(lines("a\nb\n", "a\nx\ny\nb\n"), vec![1..3]);
}

#[test]
fn a_modified_line_is_its_own_range() {
    assert_eq!(lines("a\nb\nc\n", "a\nB\nc\n"), vec![1..2]);
}

#[test]
fn a_deletion_counts_for_the_line_below_it() {
    assert_eq!(lines("a\nb\nc\n", "a\nc\n"), vec![1..2]);
    assert_eq!(lines("a\nb\nc\n", "b\nc\n"), vec![0..1], "deleting the first line marks the new first line");
}

#[test]
fn a_deletion_at_the_end_counts_for_the_last_line() {
    // `a\n` has two lines for the gutter: "a" and the empty one after the newline.
    assert_eq!(lines("a\nb", "a\n"), vec![1..2]);
}

#[test]
fn separate_hunks_are_separate_ranges() {
    let original = "1\n2\n3\n4\n5\n6\n7\n";
    assert_eq!(lines(original, "1\nX\n3\n4\n5\nY\nZ\n7\n"), vec![1..2, 5..7]);
}

#[test]
fn adjacent_changes_merge() {
    // A modified line right above an added one is a single range.
    assert_eq!(lines("a\nb\nc\n", "a\nB\nnew\nc\n"), vec![1..3]);
}

#[test]
fn turkish_and_emoji_lines_count_by_line() {
    let original = "ğüşıöç\nİstanbul\n🙂 ok\n";
    assert_eq!(lines(original, "ğüşıöç\nİSTANBUL\n🙂 ok\n"), vec![1..2]);
    assert_eq!(lines(original, "ğüşıöç\nİstanbul\n🙂🙂 ok\n"), vec![2..3]);
}

#[test]
fn an_unchanged_file_has_no_ranges() {
    assert!(lines("same\n", "same\n").is_empty());
    assert!(lines("", "").is_empty());
}

#[test]
fn an_empty_original_marks_every_line() {
    assert_eq!(lines("", "a\nb"), vec![0..2]);
}

#[test]
fn file_mode_always_formats_the_document() {
    for baseline in [Baseline::Unknown, Baseline::Untracked, Baseline::Marks(Vec::new())] {
        assert_eq!(plan(FormatOnSaveMode::File, &baseline, false), SaveFormat::Document);
    }
}

#[test]
fn modifications_formats_only_the_changed_lines() {
    let changed = Baseline::compare("a\nb\nc\n", "a\nB\nc\n");
    assert_eq!(plan(FormatOnSaveMode::Modifications, &changed, true), SaveFormat::Lines(vec![1..2]));
    assert_eq!(plan(FormatOnSaveMode::ModificationsIfAvailable, &changed, true), SaveFormat::Lines(vec![1..2]));
}

#[test]
fn an_unchanged_file_is_not_formatted_in_either_modifications_mode() {
    let same = Baseline::compare("a\n", "a\n");
    for mode in [FormatOnSaveMode::Modifications, FormatOnSaveMode::ModificationsIfAvailable] {
        assert_eq!(plan(mode, &same, true), SaveFormat::Unchanged);
        assert_eq!(plan(mode, &same, false), SaveFormat::Unchanged);
    }
}

#[test]
fn an_untracked_file_is_modified_as_a_whole() {
    for mode in [FormatOnSaveMode::Modifications, FormatOnSaveMode::ModificationsIfAvailable] {
        assert_eq!(plan(mode, &Baseline::Untracked, true), SaveFormat::Document);
        assert_eq!(plan(mode, &Baseline::Untracked, false), SaveFormat::Document);
    }
}

#[test]
fn without_a_baseline_only_if_available_formats() {
    assert_eq!(plan(FormatOnSaveMode::Modifications, &Baseline::Unknown, true), SaveFormat::Skipped(SkipReason::NoBaseline));
    assert_eq!(plan(FormatOnSaveMode::ModificationsIfAvailable, &Baseline::Unknown, true), SaveFormat::Document);
}

#[test]
fn a_formatter_without_ranges_skips_or_formats_the_whole_file() {
    let changed = Baseline::compare("a\nb\n", "a\nB\n");
    assert_eq!(plan(FormatOnSaveMode::Modifications, &changed, false), SaveFormat::Skipped(SkipReason::NoRangeFormatting));
    assert_eq!(plan(FormatOnSaveMode::ModificationsIfAvailable, &changed, false), SaveFormat::Document);
}

fn edit(from: (u32, u32), to: (u32, u32), text: &str) -> (Range16, String) {
    ((from, to), text.to_string())
}

#[test]
fn edits_of_separate_ranges_are_kept_together() {
    let first = vec![edit((1, 0), (1, 2), "  ")];
    let second = vec![edit((5, 0), (5, 1), "\t"), edit((6, 3), (6, 3), ";")];
    assert_eq!(combine_range_edits(vec![first.clone(), second.clone()]), Some([first, second].concat()));
}

#[test]
fn the_same_edit_from_two_ranges_counts_once() {
    let whole = vec![edit((0, 0), (0, 1), "x"), edit((9, 0), (9, 4), "")];
    assert_eq!(combine_range_edits(vec![whole.clone(), whole.clone()]), Some(whole));
}

#[test]
fn overlapping_edits_of_two_ranges_give_up() {
    assert_eq!(combine_range_edits(vec![vec![edit((1, 0), (3, 0), "a")], vec![edit((2, 0), (4, 0), "b")]]), None);
    assert_eq!(combine_range_edits(vec![vec![edit((1, 0), (1, 0), "a")], vec![edit((1, 0), (1, 0), "b")]]), None, "two inserts at one place");
}

#[test]
fn edits_that_only_touch_are_not_an_overlap() {
    let touching = vec![vec![edit((1, 0), (2, 0), "a")], vec![edit((2, 0), (3, 0), "b")]];
    assert_eq!(combine_range_edits(touching).map(|e| e.len()), Some(2));
}

#[test]
fn one_range_may_insert_and_replace_at_the_same_place() {
    let own = vec![edit((1, 0), (1, 0), "a"), edit((1, 0), (1, 2), "b")];
    assert_eq!(combine_range_edits(vec![own.clone()]), Some(own));
}

#[test]
fn no_ranges_no_edits() {
    assert_eq!(combine_range_edits(Vec::new()), Some(Vec::new()));
    assert_eq!(combine_range_edits(vec![Vec::new(), Vec::new()]), Some(Vec::new()));
}

#[test]
fn an_answer_inside_the_ranges_is_applied() {
    let ranges = [((1, 0), (2, 0)), ((5, 0), (7, 0))];
    let inside = [edit((1, 0), (1, 4), "fn "), edit((6, 2), (7, 0), "\n")];
    for mode in [FormatOnSaveMode::Modifications, FormatOnSaveMode::ModificationsIfAvailable] {
        assert!(accept_range_answer(mode, &ranges, &inside));
        assert!(accept_range_answer(mode, &ranges, &[]), "no edits: nothing to refuse");
    }
}

#[test]
fn an_answer_outside_the_ranges_is_the_whole_file() {
    let ranges = [((1, 0), (2, 0))];
    let whole = [edit((0, 0), (9, 3), "everything")];
    assert!(!accept_range_answer(FormatOnSaveMode::Modifications, &ranges, &whole));
    assert!(accept_range_answer(FormatOnSaveMode::ModificationsIfAvailable, &ranges, &whole), "the whole-file fallback");
    let spills = [edit((1, 0), (2, 1), "x")];
    assert!(!accept_range_answer(FormatOnSaveMode::Modifications, &ranges, &spills), "one character past the range");
}

#[test]
fn a_whole_document_answer_is_always_applied() {
    let whole = [edit((0, 0), (9, 3), "everything")];
    for mode in [FormatOnSaveMode::File, FormatOnSaveMode::Modifications, FormatOnSaveMode::ModificationsIfAvailable] {
        assert!(accept_range_answer(mode, &[], &whole));
    }
}

/// `n` separate one-line changes: every second line differs.
fn scattered_changes(n: usize) -> Baseline {
    let original: String = (0..n * 2).map(|i| format!("line {i}\n")).collect();
    let current: String = (0..n * 2).map(|i| if i % 2 == 1 { format!("changed {i}\n") } else { format!("line {i}\n") }).collect();
    Baseline::compare(&original, &current)
}

#[test]
fn as_many_ranges_as_the_cap_are_formatted_one_by_one() {
    let baseline = scattered_changes(MAX_FORMAT_RANGES);
    for mode in [FormatOnSaveMode::Modifications, FormatOnSaveMode::ModificationsIfAvailable] {
        assert!(matches!(plan(mode, &baseline, true), SaveFormat::Lines(l) if l.len() == MAX_FORMAT_RANGES), "{mode:?}");
    }
}

#[test]
fn one_range_over_the_cap_skips_or_formats_the_file() {
    let baseline = scattered_changes(MAX_FORMAT_RANGES + 1);
    assert_eq!(plan(FormatOnSaveMode::Modifications, &baseline, true), SaveFormat::Skipped(SkipReason::TooManyRanges));
    assert_eq!(plan(FormatOnSaveMode::ModificationsIfAvailable, &baseline, true), SaveFormat::Document);
}

#[test]
fn adjacent_changed_lines_count_as_one_range_toward_the_cap() {
    let original: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let current: String = (0..500).map(|i| format!("changed {i}\n")).collect();
    let baseline = Baseline::compare(&original, &current);
    assert!(matches!(plan(FormatOnSaveMode::Modifications, &baseline, true), SaveFormat::Lines(l) if l == vec![0..500]));
}

/// The straightforward comparison of every edit with every earlier one: what `combine_range_edits` must agree with.
fn combine_by_comparing_all(per_range: &[Vec<(Range16, String)>]) -> Option<Vec<(Range16, String)>> {
    let touch = |(a0, a1): Range16, (b0, b1): Range16| (a0 < b1 && b0 < a1) || (a0 == b0 && (a0 == a1 || b0 == b1));
    let mut out: Vec<(Range16, String)> = Vec::new();
    for edits in per_range {
        let earlier = out.len();
        for edit in edits {
            if out[..earlier].contains(edit) {
                continue;
            }
            if out[..earlier].iter().any(|(range, _)| touch(*range, edit.0)) {
                return None;
            }
            out.push(edit.clone());
        }
    }
    Some(out)
}

#[test]
fn combining_agrees_with_comparing_every_pair() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |bound: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound) as u32
    };
    for _ in 0..3000 {
        let groups = (0..next(4) + 1)
            .map(|_| {
                (0..next(4))
                    .map(|_| {
                        let start = (next(6), next(3));
                        let end = if next(3) == 0 { start } else { (start.0 + next(3), next(3)) };
                        ((start, end.max(start)), ["", "x"][next(2) as usize].to_string())
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(combine_range_edits(groups.clone()), combine_by_comparing_all(&groups), "{groups:?}");
    }
}

#[test]
fn thousands_of_ranges_combine_at_once() {
    let per_range: Vec<_> = (0..20_000u32).map(|i| vec![edit((i, 0), (i, 1), "x")]).collect();
    assert_eq!(combine_range_edits(per_range.clone()).map(|e| e.len()), Some(20_000));
}
