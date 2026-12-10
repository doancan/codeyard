//! Which lines of the graph belong to commits that are not pulled yet. A line is drawn faint only when nothing but such commits
//! leads into it, so the history that is really here reads as one unbroken, full-strength line wherever it runs.

use super::*;

fn c(hash: &str, parents: &[&str]) -> GraphCommit {
    GraphCommit { hash: hash.into(), short: hash.into(), parents: parents.iter().map(|p| p.to_string()).collect(), subject: hash.into(), ..Default::default() }
}

/// Not pulled yet.
fn inc(hash: &str, parents: &[&str]) -> GraphCommit {
    GraphCommit { incoming: true, ..c(hash, parents) }
}

fn head(hash: &str, parents: &[&str]) -> GraphCommit {
    GraphCommit { refs: vec![RefLabel { name: "main".into(), kind: RefKind::Head }], ..c(hash, parents) }
}

fn lane_at(lanes: &[Lane], col: usize) -> Lane {
    *lanes.iter().find(|l| l.col == col).unwrap_or_else(|| panic!("no lane in column {col}: {lanes:?}"))
}

#[test]
fn a_history_with_nothing_to_pull_has_no_faint_line() {
    let rows = layout(&[c("m", &["b", "f"]), c("b", &["a"]), c("f", &["a"]), c("a", &[])]);
    for r in &rows {
        assert!(!r.incoming && !r.above_incoming, "{r:?}");
        assert!(r.pass.iter().chain(&r.merge_in).chain(&r.fork_out).all(|l| !l.incoming), "{r:?}");
    }
}

#[test]
fn local_history_stays_full_where_it_passes_commits_that_are_not_pulled_yet() {
    // In date order the upstream's new commits sit between the local ones:
    //   i3        (not pulled)
    //   | feat    (local branch, its own lane)
    //   i2 |      (not pulled)
    //   i1 |      (not pulled)
    //   h  |      (HEAD)
    //   x--'
    let rows = layout(&[inc("i3", &["i2"]), c("feat", &["x"]), inc("i2", &["i1"]), inc("i1", &["h"]), head("h", &["x"]), c("x", &[])]);
    let (incoming_col, feat_col) = (rows[0].col, rows[1].col);
    assert_ne!(incoming_col, feat_col);
    // The local branch's row: the line of the commits to pull passes it faint, the branch itself is full.
    assert!(lane_at(&rows[1].pass, incoming_col).incoming, "the line between i3 and i2 belongs to them");
    assert!(!rows[1].incoming && rows[1].below.is_some());
    // The rows of the commits to pull: they are faint, the local branch passing them is not.
    for r in &rows[2..4] {
        assert!(r.incoming && r.above_incoming, "{r:?}");
        assert!(!lane_at(&r.pass, feat_col).incoming, "the local branch is not chopped where it passes {r:?}");
    }
    // HEAD: the line coming down from the last commit to pull is faint, HEAD and everything below it is full.
    let h = &rows[4];
    assert!(h.above_incoming, "the line from i1 into HEAD is i1's");
    assert!(!h.incoming, "HEAD is here");
    assert!(!lane_at(&h.pass, feat_col).incoming);
    let x = &rows[5];
    assert!(!x.incoming && !x.above_incoming);
    assert!(x.merge_in.iter().all(|l| !l.incoming), "{x:?}");
}

#[test]
fn the_checked_out_line_is_the_accent_color_from_head_on_even_when_behind() {
    let tip = GraphCommit { refs: vec![RefLabel { name: "origin/main".into(), kind: RefKind::Remote }], ..inc("i", &["h"]) };
    let rows = layout(&[tip, head("h", &["a"]), c("a", &[])]);
    assert_ne!(rows[0].color, HEAD_COLOR, "the upstream's line has its branch color");
    assert_eq!(rows[1].above, Some(rows[0].color), "and keeps it down to HEAD");
    assert_eq!((rows[1].color, rows[1].below), (HEAD_COLOR, Some(HEAD_COLOR)));
    assert_eq!(rows[2].color, HEAD_COLOR);
}

