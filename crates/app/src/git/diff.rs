//! Line diff for the gutter and the diff view, and staging single blocks (through `lines`).

use std::ops::Range;

use host::Host;

use super::git_ok;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    Added,
    Modified,
    /// There are deleted line(s) right above this line.
    DeletedAbove,
}

/// Mark for each line of the new text (mostly `None`).
pub fn line_marks(base: &str, current: &str) -> Vec<Option<LineMark>> {
    // Unchanged file (the most common case): skip the diff computation, no allocation.
    if base == current {
        return Vec::new();
    }
    let lines = current.split('\n').count();
    let mut marks = vec![None; lines];
    for (tag, _old, new) in diff_ops(base, current) {
        match tag {
            similar::DiffTag::Insert => new.clone().for_each(|i| set(&mut marks, i, LineMark::Added)),
            similar::DiffTag::Replace => new.clone().for_each(|i| set(&mut marks, i, LineMark::Modified)),
            similar::DiffTag::Delete => {
                let at = new.start.min(lines.saturating_sub(1));
                if marks.get(at).is_some_and(|m| m.is_none()) {
                    marks[at] = Some(LineMark::DeletedAbove);
                }
            }
            similar::DiffTag::Equal => {}
        }
    }
    marks
}

fn set(marks: &mut [Option<LineMark>], i: usize, m: LineMark) {
    if let Some(slot) = marks.get_mut(i) {
        *slot = Some(m);
    }
}

/// (kind, old lines, new lines). Lines are split on `\n`.
pub fn diff_ops(base: &str, current: &str) -> Vec<(similar::DiffTag, Range<usize>, Range<usize>)> {
    compacted_ops(&line_diff_config().diff_lines(base, current))
}

/// The operations of a line diff, with blocks slid as git places them (`slide_down`).
fn compacted_ops(diff: &similar::TextDiff<'_, '_, str>) -> Vec<LineOp> {
    let (old, new): (Vec<&str>, Vec<&str>) = (diff.iter_old_slices().collect(), diff.iter_new_slices().collect());
    slide_down(&old, &new, diff.ops().iter().map(|op| op.as_tag_tuple()))
}

/// One operation of a line diff: (kind, old lines, new lines).
pub type LineOp = (similar::DiffTag, Range<usize>, Range<usize>);

/// Moves every block of only removed or only added lines down while the line after it is the same as its first, as git does
/// before it prints a diff: of the places a block of repeated lines (`}`, a blank line) could be shown, git shows the last,
/// and the views and the line staging have to show the same lines that `git diff` does.
pub fn slide_down<T: PartialEq + ?Sized>(old: &[&T], new: &[&T], ops: impl IntoIterator<Item = LineOp>) -> Vec<LineOp> {
    use similar::DiffTag::{Delete, Equal, Insert};
    // Two blocks of one kind side by side (patience reports them so) are one block, as for git.
    let mut ops: Vec<LineOp> = ops.into_iter().filter(|(_, o, n)| !(o.is_empty() && n.is_empty())).fold(Vec::new(), |mut out, op| {
        match out.last_mut() {
            Some(last) if last.0 == op.0 && last.1.end == op.1.start && last.2.end == op.2.start => {
                last.1.end = op.1.end;
                last.2.end = op.2.end;
            }
            _ => out.push(op),
        }
        out
    });
    let mut i = 0;
    while i < ops.len() {
        let tag = ops[i].0;
        if matches!(tag, Delete | Insert) && ops.get(i + 1).is_some_and(|next| next.0 == Equal) {
            let mut moved = 0;
            loop {
                let (block, next) = (&ops[i], &ops[i + 1]);
                let same = match tag {
                    Delete => next.1.start < next.1.end && old.get(block.1.start + moved) == old.get(next.1.start),
                    _ => next.2.start < next.2.end && new.get(block.2.start + moved) == new.get(next.2.start),
                };
                if !same {
                    break;
                }
                // The block's first line becomes part of what stays the same before it; its last is the next one along.
                let next = &mut ops[i + 1];
                next.1.start += 1;
                next.2.start += 1;
                moved += 1;
            }
            if moved > 0 {
                let block = &mut ops[i];
                // Lines on both sides moved by the same count: the block's own side and the empty one where it sits.
                block.1 = block.1.start + moved..block.1.end + moved;
                block.2 = block.2.start + moved..block.2.end + moved;
                let (o, n) = (block.1.start - moved, block.2.start - moved);
                match i.checked_sub(1).and_then(|p| ops.get_mut(p)).filter(|p| p.0 == Equal) {
                    Some(prev) => {
                        prev.1.end += moved;
                        prev.2.end += moved;
                    }
                    None => {
                        ops.insert(i, (Equal, o..o + moved, n..n + moved));
                        i += 1;
                    }
                }
                if ops[i + 1].1.is_empty() {
                    ops.remove(i + 1);
                }
            }
        }
        i += 1;
    }
    ops
}

