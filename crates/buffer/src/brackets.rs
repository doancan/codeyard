//! Bracket matching and bracket edits (part of `impl Buffer`; reads the private fields of `lib.rs`).

use super::*;

impl Buffer {
    /// Match of the bracket right before or on the cursor: (bracket, its match).
    /// At most 20,000 characters are scanned; no distinction is made for strings/comments.
    pub fn matching_bracket(&self, cursor: usize) -> Option<(usize, usize)> {
        const LIMIT: usize = 20_000;
        let n = self.len_chars();
        let candidates = [cursor.checked_sub(1), (cursor < n).then_some(cursor)];
        for at in candidates.into_iter().flatten() {
            let ch = self.rope.char(at);
            let (open, close, forward) = match ch {
                '(' => ('(', ')', true),
                '[' => ('[', ']', true),
                '{' => ('{', '}', true),
                ')' => ('(', ')', false),
                ']' => ('[', ']', false),
                '}' => ('{', '}', false),
                _ => continue,
            };
            let mut depth = 0usize;
            if forward {
                for (i, c) in self.rope.chars_at(at).enumerate().take(LIMIT) {
                    if c == open {
                        depth += 1;
                    } else if c == close {
                        depth -= 1;
                        if depth == 0 {
                            return Some((at, at + i));
                        }
                    }
                }
            } else {
                let mut it = self.rope.chars_at(at + 1);
                for i in 0..LIMIT.min(at + 1) {
                    let Some(c) = it.prev() else { break };
                    if c == close {
                        depth += 1;
                    } else if c == open {
                        depth -= 1;
                        if depth == 0 {
                            return Some((at, at - i));
                        }
                    }
                }
            }
            return None;
        }
        None
    }

    /// The bracket pair at `cursor`, ordered (opener, closer): if the cursor is adjacent to a bracket, that one; otherwise the
    /// nearest pair enclosing it.
    fn bracket_pair_around(&self, cursor: usize) -> Option<(usize, usize)> {
        let pair = self.matching_bracket(cursor).or_else(|| {
            // Enclosing opener: backwards, the first unbalanced opener.
            let mut depth = 0usize;
            let mut it = self.rope.chars_at(cursor);
            for i in 0..cursor.min(20_000) {
                let c = it.prev()?;
                match c {
                    ')' | ']' | '}' => depth += 1,
                    '(' | '[' | '{' if depth > 0 => depth -= 1,
                    '(' | '[' | '{' => return self.matching_bracket(cursor - i - 1 + 1).filter(|&(a, _)| a == cursor - i - 1),
                    _ => {}
                }
            }
            None
        })?;
        Some((pair.0.min(pair.1), pair.0.max(pair.1)))
    }

    /// Select the inside of the bracket pair surrounding the cursor (excluding the brackets). If the cursor is adjacent to a bracket,
    /// that one; otherwise the nearest pair enclosing it. `false` if no pair is found.
    pub fn select_to_bracket(&mut self) -> bool {
        let Some((a, b)) = self.bracket_pair_around(self.cursor()) else { return false };
        self.sels = vec![Sel { cursor: b, anchor: Some(a + 1), goal: None }];
        self.primary = 0;
        true
    }

    /// Delete the bracket pair around each cursor (see `bracket_pair_around`), keeping what is inside, as one undo step.
    /// `false` (and no edit) if no cursor has a pair.
    pub fn remove_brackets(&mut self) -> bool {
        let mut pairs: Vec<(usize, usize)> = self.sels.iter().filter_map(|s| self.bracket_pair_around(s.start())).collect();
        pairs.sort_unstable();
        pairs.dedup();
        let mut ends: Vec<usize> = pairs.iter().flat_map(|&(a, b)| [a, b]).collect();
        ends.sort_unstable();
        ends.dedup();
        if ends.is_empty() {
            return false;
        }
        self.apply_edits(ends.into_iter().map(|at| (at..at + 1, String::new())).collect());
        true
    }
}
