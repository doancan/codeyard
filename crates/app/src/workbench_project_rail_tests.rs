use super::project_folders::Folders;
use super::rail_view::{Drawn, RAIL_W, RightSlot, clock, right_slot, row_glyph, shown_lines, stripe_color, tooltip_text};
use super::*;
use crate::picker::{Pick, PickerEvent};
use crate::workbench::rail_notify::Mute;
use gpui::{TestAppContext, VisualTestContext};

fn open_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Workbench> {
    cx.update(|app| {
        app.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx)))
            .expect("a window")
    })
}

/// Two projects: the rail lists both in every window, a terminal that asks for the person marks its project and is the one
/// shown on the way there, and hiding the rail hides it everywhere.
#[gpui::test]
fn the_rail_lists_every_project_and_walks_to_the_one_that_needs_you(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Claude needs your permission\x07", cx));
    cx.run_until_parked();
    let second_id = second.window_id();
    first
        .update(cx, |wb, window, cx| {
            let projects = wb.rail_projects(window, cx);
            assert_eq!(projects.len(), 2, "both windows are listed");
            let other = projects.iter().find(|p| p.id == second_id).expect("the other window is read");
            assert_eq!(other.status, Status::Attention);
            assert_eq!(other.urgent_tab, Some(0));
            assert_eq!(projects[0].id, window.window_handle().window_id(), "in the order they were opened");
        })
        .unwrap();
    // Closed until the title bar's right toggle (or Cmd+Alt+B) opens it, then drawn at the right.
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-rail").is_none());
    first.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    let rail = visual.debug_bounds("project-rail").expect("the list is drawn once opened");
    assert_eq!(rail.size.width, px(RAIL_W));
    first
        .update(cx, |wb, window, cx| {
            wb.chrome.sidebar_w = 333.;
            wb.next_project_needing_me(&NextProjectNeedingMe, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(second_id), "the project that waits is in front");
    assert!(second.read_with(cx, |wb, _| wb.chrome.panel_open).unwrap(), "with its terminals on screen");
    let (w1, w2) = (first.read_with(cx, |wb, _| wb.chrome.sidebar_w).unwrap(), second.read_with(cx, |wb, _| wb.chrome.sidebar_w).unwrap());
    assert_eq!((w1, w2), (333., 333.), "the project shown takes the layout of the one left");
    first
        .update(cx, |wb, window, cx| {
            let p = *palette(cx);
            wb.toggle_project_rail(&ToggleProjectRail, window, cx);
            assert!(wb.project_rail(window, &p, cx).is_none(), "closed again");
        })
        .unwrap();
}

/// Two projects, the first one shown and looked at once; then the second one's agent asks for the person, out of sight,
/// after printing `screen`. Returns the windows and the second project as the rail reads it.
fn a_call_out_of_sight(cx: &mut TestAppContext, notifications: bool, screen: &str) -> (gpui::WindowHandle<Workbench>, Project) {
    crate::qa_workbench_tests::globals(cx);
    cx.update(|cx| cx.global_mut::<crate::settings::Settings>().terminal_notifications = notifications);
    let (first, second) = (open_window(cx), open_window(cx));
    second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    cx.update(|cx| set_shown(first.window_id(), cx));
    first.update(cx, |wb, window, cx| wb.rail_review(window, cx)).unwrap();
    let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    let bytes = format!("{screen}\r\n\x1b]9;Claude needs your permission\x07");
    term.update(cx, |t, cx| t.feed_and_report_for_test(bytes.as_bytes(), cx));
    // The call is said at once, not at the next tick.
    cx.run_until_parked();
    let id = second.window_id();
    let other = first.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == id)).unwrap().expect("read");
    (first, other)
}

#[gpui::test]
fn a_call_out_of_sight_keeps_the_programs_words_for_the_banner_and_says_so_at_once(cx: &mut TestAppContext) {
    let (first, other) = a_call_out_of_sight(cx, true, "export TOKEN=hunter2");
    assert_eq!(other.status, Status::Attention);
    assert_eq!(other.osc_message.as_deref(), Some("Claude needs your permission"), "the banner's body: what the program said");
    assert!(!other.osc_message.as_deref().unwrap_or_default().contains("hunter2"), "never the terminal's text");
    let notice = first.read_with(cx, |wb, _| wb.notice_text()).unwrap().unwrap_or_default();
    assert!(notice.contains(&tf("{} needs you", &[&other.name])), "{notice:?}");
}

#[gpui::test]
fn with_terminal_notifications_off_a_call_still_flags_the_project_but_says_nothing(cx: &mut TestAppContext) {
    let (first, other) = a_call_out_of_sight(cx, false, "");
    assert_eq!(other.status, Status::Attention, "the flag shows whatever the setting says");
    let notice = first.read_with(cx, |wb, _| wb.notice_text()).unwrap().unwrap_or_default();
    assert!(!notice.contains(&tf("{} needs you", &[&other.name])), "{notice:?}");
}