/// git's `diff.algorithm`: how the lines of two versions are matched. Moved or reordered code comes out as different blocks
/// with each, so the views and "Stage Selected Lines" follow what the repository's git uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffAlgorithm {
    /// git's default (`myers`, `default`, or not set).
    #[default]
    Myers,
    Minimal,
    Patience,
    Histogram,
}

impl DiffAlgorithm {
    /// The value of `diff.algorithm`; one git does not know is its default.
    pub fn from_config(value: &str) -> DiffAlgorithm {
        match value.trim().to_ascii_lowercase().as_str() {
            "minimal" => DiffAlgorithm::Minimal,
            "patience" => DiffAlgorithm::Patience,
            "histogram" => DiffAlgorithm::Histogram,
            _ => DiffAlgorithm::Myers,
        }
    }

    fn similar(self) -> similar::Algorithm {
        match self {
            DiffAlgorithm::Myers => similar::Algorithm::Myers,
            // The shortest edit script, without the shortcuts; the deadline still bounds a hard pair.
            DiffAlgorithm::Minimal => similar::Algorithm::RawMyers,
            DiffAlgorithm::Patience => similar::Algorithm::Patience,
            DiffAlgorithm::Histogram => similar::Algorithm::Histogram,
        }
    }
}

/// The algorithm of the repository Source Control shows, set with each status it reads (`set_diff_algorithm`). One for the
/// whole process: every view of a change and the line staging must cut the same blocks, or a picked line would be another.
static ALGORITHM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

const ALGORITHMS: [DiffAlgorithm; 4] = [DiffAlgorithm::Myers, DiffAlgorithm::Minimal, DiffAlgorithm::Patience, DiffAlgorithm::Histogram];

/// Use `algorithm` from now on; `true` when that is a change (the shown diffs are then out of date).
pub fn set_diff_algorithm(algorithm: DiffAlgorithm) -> bool {
    let i = ALGORITHMS.iter().position(|a| *a == algorithm).unwrap_or(0) as u8;
    ALGORITHM.swap(i, std::sync::atomic::Ordering::Relaxed) != i
}

pub fn diff_algorithm() -> DiffAlgorithm {
    ALGORITHMS.get(usize::from(ALGORITHM.load(std::sync::atomic::Ordering::Relaxed))).copied().unwrap_or_default()
}

/// `diff.algorithm` as git resolves it for the repository at `root` (its own config, then the user's); git's default if unset.
pub fn configured_diff_algorithm(host: &dyn Host, root: &str) -> DiffAlgorithm {
    super::git(host, root, &["config", "--get", "diff.algorithm"])
        .ok()
        .filter(|o| o.ok())
        .map_or_else(DiffAlgorithm::default, |o| DiffAlgorithm::from_config(&o.stdout_str()))
}

/// The line differ every view of a file's changes uses: the algorithm git is set to use, giving up on a hard pair after 200 ms.
pub fn line_diff_config() -> similar::TextDiffConfig {
    line_diff_config_with(diff_algorithm())
}

fn line_diff_config_with(algorithm: DiffAlgorithm) -> similar::TextDiffConfig {
    let mut config = similar::TextDiff::configure();
    config.algorithm(algorithm.similar()).timeout(std::time::Duration::from_millis(200));
    config
}

