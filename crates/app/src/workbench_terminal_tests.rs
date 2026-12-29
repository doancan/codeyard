//! Tests for the terminal strip, launch menu, tab labels, overflow and accessible descriptions.

use super::*;

fn profile(name: &str, path: &str) -> Profile {
    Profile { name: name.into(), path: path.into(), args: None, env: Vec::new(), color: None }
}

#[test]
fn the_launch_menu_lists_profiles_then_the_other_shells() {
    let profiles = [profile("Work", "/bin/zsh"), profile("Plain", "/bin/sh")];
    let shells = ["/bin/bash".to_string(), "/bin/zsh".to_string(), "/opt/homebrew/bin/fish".to_string()];
    let (items, launches) = launch_menu_entries(&profiles, &shells, Some("Plain"));
    let labels: Vec<(&str, Option<bool>)> = items.iter().map(|i| (i.label.as_ref(), i.checked)).collect();
    assert_eq!(labels, [("Work", Some(false)), ("Plain", Some(true)), ("bash", None), ("fish", None)], "zsh already has a profile");
    assert_eq!(launches.len(), labels.len());
    assert_eq!(launches[2].shell.as_deref(), Some("/bin/bash"));
    assert_eq!(launches[0], launch_of(&profiles[0]));
}

#[test]
fn the_active_terminal_keeps_its_identity_when_the_list_is_reordered() {
    // (active, from, to) -> the index of the same terminal afterwards, checked against a real reorder.
    for len in 1..6 {
        for (from, to) in (0..len).flat_map(|f| (0..len).map(move |t| (f, t))) {
            for active in 0..len {
                let mut ids: Vec<usize> = (0..len).collect();
                let moved = ids.remove(from);
                ids.insert(to, moved);
                assert_eq!(ids[index_after_move(active, from, to)], active, "len {len}: {from}->{to}, active {active}");
            }
        }
    }
}

#[test]
fn the_strip_counts_the_tabs_out_of_sight() {
    // Three 100 px tabs from x = 8 with 2 px between them, in a strip 0..250 wide.
    let tabs = [(8., 108.), (110., 210.), (212., 312.)];
    assert_eq!(strip_overflow((0., 250.), 0., &tabs, 0.), StripOverflow { hidden: vec![2], more_right: true }, "the third is cut at the right");
    assert_eq!(strip_overflow((0., 400.), 0., &tabs, 0.), StripOverflow::default(), "all fit");
    // Scrolled to the end: the first is gone to the left, nothing is left at the right.
    assert_eq!(strip_overflow((0., 250.), -70., &tabs, 0.), StripOverflow { hidden: vec![0], more_right: false });
    // Partly in view still counts as out of sight: its dot may be in the part that is cut.
    assert_eq!(strip_overflow((0., 250.), -30., &tabs, 0.), StripOverflow { hidden: vec![0, 2], more_right: true });
    assert_eq!(strip_overflow((0., 250.), -120., &tabs, 0.), StripOverflow { hidden: vec![0, 1], more_right: false });
}

#[test]
fn a_tab_under_the_fade_is_out_of_sight() {
    let tabs = [(8., 108.), (110., 210.), (212., 312.)];
    // The second tab ends 30 px before the edge, inside the 40 px fade drawn while the third continues past it.
    assert_eq!(strip_overflow((0., 240.), 0., &tabs, 40.), StripOverflow { hidden: vec![1, 2], more_right: true });
    // Nothing continues past the edge: no fade, the last tab is in view.
    assert_eq!(strip_overflow((0., 320.), 0., &tabs, 40.), StripOverflow::default());
}

#[test]
fn revealing_a_tab_scrolls_it_clear_of_the_edges_and_the_fade() {
    // A strip 0..250 whose content can scroll 70 px; tabs as laid out unscrolled.
    let reveal = |offset, tab, fade| reveal_offset((0., 250.), offset, tab, fade, 70.);
    assert_eq!(reveal(0., (110., 210.), 24.), 0., "already in view, clear of the fade");
    assert_eq!(reveal(0., (212., 312.), 0.), -62., "the last tab: to the edge, no fade after it");
    assert_eq!(reveal(0., (150., 240.), 24.), -14., "out from under the fade");
    assert_eq!(reveal(-70., (8., 108.), 24.), 0., "back to the start, padding kept");
    assert_eq!(reveal(0., (300., 400.), 24.), -70., "never past the end");
}

