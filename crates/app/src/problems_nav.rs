//! Problems: the next or the previous problem across files, in the order of the files' paths and then of the positions.
//! Pure: *Go to Next Problem in Files* (workbench_problems.rs) opens what it picks.

use std::collections::BTreeMap;

use crate::lsp::Diagnostic;

/// A place in a file: its path and (line, UTF-16 column), 0-based, as language servers count them.
pub type Place<'a> = (&'a str, (u32, u32));

/// The problem after `from` (`forward`) or before it, wrapping around at the ends; without `from` (no file in front) the
/// first or the last. Problems that start at one place count once, so each step moves.
pub fn step<'a>(problems: &'a BTreeMap<String, Vec<Diagnostic>>, from: Option<Place<'_>>, forward: bool) -> Option<Place<'a>> {
    let mut places: Vec<Place<'a>> = problems.iter().flat_map(|(path, list)| list.iter().map(move |d| (path.as_str(), d.start))).collect();
    places.sort_unstable();
    places.dedup();
    let (first, last) = (places.first().copied(), places.last().copied());
    match (from, forward) {
        (None, true) => first,
        (None, false) => last,
        (Some(from), true) => places.iter().copied().find(|&p| p > from).or(first),
        (Some(from), false) => places.iter().rev().copied().find(|&p| p < from).or(last),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::lsp::Diagnostic;

    fn at(line: u32, col: u32) -> Diagnostic {
        Diagnostic { start: (line, col), end: (line, col + 1), severity: 1, message: "m".into(), ..Default::default() }
    }

    /// `/p/a.rs` has problems on lines 2 and 8, `/p/b.rs` on line 0 (twice at one place), `/p/ç.rs` on line 4.
    fn problems() -> BTreeMap<String, Vec<Diagnostic>> {
        BTreeMap::from([
            ("/p/b.rs".to_string(), vec![at(0, 3), at(0, 3)]),
            ("/p/a.rs".to_string(), vec![at(8, 0), at(2, 5)]),
            ("/p/ç.rs".to_string(), vec![at(4, 1)]),
            ("/p/empty.rs".to_string(), Vec::new()),
        ])
    }

    #[test]
    fn forward_goes_to_the_next_problem_in_the_file_then_the_next_file() {
        let p = problems();
        assert_eq!(step(&p, Some(("/p/a.rs", (0, 0))), true), Some(("/p/a.rs", (2, 5))));
        assert_eq!(step(&p, Some(("/p/a.rs", (2, 5))), true), Some(("/p/a.rs", (8, 0))), "the problem under the caret is passed");
        assert_eq!(step(&p, Some(("/p/a.rs", (9, 0))), true), Some(("/p/b.rs", (0, 3))));
        assert_eq!(step(&p, Some(("/p/b.rs", (0, 3))), true), Some(("/p/ç.rs", (4, 1))), "two problems at one place count once");
    }

    #[test]
    fn backward_goes_to_the_previous_problem_then_the_previous_file() {
        let p = problems();
        assert_eq!(step(&p, Some(("/p/b.rs", (0, 0))), false), Some(("/p/a.rs", (8, 0))));
        assert_eq!(step(&p, Some(("/p/a.rs", (8, 0))), false), Some(("/p/a.rs", (2, 5))));
    }

    #[test]
    fn the_ends_wrap_around() {
        let p = problems();
        assert_eq!(step(&p, Some(("/p/ç.rs", (4, 1))), true), Some(("/p/a.rs", (2, 5))));
        assert_eq!(step(&p, Some(("/p/a.rs", (2, 5))), false), Some(("/p/ç.rs", (4, 1))));
    }

    #[test]
    fn a_file_without_problems_starts_where_it_sorts() {
        let p = problems();
        assert_eq!(step(&p, Some(("/p/c.rs", (100, 0))), true), Some(("/p/ç.rs", (4, 1))));
        assert_eq!(step(&p, Some(("/p/c.rs", (0, 0))), false), Some(("/p/b.rs", (0, 3))));
    }

    #[test]
    fn without_a_file_in_front_the_first_or_the_last() {
        let p = problems();
        assert_eq!(step(&p, None, true), Some(("/p/a.rs", (2, 5))));
        assert_eq!(step(&p, None, false), Some(("/p/ç.rs", (4, 1))));
    }

    #[test]
    fn nothing_to_go_to_without_problems() {
        let p = BTreeMap::from([("/p/a.rs".to_string(), Vec::new())]);
        assert_eq!(step(&p, Some(("/p/a.rs", (0, 0))), true), None);
        assert_eq!(step(&BTreeMap::new(), None, false), None);
    }

    #[test]
    fn a_lone_problem_is_found_again_from_itself() {
        let p = BTreeMap::from([("/p/a.rs".to_string(), vec![at(3, 0)])]);
        assert_eq!(step(&p, Some(("/p/a.rs", (3, 0))), true), Some(("/p/a.rs", (3, 0))));
        assert_eq!(step(&p, Some(("/p/a.rs", (3, 0))), false), Some(("/p/a.rs", (3, 0))));
    }
}