fn project(id: u64, host: Option<&str>, status: Status) -> Project {
    Project {
        id: gpui::WindowId::from(id),
        name: format!("p{id}"),
        host: host.map(str::to_string),
        branch: None,
        changes: 0,
        status,
        elapsed: None,
        osc_message: None,
        mute: Mute::Default,
        twin: None,
        folder: None,
        key: None,
        urgent_tab: None,
        limit: None,
        link: None,
    }
}

#[test]
fn every_status_has_its_palette_role() {
    let p = theme::DARK;
    let cases = [
        (Status::Idle, None, p.text_muted),
        (Status::Running, None, p.info),
        (Status::Attention, None, p.warning),
        (Status::Limit, None, p.warning),
        (Status::Failed, None, p.danger),
        (Status::Done, None, p.success),
        (Status::Idle, Some(Link::Connecting), p.text_muted),
        (Status::Failed, Some(Link::Lost("gone".into())), p.danger),
    ];
    for (status, link, color) in cases {
        assert_eq!(stripe_color(status, link.as_ref(), &p), color, "{status:?} {link:?}");
    }
    // The link, while it is not up, says more than the terminals of a project that cannot be reached.
    assert_eq!(stripe_color(Status::Running, Some(&Link::Connecting), &p), p.text_muted);
}

/// A running project shows the still `loader` icon, never a spinner: an animation would redraw the window at every frame for
/// as long as an agent works, and the blue stripe already says it runs. `row_glyph` names an icon, so nothing can animate.
#[test]
fn a_running_project_has_a_still_glyph() {
    assert_eq!(row_glyph(Status::Running, None), Some("loader"));
    assert_eq!(row_glyph(Status::Idle, Some(&Link::Connecting)), Some("loader"));
    assert_eq!(row_glyph(Status::Failed, Some(&Link::Lost("x".into()))), Some("plug"));
    assert_eq!(row_glyph(Status::Attention, None), Some("bell"));
    assert_eq!(row_glyph(Status::Idle, None), None);
}

/// The same folder name twice in a group: the branch tells them apart when the branches differ, else the parent folder.
#[test]
fn twins_show_the_branch_when_branches_differ() {
    let twin = |id, path: &str, branch: Option<&str>| Project {
        name: "api".into(),
        key: Some((None, path.into())),
        branch: branch.map(str::to_string),
        ..project(id, None, Status::Idle)
    };
    let mut list = vec![twin(1, "/w/shop/api", Some("main")), twin(2, "/w/blog/api", Some("fix-login")), project(3, None, Status::Idle)];
    mark_twins(&mut list);
    assert_eq!(list[0].twin.as_deref(), Some("main"));
    assert_eq!(list[1].twin.as_deref(), Some("fix-login"));
    assert_eq!(list[2].twin, None, "a name of its own needs nothing beside it");
    assert_eq!(right_slot(&list[1], false), RightSlot::Twin("fix-login".into()));
    let mut list = vec![twin(1, "/w/shop/api", Some("main")), twin(2, "/w/blog/api", Some("main"))];
    mark_twins(&mut list);
    assert_eq!((list[0].twin.as_deref(), list[1].twin.as_deref()), (Some("shop"), Some("blog")), "the same branch: the parent folder");
    // The same name on another host is in another group: no twin.
    let mut list = vec![twin(1, "/w/shop/api", None), Project { host: Some("box".into()), ..twin(2, "/w/blog/api", None) }];
    mark_twins(&mut list);
    assert_eq!((list[0].twin.as_deref(), list[1].twin.as_deref()), (None, None));
}

#[test]
fn the_close_button_wins_the_right_slot_on_hover() {
    let busy = Project { elapsed: Some(Duration::from_secs(75)), mute: Mute::Off, twin: Some("main".into()), ..project(1, None, Status::Running) };
    assert_eq!(right_slot(&busy, true), RightSlot::Close);
    assert_eq!(right_slot(&busy, false), RightSlot::Muted, "then the muted bell");
    let unmuted = Project { mute: Mute::Default, ..busy };
    assert_eq!(right_slot(&unmuted, false), RightSlot::Elapsed(Duration::from_secs(75)), "then the elapsed time");
    assert_eq!(right_slot(&project(2, None, Status::Idle), false), RightSlot::None);
}

#[test]
fn elapsed_shows_for_running_and_waiting_only() {
    let with = |status| Project { elapsed: Some(Duration::from_secs(192)), twin: Some("main".into()), ..project(1, None, status) };
    for status in [Status::Running, Status::Attention] {
        assert_eq!(right_slot(&with(status), false), RightSlot::Elapsed(Duration::from_secs(192)), "{status:?}");
    }
    for status in [Status::Idle, Status::Done, Status::Failed, Status::Limit] {
        assert_eq!(right_slot(&with(status), false), RightSlot::Twin("main".into()), "{status:?}");
    }
    assert_eq!(clock(Duration::from_secs(192)), "3:12");
    assert_eq!(clock(Duration::from_secs(5)), "0:05");
    assert_eq!(clock(Duration::from_secs(3 * 3600 + 62)), "3:01:02");
}