#[test]
fn the_more_button_takes_the_most_urgent_dot_of_the_hidden_tabs() {
    use crate::terminal::{Activity, Finished};
    let row = |activity, unseen| TermRow { label: "zsh".into(), mark: None, icon: None, exited: false, activity, unseen, agent: None, cwd: None };
    let running = row(Activity::Running("make".into()), None);
    let done = row(Activity::Idle, Some(Finished::Succeeded));
    let failed = row(Activity::Failed(1), None);
    let failed_out_of_sight = row(Activity::Idle, Some(Finished::Failed));
    // An agent asking for the user is still the running command: waiting must not hide behind "running".
    let waiting = row(Activity::Running("claude".into()), Some(Finished::Attention));
    let idle = row(Activity::Idle, None);
    assert_eq!(most_urgent([&idle]), None);
    assert_eq!(most_urgent([&idle, &running]), Some(Urgency::Running));
    assert_eq!(most_urgent([&running, &done]), Some(Urgency::Done));
    assert_eq!(most_urgent([&done, &failed, &running]), Some(Urgency::Failed));
    assert_eq!(most_urgent([&failed_out_of_sight]), Some(Urgency::Failed));
    assert_eq!(most_urgent([&failed, &waiting, &done]), Some(Urgency::Waiting));
    assert_eq!(most_urgent(std::iter::empty::<&TermRow>()), None);
}

#[test]
fn the_overflow_menu_says_what_each_terminal_is_doing() {
    use crate::terminal::{Activity, Finished};
    let _en = crate::i18n::LangGuard::set("en");
    let row = |activity, unseen| TermRow { label: "claude".into(), mark: None, icon: None, exited: false, activity, unseen, agent: None, cwd: None };
    assert_eq!(row(Activity::Idle, None).menu_label(), "claude");
    assert_eq!(row(Activity::Running("claude".into()), Some(Finished::Attention)).menu_label(), "claude (asks for you)");
    assert_eq!(row(Activity::Failed(2), None).menu_label(), "claude (failed)");
    assert_eq!(row(Activity::Idle, Some(Finished::Succeeded)).menu_label(), "claude (finished)");
    assert_eq!(row(Activity::Running("make".into()), None).menu_label(), "claude (running)");
}

#[test]
fn a_long_profile_name_is_cut_for_the_menu() {
    assert_eq!(menu_name("zsh"), "zsh");
    let long = "x".repeat(100);
    let cut = menu_name(&long);
    assert_eq!(cut.chars().count(), MENU_NAME_MAX);
    assert!(cut.ends_with('…'));
}

#[test]
fn a_row_shows_what_its_terminal_is_doing() {
    use crate::terminal::{Activity, Finished};
    let row =
        |activity, unseen| TermRow { label: "zsh".into(), mark: None, icon: None, exited: false, activity, unseen, agent: None, cwd: Some("/srv/app".into()) };
    let p = theme::DARK;
    assert!(row(Activity::Idle, None).indicator(&p).is_none(), "nothing to say");
    assert!(row(Activity::Running("$ make".into()), None).indicator(&p).is_some());
    assert!(row(Activity::Idle, Some(Finished::Succeeded)).indicator(&p).is_some());
    assert!(row(Activity::Failed(2), None).indicator(&p).is_some());
    assert_eq!(
        row(Activity::Running("claude".into()), Some(Finished::Attention)).urgency(),
        Some(Urgency::Waiting),
        "an agent asking for the user shows the waiting dot, not the running one"
    );
    assert_eq!(row(Activity::Running("$ make".into()), None).accessible_description(), "zsh\n/srv/app\nRunning: $ make");
    assert_eq!(row(Activity::Failed(2), None).accessible_description(), "zsh\n/srv/app\nThe last command exited with code 2");
    let gone = TermRow { exited: true, ..row(Activity::Idle, None) };
    assert_eq!(gone.accessible_description(), "zsh\n/srv/app\nThe shell has exited", "a closed shell says so, not only by its colour");
}
