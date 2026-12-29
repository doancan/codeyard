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
    // The bell and the green dot of a terminal out of sight are said too, once.
    let asks = |agent| TermRow { agent, ..row(Activity::Running("claude".into()), Some(Finished::Attention)) }.accessible_description();
    assert_eq!(asks(None), "zsh\n/srv/app\nWaiting for you\nRunning: claude");
    let need = crate::terminal_status::Need::Permission;
    assert_eq!(asks(Some(AgentState::Waiting(need))), "zsh\n/srv/app\nWaiting for your permission\nRunning: claude");
    assert_eq!(row(Activity::Idle, Some(Finished::Succeeded)).accessible_description(), "zsh\n/srv/app\nDone");
    let failed = |activity| row(activity, Some(Finished::Failed)).accessible_description();
    assert_eq!(failed(Activity::Idle), "zsh\n/srv/app\nFailed", "the red dot stays after a later success");
    assert_eq!(failed(Activity::Failed(2)), "zsh\n/srv/app\nThe last command exited with code 2", "said once");
    let gone = TermRow { exited: true, ..row(Activity::Idle, None) };
    assert_eq!(gone.accessible_description(), "zsh\n/srv/app\nThe shell has exited", "a closed shell says so, not only by its colour");
}

/// Hovers the element drawn as `selector` until its tooltip shows; whether it says `text`.
fn hovered_says(cx: &mut gpui::VisualTestContext, selector: &'static str, text: &'static str) -> bool {
    let at = cx.debug_bounds(selector).expect(selector).center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.tooltip_shown() && cx.debug_bounds(text).is_some()
}

/// Two terminals without a shell, "api" and "web", in the panel.
fn two_terminals(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> [Entity<TerminalView>; 2] {
    let terms = wb.update_in(cx, |wb, window, cx| {
        let terms = ["api", "web"].map(|name| cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), name.into(), cx)));
        for term in &terms {
            wb.adopt_terminal(term, window, cx);
            wb.terminals.push(term.clone());
        }
        wb.active_terminal = 1;
        wb.chrome.bottom = Bottom::Terminal;
        wb.chrome.panel_open = true;
        cx.notify();
        terms
    });
    cx.run_until_parked();
    terms
}

const STATES: [&[u8]; 4] =
    [b"\x1b]7501;state=working\x1b\\", b"\x1b]7501;state=blocked:kind=question\x1b\\", b"\x1b]7501;state=error\x1b\\", b"\x1b]7501;state=idle\x1b\\"];

/// The dot and the bell come and go in a place of their own, and the tooltip has the whole name and the state in words.
#[gpui::test]
fn what_a_terminal_says_moves_no_tab(cx: &mut gpui::TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let [term, _] = two_terminals(&wb, cx);
    let tabs = |cx: &mut gpui::VisualTestContext| ["term-tab-0", "term-tab-1"].map(|tab| cx.debug_bounds(tab).expect(tab));
    let quiet = tabs(cx);
    for state in STATES {
        term.update(cx, |t, cx| t.feed_and_report_for_test(state, cx));
        cx.run_until_parked();
        assert_eq!(tabs(cx), quiet, "{:?}", String::from_utf8_lossy(state));
    }
    term.update(cx, |t, cx| t.feed_and_report_for_test(STATES[1], cx));
    cx.run_until_parked();
    assert!(hovered_says(cx, "term-tab-0", "tooltip:api\nHas a question for you"));
}

/// A tab in the editor area says it too, in the group it is in, whether it is in front or not.
#[gpui::test]
fn a_terminal_tab_of_the_editor_area_shows_what_its_agent_does(cx: &mut gpui::TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let [term, _] = two_terminals(&wb, cx);
    for ix in [0, 0] {
        wb.update_in(cx, |wb, window, cx| {
            wb.active_terminal = ix;
            wb.move_terminal_into_editor(window, cx);
        });
        cx.run_until_parked();
    }
    let group = wb.read_with(cx, |wb, _| wb.tabs.layout.focused());
    let tabs: [&'static str; 2] = [0, 1].map(|ix| &*format!("tab-terminal-{group}-{ix}").leak());
    let place = |cx: &mut gpui::VisualTestContext| tabs.map(|tab| cx.debug_bounds(tab).expect(tab));
    let quiet = place(cx);
    for state in STATES {
        term.update(cx, |t, cx| t.feed_and_report_for_test(state, cx));
        cx.run_until_parked();
        assert_eq!(place(cx), quiet);
    }
    // The failure among them was not seen: the dot stays red while the agent works again, and the words say why.
    for (state, tip) in [(STATES[0], "tooltip:api\nFailed\nWorking"), (STATES[1], "tooltip:api\nHas a question for you")] {
        term.update(cx, |t, cx| t.feed_and_report_for_test(state, cx));
        cx.run_until_parked();
        assert!(hovered_says(cx, tabs[0], tip), "{tip}");
        cx.simulate_mouse_move(gpui::point(gpui::px(1.), gpui::px(1.)), None, gpui::Modifiers::default());
        cx.run_until_parked();
    }
}

/// A name too long for its tab ends in an ellipsis: the box of a tab is as wide as its content up to a maximum.
#[gpui::test]
fn a_long_name_ends_in_an_ellipsis(cx: &mut gpui::TestAppContext) {
    struct Tabs(Vec<gpui::TextLayout>);
    impl Render for Tabs {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let names = ["Fix the login page that never ends", "api"].map(gpui::StyledText::new);
            self.0 = names.iter().map(|name| name.layout().clone()).collect();
            let tab = |name| {
                let tab = div().flex().flex_none().items_center().h(px(TAB_H)).min_w(px(TAB_MIN_W)).max_w(px(TAB_MAX_W));
                tab.child(div().size(px(20.)).flex_none()).child(tab_label(name)).child(div().size(px(40.)).flex_none())
            };
            div().size_full().flex().overflow_hidden().text_size(px(12.)).children(names.map(tab))
        }
    }
    let (tabs, cx) = cx.add_window_view(|_, _| Tabs(Vec::new()));
    cx.run_until_parked();
    tabs.read_with(cx, |tabs, _| {
        let long = &tabs.0[0];
        assert!(long.text().starts_with("Fix the") && long.text().ends_with('…'), "{:?}", long.text());
        let end = long.position_for_index(long.len()).expect("the end of the name").x;
        assert!(end <= long.bounds().right(), "{:?} ends at {end:?}, outside {:?}", long.text(), long.bounds());
        assert_eq!(tabs.0[1].text(), "api");
    });
}

#[gpui::test]
fn the_first_terminal_opens_maximized_and_later_ones_keep_the_size(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
    assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_max), "the window's first terminal fills the editor area");
    wb.update_in(cx, |wb, window, cx| wb.toggle_maximized_panel(window, cx));
    assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_max));
    wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
    assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_max), "a second terminal does not maximize again");
}

#[gpui::test]
fn the_setting_turns_it_off(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().panel_first_terminal_maximized = false);
    wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
    assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_max));
}