/// The tooltip, in its order: name, status and time, branch and changes, path and host, what the program said (never the
/// terminal's text), the notification state, a shortcut.
#[test]
fn the_tooltip_says_the_rest_in_order() {
    let p = Project {
        branch: Some("main".into()),
        changes: 3,
        elapsed: Some(Duration::from_secs(192)),
        osc_message: Some("Claude needs your permission".into()),
        key: Some((Some("box".into()), "/srv/api".into())),
        ..project(1, Some("box"), Status::Attention)
    };
    let tip = tooltip_text(&p, "Notifications: always", Some("⌥⌘A: next project that needs you"));
    let lines: Vec<&str> = tip.lines().collect();
    assert_eq!(
        lines,
        [
            "p1",
            &*format!("{} · 3:12", Status::Attention.label()),
            &*format!("main · {}", tf("{} changes", &[&3])),
            "/srv/api · box",
            "Claude needs your permission",
            "Notifications: always",
            "⌥⌘A: next project that needs you",
        ]
    );
    let lost = Project { link: Some(Link::Lost("timeout".into())), ..project(2, Some("box"), Status::Failed) };
    assert_eq!(tooltip_text(&lost, "n", None).lines().nth(1), Some(&*tf("Not connected: {}", &[&"timeout"])));
}

#[test]
fn the_rail_lists_this_computer_first_then_hosts_in_opening_order_and_never_moves_a_waiting_project() {
    let list = ordered(
        vec![
            project(5, Some("prod"), Status::Idle),
            project(2, Some("dev"), Status::Attention),
            project(4, None, Status::Idle),
            project(1, None, Status::Running),
            project(3, Some("prod"), Status::Idle),
        ],
        &Folders::default(),
    );
    let ids: Vec<gpui::WindowId> = list.iter().map(|p| p.id).collect();
    assert_eq!(ids, [1, 4, 2, 3, 5].map(gpui::WindowId::from));
}

#[test]
fn stepping_wraps_and_the_urgent_step_skips_to_a_project_that_needs_you() {
    let list = ordered(vec![project(1, None, Status::Idle), project(2, None, Status::Limit), project(3, None, Status::Idle)], &Folders::default());
    let id = |n| gpui::WindowId::from(n);
    assert_eq!(step_from(&list, id(3), 1, false), Some(id(1)));
    assert_eq!(step_from(&list, id(1), -1, false), Some(id(3)));
    assert_eq!(step_from(&list, id(3), 1, true), Some(id(2)));
    assert_eq!(step_from(&list, id(2), 1, true), None, "only itself needs you");
}

#[test]
fn go_to_project_offers_the_most_recent_first_then_the_list() {
    let list = ordered(vec![project(1, None, Status::Idle), project(2, None, Status::Idle), project(3, Some("box"), Status::Idle)], &Folders::default());
    let id = |n| gpui::WindowId::from(n);
    assert_eq!(by_recency(&list, &[id(3), id(1)]), vec![2, 0, 1]);
    assert_eq!(by_recency(&list, &[id(9)]), vec![0, 1, 2], "a closed project is skipped");
    assert_eq!(by_recency(&list, &[]), vec![0, 1, 2]);
}

/// The Welcome page asks for the last projects while its own window draws: reading that window again panicked at every
/// start once two projects had been open (an SSH folder and another one), and Codeyard no longer opened.
#[gpui::test]
fn the_last_projects_are_read_from_inside_their_own_window(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    // A second window, so the walk over the windows reads another one as well as skipping its own.
    let (first, _second) = (open_window(cx), open_window(cx));
    let last = r#"[["mess-d","/home/kmadmin/mess"],["messd-03","/home/kmadmin/mess"]]"#;
    first.update(cx, |wb, _, _| wb.persist.state.as_ref().expect("state").set(LAST_KEY, last).expect("saved")).unwrap();
    let keys = first.update(cx, |wb, _, cx| wb.last_projects(cx)).unwrap();
    assert_eq!(keys.len(), 2, "nothing of the saved set is open yet");
}

/// The same folder on two SSH hosts (`mess-d` and `messd-03`): while their links are down they are still those projects,
/// so the set kept for the next start keeps both with their hosts, not one folder of this computer.
#[gpui::test]
fn ssh_projects_whose_link_dropped_are_kept_with_their_hosts(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-lost-link"));
    let (first, second) = (open_window(cx), open_window(cx));
    let projects = [(first, "mess-d"), (second, "messd-03")];
    for (w, alias) in projects {
        let dir = dir.clone();
        w.update(cx, |wb, window, cx| {
            wb.remote.pending_path = Some(dir);
            wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), alias.into(), window, cx);
        })
        .unwrap();
    }
    cx.run_until_parked();
    let saved = |cx: &mut TestAppContext| {
        cx.update(remember_open_projects);
        first.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(LAST_KEY))).unwrap()
    };
    let both = serde_json::to_string(&[(Some("mess-d"), &dir), (Some("messd-03"), &dir)]).unwrap();
    assert_eq!(saved(cx).as_deref(), Some(both.as_str()));
    for (w, alias) in projects {
        w.update(cx, |wb, _, cx| {
            wb.remote.conn = Conn::Failed { alias: alias.into(), message: "Connection lost".into() };
            assert_eq!(wb.workspace_key(cx), Some((Some(alias.to_string()), dir.clone())), "still the project on {alias}");
        })
        .unwrap();
    }
    assert_eq!(saved(cx).as_deref(), Some(both.as_str()), "both stay to be reopened on their hosts");
}

