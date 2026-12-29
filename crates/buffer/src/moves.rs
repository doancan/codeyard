//! Moving and placing text at a given position (drag and drop; part of `impl Buffer`, accesses the private fields of `lib.rs`).

use super::*;

impl Buffer {
    /// Moves the text in `from` to `to` (both counted in the text as it is now) as one undo step; the moved text ends up
    /// selected. Nothing happens, and `false` comes back, if `to` is inside `from` or at one of its ends.
    pub fn move_text(&mut self, from: Range<usize>, to: usize) -> bool {
        let end = self.len_chars();
        let (from, to) = (from.start.min(end)..from.end.min(end), to.min(end));
        if from.is_empty() || (from.start..=from.end).contains(&to) {
            return false;
        }
        let text = self.text_range(from.clone());
        let start = if to < from.start { to } else { to - from.len() };
        let moved = Sel { cursor: start + from.len(), anchor: Some(start), goal: None };
        let mut parts = vec![(from.clone(), String::new()), (to..to, text)];
        parts.sort_by_key(|(range, _)| range.start);
        self.edit_parts(parts, Place::Custom(&|_, _| moved), false);
        true
    }

    /// Inserts `text` at `at` as one undo step, whatever is selected; the new text ends up selected.
    pub fn insert_selected(&mut self, at: usize, text: &str) {
        let at = at.min(self.len_chars());
        let text = if text.contains('\r') { unify_breaks(text) } else { text.to_string() };
        let len = text.chars().count();
        self.edit_parts(vec![(at..at, text)], Place::Custom(&|_, start| Sel { cursor: start + len, anchor: Some(start), goal: None }), false);
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)] // one selection
mod tests {
    use super::*;

    fn moved(text: &str, from: Range<usize>, to: usize) -> (Buffer, bool) {
        let mut b = Buffer::from_str(text);
        b.set_selections(std::slice::from_ref(&from));
        let done = b.move_text(from, to);
        (b, done)
    }

    #[test]
    fn text_moves_forward_and_back_and_stays_selected() {
        for (to, text, at) in [(11, "bir üç iki ", 7..11), (0, "iki bir üç ", 0..4)] {
            let (b, done) = moved("bir iki üç ", 4..8, to);
            assert!(done);
            assert_eq!(b.rope().to_string(), text);
            assert_eq!(b.selections(), [at], "to {to}");
        }
    }

    #[test]
    fn a_drop_on_the_text_itself_changes_nothing() {
        for to in 4..=8 {
            let (mut b, done) = moved("bir iki üç ", 4..8, to);
            assert!(!done, "to {to}");
            assert_eq!(b.rope().to_string(), "bir iki üç ");
            assert!(!b.undo(), "no undo step for a drop at {to}");
        }
        assert!(!moved("bir", 1..1, 3).1, "nothing is selected");
    }

    #[test]
    fn a_move_is_one_undo_step_that_brings_the_selection_back() {
        let (mut b, _) = moved("a👩‍👩‍👧b\nğ\n", 1..6, 8);
        assert_eq!(b.rope().to_string(), "ab\n👩‍👩‍👧ğ\n");
        assert!(b.undo());
        assert_eq!((b.rope().to_string().as_str(), b.selections()), ("a👩‍👩‍👧b\nğ\n", vec![1..6]));
        assert!(!b.undo());
        assert!(b.redo());
        assert_eq!((b.rope().to_string().as_str(), b.selections()), ("ab\n👩‍👩‍👧ğ\n", vec![3..8]));
    }

    #[test]
    fn whole_lines_move_across_lines() {
        let (b, _) = moved("bir\niki\nüç", 0..4, 10);
        assert_eq!(b.rope().to_string(), "iki\nüçbir\n");
    }

    #[test]
    fn other_cursors_end_with_the_move() {
        let mut b = Buffer::from_str("aa bb cc");
        b.set_selections(&[0..2, 3..5]);
        assert!(b.move_text(3..5, 8));
        assert_eq!((b.rope().to_string().as_str(), b.selections()), ("aa  ccbb", vec![6..8]));
        assert!(b.undo());
        assert_eq!(b.selections(), [0..2, 3..5]);
    }

    #[test]
    fn inserted_text_is_selected_and_replaces_nothing() {
        let mut b = Buffer::from_str("bir üç");
        b.set_selections(&[0..3]);
        b.insert_selected(4, "iki\r\n");
        assert_eq!((b.rope().to_string().as_str(), b.selections()), ("bir iki\nüç", vec![4..8]));
        assert!(b.undo());
        assert_eq!((b.rope().to_string().as_str(), b.selections()), ("bir üç", vec![0..3]));
    }
}