/// The lines of `text` as the diff counts them: split on `\n`, and the final newline does not start another line.
pub fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// Inline diffs within a changed line pair: byte ranges in the old and new line. Words are compared whole (a renamed
/// identifier is one mark, not the letters the names differ in), and marks with only punctuation or spaces between them
/// join. Returns empty if the two lines are only slightly similar or very long (piecemeal highlighting would be noise;
/// the whole line is already painted).
pub fn intraline(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    const MAX_LEN: usize = 2000;
    const MIN_RATIO: f32 = 0.4;
    if old.len() > MAX_LEN || new.len() > MAX_LEN {
        return Default::default();
    }
    let (old_tokens, new_tokens) = (tokens(old), tokens(new));
    let diff =
        similar::TextDiff::configure().algorithm(similar::Algorithm::Myers).timeout(std::time::Duration::from_millis(20)).diff_slices(&old_tokens, &new_tokens);
    let ops = diff.ops();
    // Offsets of each token, and one past the last: token range → byte range.
    let starts =
        |toks: &[&str]| toks.iter().scan(0, |at, t| Some(std::mem::replace(at, *at + t.len()))).chain([toks.iter().map(|t| t.len()).sum()]).collect::<Vec<_>>();
    let (old_at, new_at) = (starts(&old_tokens), starts(&new_tokens));
    let mut same = 0;
    let (mut old_marks, mut new_marks) = (Vec::new(), Vec::new());
    for op in ops {
        let (tag, o, n) = op.as_tag_tuple();
        match tag {
            similar::DiffTag::Equal => same += old_at[o.end] - old_at[o.start],
            _ => {
                join(&mut old_marks, old_at[o.start]..old_at[o.end], old);
                join(&mut new_marks, new_at[n.start]..new_at[n.end], new);
            }
        }
    }
    if (2 * same) as f32 / (old.len() + new.len()).max(1) as f32 > MIN_RATIO { (old_marks, new_marks) } else { Default::default() }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Words (letters, digits, `_`), runs of spaces, and every other character alone.
fn tokens(line: &str) -> Vec<&str> {
    // 0: a character that stands alone; equal non-zero classes run together.
    let class = |c: char| {
        if is_word(c) {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = line.char_indices().map(|(i, c)| (i, class(c))).peekable();
    while let Some((_, k)) = chars.next() {
        let next = chars.peek().copied();
        if k == 0 || next.is_none_or(|(_, n)| n != k) {
            let end = next.map_or(line.len(), |(j, _)| j);
            out.push(&line[start..end]);
            start = end;
        }
    }
    out
}

/// Adds a mark, joined to the previous one when only a little punctuation or space separates them.
fn join(marks: &mut Vec<Range<usize>>, r: Range<usize>, line: &str) {
    const GAP: usize = 3;
    if r.is_empty() {
        return;
    }
    match marks.last_mut() {
        Some(last) if r.start - last.end <= GAP && !line[last.end..r.start].chars().any(is_word) => last.end = r.end,
        _ => marks.push(r),
    }
}

/// Make the file's index content `content` (empty if absent); file mode is preserved. Does not touch
/// the working tree: only for "stage these blocks".
pub fn write_index(host: &dyn Host, root: &str, rel: &str, content: &str) -> Result<(), String> {
    let entry = git_ok(host, root, &["--literal-pathspecs", "ls-files", "-s", "--", rel])?;
    let mode = entry.split_whitespace().next().unwrap_or("100644");
    let out = host.exec("git", &["hash-object", "-w", "--stdin"], Some(root), Some(content.as_bytes().to_vec())).map_err(|e| e.to_string())?;
    if !out.ok() {
        return Err(out.stderr_str());
    }
    let sha = out.stdout_str().trim().to_string();
    let info = format!("{mode},{sha},{rel}");
    git_ok(host, root, &["update-index", "--add", "--cacheinfo", &info]).map(|_| ())
}

/// Whether any line ends in a bare `\r` (old Mac); diff and rope line counting would disagree.
pub fn has_lone_cr(s: &str) -> bool {
    let b = s.as_bytes();
    b.iter().enumerate().any(|(i, &c)| c == b'\r' && b.get(i + 1) != Some(&b'\n'))
}

/// Side-by-side diff row: left (old) and right (new) line numbers, 0-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRow {
    Same(usize, usize),
    /// Side by side in a changed block; one side may be missing.
    Changed(Option<usize>, Option<usize>),
}

/// Inline (single column) diff row: in a changed block, deletions first, then additions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineRow {
    Same(usize, usize),
    Removed(usize),
    Added(usize),
}

pub fn inline_rows(rows: &[DiffRow]) -> Vec<InlineRow> {
    let mut out = Vec::with_capacity(rows.len());
    let mut i = 0;
    while i < rows.len() {
        match rows[i] {
            DiffRow::Same(a, b) => {
                out.push(InlineRow::Same(a, b));
                i += 1;
            }
            DiffRow::Changed(..) => {
                let start = i;
                while i < rows.len() && matches!(rows[i], DiffRow::Changed(..)) {
                    i += 1;
                }
                out.extend(rows[start..i].iter().filter_map(|r| if let DiffRow::Changed(Some(a), _) = r { Some(InlineRow::Removed(*a)) } else { None }));
                out.extend(rows[start..i].iter().filter_map(|r| if let DiffRow::Changed(_, Some(b)) = r { Some(InlineRow::Added(*b)) } else { None }));
            }
        }
    }
    out
}

pub fn side_by_side(base: &str, current: &str) -> Vec<DiffRow> {
    rows_from_ops(diff_ops(base, current))
}

/// The side-by-side rows of a line diff's operations (`diff_ops`).
pub fn rows_from_ops(ops: impl IntoIterator<Item = (similar::DiffTag, Range<usize>, Range<usize>)>) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    for (tag, old, new) in ops {
        match tag {
            similar::DiffTag::Equal => rows.extend(old.zip(new).map(|(a, b)| DiffRow::Same(a, b))),
            _ => {
                let n = old.len().max(new.len());
                for k in 0..n {
                    let a = (k < old.len()).then(|| old.start + k);
                    let b = (k < new.len()).then(|| new.start + k);
                    rows.push(DiffRow::Changed(a, b));
                }
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{has_unmerged, merge, merge_abort, repo};

    #[test]
    fn line_marks_from_diff() {
        let base = "a\nb\nc\nd\n";
        assert!(line_marks(base, base).is_empty(), "same content: no marks, no diff");
        let m = line_marks(base, "a\nB\nc\nyeni\nd\n");
        assert_eq!(m[1], Some(LineMark::Modified));
        assert_eq!(m[3], Some(LineMark::Added));
        assert_eq!((m[0], m[2], m[4]), (None, None, None));
        let m = line_marks(base, "a\nd\n");
        assert_eq!(m[1], Some(LineMark::DeletedAbove), "b and c deleted, above d");
    }

    #[test]
    fn side_by_side_aligns_rows() {
        let rows = side_by_side("a\nb\nc\n", "a\nB\nx\nc\n");
        assert_eq!(rows[0], DiffRow::Same(0, 0));
        assert_eq!(rows[1], DiffRow::Changed(Some(1), Some(1)));
        assert_eq!(rows[2], DiffRow::Changed(None, Some(2)));
        assert_eq!(rows[3], DiffRow::Same(2, 3));
    }

    fn nums(n: usize, change: &[(usize, &str)]) -> String {
        (1..=n).map(|i| format!("{}\n", change.iter().find(|(k, _)| *k == i).map_or(format!("l{i}"), |(_, t)| t.to_string()))).collect()
    }

    /// The editor's block staging: the blocks touching lines `lo..=hi`, as the number of blocks staged.
    fn stage_hunks(host: &dyn Host, root: &str, rel: &str, current: &str, lo: usize, hi: usize) -> Result<usize, String> {
        crate::git::stage_lines(host, root, rel, current, None, |rows| crate::git::rows_for_lines(rows, lo, hi, true)).map(|t| t.blocks)
    }

    #[test]
    fn blocks_pick_stage_and_revert_by_line() {
        use crate::git::{blocks, compose, revert_parts, rows_for_lines};
        let base = nums(12, &[]);
        // Line 3 changed, a line was added after line 8, line 11 was deleted.
        let mut cur: Vec<String> = base.split_inclusive('\n').map(str::to_string).collect();
        cur[2] = "L3\n".into();
        cur.insert(8, "yeni\n".into());
        cur.remove(11);
        let cur = cur.concat();
        let rows = side_by_side(&base, &cur);
        assert_eq!(blocks(&rows).len(), 3);
        // Only the block at line 3 (0-based 2).
        let first = rows_for_lines(&rows, 2, 2, true);
        assert_eq!(compose(&rows, &base, &cur, true, &first, None), nums(12, &[(3, "L3")]));
        // All three blocks: index = working text.
        let all = blocks(&rows).into_iter().flatten().collect();
        assert_eq!(compose(&rows, &base, &cur, true, &all, None), cur);
        // Revert: only the added line goes away.
        let added = rows_for_lines(&rows, 8, 8, true);
        assert_eq!(revert_parts(&rows, &base, &cur, &added), vec![(8..9, String::new())]);
        // Untouched lines: nothing picked.
        assert!(rows_for_lines(&rows, 5, 6, true).is_empty());
    }

    #[test]
    fn a_missing_final_newline_and_an_empty_base_stage_whole() {
        use crate::git::{blocks, compose};
        for (base, cur) in [("", "a\nb"), ("a\nb", "a\nb\nc")] {
            let rows = side_by_side(base, cur);
            assert_eq!(compose(&rows, base, cur, true, &blocks(&rows).into_iter().flatten().collect(), None), cur);
        }
    }

    #[test]
    fn stage_hunks_writes_only_the_chosen_block_to_the_index() {
        let dir = std::env::temp_dir().join(format!("codeyard-hunk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| crate::test_git::git().args(args).current_dir(&dir).output().ok().filter(|o| o.status.success());
        if run(&["init", "-q"]).is_none() {
            return;
        }
        let base = nums(10, &[]);
        std::fs::write(dir.join("f.txt"), &base).unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "x"]).unwrap();
        let cur = nums(10, &[(2, "B"), (9, "I")]);
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        assert_eq!(stage_hunks(&host, &root, "f.txt", &cur, 1, 1), Ok(1));
        let staged = run(&["show", ":f.txt"]).unwrap().stdout;
        assert_eq!(String::from_utf8(staged).unwrap(), nums(10, &[(2, "B")]));
        // Second block afterwards: the index is now the full working text.
        assert_eq!(stage_hunks(&host, &root, "f.txt", &cur, 8, 8), Ok(1));
        assert_eq!(String::from_utf8(run(&["show", ":f.txt"]).unwrap().stdout).unwrap(), cur);
        // No changes left.
        assert_eq!(stage_hunks(&host, &root, "f.txt", &cur, 0, 9), Ok(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inline_rows_put_removed_before_added_per_block() {
        let rows = side_by_side("a\nb\nc\nd\n", "a\nB\nB2\nd\n");
        assert_eq!(
            inline_rows(&rows),
            vec![InlineRow::Same(0, 0), InlineRow::Removed(1), InlineRow::Removed(2), InlineRow::Added(1), InlineRow::Added(2), InlineRow::Same(3, 3)]
        );
        assert!(inline_rows(&side_by_side("x\n", "x\n")).iter().all(|r| matches!(r, InlineRow::Same(..))));
        assert_eq!(inline_rows(&side_by_side("", "n\n")), vec![InlineRow::Added(0)]);
    }

    #[test]
    fn intraline_marks_only_the_changed_characters() {
        let (o, n) = intraline("let total = a + b;", "let total = a - b;");
        assert_eq!((o, n), (vec![14..15], vec![14..15]));
        // Addition: mark only on the new line.
        let (o, n) = intraline("foo(a)", "foo(a, b)");
        assert!(o.is_empty(), "{o:?}");
        assert_eq!(n, vec![5..8]);
        // Very different lines: no mark (the whole line is already painted).
        assert_eq!(intraline("alpha beta gamma", "0123456789 xyz!!"), Default::default());
        // A very long line is skipped; with multibyte characters the range stays on a character boundary.
        assert_eq!(intraline(&"a".repeat(3000), &"b".repeat(3000)), Default::default());
        let (_, n) = intraline("ğüş x", "ğüş y");
        assert_eq!(n, vec![7..8]);
    }

    #[test]
    fn intraline_marks_whole_words_and_joins_close_ones() {
        // A renamed word is marked whole, not as the scattered letters the two names happen to differ in.
        assert_eq!(intraline("let count = items.len();", "let amount = items.len();"), (vec![4..9], vec![4..10]));
        assert_eq!(intraline("const değer = 1;", "const sayı = 1;"), (vec![6..12], vec![6..11]));
        // Two changed words with only a comma and a space between them read as one change.
        assert_eq!(intraline("foo(bar, baz)", "foo(qux, quux)"), (vec![4..12], vec![4..13]));
        // A real word in between keeps them apart.
        assert_eq!(intraline("a(bar, keep, baz)", "a(qux, keep, quux)"), (vec![2..5, 13..16], vec![2..5, 13..17]));
        // Lines that share only their spaces are not marked piecemeal.
        assert_eq!(intraline("alpha beta", "gamma delta"), Default::default());
    }

    #[test]
    fn stage_hunks_keeps_bytes_and_refuses_unsafe_files() {
        let Some((dir, run)) = repo("stagesafe") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        let commit = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            run(&["add", name]).unwrap();
            run(&["commit", "-q", "-m", name]).unwrap();
        };
        let index = |name: &str| {
            let o = crate::test_git::git().args(["show", &format!(":{name}")]).current_dir(&dir).output().unwrap();
            o.stdout
        };
        // Mixed line endings: unchanged line stays as is, the new line uses the dominant (CRLF) style.
        commit("mixed.txt", b"l1\r\nl2\r\nl3\n");
        assert_eq!(stage_hunks(&host, &root, "mixed.txt", "l1\nL2\nl3\n", 1, 1), Ok(1));
        assert_eq!(index("mixed.txt"), b"l1\r\nL2\r\nl3\n");
        // The BOM is preserved; the working text has no BOM (the editor strips the BOM).
        commit("bom.txt", b"\xef\xbb\xbfa\nb\nc\n");
        assert_eq!(stage_hunks(&host, &root, "bom.txt", "a\nb\nC\n", 2, 2), Ok(1));
        assert_eq!(index("bom.txt"), b"\xef\xbb\xbfa\nb\nC\n");
        // Non-UTF-8 file: rejected, index unchanged.
        commit("latin.txt", b"caf\xe9\nx\n");
        let err = stage_hunks(&host, &root, "latin.txt", "café\ny\n", 1, 1).unwrap_err();
        assert!(err.contains("UTF-8"), "{err}");
        assert_eq!(index("latin.txt"), b"caf\xe9\nx\n");
        // CR-only line endings: rejected.
        commit("cr.txt", b"a\rb\nl2\nl3\n");
        assert!(stage_hunks(&host, &root, "cr.txt", "a\rb\nl2\nX\nl3\n", 2, 2).unwrap_err().contains("CR"));
        // Symlink: rejected.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("mixed.txt", dir.join("link")).unwrap();
            run(&["add", "link"]).unwrap();
            run(&["commit", "-q", "-m", "link"]).unwrap();
            assert!(stage_hunks(&host, &root, "link", "x\n", 0, 0).unwrap_err().contains("symlink"));
        }
        // Conflicted file: not written to stage 0 as "resolved".
        run(&["checkout", "-q", "-b", "c1"]).unwrap();
        std::fs::write(dir.join("f.txt"), "one\n").unwrap();
        run(&["commit", "-qam", "one"]).unwrap();
        run(&["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.join("f.txt"), "two\n").unwrap();
        run(&["commit", "-qam", "two"]).unwrap();
        assert_eq!(merge(&host, &root, "c1"), Ok(true));
        let err = stage_hunks(&host, &root, "f.txt", "<<<<<<< HEAD\ntwo\n=======\none\n>>>>>>> c1\n", 0, 5).unwrap_err();
        assert!(err.contains("conflict"), "{err}");
        assert!(has_unmerged(&host, &root), "conflict is still unresolved");
        merge_abort(&host, &root).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    const FROB_OLD: &str = "#include <stdio.h>\n\n// Frobs foo heartily\nint frobnitz(int foo)\n{\n    int i;\n    for(i = 0; i < 10; i++)\n    {\n        printf(\"Your answer is: \");\n        printf(\"%d\\n\", foo);\n    }\n}\n\nint fact(int n)\n{\n    if(n > 1)\n    {\n        return fact(n-1) * n;\n    }\n    return 1;\n}\n\nint main(int argc, char **argv)\n{\n    frobnitz(fact(10));\n}\n";
    const FROB_NEW: &str = "#include <stdio.h>\n\nint fib(int n)\n{\n    if(n > 2)\n    {\n        return fib(n-1) + fib(n-2);\n    }\n    return 1;\n}\n\n// Frobs foo heartily\nint frobnitz(int foo)\n{\n    int i;\n    for(i = 0; i < 10; i++)\n    {\n        printf(\"%d\\n\", foo);\n    }\n}\n\nint main(int argc, char **argv)\n{\n    frobnitz(fib(10));\n}\n";

    /// The removed and added line numbers (from 1) of a diff: what a view paints and what line staging picks from.
    fn changed_lines(ops: &[(similar::DiffTag, Range<usize>, Range<usize>)]) -> (Vec<usize>, Vec<usize>) {
        let (mut old, mut new) = (Vec::new(), Vec::new());
        for (tag, o, n) in ops {
            if *tag != similar::DiffTag::Equal {
                old.extend(o.clone().map(|i| i + 1));
                new.extend(n.clone().map(|i| i + 1));
            }
        }
        (old, new)
    }

    /// The same from `git diff -U0`'s hunk headers (`@@ -a,b +c,d @@`; a missing count is 1).
    fn git_changed_lines(diff: &str) -> (Vec<usize>, Vec<usize>) {
        let span = |s: &str| {
            let (start, count) = s.split_once(',').map_or((s, "1"), |(a, b)| (a, b));
            let (start, count): (usize, usize) = (start.parse().unwrap(), count.parse().unwrap());
            (start..start + count).collect::<Vec<_>>()
        };
        let (mut old, mut new) = (Vec::new(), Vec::new());
        for line in diff.lines().filter(|l| l.starts_with("@@ ")) {
            let mut parts = line.split(' ').skip(1);
            old.extend(span(parts.next().unwrap().trim_start_matches('-')));
            new.extend(span(parts.next().unwrap().trim_start_matches('+')));
        }
        (old, new)
    }

    /// A removed `}` among several: git shows the last one that could be it, and so do the views.
    #[test]
    fn a_block_of_repeated_lines_slides_down_as_in_git() {
        let ops = |old: &str, new: &str| changed_lines(&compacted_ops(&line_diff_config_with(DiffAlgorithm::Myers).diff_lines(old, new)));
        assert_eq!(ops("a\n}\n}\n}\nb\n", "a\n}\n}\nb\n"), (vec![4], vec![]), "the removed brace is the last of the three");
        assert_eq!(ops("a\nb\n", "a\nx\nx\nb\n").1, vec![2, 3]);
        assert_eq!(ops("x\na\n", "x\nx\na\n"), (vec![], vec![2]), "an added line at the top slides below its twin");
        assert_eq!(ops("a\nb\nc\n", "a\nb\nc\n"), (vec![], vec![]));
    }

    #[test]
    fn the_diff_algorithm_is_read_as_git_spells_it() {
        assert_eq!(DiffAlgorithm::from_config("histogram\n"), DiffAlgorithm::Histogram);
        assert_eq!(DiffAlgorithm::from_config("Patience"), DiffAlgorithm::Patience);
        assert_eq!(DiffAlgorithm::from_config("minimal"), DiffAlgorithm::Minimal);
        assert_eq!(DiffAlgorithm::from_config("default"), DiffAlgorithm::Myers);
        assert_eq!(DiffAlgorithm::from_config("myers"), DiffAlgorithm::Myers);
        assert_eq!(DiffAlgorithm::from_config("something-new"), DiffAlgorithm::Myers);
    }

    /// Code that moved: histogram and patience keep the moved function whole, Myers matches its braces and blank lines with the
    /// old code. With each algorithm the blocks are the ones `git diff` shows with it.
    #[test]
    fn moved_code_is_cut_into_the_blocks_git_shows() {
        let Some((dir, run)) = repo("diff-algorithm") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        std::fs::write(dir.join("f.c"), FROB_OLD).unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "old"]).unwrap();
        std::fs::write(dir.join("f.c"), FROB_NEW).unwrap();
        let mut seen = Vec::new();
        for (name, algorithm) in [("histogram", DiffAlgorithm::Histogram), ("patience", DiffAlgorithm::Patience), ("myers", DiffAlgorithm::Myers)] {
            run(&["config", "diff.algorithm", name]).unwrap();
            assert_eq!(configured_diff_algorithm(&host, &root), algorithm);
            let git = git_changed_lines(&run(&["diff", "-U0", "--no-color"]).unwrap());
            let ours = changed_lines(&compacted_ops(&line_diff_config_with(algorithm).diff_lines(FROB_OLD, FROB_NEW)));
            assert_eq!(ours, git, "{name}");
            seen.push(ours);
        }
        assert_ne!(seen[0], seen[2], "the fixture tells histogram from Myers");
        // The function the views use goes the same way (the process-wide choice is git's default in tests: changing it here would
        // change it under the tests running alongside).
        assert_eq!(changed_lines(&diff_ops(FROB_OLD, FROB_NEW)), seen[2]);
        // Not set at all: git's default.
        run(&["config", "--unset", "diff.algorithm"]).unwrap();
        assert_eq!(configured_diff_algorithm(&host, &root), DiffAlgorithm::Myers);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