#[test]
fn two_commits_to_pull_meeting_in_a_local_one_curve_in_faint() {
    let rows = layout(&[inc("a", &["base"]), inc("b", &["base"]), head("base", &[])]);
    let base = &rows[2];
    assert!(base.above_incoming && !base.incoming);
    assert!(!base.merge_in.is_empty() && base.merge_in.iter().all(|l| l.incoming), "{base:?}");
}

#[test]
fn a_local_merge_that_needs_a_line_a_commit_to_pull_started_makes_the_rest_of_it_full() {
    //   i       (not pulled, parent p)
    //   | m     (local merge of q and p: reuses i's line to p)
    //   | q
    //   p
    let rows = layout(&[inc("i", &["p"]), head("m", &["q", "p"]), c("q", &["p"]), c("p", &[])]);
    let shared = rows[0].col;
    assert!(rows[0].incoming && rows[0].below.is_some());
    let m = &rows[1];
    assert!(!m.incoming);
    assert!(m.fork_out.iter().all(|l| !l.incoming), "the merge's own curve is full: {m:?}");
    assert!(!lane_at(&m.pass, shared).incoming, "from the merge on, a local commit needs the line too");
    assert!(!lane_at(&rows[2].pass, shared).incoming);
    let p = &rows[3];
    assert!(!p.above_incoming && p.merge_in.iter().all(|l| !l.incoming), "{p:?}");
}

#[test]
fn a_merge_that_is_not_pulled_yet_draws_its_own_curves_faint() {
    let rows = layout(&[inc("m", &["a", "b"]), head("a", &["r"]), c("b", &["r"]), c("r", &[])]);
    assert!(rows[0].incoming);
    assert!(!rows[0].fork_out.is_empty() && rows[0].fork_out.iter().all(|l| l.incoming));
}

#[test]
fn capping_the_lanes_keeps_which_ones_are_faint() {
    let commits: Vec<GraphCommit> =
        (0..6).map(|i| if i % 2 == 0 { inc(&format!("t{i}"), &["root"]) } else { c(&format!("t{i}"), &["root"]) }).chain([c("root", &[])]).collect();
    let mut rows = layout(&commits);
    let before: Vec<Vec<bool>> = rows.iter().map(|r| r.pass.iter().map(|l| l.incoming).collect()).collect();
    cap_lanes(&mut rows, 2);
    let after: Vec<Vec<bool>> = rows.iter().map(|r| r.pass.iter().map(|l| l.incoming).collect()).collect();
    assert_eq!(before, after);
}

#[test]
fn text_of_commits_not_pulled_yet_is_faint_but_readable_in_every_theme() {
    for theme in theme::themes::builtin() {
        let p = theme.palette;
        let faint = incoming_text(&p);
        for bg in [p.surface, p.surface_hover, p.surface_active] {
            let ratio = theme::themes::contrast(faint, bg);
            assert!(ratio >= INCOMING_TEXT_CONTRAST - 0.01, "{}: {ratio:.2} on {bg:06x}", theme.name);
        }
        // It never stands out more than ordinary text. (In a low-contrast theme such as Solarized the text itself sits near AA,
        // so there is no room to fade it further; the lines and the hollow node still say "not pulled yet".)
        assert!(theme::themes::contrast(faint, p.surface) <= theme::themes::contrast(p.text, p.surface) + 0.01, "{}: it recedes", theme.name);
    }
    let p = theme::DARK;
    assert!(theme::themes::contrast(incoming_text(&p), p.surface) < theme::themes::contrast(p.text, p.surface), "the default dark theme fades it");
    let p = theme::LIGHT;
    assert!(theme::themes::contrast(incoming_text(&p), p.surface) < theme::themes::contrast(p.text, p.surface), "the default light theme fades it");
}

#[test]
fn labels_of_commits_not_pulled_yet_recede_and_keep_aa_text_in_every_theme() {
    for theme in theme::themes::builtin() {
        let p = theme.palette;
        for n in 0..=HEAD_COLOR {
            let (fg, bg) = ref_chip_colors(RefKind::Remote, incoming_lane(lane_color(&p, n), &p), &p);
            let ratio = theme::themes::contrast(fg, bg);
            assert!(ratio >= 4.5, "{} lane {n}: {ratio:.2}", theme.name);
        }
    }
}