/// Connected to an SSH host with a folder open, the person connects to that host again (the rail's *Connect to SSH Host…*)
/// and picks another folder there: it opens as a project of its own next to the first, which keeps its folder.
#[gpui::test]
fn another_folder_on_the_same_host_opens_as_a_project_of_its_own(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let alias = "codeyard-test-nohost";
    let (one, two) =
        (ui::local_path(&crate::qa_workbench_tests::fresh("rail-same-host-one")), ui::local_path(&crate::qa_workbench_tests::fresh("rail-same-host-two")));
    let first = open_window(cx);
    let path = one.clone();
    first
        .update(cx, |wb, window, cx| {
            wb.remote.pending_path = Some(path);
            wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), alias.into(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let path = two.clone();
    first
        .update(cx, |wb, window, cx| {
            wb.pick_switch(super::projects::SwitchChoice::Connect(alias.into()), window, cx);
            let picker = wb.overlay.as_ref().expect("the folder picker").picker.clone();
            picker.update(cx, |p, cx| p.set_query(path, cx));
            wb.on_folder_event(&crate::picker::PickerEvent::Confirm(crate::picker::Pick::Input), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(first.read_with(cx, |wb, cx| wb.root(cx)).unwrap().as_deref(), Some(one.as_str()), "the first project keeps its folder");
    let windows: Vec<_> = cx.update(|cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    assert_eq!(windows.len(), 2, "a project of its own");
    let key = windows[1].read_with(cx, |wb, cx| wb.workspace_key(cx)).unwrap();
    assert_eq!(key, Some((Some(alias.to_string()), two)), "that folder on the same host");
}

/// An SSH window connected with no folder yet (its folder picker was closed): the rail's *Open Folder…* opens this computer's
/// folder as a project of its own, never as a folder of that path on the server.
#[gpui::test]
fn a_local_folder_from_an_ssh_window_without_a_folder_opens_beside_it(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-local-beside-ssh"));
    let first = open_window(cx);
    let path = dir.clone();
    first
        .update(cx, |wb, window, cx| {
            wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), "codeyard-test-nohost".into(), window, cx);
            wb.close_overlay(window, cx);
            wb.rail_open_path(&path, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(first.read_with(cx, |wb, cx| wb.root(cx)).unwrap(), None, "the SSH window still has no folder");
    let windows: Vec<_> = cx.update(|cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    assert_eq!(windows.len(), 2, "a project of its own");
    let (root, remote) = windows[1].read_with(cx, |wb, cx| (wb.root(cx), wb.remote.host.is_remote())).unwrap();
    assert_eq!((root.as_deref(), remote), (Some(dir.as_str()), false));
}

/// A project opened through a workspace file is named after its folder in the rail, not after the file.
#[gpui::test]
fn a_workspace_file_project_is_named_after_its_folder(cx: &mut TestAppContext) {
    let base = crate::qa_workbench_tests::fresh("rail-workspace-name");
    std::fs::create_dir_all(base.join("api")).unwrap();
    let file = base.join("shop.code-workspace");
    std::fs::write(&file, r#"{ "folders": [ { "path": "api" } ] }"#).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let path = ui::local_path(&file);
    wb.update_in(cx, |wb, window, cx| wb.open_path(&path, window, cx));
    crate::qa_integration_tests::wait_secs(cx, 15, "the workspace file is open", |cx| {
        wb.read_with(cx, |wb, cx| wb.workspace_key(cx).is_some_and(|(_, p)| p.ends_with(".code-workspace")))
    });
    let name = wb.update_in(cx, |wb, window, cx| wb.rail_project(window.window_handle().window_id(), cx).name);
    assert_eq!(name, "api");
}

#[gpui::test]
fn the_shown_project_is_remembered_most_recent_first(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let id = |n| gpui::WindowId::from(n);
        for n in [1, 2, 1, 3] {
            set_shown(id(n), cx);
        }
        assert_eq!(shown_project(cx), Some(id(3)));
        assert_eq!(cx.global::<Shown>().0, vec![id(3), id(1), id(2)]);
    });
}

#[test]
fn the_set_of_open_projects_is_kept_until_this_run_closes_down_to_one() {
    let one = vec![(None, "/a".to_string())];
    let two = vec![(None, "/a".to_string()), (Some("mess-d".to_string()), "/srv/b".to_string())];
    assert_eq!(set_to_keep(&[], true), None, "back to the welcome screen: the set stays to be reopened");
    assert_eq!(set_to_keep(&one, false), None, "a start with one folder keeps the last run's set");
    assert_eq!(set_to_keep(&one, true), Some(String::new()), "closed down to one: the others are not offered again");
    assert_eq!(set_to_keep(&two, false).as_deref(), Some(r#"[[null,"/a"],["mess-d","/srv/b"]]"#));
}

#[test]
fn a_waiting_terminal_outranks_a_running_one() {
    use crate::terminal::{Activity, Finished};
    let term = |unseen, activity| TermSnapshot {
        exited: false,
        exit_code: None,
        launcher: false,
        unseen,
        activity,
        quiet_for: None,
        running_for: None,
        waiting_for: None,
    };
    let (waiting, running) = (term(Some(Finished::Attention), Activity::Idle), term(None, Activity::Running("make".into())));
    assert_eq!(project_status(&[running, waiting], None, false), (Status::Attention, Some(1)));
    assert!(Status::Attention < Status::Running);
}

/// A click on a group's header only folds the group; a click on another project's row shows that project.
#[gpui::test]
fn a_group_header_click_only_folds_and_a_row_click_switches(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    first.update(cx, |_, window, _| window.activate_window()).unwrap();
    first.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    let header = visual.debug_bounds("rail-group-0").expect("this computer's header is drawn").center();
    visual.simulate_click(header, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(first.window_id()), "the header does not switch");
    assert!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.host_folded(&None)), "it folds its group");
    visual.simulate_click(header, gpui::Modifiers::none());
    visual.run_until_parked();
    let row = visual.debug_bounds(format!("rail-row-{}", second.window_id().as_u64()).leak()).expect("the other project's row is drawn").center();
    visual.simulate_click(row, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(second.window_id()), "the row shows its project");
}

/// The same folder on two SSH hosts ("mess" on mess-d and on messd-03) read as the same row twice: the row names its host
/// then. Two of one group are told apart by their parent folder, a project with a name of its own needs nothing more.
#[test]
fn a_name_on_two_hosts_shows_its_host_and_one_twice_on_a_host_its_parent_folder() {
    let named = |id, host: Option<&str>, name: &str, path: &str| Project {
        name: name.to_string(),
        key: Some((host.map(str::to_string), path.to_string())),
        ..project(id, host, Status::Idle)
    };
    let all = vec![
        named(1, Some("mess-d"), "mess", "/home/me/mess"),
        named(2, Some("messd-03"), "mess", "/home/me/mess"),
        named(3, Some("messd-03"), "api", "/srv/a/api"),
        named(4, Some("messd-03"), "api", "/srv/b/api"),
        named(5, None, "mess", "/Users/me/mess"),
        named(6, None, "notes", "/Users/me/notes"),
    ];
    let detail = |ix: usize| row_detail(&all[ix], &all);
    assert_eq!(detail(0).as_deref(), Some("mess-d"));
    assert_eq!(detail(1).as_deref(), Some("messd-03"));
    assert_eq!(detail(2).as_deref(), Some("a"));
    assert_eq!(detail(3).as_deref(), Some("b"));
    assert_eq!(detail(4), None, "this computer's own is the one without a host");
    assert_eq!(detail(5), None);
}

/// With `window.restoreSession` on (the owner's `window.startup` is "welcome"), the projects of the last run come back by
/// themselves at the start: the first in the window the app started with, the others hidden behind it. It runs from inside
/// that window's update, as `main` calls it, and never reads that window again (a debug build panics on such a read).
#[gpui::test]
fn the_last_projects_reopen_by_themselves_when_restore_session_is_on(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let canon = |name: &str| ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project(name)).unwrap());
    let (a, b, c) = (canon("rail-reopen-a"), canon("rail-reopen-b"), canon("rail-reopen-c"));
    let made = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = made.clone();
    cx.update(|app| {
        app.set_global(crate::update_restart::TestWindows(std::rc::Rc::new(move |app, show| {
            let w = open_in_memory(app);
            record.borrow_mut().push((w, show));
            Some(w)
        })));
    });
    let settings = |cx: &mut TestAppContext, restore: bool| {
        cx.update(|app| {
            let mut s = app.global::<Settings>().clone();
            (s.startup, s.restore_session) = (crate::settings::Startup::Welcome, restore);
            app.set_global(s);
        });
    };
    let (first, _other) = (open_window(cx), open_window(cx));
    let last = serde_json::to_string(&[(None::<String>, &a), (None, &b), (None, &c)]).unwrap();
    first.update(cx, |wb, _, _| wb.persist.state.as_ref().expect("state").set(LAST_KEY, &last).expect("saved")).unwrap();

    // Without it, the Welcome page only offers them.
    settings(cx, false);
    first.update(cx, |wb, window, cx| wb.restore_last(window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(first.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap(), None);
    assert!(made.borrow().is_empty());

    settings(cx, true);
    first.update(cx, |wb, window, cx| wb.restore_last(window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(first.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap(), Some(a));
    let made = made.borrow().clone();
    assert_eq!(made.iter().map(|(_, show)| *show).collect::<Vec<_>>(), [false, false], "the others open hidden");
    let roots: Vec<_> = made.iter().map(|(w, _)| w.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap()).collect();
    assert_eq!(roots, [Some(b), Some(c)]);
    assert!(first.update(cx, |wb, _, cx| wb.last_projects(cx)).unwrap().is_empty(), "nothing left to offer");
}

fn open_in_memory(app: &mut gpui::App) -> gpui::WindowHandle<Workbench> {
    app.open_window(gpui::WindowOptions { show: false, ..Default::default() }, |window, cx| {
        cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx))
    })
    .expect("a window")
}

fn keyed(id: u64, host: Option<&str>, path: &str) -> Project {
    Project { key: Some((host.map(str::to_string), path.to_string())), name: ui::file_name(path).to_string(), ..project(id, host, Status::Idle) }
}

/// Next and Previous Project walk the list as it is shown: the folders first, folded ones too, then the host groups; a
/// window without a folder keeps its place in its host group.
#[test]
fn next_project_follows_display_order() {
    let mut folders = Folders::default();
    let work = folders.create("Work");
    folders.put((Some("box".into()), "/srv/api".into()), Some(work), &[]);
    let list = |folders: &Folders| {
        ordered(vec![keyed(1, None, "/a"), keyed(2, Some("box"), "/srv/api"), keyed(3, None, "/b"), project(4, None, Status::Idle)], folders)
    };
    let id = |n| gpui::WindowId::from(n);
    let ids: Vec<_> = list(&folders).iter().map(|p| p.id).collect();
    assert_eq!(ids, [2, 1, 3, 4].map(id));
    assert_eq!(step_from(&list(&folders), id(4), 1, false), Some(id(2)), "past the last, the folder's first");
    assert_eq!(step_from(&list(&folders), id(2), 1, false), Some(id(1)));
    folders.toggle_folder(work);
    assert_eq!(step_from(&list(&folders), id(1), -1, false), Some(id(2)), "a folded folder's members count");
    assert_eq!(list(&folders)[0].folder, Some(work));
    let lines = arrange(&list(&folders), &folders);
    assert_eq!(lines, [Line::Folder(work), Line::Project(0), Line::Host(None), Line::Project(1), Line::Project(2), Line::Project(3)]);
}

/// Two projects of one name in a folder, from two hosts: each shows its host (one rule for the rail, in `row_detail`). The
/// same name in a folder and in a host group is two groups, and needs nothing more.
#[test]
fn a_name_twice_in_a_folder_from_two_hosts_shows_each_host() {
    let in_folder = |p: Project| Project { folder: Some(1), ..p };
    let mut all =
        vec![in_folder(keyed(1, Some("mess-d"), "/home/me/mess")), in_folder(keyed(2, Some("messd-03"), "/home/me/mess")), keyed(3, None, "/srv/api")];
    all.push(in_folder(keyed(4, None, "/x/api")));
    mark_twins(&mut all);
    assert_eq!(row_detail(&all[0], &all).as_deref(), Some("mess-d"));
    assert_eq!(row_detail(&all[1], &all).as_deref(), Some("messd-03"));
    assert_eq!((all[2].twin.as_deref(), row_detail(&all[2], &all)), (None, None), "one in a folder, one in its host group");
    assert_eq!(all[3].twin, None);
}

fn window_on(cx: &mut TestAppContext, alias: &str, dir: &str) -> gpui::WindowHandle<Workbench> {
    let w = open_window(cx);
    let (alias, dir) = (alias.to_string(), dir.to_string());
    w.update(cx, |wb, window, cx| {
        wb.remote.pending_path = Some(dir);
        wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), alias, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    w
}

/// An SSH project put in a folder stays there while its link is lost, made again, or made anew after a restart: its key is
/// the connection's alias and its folder, whatever the state of the link.
#[gpui::test]
fn folder_membership_survives_a_lost_link(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-folder-lost-link"));
    let w = window_on(cx, "mess-d", &dir);
    let key = (Some("mess-d".to_string()), dir.clone());
    w.update(cx, |wb, window, cx| {
        assert_eq!(wb.rail_project(window.window_handle().window_id(), cx).key.as_ref(), Some(&key));
        wb.edit_folders(cx, |f| {
            let id = f.create("Servers");
            f.put(key.clone(), Some(id), &[]);
        });
    })
    .unwrap();
    let states = [
        Conn::Failed { alias: "mess-d".into(), message: "Connection lost".into() },
        Conn::Reconnecting { alias: "mess-d".into(), attempt: 2 },
        Conn::Connecting { alias: "mess-d".into(), step: Default::default() },
    ];
    for conn in states {
        w.update(cx, |wb, window, cx| {
            wb.remote.connection_origin = None;
            wb.remote.conn = conn;
            let projects = wb.rail_projects(window, cx);
            assert_eq!(projects[0].key.as_ref(), Some(&key), "{:?}", projects[0].link);
            assert!(projects[0].folder.is_some(), "still in its folder: {:?}", projects[0].link);
        })
        .unwrap();
    }
}

/// Folded, a folder hides its hint and its projects, but the current one, which stays visible alone.
#[test]
fn a_folded_group_hides_its_projects_but_the_current_one() {
    let mut folders = Folders::default();
    let (empty, work) = (folders.create("Empty"), folders.create("Work"));
    folders.put((None, "/a".into()), Some(work), &[]);
    folders.put((None, "/b".into()), Some(work), &[]);
    let list = ordered(vec![keyed(1, None, "/a"), keyed(2, None, "/b"), keyed(3, None, "/c")], &folders);
    let me = gpui::WindowId::from(2);
    assert_eq!(
        shown_lines(&list, &folders, me),
        [Drawn::Folder(empty), Drawn::Hint(empty), Drawn::Folder(work), Drawn::Row(0), Drawn::Row(1), Drawn::Host(None, 2), Drawn::Row(2)]
    );
    folders.toggle_folder(empty);
    folders.toggle_folder(work);
    folders.toggle_host(None);
    assert_eq!(shown_lines(&list, &folders, me), [Drawn::Folder(empty), Drawn::Folder(work), Drawn::Row(1), Drawn::Host(None, 2)]);
}

/// A folder whose members are all closed shows a hint row where they would be; a closed member is never drawn, an open one
/// is drawn in its folder; a click on the folder's header only folds it.
#[gpui::test]
fn closed_members_are_hidden_and_an_empty_folder_shows_a_hint_row(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::project("rail-folder-hint"));
    let (first, second) = (open_window(cx), open_window(cx));
    first.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    first.update(cx, |_, window, _| window.activate_window()).unwrap();
    let (empty, full) = first
        .update(cx, |wb, window, cx| {
            let key = wb.rail_project(window.window_handle().window_id(), cx).key.expect("a folder is open");
            let ids = wb.edit_folders(cx, |f| {
                let (empty, full) = (f.create("Empty"), f.create("Full"));
                f.put((None, "/closed/project".into()), Some(empty), &[]);
                f.put(key, Some(full), &[]);
                (empty, full)
            });
            wb.toggle_project_rail(&ToggleProjectRail, window, cx);
            ids
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds(format!("rail-folder-hint-{empty}").leak()).is_some(), "the empty folder's hint row");
    assert!(visual.debug_bounds(format!("rail-folder-hint-{full}").leak()).is_none(), "a folder with an open member has none");
    let row = visual.debug_bounds(format!("rail-row-{}", first.window_id().as_u64()).leak()).expect("the member is drawn");
    let header = visual.debug_bounds(format!("rail-folder-{full}").leak()).expect("its folder's header").center();
    assert!(row.origin.y > header.y, "under its folder");
    assert!(visual.debug_bounds(format!("rail-row-{}", second.window_id().as_u64()).leak()).is_some(), "the other project in its host group");
    // A click folds the folder and switches to nothing.
    let other = visual.debug_bounds(format!("rail-folder-{empty}").leak()).expect("drawn").center();
    visual.simulate_click(other, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(first.window_id()), "the header does not switch");
    assert!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.folder(empty).unwrap().folded), "it folds");
    // A double click renames it in place and leaves the fold as it was.
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    for click_count in [1, 2] {
        let (position, button, modifiers) = (other, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_event(gpui::MouseDownEvent { position, button, modifiers, click_count, first_mouse: false });
        visual.simulate_event(gpui::MouseUpEvent { position, button, modifiers, click_count });
    }
    visual.run_until_parked();
    assert!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.folder(empty).unwrap().folded), "still folded");
    first
        .update(cx, |wb, _, cx| {
            let renaming = wb.chrome.rail.renaming.as_ref().expect("its name is a field");
            assert_eq!(renaming.id, empty);
            let field = renaming.field.clone();
            assert_eq!(field.read(cx).text(), "Empty");
            field.update(cx, |f, cx| {
                f.set_text(" Later ", cx);
                cx.emit(crate::input::FieldEvent::Submit);
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.folder(empty).unwrap().name.clone()), "Later");
    assert!(first.read_with(cx, |wb, _| wb.chrome.rail.renaming.is_none()).unwrap(), "the field is gone");
    assert!(first.update(cx, |_, window, cx| window.focused(cx).is_some()).unwrap(), "the keyboard is back where it was");
}

/// The palette's folder commands: a new folder takes this project, the project moves up and out of it, the folder is renamed
/// and deleted; every change is kept and read back, and a project's mute reaches its notifications.
#[gpui::test]
fn folders_are_made_from_the_palette_and_kept(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::project("rail-folder-palette"));
    let w = open_window(cx);
    w.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    let pick = |cx: &mut TestAppContext, label: &str| {
        w.update(cx, |wb, window, cx| {
            let picker = wb.overlay.as_ref().expect("a picker").picker.clone();
            let ix = picker.read(cx).labels().iter().position(|l| l == label).unwrap_or_else(|| panic!("{label} in {:?}", picker.read(cx).labels()));
            wb.on_overlay_event(&PickerEvent::Confirm(Pick::Item { source: 0, index: ix }), window, cx);
        })
        .unwrap();
    };
    let type_in = |cx: &mut TestAppContext, text: &str| {
        w.update(cx, |wb, window, cx| {
            let picker = wb.overlay.as_ref().expect("an input").picker.clone();
            picker.update(cx, |p, cx| p.set_query(text.to_string(), cx));
            wb.on_overlay_event(&PickerEvent::Confirm(Pick::Input), window, cx);
        })
        .unwrap();
    };
    let folders = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone());
    let key = (None, dir.clone());
    w.update(cx, |wb, window, cx| wb.move_project_to_folder(&MoveProjectToFolder, window, cx)).unwrap();
    pick(cx, t("New Folder…"));
    type_in(cx, "  Clients ");
    let f = folders(cx);
    assert_eq!((f.folders.len(), f.folders[0].name.as_str()), (1, "Clients"));
    assert_eq!(f.folder_of(&key), Some(f.folders[0].id), "this project went in");
    w.update(cx, |wb, window, cx| wb.new_project_folder(&NewProjectFolder, window, cx)).unwrap();
    type_in(cx, "Later");
    w.update(cx, |wb, window, cx| wb.rename_project_folder(&RenameProjectFolder, window, cx)).unwrap();
    pick(cx, "Later");
    type_in(cx, "Archive");
    w.update(cx, |wb, window, cx| wb.move_project_folder_up(&MoveProjectFolderUp, window, cx)).unwrap();
    pick(cx, "Archive");
    assert_eq!(folders(cx).folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Archive", "Clients"]);
    w.update(cx, |wb, window, cx| wb.move_project_to_folder(&MoveProjectToFolder, window, cx)).unwrap();
    pick(cx, t("Remove from Folder"));
    assert_eq!(folders(cx).folder_of(&key), None);
    w.update(cx, |wb, window, cx| wb.delete_project_folder(&DeleteProjectFolder, window, cx)).unwrap();
    pick(cx, "Clients");
    w.update(cx, |wb, window, cx| wb.project_notify_when_waiting(&ProjectNotifyWhenWaiting, window, cx)).unwrap();
    pick(cx, t("Off"));
    let id = w.window_id();
    let project = w.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == id)).unwrap().unwrap();
    assert_eq!(project.mute, Mute::Off);
    // Kept: read back from the store at the next start.
    let saved = folders(cx);
    assert_eq!(saved.folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Archive"]);
    cx.update(|cx| cx.remove_global::<ProjectsOpen>());
    w.update(cx, |wb, _, cx| wb.load_projects_state(cx)).unwrap();
    assert_eq!(folders(cx), saved);
}

/// The value of an earlier version (the folded host groups) becomes the folded groups of `Folders` at the first start.
#[gpui::test]
fn the_folded_groups_of_an_earlier_version_are_kept(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = open_window(cx);
    w.update(cx, |wb, _, cx| {
        wb.persist.state.as_ref().expect("state").set(FOLDED_KEY, r#"[null,"mess-d"]"#).expect("saved");
        // As at a start: nothing read yet.
        cx.remove_global::<ProjectsOpen>();
        wb.load_projects_state(cx);
    })
    .unwrap();
    let f = cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone());
    assert_eq!(f.folded_hosts, [None, Some("mess-d".to_string())]);
}

/// Move Project Up and Down reorder this project among those shown next to it.
#[gpui::test]
fn a_project_moves_up_and_down_in_its_group(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dirs: Vec<String> = ["rail-move-a", "rail-move-b"].iter().map(|n| ui::local_path(&crate::qa_workbench_tests::project(n))).collect();
    let windows: Vec<_> = dirs.iter().map(|_| open_window(cx)).collect();
    for (w, dir) in windows.iter().zip(&dirs) {
        w.update(cx, |wb, window, cx| wb.open_path(dir, window, cx)).unwrap();
    }
    cx.run_until_parked();
    let order =
        |cx: &mut TestAppContext| windows[0].update(cx, |wb, window, cx| wb.rail_projects(window, cx).iter().map(|p| p.id).collect::<Vec<_>>()).unwrap();
    let ids: Vec<_> = windows.iter().map(|w| w.window_id()).collect();
    assert_eq!(order(cx), ids);
    windows[1].update(cx, |wb, window, cx| wb.move_project_up(&MoveProjectUp, window, cx)).unwrap();
    assert_eq!(order(cx), [ids[1], ids[0]]);
    windows[1].update(cx, |wb, window, cx| wb.move_project_down(&MoveProjectDown, window, cx)).unwrap();
    assert_eq!(order(cx), ids);
}

/// A project muted with *Notify When Waiting* ▸ Off posts no banner, chime or bounce when it calls out of sight, whatever the
/// setting says; On posts a banner even with the setting off.
#[test]
fn a_projects_mute_rules_its_notifications() {
    use super::rail_notify::NotifyMode;
    let me = gpui::WindowId::from(9);
    let call = |mute, mode| {
        let project = Project { mute, ..project(1, None, Status::Attention) };
        decide(Some(Status::Idle), Status::Attention, &project.notify_ctx(mode, true, me, false))
    };
    let off = call(Mute::Off, NotifyMode::Always);
    assert!(!off.banner && !off.chime && !off.bounce, "{off:?}");
    let on = call(Mute::On, NotifyMode::Off);
    assert!(on.banner && on.chime && on.bounce, "{on:?}");
    assert!(call(Mute::Default, NotifyMode::WhenInactive).banner, "default follows the setting");
}
