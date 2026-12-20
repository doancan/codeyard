//! Moving between folding regions: the next or previous region beside the one the caret is in, and the region around it.
//! Pure: regions in, a header line out.

/// Where to go from the caret's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldMove {
    /// The next region at the same depth as the innermost one holding the caret (beside it, inside the same parent).
    Next,
    /// The previous region at that depth.
    Previous,
    /// The header of the region holding the caret; on a header line, that region's parent's header.
    Parent,
}

/// The header line `step` leads to from `line`, `None` when there is none (no regions, no next one, top level).
/// `regions` are (header, last line), sorted by header with at most one region per header, as the editor keeps them.
pub fn target(regions: &[(usize, usize)], line: usize, step: FoldMove) -> Option<usize> {
    let parents = parents(regions);
    // Innermost region holding the line: regions only nest inside earlier ones, so the last one that holds it.
    let inner = regions.iter().rposition(|&(header, end)| header <= line && line <= end);
    match step {
        FoldMove::Parent => {
            let inner = inner?;
            if regions[inner].0 != line {
                return Some(regions[inner].0);
            }
            parents[inner].map(|p| regions[p].0)
        }
        FoldMove::Next | FoldMove::Previous => {
            let parent = inner.and_then(|i| parents[i]);
            let siblings = (0..regions.len()).filter(|&i| parents[i] == parent);
            if step == FoldMove::Next {
                siblings.map(|i| regions[i].0).find(|&header| header > line)
            } else {
                let from = inner.map_or(line, |i| regions[i].0);
                siblings.map(|i| regions[i].0).rfind(|&header| header < from)
            }
        }
    }
}

/// Each region's parent: the innermost earlier region that still holds its header.
fn parents(regions: &[(usize, usize)]) -> Vec<Option<usize>> {
    let mut open: Vec<usize> = Vec::new();
    let mut parents = Vec::with_capacity(regions.len());
    for (i, &(header, _)) in regions.iter().enumerate() {
        while open.last().is_some_and(|&o| regions[o].1 < header) {
            open.pop();
        }
        parents.push(open.last().copied());
        open.push(i);
    }
    parents
}

#[cfg(test)]
mod tests {
    use super::{FoldMove::*, target};

    /// fn a (0–7) holding two ifs (1–3, 4–6), fn b (8–10) holding one (9–10), and a lone region (12–13).
    const REGIONS: [(usize, usize); 6] = [(0, 7), (1, 3), (4, 6), (8, 10), (9, 10), (12, 13)];

    #[test]
    fn next_and_previous_stay_beside_the_region_at_the_caret() {
        assert_eq!(target(&REGIONS, 2, Next), Some(4), "from inside the first if: the second");
        assert_eq!(target(&REGIONS, 1, Next), Some(4), "from its header too");
        assert_eq!(target(&REGIONS, 5, Next), None, "the last if of fn a has none after it");
        assert_eq!(target(&REGIONS, 7, Next), Some(8), "from fn a's body: fn b");
        assert_eq!(target(&REGIONS, 11, Next), Some(12), "outside every region: the next top-level one");
        assert_eq!(target(&REGIONS, 13, Next), None);
        assert_eq!(target(&REGIONS, 5, Previous), Some(1));
        assert_eq!(target(&REGIONS, 2, Previous), None, "the first if has none before it");
        assert_eq!(target(&REGIONS, 10, Previous), None, "a region's only child");
        assert_eq!(target(&REGIONS, 8, Previous), Some(0));
        assert_eq!(target(&REGIONS, 11, Previous), Some(8), "outside every region: the previous top-level one");
    }

    #[test]
    fn parent_goes_to_the_header_then_outwards() {
        assert_eq!(target(&REGIONS, 2, Parent), Some(1), "inside a region: its header");
        assert_eq!(target(&REGIONS, 1, Parent), Some(0), "on a header: the region around it");
        assert_eq!(target(&REGIONS, 0, Parent), None, "a top-level header has no parent");
        assert_eq!(target(&REGIONS, 11, Parent), None, "outside every region");
        assert_eq!(target(&REGIONS, 10, Parent), Some(9), "the innermost of two regions ending on the same line");
    }

    #[test]
    fn no_regions_go_nowhere() {
        for step in [Next, Previous, Parent] {
            assert_eq!(target(&[], 0, step), None);
            assert_eq!(target(&[], usize::MAX, step), None);
        }
    }
}
