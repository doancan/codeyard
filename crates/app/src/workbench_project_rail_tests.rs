use super::project_folders::Folders;
use super::rail_menu::{RailCmd, RailItem, folder_choices, folder_menu, host_menu, mode_choices, more_menu, mute_choices, plus_menu, project_menu};
use super::rail_view::{Drawn, RAIL_W, RightSlot, RowSign, right_slot, row_glyph, shown_lines, stripe_color, tooltip_text};
use super::*;
use crate::picker::{Pick, PickerEvent};
use crate::workbench::rail_notify::Mute;
use gpui::{TestAppContext, VisualTestContext};

/// The group the windows of `open_window` share: one set of projects, as windows opened from one another's list are.
const SET: u64 = 7;

/// A project window of the test's one set of projects (`SET`).
fn open_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Workbench> {
    let w = open_alone(cx);
    cx.update(|app| rail_groups::join(w.window_id(), SET, app));
    w
}

/// A project window that is a set by itself (a fresh start, *New Window*).
fn open_alone(cx: &mut TestAppContext) -> gpui::WindowHandle<Workbench> {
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

/// A terminal moved into the editor area still speaks for its project: its call turns the project to Attention (and the rail does
/// not point at a panel tab for it).
#[gpui::test]
fn a_terminal_moved_into_the_editor_area_that_rings_flags_its_project(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    second
        .update(cx, |wb, window, cx| {
            wb.new_terminal(&NewTerminal, window, cx);
            wb.move_terminal_into_editor(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| set_shown(first.window_id(), cx));
    first.update(cx, |wb, window, cx| wb.rail_review(window, cx)).unwrap();
    let term = second.read_with(cx, |wb, _| wb.editor_terminals_for_test()).unwrap().remove(0);
    assert!(second.read_with(cx, |wb, _| wb.terminals_for_test().is_empty()).unwrap(), "out of the panel");
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Claude needs your permission\x07", cx));
    cx.run_until_parked();
    let id = second.window_id();
    let other = first.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == id)).unwrap().expect("read");
    assert_eq!(other.status, Status::Attention);
    assert_eq!(other.urgent_tab, None, "not a tab of the panel");
    let notice = first.read_with(cx, |wb, _| wb.notice_text()).unwrap().unwrap_or_default();
    assert!(notice.contains(&tf("{} needs you", &[&other.name])), "and it is said: {notice:?}");
    // Brought to the front of its group, it has been looked at: the project no longer waits.
    second.update(cx, |wb, window, cx| wb.show_editor_terminal(term.clone(), window, cx)).unwrap();
    cx.run_until_parked();
    let other = first.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == id)).unwrap().expect("read");
    assert_ne!(other.status, Status::Attention);
}

fn project(id: u64, host: Option<&str>, status: Status) -> Project {
    Project {
        id: gpui::WindowId::from(id),
        name: format!("p{id}"),
        host: host.map(str::to_string),
        opened: Opened(id),
        branch: None,
        changes: 0,
        status,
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

/// A running project shows a still dot, never a spinner or a pulse: an animation would redraw the window at every frame for
/// as long as an agent works. The dot goes with the running state; a connection being made has a glyph of its own.
#[test]
fn a_running_project_has_a_still_glyph() {
    assert_eq!(row_glyph(Status::Running, None), Some(RowSign::Running), "a sign of its own while it runs");
    assert_eq!(row_glyph(Status::Idle, Some(&Link::Connecting)), Some(RowSign::Icon("circle-dashed")));
    assert_eq!(row_glyph(Status::Failed, Some(&Link::Lost("x".into()))), Some(RowSign::Icon("plug")));
    assert_eq!(row_glyph(Status::Attention, None), Some(RowSign::Icon("bell")));
    assert_eq!(row_glyph(Status::Done, None), Status::Done.glyph().map(RowSign::Icon));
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
    let busy = Project { mute: Mute::Off, twin: Some("main".into()), ..project(1, None, Status::Running) };
    assert_eq!(right_slot(&busy, true), RightSlot::Close);
    assert_eq!(right_slot(&busy, false), RightSlot::Muted, "then the muted bell");
    let unmuted = Project { mute: Mute::Default, ..busy };
    assert_eq!(right_slot(&unmuted, false), RightSlot::Twin("main".into()), "then the twin hint");
    assert_eq!(right_slot(&project(2, None, Status::Idle), false), RightSlot::None);
}

/// No row shows a clock: whatever runs or waits, the right slot is the twin hint (or nothing), and the tooltip says the status
/// alone.
#[test]
fn no_row_shows_how_long_its_project_has_run_or_waited() {
    let with = |status| Project { twin: Some("main".into()), ..project(1, None, status) };
    for status in [Status::Running, Status::Attention, Status::Idle, Status::Done, Status::Failed, Status::Limit] {
        assert_eq!(right_slot(&with(status), false), RightSlot::Twin("main".into()), "{status:?}");
        assert_eq!(tooltip_text(&with(status), "n", None).lines().nth(1), Some(&*status.label().to_string()), "{status:?}");
    }
}

/// The tooltip, in its order: name, status, branch and changes, path and host, what the program said (never the
/// terminal's text), the notification state, a shortcut.
#[test]
fn the_tooltip_says_the_rest_in_order() {
    let p = Project {
        branch: Some("main".into()),
        changes: 3,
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
            &*Status::Attention.label().to_string(),
            &*format!("main · {}", tf("{} changes", &[&3])),
            "/srv/api · box",
            "Claude needs your permission",
            "Notifications: always",
            "⌥⌘A: next project that needs you",
        ]
    );
    let lost = Project { link: Some(Link::Lost("timeout".into())), ..project(2, Some("box"), Status::Failed) };
    assert_eq!(tooltip_text(&lost, "n", None).lines().nth(1), Some(&*tf("Not connected: {}", &[&"timeout"])));
    // A lost connection's own words already say so: not "Not connected: Connection lost: …".
    let why = tf("Connection lost: {}", &[&"broken pipe"]);
    let dropped = Project { link: Some(Link::Lost(why.clone())), ..project(3, Some("box"), Status::Failed) };
    assert_eq!(tooltip_text(&dropped, "n", None).lines().nth(1), Some(why.as_str()));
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
    let both = vec![vec![(Some("mess-d".to_string()), dir.clone()), (Some("messd-03".to_string()), dir.clone())]];
    let saved = |cx: &mut TestAppContext| LastProjects::parse(&saved(cx).unwrap_or_default()).groups;
    assert_eq!(saved(cx), both);
    for (w, alias) in projects {
        w.update(cx, |wb, _, cx| {
            wb.remote.conn = Conn::Failed { alias: alias.into(), message: "Connection lost".into() };
            assert_eq!(wb.workspace_key(cx), Some((Some(alias.to_string()), dir.clone())), "still the project on {alias}");
        })
        .unwrap();
    }
    assert_eq!(saved(cx), both, "both stay to be reopened on their hosts");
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
    // The new project's connection to the host reaches the same fixture host.
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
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
    crate::qa_workbench_tests::globals(cx);
    let w: Vec<gpui::WindowId> = (0..3).map(|_| open_window(cx).window_id()).collect();
    cx.update(|cx| {
        for n in [0, 1, 0, 2] {
            set_shown(w[n], cx);
        }
        assert_eq!(shown_project(cx), Some(w[2]));
        assert_eq!(cx.global::<Shown>().0, vec![w[2], w[0], w[1]]);
    });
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
        quiet_for: Some(Duration::from_secs(1)),
        transcript_quiet_for: None,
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
    let header = visual.debug_bounds("rail-group-host").expect("this computer's header is drawn").center();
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
        app.set_global(crate::update_restart::TestWindows(std::rc::Rc::new(move |app, how| {
            let w = open_in_memory(app);
            record.borrow_mut().push((w, !matches!(how, crate::NewWindow::Behind(_))));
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
    // A click folds the folder (once no second click comes) and switches to nothing.
    let other = visual.debug_bounds(format!("rail-folder-{empty}").leak()).expect("drawn").center();
    visual.simulate_click(other, gpui::Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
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
    pick(cx, t("New Group…"));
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
    pick(cx, t("Remove from Group"));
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

/// Windows on folders of their own (`names`), opened in that order, every one read by the rail.
fn projects_on(cx: &mut TestAppContext, names: &[&str]) -> Vec<gpui::WindowHandle<Workbench>> {
    crate::qa_workbench_tests::globals(cx);
    let dirs: Vec<String> = names.iter().map(|n| ui::local_path(&crate::qa_workbench_tests::project(n))).collect();
    let windows: Vec<_> = dirs.iter().map(|_| open_window(cx)).collect();
    for (w, dir) in windows.iter().zip(&dirs) {
        w.update(cx, |wb, window, cx| wb.open_path(dir, window, cx)).unwrap();
    }
    cx.run_until_parked();
    windows[0].update(cx, |_, window, _| window.activate_window()).unwrap();
    cx.run_until_parked();
    windows
}

fn front(cx: &mut TestAppContext) -> Option<gpui::WindowId> {
    cx.update(|cx| cx.active_window().map(|w| w.window_id()))
}

/// The list's cursor and whether the list has the keyboard.
fn list_state(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> (Option<RailItem>, bool) {
    w.update(cx, |wb, window, _| (wb.chrome.rail.cursor.clone(), wb.chrome.rail.focus.as_ref().is_some_and(|f| f.is_focused(window)))).unwrap()
}

/// The controls the list declared to assistive technology in its last frame, by key.
fn rail_controls(visual: &mut VisualTestContext) -> Vec<crate::a11y_controls::ControlSnap> {
    visual.update(|window, cx| crate::a11y_controls::snapshot(window, cx)).into_iter().filter(|c| c.surface == t("Projects")).collect()
}

fn menu_labels(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<String> {
    w.update(cx, |wb, _, cx| wb.menu.as_ref().map(|m| m.menu.read(cx).labels()).unwrap_or_default()).unwrap()
}

/// *Projects: Focus Project List* gives the list the keyboard on this project; ↑/↓ walk the headers and rows shown, ← and
/// → fold and unfold a group, Shift+F10 opens the menu of the row under the cursor, the ring follows the cursor, and Enter on
/// a row shows its project.
#[gpui::test]
fn arrow_keys_move_focus_and_enter_switches(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-keys-a", "rail-keys-b"]);
    let (first, second) = (w[0], w[1]);
    first.update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    assert!(cx.update(|cx| Workbench::projects_open(cx)), "the list opens to take the keyboard");
    assert_eq!(list_state(first, cx), (Some(RailItem::Project(first.window_id())), true), "on this project");
    // The screen reader's focus is on the cursor's item; *selected* stays on the project on screen.
    let ring = |visual: &mut VisualTestContext| rail_controls(visual).into_iter().filter(|c| c.focused).map(|c| c.label).collect::<Vec<_>>();
    let current = |visual: &mut VisualTestContext| rail_controls(visual).into_iter().filter(|c| c.selected == Some(true)).map(|c| c.label).collect::<Vec<_>>();
    assert_eq!(ring(&mut visual).len(), 1, "one focus");
    visual.simulate_keystrokes("down");
    assert_eq!(list_state(first, cx).0, Some(RailItem::Project(second.window_id())));
    assert!(ring(&mut visual)[0].starts_with("rail-keys-b"), "the focus follows: {:?}", ring(&mut visual));
    assert_eq!(current(&mut visual), ["rail-keys-a, Idle, current project"], "the project on screen is still the one selected");
    visual.simulate_keystrokes("down up up up");
    assert_eq!(list_state(first, cx).0, Some(RailItem::Host(None)), "this computer's header, and no further");
    visual.simulate_keystrokes("left");
    assert!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.host_folded(&None)), "← folds the group");
    assert_eq!(front(cx), Some(first.window_id()), "and switches to nothing");
    visual.simulate_keystrokes("down down");
    assert_eq!(list_state(first, cx).0, Some(RailItem::Project(first.window_id())), "folded, only the current project shows");
    visual.simulate_keystrokes("up right");
    assert!(!cx.update(|cx| cx.global::<ProjectsOpen>().folders.host_folded(&None)), "→ unfolds it");
    visual.simulate_keystrokes("shift-f10");
    visual.run_until_parked();
    let expected: Vec<String> = host_menu(&None, &Folders::default(), 0).into_iter().map(|(item, _)| item.label.to_string()).collect();
    assert_eq!(menu_labels(first, cx), expected, "the header's menu");
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(list_state(first, cx).1, "the keyboard is back in the list");
    visual.simulate_keystrokes("down down enter");
    visual.run_until_parked();
    assert_eq!(front(cx), Some(second.window_id()), "Enter shows the project under the cursor");
}

/// Alt+↑/↓ move the row (or the folder) under the cursor among those shown next to it, and the cursor stays on it.
#[gpui::test]
fn alt_up_moves_the_focused_project(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-alt-a", "rail-alt-b"]);
    let ids: Vec<_> = w.iter().map(|w| w.window_id()).collect();
    let order = |cx: &mut TestAppContext| w[0].update(cx, |wb, window, cx| wb.rail_projects(window, cx).iter().map(|p| p.id).collect::<Vec<_>>()).unwrap();
    w[0].update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes("down alt-up");
    assert_eq!(order(cx), [ids[1], ids[0]], "the other project moved up");
    assert_eq!(list_state(w[0], cx).0, Some(RailItem::Project(ids[1])), "the cursor stays on it");
    visual.simulate_keystrokes("alt-down");
    assert_eq!(order(cx), ids);
    // A folder moves among the folders.
    let (a, b) = w[0].update(cx, |wb, _, cx| wb.edit_folders(cx, |f| (f.create("A"), f.create("B")))).unwrap();
    visual.run_until_parked();
    w[0].update(cx, |wb, _, _| wb.chrome.rail.cursor = Some(RailItem::Folder(b))).unwrap();
    visual.simulate_keystrokes("alt-up");
    assert_eq!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.folders.iter().map(|f| f.id).collect::<Vec<_>>()), [b, a]);
    assert_eq!(list_state(w[0], cx), (Some(RailItem::Folder(b)), true));
}

/// *Go to Project N* counts the projects as the list shows them (the folders first, folded ones too), from 1; past the last it
/// does nothing; and a key the person binds in `keybindings.jsonc` with `"args": { "index": n }` reaches it.
#[gpui::test]
fn go_to_project_at_uses_display_order(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-goto-a", "rail-goto-b", "rail-goto-c"]);
    let ids: Vec<_> = w.iter().map(|w| w.window_id()).collect();
    w[0].update(cx, |wb, window, cx| {
        let key = wb.rail_projects(window, cx).into_iter().find(|p| p.id == ids[2]).and_then(|p| p.key).expect("a folder");
        wb.edit_folders(cx, |f| {
            let id = f.create("Work");
            f.put(key, Some(id), &[]);
            f.toggle_folder(id);
        });
    })
    .unwrap();
    w[0].update(cx, |wb, window, cx| wb.go_to_project_at(&GoToProjectAt { index: 1 }, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(front(cx), Some(ids[2]), "1: the folded folder's project, shown first");
    w[2].update(cx, |wb, window, cx| wb.go_to_project_at(&GoToProjectAt { index: 9 }, window, cx)).unwrap();
    w[2].update(cx, |wb, window, cx| wb.go_to_project_at(&GoToProjectAt { index: 0 }, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(front(cx), Some(ids[2]), "past the last, and 0, do nothing");
    let file = std::env::temp_dir().join(format!("codeyard-goto-{}.jsonc", std::process::id()));
    std::fs::write(&file, r#"[{ "key": "ctrl-alt-shift-f7", "command": "workbench.goToProjectAt", "args": { "index": 3 } }]"#).unwrap();
    let warnings = cx.update(|cx| crate::apply_keymap(cx, Some(&file)));
    assert!(warnings.is_empty(), "{warnings:?}");
    w[2].update(cx, |wb, window, cx| window.focus(&wb.focus_handle(cx))).unwrap();
    let mut visual = VisualTestContext::from_window(w[2].into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-alt-shift-f7");
    visual.run_until_parked();
    assert_eq!(front(cx), Some(ids[1]), "3: the second project of this computer's group");
    let _ = std::fs::remove_file(file);
}

/// *Next Project Needing Me* with nobody waiting: no notice, no switch.
#[gpui::test]
fn needing_me_with_nobody_waiting_is_silent(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-silent-a", "rail-silent-b"]);
    w[0].update(cx, |wb, window, cx| wb.next_project_needing_me(&NextProjectNeedingMe, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(front(cx), Some(w[0].window_id()));
    assert_eq!(w[0].read_with(cx, |wb, _| wb.notice_text()).unwrap(), None, "nothing is said");
}

/// Every entry of every menu of the list (a project's, a folder's, a host group's, the header's, and their submenus) has a
/// command in the palette that does the same, so the keyboard and the palette reach all of it (ACCESSIBILITY.md).
#[gpui::test]
fn every_menu_action_has_a_palette_command(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = open_window(cx);
    let mut folders = Folders::default();
    let id = folders.create("Work");
    let p = Project { folder: Some(id), ..keyed(1, None, "/a") };
    folders.put(p.key.clone().unwrap(), Some(id), &[]);
    let folder = folders.folder(id).unwrap().clone();
    let menus: Vec<(RailItem, Vec<(crate::menu::MenuItem, RailCmd)>)> = vec![
        (RailItem::Project(p.id), project_menu(&p, &folders)),
        (RailItem::Project(p.id), folder_choices(&p, &folders)),
        (RailItem::Project(p.id), mute_choices(Mute::Default)),
        (RailItem::Folder(id), folder_menu(&folder)),
        (RailItem::Host(None), host_menu(&None, &folders, 0)),
        (RailItem::Host(Some("box".into())), host_menu(&Some("box".into()), &folders, 2)),
        (RailItem::Project(p.id), project_menu(&Project { host: Some("box".into()), link: Some(Link::Lost("x".into())), ..p.clone() }, &folders)),
        (RailItem::Header, plus_menu(None, true)),
        (RailItem::Header, plus_menu(Some("box"), false)),
        (RailItem::Header, recent_submenu_for_test()),
        (RailItem::Project(p.id), project_menu(&Project { host: Some("box".into()), ..p.clone() }, &folders)),
        (RailItem::Header, more_menu()),
        (RailItem::Header, mode_choices(crate::workbench::rail_notify::NotifyMode::Always)),
    ];
    let commands = w.read_with(cx, |wb, _| wb.commands()).unwrap();
    let mut checked = 0;
    for (on, menu) in menus {
        for (item, cmd) in menu {
            assert!(!item.label.is_empty());
            let action = cmd.palette_action(&on);
            let found = commands.iter().any(|c| matches!(&c.run, crate::commands::Run::Action(a) if a.partial_eq(action.as_ref())));
            assert!(found, "“{}” ({cmd:?} on {on:?}) has no palette command ({})", item.label, action.name());
            checked += 1;
        }
    }
    assert!(checked >= 34, "{checked}");
}

/// The header (40 px) has New Folder, the "+" menu (Open Folder…, Connect to SSH Host…, Clone Git Repository…) and More
/// Actions; the two buttons at the bottom are gone; every row and header says "More Actions…" to assistive technology, and a
/// right click on a row opens its menu.
#[gpui::test]
fn header_has_new_folder_open_and_more(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-header-a", "rail-header-b"]);
    w[0].update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("project-rail-header").expect("a header").size.height, px(40.));
    assert!(visual.debug_bounds("project-rail-open").is_none() && visual.debug_bounds("project-rail-ssh").is_none(), "no buttons at the bottom");
    let controls = rail_controls(&mut visual);
    for label in [t("New Group…"), t("Add Project…")] {
        assert!(controls.iter().any(|c| c.label == label && c.pressable), "{label} in {controls:#?}");
    }
    // The header's own, this computer's header and the two rows.
    assert_eq!(controls.iter().filter(|c| c.label == t("More Actions…") && c.pressable).count(), 4, "{controls:#?}");
    let plus = visual.debug_bounds("project-rail-add").expect("drawn").center();
    visual.simulate_click(plus, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(menu_labels(w[0], cx), [t("Open Folder…"), t("Recent Projects"), t("Connect to SSH Host…"), t("Clone Git Repository…")]);
    visual.simulate_keystrokes("escape");
    let more = visual.debug_bounds("project-rail-more").expect("drawn").center();
    visual.simulate_click(more, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(menu_labels(w[0], cx), more_menu().into_iter().map(|(i, _)| i.label.to_string()).collect::<Vec<_>>());
    // Its entries run the palette's commands.
    let folded = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ProjectsOpen>().folders.host_folded(&None));
    for (label, want) in [(t("Fold All"), true), (t("Unfold All"), false)] {
        if w[0].read_with(cx, |wb, _| wb.menu.is_none()).unwrap() {
            visual.simulate_click(more, gpui::Modifiers::none());
            visual.run_until_parked();
        }
        w[0].update(cx, |wb, _, cx| {
            let menu = wb.menu.as_ref().expect("the … menu").menu.clone();
            let ix = menu.read(cx).labels().iter().position(|l| l == label).expect("listed");
            menu.update(cx, |m, cx| m.activate(ix, cx));
        })
        .unwrap();
        visual.run_until_parked();
        assert_eq!(folded(cx), want, "{label}");
    }
    let row = visual.debug_bounds(format!("rail-row-{}", w[1].window_id().as_u64()).leak()).expect("drawn").center();
    visual.simulate_mouse_down(row, gpui::MouseButton::Right, gpui::Modifiers::none());
    visual.run_until_parked();
    let labels = menu_labels(w[0], cx);
    assert_eq!(labels.first().map(String::as_str), Some(t("Switch to Project")), "{labels:?}");
    assert!(labels.contains(&t("Close Project").to_string()));
    assert_eq!(front(cx), Some(w[0].window_id()), "a right click switches to nothing");
    visual.simulate_keystrokes("escape");
    let new_folder = visual.debug_bounds("project-rail-new-folder").expect("drawn").center();
    visual.simulate_click(new_folder, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(w[0].read_with(cx, |wb, _| wb.overlay.is_some()).unwrap(), "New Folder asks for its name");
}

/// A row's menu acts on its own project, not on the one in front: *Move to Folder ▸* opens the folders there, and the one
/// chosen takes that project; *Notify When Waiting ▸* mutes it.
#[gpui::test]
fn a_rows_menu_acts_on_its_project(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-menu-a", "rail-menu-b"]);
    let other = w[1].window_id();
    let id = w[0].update(cx, |wb, _, cx| wb.edit_folders(cx, |f| f.create("Work"))).unwrap();
    let choose = |cx: &mut TestAppContext, label: &str| {
        w[0].update(cx, |wb, _, cx| {
            let menu = wb.menu.as_ref().expect("a menu").menu.clone();
            let ix = menu.read(cx).labels().iter().position(|l| l == label).unwrap_or_else(|| panic!("{label} in {:?}", menu.read(cx).labels()));
            menu.update(cx, |m, cx| m.activate(ix, cx));
        })
        .unwrap();
        cx.run_until_parked();
    };
    w[0].update(cx, |wb, window, cx| wb.open_rail_menu(RailItem::Project(other), Some(gpui::point(px(10.), px(10.))), window, cx)).unwrap();
    choose(cx, t("Move to Group"));
    choose(cx, "Work");
    let key = w[0].update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == other).and_then(|p| p.key)).unwrap().unwrap();
    let folders = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone());
    assert_eq!(folders(cx).folder_of(&key), Some(id), "the row's project went in");
    let mine = w[0].update(cx, |wb, _, cx| wb.rail_key_here(cx)).unwrap().unwrap();
    assert_eq!(folders(cx).folder_of(&mine), None, "not the one in front");
    w[0].update(cx, |wb, window, cx| wb.open_rail_menu(RailItem::Project(other), None, window, cx)).unwrap();
    choose(cx, t("Notify When Waiting"));
    choose(cx, t("Off"));
    assert_eq!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.mute_of(&key)), Mute::Off);
}

/// While a folder's name is edited in its header, the list's keys stay out of the field: ↑ does not move the cursor, Alt+↑
/// does not move the folder, a second F2 does not start again (the typed name is kept), and Return gives the keyboard back
/// to the list.
#[gpui::test]
fn the_list_keys_stay_out_of_the_rename_field(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-rename-keys"]);
    let (a, b) = w[0].update(cx, |wb, _, cx| wb.edit_folders(cx, |f| (f.create("A"), f.create("B")))).unwrap();
    w[0].update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    w[0].update(cx, |wb, _, _| wb.chrome.rail.cursor = Some(RailItem::Folder(b))).unwrap();
    let mut visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes("f2");
    visual.simulate_input("x");
    visual.simulate_keystrokes("up alt-up f2");
    visual.run_until_parked();
    let typed = w[0].update(cx, |wb, _, cx| wb.chrome.rail.renaming.as_ref().map(|r| r.field.read(cx).text().to_string())).unwrap();
    assert!(typed.as_deref().is_some_and(|t| t.contains('x')), "still the same field, with what was typed: {typed:?}");
    assert_eq!(list_state(w[0], cx).0, Some(RailItem::Folder(b)), "↑ went to the field, not the list");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    let folders = cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone());
    assert_eq!(folders.folders.iter().map(|f| f.id).collect::<Vec<_>>(), [a, b], "the folder did not move");
    assert_eq!(Some(folders.folder(b).unwrap().name.clone()), typed, "the typed name is kept");
    assert!(list_state(w[0], cx).1, "the list has the keyboard again");
}

/// The cursor moved past the bottom of a short window scrolls its row into view; the keyboard row also shows its close button.
#[gpui::test]
fn the_cursor_scrolls_into_view_and_shows_its_close_button(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..10).map(|n| format!("rail-scroll-{n}")).collect();
    let w = projects_on(cx, &names.iter().map(String::as_str).collect::<Vec<_>>());
    w[0].update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.simulate_resize(gpui::size(px(900.), px(260.)));
    visual.run_until_parked();
    assert_eq!(w[0].read_with(cx, |wb, _| wb.chrome.rail.scroll.offset().y).unwrap(), px(0.));
    visual.simulate_keystrokes("end");
    visual.run_until_parked();
    assert_eq!(list_state(w[0], cx).0, Some(RailItem::Project(w[9].window_id())));
    assert!(w[0].read_with(cx, |wb, _| wb.chrome.rail.scroll.offset().y).unwrap() < px(0.), "scrolled to the last row");
    let closes: Vec<_> = rail_controls(&mut visual).into_iter().filter(|c| c.label == t("Close Project")).collect();
    assert_eq!(closes.len(), 1, "one close button, the cursor's: {closes:#?}");
    assert_eq!(closes[0].description.as_deref(), Some("rail-scroll-9"), "on the cursor's row");
}

/// Press at `from`, move past the drag threshold, then to `to` and let go there.
fn drag_to(visual: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>) {
    use gpui::{Modifiers, MouseButton, point};
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(from + point(px(6.), px(4.)), Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

/// Projects `names` with the list open in the first one, and that window to drive the pointer in.
fn rail_open_on(cx: &mut TestAppContext, names: &[&str]) -> (Vec<gpui::WindowHandle<Workbench>>, VisualTestContext) {
    let w = projects_on(cx, names);
    w[0].update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.simulate_resize(gpui::size(px(1000.), px(700.)));
    visual.run_until_parked();
    (w, visual)
}

fn row_at(visual: &mut VisualTestContext, w: gpui::WindowHandle<Workbench>) -> gpui::Point<gpui::Pixels> {
    visual.debug_bounds(format!("rail-row-{}", w.window_id().as_u64()).leak()).expect("the row is drawn").center()
}

fn key_of(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> ProjectKey {
    w.read_with(cx, |wb, cx| wb.rail_key_here(cx)).unwrap().expect("a folder is open")
}

/// A row dragged and let go (on itself, or on another project's row) switches to nothing; a click still does.
#[gpui::test]
fn dragging_does_not_switch_projects(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-drag-switch-a", "rail-drag-switch-b"]);
    let (a, b) = (row_at(&mut visual, w[0]), row_at(&mut visual, w[1]));
    drag_to(&mut visual, b, b + gpui::point(px(0.), px(8.)));
    assert_eq!(front(cx), Some(w[0].window_id()), "a drag let go on its own row does not switch");
    drag_to(&mut visual, b, a);
    assert_eq!(front(cx), Some(w[0].window_id()), "nor one let go on another row");
}

/// A project dragged onto a folder's header, or onto the empty folder's hint row, goes into that folder; a folder dragged onto
/// another takes its place.
#[gpui::test]
fn dropping_on_a_folder_header_moves_into_it(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-drop-folder-a", "rail-drop-folder-b"]);
    let (work, empty) = w[0].update(cx, |wb, _, cx| wb.edit_folders(cx, |f| (f.create("Work"), f.create("Empty")))).unwrap();
    visual.run_until_parked();
    let header = visual.debug_bounds(format!("rail-folder-{work}").leak()).expect("the folder's header").center();
    let from = row_at(&mut visual, w[1]);
    drag_to(&mut visual, from, header);
    let folders = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone());
    let (key_a, key_b) = (key_of(w[0], cx), key_of(w[1], cx));
    assert_eq!(folders(cx).folder_of(&key_b), Some(work), "into the folder");
    assert_eq!(front(cx), Some(w[0].window_id()), "and switched to nothing");
    assert_eq!(list_state(w[0], cx).0, Some(RailItem::Project(w[1].window_id())), "the cursor follows the project it moved");
    let hint = visual.debug_bounds(format!("rail-folder-hint-{empty}").leak()).expect("the empty folder's hint").center();
    let from = row_at(&mut visual, w[0]);
    drag_to(&mut visual, from, hint);
    assert_eq!(folders(cx).folder_of(&key_a), Some(empty), "the hint row takes a project too");
    let (from, to) = (
        visual.debug_bounds(format!("rail-folder-{empty}").leak()).unwrap().center(),
        visual.debug_bounds(format!("rail-folder-{work}").leak()).unwrap().center(),
    );
    drag_to(&mut visual, from, to);
    assert_eq!(folders(cx).folders.iter().map(|f| f.id).collect::<Vec<_>>(), [empty, work], "the folder took the other's place");
    assert!(!folders(cx).folders.iter().any(|f| f.folded), "a drag folds nothing");
}

/// A project dragged onto another of its group takes that one's place: before it coming from below, after it from above.
#[gpui::test]
fn dropping_between_rows_reorders(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-drop-order-a", "rail-drop-order-b", "rail-drop-order-c"]);
    let ids: Vec<_> = w.iter().map(|w| w.window_id()).collect();
    let order = |cx: &mut TestAppContext| w[0].update(cx, |wb, window, cx| wb.rail_projects(window, cx).iter().map(|p| p.id).collect::<Vec<_>>()).unwrap();
    let (from, to) = (row_at(&mut visual, w[2]), row_at(&mut visual, w[0]));
    drag_to(&mut visual, from, to);
    assert_eq!(order(cx), [ids[2], ids[0], ids[1]]);
    let (from, to) = (row_at(&mut visual, w[2]), row_at(&mut visual, w[1]));
    drag_to(&mut visual, from, to);
    assert_eq!(order(cx), ids, "from above: after the one it was dropped on");
    assert_eq!(front(cx), Some(ids[0]));
}

/// The list's left edge drags its width between 160 and 360 px, the same in every window, and the width is kept for the
/// next start (a saved value out of range reads back within it).
#[gpui::test]
fn width_is_clamped_and_remembered(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let (w, mut visual) = rail_open_on(cx, &["rail-width"]);
    let total = visual.update(|window, _| window.viewport_size().width);
    let sash = visual.debug_bounds("project-rail-sash").expect("the list's edge is a sash").center();
    visual.simulate_mouse_down(sash, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(point(total - px(300.), sash.y), Some(MouseButton::Left), Modifiers::none());
    let width = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ProjectsOpen>().width());
    assert_eq!(width(cx), 300.);
    visual.simulate_mouse_move(point(px(10.), sash.y), Some(MouseButton::Left), Modifiers::none());
    assert_eq!(width(cx), 360., "never wider");
    visual.simulate_mouse_move(point(total - px(20.), sash.y), Some(MouseButton::Left), Modifiers::none());
    assert_eq!(width(cx), 160., "never narrower");
    visual.simulate_mouse_up(point(total - px(20.), sash.y), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("project-rail").unwrap().size.width, px(160.));
    let saved = |cx: &mut TestAppContext| w[0].read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get("projects_width"))).unwrap();
    assert_eq!(saved(cx).as_deref(), Some("160"), "kept on release");
    let reload = |cx: &mut TestAppContext| {
        cx.update(|cx| cx.remove_global::<ProjectsOpen>());
        w[0].update(cx, |wb, _, cx| wb.load_projects_state(cx)).unwrap();
    };
    reload(cx);
    assert_eq!(width(cx), 160., "read back at the next start");
    w[0].read_with(cx, |wb, _| wb.persist.state.as_ref().map(|s| s.set("projects_width", "9000"))).unwrap();
    reload(cx);
    assert_eq!(width(cx), 360., "a saved value out of range reads back within it");
}

#[gpui::test]
fn a_click_in_the_list_shows_no_focus_ring_until_a_key_moves_in_it(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-ring-a", "rail-ring-b"]);
    let ring = |cx: &mut TestAppContext| w[0].update(cx, |wb, window, cx| wb.rail_ring_shown(window, cx)).unwrap();
    let at = row_at(&mut visual, w[0]);
    visual.simulate_click(at, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(list_state(w[0], cx).1, "a click gives the list the keyboard");
    assert!(!ring(cx), "but a pointer click draws no ring");
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert!(ring(cx), "a key in the list shows where its cursor is");
    let header = visual.debug_bounds("rail-group-host").expect("the group header is drawn").center();
    visual.simulate_click(header, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(!ring(cx), "the next click hides it again");
}

/// The rail's *Connect to SSH Host…* (and the menu bar's, and the palette's) lists the SSH hosts and the SSH actions only, never
/// this computer's folders or the recents; *Switch Project…* (⌃R) keeps the full list.
#[gpui::test]
fn connect_to_ssh_host_lists_only_ssh(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = open_window(cx);
    let labels = |cx: &mut TestAppContext| w.read_with(cx, |wb, cx| wb.overlay_labels(cx)).unwrap().expect("a list");
    let ssh_only = |labels: &[String]| {
        labels.iter().any(|l| l == t("Add SSH Host…"))
            && !labels.iter().any(|l| l == t("Open Folder…") || l == t("Clone Git Repository…") || l.starts_with('★'))
    };
    w.update(cx, |wb, window, cx| {
        window.focus(&wb.focus_handle(cx));
        wb.chrome.rail.menu_on = Some((RailItem::Header, gpui::point(px(10.), px(10.))));
        wb.run_rail_menu(RailCmd::ConnectSsh, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let l = labels(cx);
    assert!(ssh_only(&l), "the rail's: {l:?}");
    w.update(cx, |wb, window, cx| {
        wb.close_overlay(window, cx);
        wb.run_command_for_test("Remote: Connect to SSH Host…", window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let l = labels(cx);
    assert!(ssh_only(&l), "the palette's: {l:?}");
    w.update(cx, |wb, window, cx| {
        wb.close_overlay(window, cx);
        window.dispatch_action(Box::new(SwitchProject), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let l = labels(cx);
    assert!(l.iter().any(|l| l == t("Open Folder…")), "⌃R keeps everything: {l:?}");
}

/// The *Recent Projects ▸* submenu with a folder of this computer and one of a host that is not connected.
fn recent_submenu_for_test() -> Vec<(crate::menu::MenuItem, RailCmd)> {
    use super::rail_recent::{Offer, recent_entries, recent_menu};
    let recent = [
        state::RecentWorkspace { host: None, path: "/a/b".into(), last_opened_at: 2 },
        state::RecentWorkspace { host: Some("box".into()), path: "/srv/c".into(), last_opened_at: 1 },
    ];
    let lines = recent_menu(&Offer { recent: &recent, pinned: &[], open: &[], live: &[], docker_enabled: true });
    recent_entries(&lines, &|p: &str| p.to_string(), None).0
}

fn ids(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<gpui::WindowId> {
    w.update(cx, |wb, window, cx| wb.rail_project_ids_for_test(window, cx)).unwrap()
}

/// Two windows that each started a set of their own (a fresh start and *New Window*) list only their own projects; a project
/// opened from one list joins that list; Next Project walks only its own list; a project of the other set is shown where it is.
#[gpui::test]
fn each_window_lists_only_its_own_set_of_projects(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let canon = |name: &str| ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project(name)).unwrap());
    let (dir_a, dir_b, dir_c) = (canon("rail-sets-a"), canon("rail-sets-b"), canon("rail-sets-c"));
    cx.update(|app| app.set_global(crate::update_restart::TestWindows(std::rc::Rc::new(|app, _| Some(open_in_memory(app))))));
    let (a, b) = (open_alone(cx), open_alone(cx));
    for (w, dir) in [(a, &dir_a), (b, &dir_b)] {
        w.update(cx, |wb, window, cx| wb.open_path(dir, window, cx)).unwrap();
    }
    cx.run_until_parked();
    assert_eq!(ids(a, cx), [a.window_id()], "a lists only itself");
    assert_eq!(ids(b, cx), [b.window_id()], "b lists only itself");
    // A folder from a's list ("+"): a new project of a's set.
    a.update(cx, |wb, window, cx| wb.rail_open_path(&dir_c, window, cx)).unwrap();
    cx.run_until_parked();
    let c = cx
        .update(|cx| cx.windows())
        .into_iter()
        .filter_map(|w| w.downcast::<Workbench>())
        .find(|w| w.read_with(cx, |wb, cx| wb.root_for_test(cx)).ok().flatten().as_deref() == Some(dir_c.as_str()))
        .expect("c opened");
    assert_eq!(ids(a, cx), [a.window_id(), c.window_id()], "c joined a's list");
    assert_eq!(ids(b, cx), [b.window_id()], "b's list is as it was");
    // A folder open in the other set is shown there, never opened twice.
    b.update(cx, |wb, window, cx| wb.rail_open_path(&dir_c, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), 3, "no second copy of c");
    assert_eq!(ids(b, cx), [b.window_id()]);
    // Next Project in b has nowhere to go: a's projects are not its own.
    b.update(cx, |wb, window, cx| wb.next_project(&NextProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(ids(b, cx), [b.window_id()]);
}

/// The projects kept for the next start keep their sets and the one on screen, and *Reopen Last Projects* brings back each set
/// as one list: the first in this window's list, the other in a window of its own beside it, with the one on screen in front.
#[gpui::test]
fn the_last_projects_come_back_set_by_set(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let canon = |name: &str| ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project(name)).unwrap());
    let (pa, pb, pc) = (canon("rail-last-sets-a"), canon("rail-last-sets-b"), canon("rail-last-sets-c"));
    let (a, b, c) = (open_window(cx), open_window(cx), open_alone(cx));
    for (w, dir) in [(a, &pa), (b, &pb), (c, &pc)] {
        w.update(cx, |wb, window, cx| wb.open_path(dir, window, cx)).unwrap();
    }
    cx.run_until_parked();
    cx.update(|cx| set_shown(c.window_id(), cx));
    cx.update(remember_open_projects);
    let saved = a.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(LAST_KEY))).unwrap().expect("saved");
    let last = LastProjects::parse(&saved);
    assert_eq!(last.groups, vec![vec![(None, pa.clone()), (None, pb.clone())], vec![(None, pc.clone())]], "two sets");
    assert_eq!(last.front, Some((None, pc.clone())), "and the one on screen");

    // The next start: one empty window, the saved value in its state.
    let made = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = made.clone();
    cx.update(|app| {
        app.set_global(crate::update_restart::TestWindows(std::rc::Rc::new(move |app, how| {
            let w = open_in_memory(app);
            record.borrow_mut().push((w, how));
            Some(w)
        })))
    });
    let fresh = open_alone(cx);
    fresh.update(cx, |wb, _, _| wb.persist.state.as_ref().map(|s| s.set(LAST_KEY, &saved))).unwrap();
    // The earlier windows are gone by now.
    for w in [a, b, c] {
        w.update(cx, |_, window, _| window.remove_window()).unwrap();
    }
    cx.run_until_parked();
    fresh.update(cx, |wb, window, cx| wb.reopen_last_projects(&ReopenLastProjects, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(fresh.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap(), Some(pa.clone()), "the first set in this window");
    let made = made.borrow().clone();
    let root = |w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext| w.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap();
    let hidden: Vec<_> = made.iter().filter(|(_, how)| matches!(how, crate::NewWindow::Behind(_))).map(|(w, _)| *w).collect();
    let beside: Vec<_> = made.iter().filter(|(_, how)| matches!(how, crate::NewWindow::Apart)).map(|(w, _)| *w).collect();
    assert_eq!((hidden.len(), beside.len()), (1, 1), "b behind this window, c in a window of its own");
    assert_eq!(root(hidden[0], cx), Some(pb));
    assert_eq!(root(beside[0], cx), Some(pc));
    assert_eq!(ids(fresh, cx), [fresh.window_id(), hidden[0].window_id()], "a and b are one list again");
    assert_eq!(ids(beside[0], cx), [beside[0].window_id()], "c is a list of its own");
}

/// With `window.restoreSession` on, a start brings back the last run's projects whatever their number: one project too.
#[gpui::test]
fn one_project_comes_back_at_the_start_too(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let canon = |name: &str| ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project(name)).unwrap());
    let only = canon("rail-one-back");
    let first = open_window(cx);
    first.update(cx, |wb, window, cx| wb.open_path(&only, window, cx)).unwrap();
    cx.run_until_parked();
    cx.update(remember_open_projects);
    let saved = first.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(LAST_KEY))).unwrap();
    assert!(saved.is_some(), "one project is kept for the next start");
    let fresh = open_alone(cx);
    fresh.update(cx, |wb, _, _| wb.persist.state.as_ref().map(|s| s.set(LAST_KEY, &saved.unwrap()))).unwrap();
    first.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.update(|app| {
        let mut s = app.global::<Settings>().clone();
        (s.startup, s.restore_session) = (crate::settings::Startup::Welcome, true);
        app.set_global(s);
    });
    fresh.update(cx, |wb, window, cx| wb.restore_last(window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(fresh.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap(), Some(only));
}

/// A new project window whose connection fails closes, and the project it was opened from is shown again with why.
#[gpui::test]
fn a_new_project_that_cannot_connect_closes_and_the_last_project_is_back(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-give-up"));
    let made = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = made.clone();
    cx.update(|app| {
        app.set_global(crate::update_restart::TestWindows(std::rc::Rc::new(move |app, _| {
            count.set(count.get() + 1);
            Some(open_in_memory(app))
        })))
    });
    let first = open_window(cx);
    first.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    first.update(cx, |wb, window, cx| wb.connect("codeyard-test-nohost-at-all.invalid".into(), window, cx)).unwrap();
    let start = std::time::Instant::now();
    cx.run_until_parked();
    assert_eq!(made.get(), 1, "a new project window tried to connect");
    while cx.update(|cx| cx.windows().len()) != 1 {
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "the new window gives up");
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
    let notice = first.read_with(cx, |wb, _| wb.notice_text()).unwrap().unwrap_or_default();
    assert!(notice.contains("codeyard-test-nohost-at-all.invalid"), "the opener says why: {notice:?}");
}

/// An update restart brings back each set of projects as one list: the first set in the window the process started with,
/// the other in a window of its own beside it, the rest of each set hidden behind; the project that was in front is in front.
#[gpui::test]
fn an_update_restart_brings_back_each_set_as_one_list(cx: &mut TestAppContext) {
    use crate::update_restart::{Folder, Handover};
    crate::qa_workbench_tests::globals(cx);
    let canon = |name: &str| ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project(name)).unwrap());
    let (pa, pb, pc) = (canon("rail-restart-sets-a"), canon("rail-restart-sets-b"), canon("rail-restart-sets-c"));
    let h = Handover {
        to: "0.2.0".into(),
        windows: vec![
            Folder { host: None, path: pa.clone(), group: 0 },
            Folder { host: None, path: pc.clone(), group: 1 },
            Folder { host: None, path: pb.clone(), group: 0 },
        ],
        focused: 1,
        old_daemon_pid: None,
    };
    let first = open_alone(cx);
    let mut made = Vec::new();
    cx.update(|app| {
        crate::update_restart::reopen_windows(
            &h,
            first,
            &mut |app, how| {
                let w = open_in_memory(app);
                made.push((w, how));
                Some(w)
            },
            app,
        )
    });
    cx.run_until_parked();
    let root = |w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext| w.read_with(cx, |wb, cx| wb.root_for_test(cx)).unwrap();
    assert_eq!(root(first, cx), Some(pa));
    let beside = made.iter().find(|(_, how)| matches!(how, crate::NewWindow::Apart)).map(|(w, _)| *w).expect("c beside");
    let behind = made.iter().find(|(_, how)| matches!(how, crate::NewWindow::Behind(_))).map(|(w, _)| *w).expect("b behind");
    assert_eq!((root(beside, cx), root(behind, cx)), (Some(pc), Some(pb)));
    assert_eq!(ids(first, cx), [first.window_id(), behind.window_id()], "a and b: one list");
    assert_eq!(ids(beside, cx), [beside.window_id()], "c: a list of its own");
    assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(beside.window_id()), "the one that was in front");
}

/// The title bar's bell counts the projects of its own list that wait (a click walks that list), and a click on the banner
/// of a project of another set brings that set's window forward instead of putting it in this window's place.
#[gpui::test]
fn the_bell_counts_its_own_list_and_a_banner_of_another_set_shows_it_where_it_is(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (a, b) = (open_alone(cx), open_alone(cx));
    b.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        set_shown(b.window_id(), cx);
        set_shown(a.window_id(), cx);
    });
    let term = b.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Claude needs your permission\x07", cx));
    cx.run_until_parked();
    a.update(cx, |wb, window, cx| wb.rail_review(window, cx)).unwrap();
    let waiting = |w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext| {
        cx.update(|cx| cx.try_global::<Seen>().and_then(|s| s.1.get(&rail_groups::group_of(w.window_id(), cx)).copied()).unwrap_or(0))
    };
    assert_eq!(waiting(a, cx), 0, "nothing of a's list waits");
    let a_frame = a.update(cx, |wb, _, _| wb.chrome.sidebar_w).unwrap();
    a.update(cx, |wb, window, cx| {
        wb.chrome.sidebar_w = a_frame + 17.;
        wb.switch_to_project(b.window_id(), window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window().map(|w| w.window_id())), Some(b.window_id()), "b comes forward");
    assert_ne!(b.read_with(cx, |wb, _| wb.chrome.sidebar_w).unwrap(), a_frame + 17., "not as a switch inside a's list (no layout taken)");
}

/// Connected to mess-d in /mess, the person wants erp, a sibling of /mess, on the same server: the list's "+" offers *Open
/// Folder on mess-d…*, whose picker opens on that host at /mess's parent; a few letters and Enter open erp (the first match,
/// not the partial path) as a project of its own in this window's list, on the same host. The next picker on that host starts
/// where this one was; Tab completes a partial name. A local project's "+" has no such entry.
#[gpui::test]
fn open_folder_on_host_opens_a_sibling_on_the_same_host_in_this_list(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let alias = "mess-d";
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("rail-on-host"));
    for d in ["mess", "erp", "hr"] {
        std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
    }
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    assert!(!plus_menu(None, true).iter().any(|(_, cmd)| *cmd == RailCmd::OpenFolderOnHost), "a local project's + has no host entry");
    assert_eq!(plus_menu(Some(alias), true)[0].0.label, tf("Open Folder on {}…", &[&alias]));
    let first = window_on(cx, alias, &format!("{base}/mess"));
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    let query = |cx: &mut VisualTestContext| first.read_with(cx, |wb, cx| wb.overlay_query(cx)).unwrap();
    let wait_for = |cx: &mut VisualTestContext, label: &str| {
        let start = std::time::Instant::now();
        while !first.read_with(cx, |wb, cx| wb.overlay_labels(cx)).unwrap().unwrap_or_default().iter().any(|l| l == label) {
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "{label} listed");
            cx.executor().advance_clock(std::time::Duration::from_millis(150));
            cx.run_until_parked();
        }
    };
    first
        .update(&mut visual, |wb, window, cx| {
            wb.chrome.rail.menu_on = Some((RailItem::Header, gpui::point(px(10.), px(10.))));
            wb.run_rail_menu(RailCmd::OpenFolderOnHost, window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(query(&mut visual).as_deref(), Some(&*format!("{base}/")), "the picker starts at the parent of /mess");
    first.update(&mut visual, |wb, _, cx| wb.overlay.as_ref().unwrap().picker.update(cx, |p, cx| p.set_query(format!("{base}/er"), cx))).unwrap();
    wait_for(&mut visual, "erp/");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    let windows: Vec<_> = visual.update(|_, cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    assert_eq!(windows.len(), 2, "a project of its own");
    let erp = windows.into_iter().find(|w| *w != first).unwrap();
    assert_eq!(erp.read_with(&visual, |wb, cx| wb.workspace_key(cx)).unwrap(), Some((Some(alias.to_string()), format!("{base}/erp"))));
    assert_eq!(first.read_with(&visual, |wb, cx| wb.root(cx)).unwrap(), Some(format!("{base}/mess")), "/mess stays");
    assert_eq!(ids(first, &mut visual), [first.window_id(), erp.window_id()], "in this window's list");

    // From erp's own "+": the picker starts where the last one on mess-d was; Tab completes "h" to "hr/".
    erp.update(&mut visual, |wb, window, cx| wb.open_folder_on_host(&OpenFolderOnHost, window, cx)).unwrap();
    let mut on_erp = VisualTestContext::from_window(erp.into(), &visual);
    on_erp.run_until_parked();
    let query = |cx: &mut VisualTestContext| erp.read_with(cx, |wb, cx| wb.overlay_query(cx)).unwrap();
    assert_eq!(query(&mut on_erp).as_deref(), Some(&*format!("{base}/")), "where the last picker on mess-d was");
    erp.update(&mut on_erp, |wb, _, cx| wb.overlay.as_ref().unwrap().picker.update(cx, |p, cx| p.set_query(format!("{base}/h"), cx))).unwrap();
    let start = std::time::Instant::now();
    while !erp.read_with(&on_erp, |wb, cx| wb.overlay_labels(cx)).unwrap().unwrap_or_default().iter().any(|l| l == "hr/") {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "hr/ listed");
        on_erp.executor().advance_clock(std::time::Duration::from_millis(150));
        on_erp.run_until_parked();
    }
    on_erp.simulate_keystrokes("tab");
    on_erp.run_until_parked();
    assert_eq!(query(&mut on_erp).as_deref(), Some(&*format!("{base}/hr/")), "Tab completes the folder under the cursor");
    // Enter then opens hr itself (the path typed), and the next picker on mess-d starts at hr's parent, not inside hr.
    on_erp.executor().advance_clock(std::time::Duration::from_millis(150));
    on_erp.run_until_parked();
    on_erp.simulate_keystrokes("enter");
    on_erp.run_until_parked();
    let hr = on_erp.update(|_, cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).find(|w| *w != first && *w != erp).expect("hr opened");
    assert_eq!(hr.read_with(&on_erp, |wb, cx| wb.root(cx)).unwrap(), Some(format!("{base}/hr")));
    hr.update(&mut on_erp, |wb, window, cx| wb.open_folder_on_host(&OpenFolderOnHost, window, cx)).unwrap();
    on_erp.run_until_parked();
    assert_eq!(hr.read_with(&on_erp, |wb, cx| wb.overlay_query(cx)).unwrap().as_deref(), Some(&*format!("{base}/")), "at hr's parent");
}

/// `~` and Enter opens the home folder: an empty last part is no partial name, so no subfolder is under the cursor.
#[gpui::test]
fn the_home_folder_and_enter_opens_home_not_its_first_subfolder(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("rail-picker-home"));
    std::fs::create_dir_all(format!("{base}/sub")).unwrap();
    let w = window_on(cx, "mess-d", &format!("{base}/sub"));
    let mut visual = VisualTestContext::from_window(w.into(), cx);
    w.update(&mut visual, |wb, window, cx| {
        wb.open_remote_folder(window, cx);
        wb.overlay.as_ref().unwrap().picker.update(cx, |p, cx| p.set_query(format!("{base}/"), cx));
    })
    .unwrap();
    visual.executor().advance_clock(std::time::Duration::from_millis(150));
    visual.run_until_parked();
    let selected = w.read_with(&visual, |wb, cx| wb.overlay.as_ref().map(|o| o.picker.read(cx).selected_for_test())).unwrap();
    assert_eq!(selected, Some(0), "the typed path, not the first subfolder");
    let home = w.read_with(&visual, |wb, _| wb.remote.host.info().home.clone()).unwrap();
    w.update(&mut visual, |wb, _, cx| wb.overlay.as_ref().unwrap().picker.update(cx, |p, cx| p.set_query("~".into(), cx))).unwrap();
    visual.executor().advance_clock(std::time::Duration::from_millis(150));
    visual.run_until_parked();
    let selected = w.read_with(&visual, |wb, cx| wb.overlay.as_ref().map(|o| o.picker.read(cx).selected_for_test())).unwrap();
    assert_eq!(selected, Some(0), "~ is {home}: the typed path stays under the cursor");
}

/// ⌃R's Disconnect is the last row, and while a command runs in the project it asks first: disconnecting ends it.
#[gpui::test]
fn disconnect_asks_first_while_a_command_runs(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-disconnect-asks"));
    let w = window_on(cx, "mess-d", &dir);
    w.update(cx, |wb, window, cx| {
        wb.set_shell("/bin/cat");
        wb.new_terminal(&NewTerminal, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let term = w.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, _| t.feed_for_test(b"\x1b]133;A\x07$ make\r\n\x1b]133;C\x07"));
    w.update(cx, |wb, window, cx| wb.pick_switch(super::projects::SwitchChoice::Disconnect, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "asks before ending the command");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(w.read_with(cx, |wb, _| wb.host_alias()).unwrap().is_some(), "Cancel keeps the connection");
}

/// ⌘O in a project on an SSH host opens the folder picker for a project of its own (the folder open stays), as the list's "+"
/// does; it never swaps the project here for another folder.
#[gpui::test]
fn open_folder_with_a_project_here_opens_a_project_of_its_own(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-cmd-o"));
    let w = window_on(cx, "mess-d", &dir);
    w.update(cx, |wb, window, cx| {
        window.focus(&wb.focus_handle(cx));
        window.dispatch_action(Box::new(super::super::OpenFolder), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let new_project = w.read_with(cx, |wb, _| matches!(wb.overlay, Some(Overlay { kind: OverlayKind::RemoteFolder { new_project: true, .. }, .. }))).unwrap();
    assert!(new_project, "the folder picked opens as a project of its own");
}

/// The keys for Next / Previous Project that need no backtick reach the project switch from the terminal and from the editor,
/// where Cmd+Alt+arrows are taken (Add Cursor, the terminal's previous and next command).
#[gpui::test]
fn the_project_keys_without_a_backtick_work_in_the_terminal_and_the_editor(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let canon = |name: &str| ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project(name)).unwrap());
    let (first, second) = (open_window(cx), open_window(cx));
    let (dir_a, dir_b) = (canon("rail-keys-a"), canon("rail-keys-b"));
    for (w, dir) in [(first, &dir_a), (second, &dir_b)] {
        w.update(cx, |wb, window, cx| wb.open_path(dir, window, cx)).unwrap();
    }
    first.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    let front = |cx: &mut TestAppContext| cx.update(|cx| cx.active_window().map(|w| w.window_id()));
    // From the terminal.
    first
        .update(cx, |wb, window, cx| {
            window.activate_window();
            let term = wb.terminals_for_test().remove(0);
            window.focus(&term.focus_handle(cx));
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes(crate::PROJECT_DOWN);
    visual.run_until_parked();
    assert_eq!(front(cx), Some(second.window_id()), "from the terminal");
    // From the editor.
    let file = dir_b.clone() + "/src/main.rs";
    second.update(cx, |wb, window, cx| wb.open_path(&file, window, cx)).unwrap();
    cx.run_until_parked();
    second
        .update(cx, |wb, window, cx| {
            window.activate_window();
            let ed = wb.active_editor_entity().expect("an editor");
            window.focus(&ed.focus_handle(cx));
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(second.into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes(crate::PROJECT_UP);
    visual.run_until_parked();
    assert_eq!(front(cx), Some(first.window_id()), "from the editor");
}

/// A project whose connection was lost has *Reconnect* in its menu, which comes back to its own folder (no folder picker); its
/// host's header has *Reconnect All on <host>* while any of its projects is lost. Picking the lost host in ⌃R does the same.
#[gpui::test]
fn a_lost_project_reconnects_to_its_folder_from_the_list(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-reconnect"));
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    let w = window_on(cx, "mess-d", &dir);
    w.update(cx, |wb, _, _| wb.remote.conn = Conn::Failed { alias: "mess-d".into(), message: "Connection lost".into() }).unwrap();
    let id = w.window_id();
    let p = w.update(cx, |wb, window, cx| wb.rail_projects(window, cx).remove(0)).unwrap();
    let labels: Vec<String> = project_menu(&p, &Folders::default()).into_iter().map(|(i, _)| i.label.to_string()).collect();
    assert!(labels.contains(&t("Reconnect").to_string()), "{labels:?}");
    let header: Vec<String> = host_menu(&Some("mess-d".into()), &Folders::default(), 1).into_iter().map(|(i, _)| i.label.to_string()).collect();
    assert_eq!(header[0], tf("Reconnect All on {}", &[&"mess-d"]));
    w.update(cx, |wb, window, cx| {
        wb.chrome.rail.menu_on = Some((RailItem::Project(id), gpui::point(px(10.), px(10.))));
        wb.run_rail_menu(RailCmd::Reconnect, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let (connected, root, picker) = w.read_with(cx, |wb, cx| (wb.host_alias(), wb.root(cx), wb.remote_folder_open())).unwrap();
    assert_eq!((connected.as_deref(), root.as_deref(), picker), (Some("mess-d"), Some(dir.as_str()), false), "back in its folder");
    // ⌃R: the lost host's row reconnects the same way.
    w.update(cx, |wb, _, _| wb.remote.conn = Conn::Failed { alias: "mess-d".into(), message: "Connection lost".into() }).unwrap();
    w.update(cx, |wb, window, cx| wb.pick_switch(super::projects::SwitchChoice::Connect("mess-d".into()), window, cx)).unwrap();
    cx.run_until_parked();
    let (connected, picker) = w.read_with(cx, |wb, _| (wb.host_alias(), wb.remote_folder_open())).unwrap();
    assert_eq!((connected.as_deref(), picker), (Some("mess-d"), false));
}

/// File ▸ Close Project has ⇧⌘W on macOS, as the list's ×; elsewhere no key (Ctrl+Shift+W closes a terminal tab there).
#[gpui::test]
fn close_project_has_a_key(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let keys = cx.update(|cx| crate::commands::Command::action("", CloseProject).shortcut(cx));
    assert_eq!(keys.is_some(), cfg!(target_os = "macos"), "a key for Close Project on macOS only");
}

/// A project saved under a name of its own (★ in ⌃R, projects.jsonc) is called by that name in the list too.
#[gpui::test]
fn a_saved_project_is_listed_by_its_saved_name(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let config = crate::qa_workbench_tests::fresh("rail-saved-name-config");
    let dir = ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project("erp")).unwrap());
    std::fs::write(config.join("projects.jsonc"), format!(r#"[{{ "name": "ERP", "path": {dir:?}, "host": null }}]"#)).unwrap();
    let w = cx.update(|app| {
        app.open_window(gpui::WindowOptions::default(), |window, cx| {
            cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), Some(config.clone()), window, cx))
        })
        .expect("a window")
    });
    w.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    let name = w.update(cx, |wb, window, cx| wb.rail_projects(window, cx).remove(0).name).unwrap();
    assert_eq!(name, "ERP");
}

/// The processes of the test server's `agent --attach` bridges, as (pid, whether it is this computer's `ssh` end).
#[cfg(unix)]
fn bridges(sshd: &crate::test_sshd::Sshd) -> Vec<(String, bool)> {
    let marker = format!("{}/remote/agent", sshd.dir.display());
    let out = std::process::Command::new("ps").args(["-Ao", "pid=,comm=,args="]).output().map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&out)
        .lines()
        .filter(|l| l.contains(&marker) && l.contains("--attach"))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            Some((words.next()?.to_string(), words.next()?.ends_with("ssh")))
        })
        .collect()
}

/// Runs `cx` until `done`, for at most `secs` seconds of real time (the connection's threads run outside the test clock).
#[cfg(unix)]
fn wait_real(cx: &mut TestAppContext, secs: u64, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let limit = std::time::Duration::from_secs(secs * crate::test_sshd::timeout_scale());
    let start = std::time::Instant::now();
    loop {
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(start.elapsed() < limit, "timeout: {what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Two projects, `a` and `b`, on the test's SSH host, in one list and one state (as the app has: a folder's session is kept
/// there under the folder). `a`'s terminal floods just after its bridge on the host stops reading (stuck behind an ssh channel
/// that went dead), and then its connection drops, as its heartbeat drops it.
#[cfg(unix)]
struct StalledPair {
    sshd: crate::test_sshd::Sshd,
    a: gpui::WindowHandle<Workbench>,
    b: gpui::WindowHandle<Workbench>,
    a_path: String,
    b_path: String,
    /// The bridges on the host before the stall: a new one of `a` is not among them.
    known: Vec<(String, bool)>,
    _stopped: Stopped,
}

#[cfg(unix)]
fn connected(w: gpui::WindowHandle<Workbench>, path: &str, cx: &mut TestAppContext) -> bool {
    w.read_with(cx, |wb, cx| wb.conn_for_test() == "connected" && wb.root(cx).as_deref() == Some(path)).unwrap_or(false)
}

/// Whether `a`'s first terminal shows what its flood prints when it is done. Not always on a line of its own: what had gone
/// into the dead connection is lost, so the line before it may be cut.
#[cfg(unix)]
fn flood_done(wb: &Workbench, cx: &gpui::App) -> bool {
    wb.terminals.first().is_some_and(|t| t.read(cx).screen_text().contains("flood-2"))
}

#[cfg(unix)]
fn stalled_pair(cx: &mut TestAppContext, name: &str) -> Option<StalledPair> {
    let sshd = crate::test_sshd::start(name)?;
    crate::qa_workbench_tests::globals(cx);
    let state_file = sshd.dir.join("state.db");
    let make = move |app: &mut gpui::App| {
        app.open_window(gpui::WindowOptions { show: false, ..Default::default() }, |window, cx| {
            cx.new(|cx| Workbench::with_state(state::State::open(&state_file).ok(), None, window, cx))
        })
        .expect("a window")
    };
    let made = make.clone();
    cx.update(|app| app.set_global(crate::update_restart::TestWindows(std::rc::Rc::new(move |app, _| Some(made(app))))));
    let (a_dir, b_dir) = (sshd.dir.join("a"), sshd.dir.join("b"));
    for dir in [&a_dir, &b_dir] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let (a_path, b_path) = (a_dir.to_string_lossy().into_owned(), b_dir.to_string_lossy().into_owned());
    let connect = |path: &str, cx: &mut TestAppContext| {
        let w = cx.update(|app| make(app));
        cx.update(|app| rail_groups::join(w.window_id(), SET, app));
        let path = path.to_string();
        w.update(cx, |wb, window, cx| {
            wb.remote.pending_path = Some(path);
            wb.connect(crate::test_sshd::ALIAS.into(), window, cx);
        })
        .unwrap();
        w
    };
    let a = connect(&a_path, cx);
    wait_real(cx, 30, "a connected", |cx| connected(a, &a_path, cx));
    let a_bridge = bridges(&sshd);
    let b = connect(&b_path, cx);
    wait_real(cx, 30, "b connected", |cx| connected(b, &b_path, cx));
    let known = bridges(&sshd);

    // The flood is bounded, so the test clock can settle once it is shown.
    a.update(cx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx)).unwrap();
    wait_real(cx, 30, "a's terminal", |cx| a.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some())).unwrap());
    // It prints `flood-2` when done: computed by the shell, so the command line it echoes never shows it.
    a.update(cx, |wb, _, cx| wb.terminals[0].update(cx, |t, _| t.send("sleep 2; yes stall-flood | head -c 2000000; echo flood-$((1+1))\n"))).unwrap();
    wait_real(cx, 10, "the command echoed", |cx| a.read_with(cx, |wb, cx| wb.terminals[0].read(cx).screen_text().contains("flood-$((1+1))")).unwrap());
    let stopped = Stopped(a_bridge.iter().filter(|(_, ssh)| !ssh).map(|(pid, _)| pid.clone()).collect());
    for pid in &stopped.0 {
        std::process::Command::new("kill").args(["-STOP", pid]).status().unwrap();
    }
    std::thread::sleep(std::time::Duration::from_secs(4));
    cx.run_until_parked();
    assert!(!a.read_with(cx, flood_done).unwrap(), "the flood was still running when the bridge stopped");
    for (pid, _) in a_bridge.iter().filter(|(_, ssh)| *ssh) {
        std::process::Command::new("kill").arg(pid).status().unwrap();
    }
    // Meanwhile the other project on that host works.
    let host = b.read_with(cx, |wb, _| wb.remote.host.clone()).unwrap();
    let path = b_path.clone();
    assert!(std::thread::spawn(move || host.read_dir(&path).is_ok()).join().unwrap(), "the other project on the host reads its folder");
    assert_eq!(b.read_with(cx, |wb, _| wb.conn_for_test()).unwrap(), "connected");
    Some(StalledPair { sshd, a, b, a_path, b_path, known, _stopped: stopped })
}

/// The stalled project gets its own session back through a new bridge, and the other project on the host works throughout.
#[cfg(unix)]
#[gpui::test]
fn a_stalled_ssh_project_comes_back_and_its_neighbour_on_the_host_keeps_working(cx: &mut TestAppContext) {
    let Some(pair) = stalled_pair(cx, "rail-stall") else { return };
    let StalledPair { sshd, a, b, a_path, b_path, known, .. } = &pair;
    wait_real(cx, 60, "a back on its own session", |cx| {
        connected(*a, a_path, cx) && bridges(sshd).iter().any(|(pid, ssh)| !ssh && !known.iter().any(|(k, _)| k == pid))
    });
    // The same terminal, whose shell ran on through the stall, finishes its flood: the session was resumed, not replaced.
    wait_real(cx, 60, "a's terminal finishes its flood", |cx| a.read_with(cx, flood_done).unwrap());
    assert!(connected(*b, b_path, cx), "b stayed connected");
}

/// The stalled project closed from the list (its row's ×) and its folder opened again from the other project's *Open Folder
/// on <host>…*: it opens as a project of its own, connected (the session kept under the folder is the stalled one).
#[cfg(unix)]
#[gpui::test]
fn a_stalled_ssh_project_closed_and_opened_again_connects(cx: &mut TestAppContext) {
    let Some(pair) = stalled_pair(cx, "rail-stall-reopen") else { return };
    let StalledPair { a, b, a_path, b_path, .. } = &pair;
    let (a, b) = (*a, *b);
    b.update(cx, |wb, window, cx| wb.rail_close(a.window_id(), window, cx)).unwrap();
    cx.run_until_parked();
    // Its terminal is still printing, so closing it asks first.
    if cx.has_pending_prompt() {
        cx.simulate_prompt_answer(t("Close Project"));
    }
    wait_real(cx, 10, "a closed", |cx| !cx.update(|app| app.windows().iter().any(|w| w.window_id() == a.window_id())));
    b.update(cx, |wb, window, cx| {
        wb.open_folder_on_host(&OpenFolderOnHost, window, cx);
        wb.overlay.as_ref().expect("the folder picker").picker.update(cx, |p, cx| p.set_query(a_path.clone(), cx));
        wb.on_folder_event(&PickerEvent::Confirm(Pick::Input), window, cx);
    })
    .unwrap();
    let again = |cx: &mut TestAppContext| {
        cx.update(|app| app.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).find(|w| *w != b && w.window_id() != a.window_id())
    };
    wait_real(cx, 60, "the folder open again, connected", |cx| again(cx).is_some_and(|w| connected(w, a_path, cx)));
    assert!(connected(b, b_path, cx), "b stayed connected");
}

/// Processes stopped by a test: continued when it ends, failed or not, so the server's cleanup can end them.
#[cfg(unix)]
struct Stopped(Vec<String>);

#[cfg(unix)]
impl Drop for Stopped {
    fn drop(&mut self) {
        for pid in &self.0 {
            let _ = std::process::Command::new("kill").args(["-CONT", pid]).status();
        }
    }
}

/// The "+" menu: the two ways to open a folder, then *Recent Projects ▸*, a line, then the ways to get one from elsewhere.
/// With nothing left to offer (every recent folder is open) *Recent Projects* is dimmed.
#[test]
fn plus_menu_offers_recent_projects_and_dims_it_when_nothing_is_left() {
    let labels = |menu: &[(crate::menu::MenuItem, RailCmd)]| menu.iter().map(|(i, _)| i.label.to_string()).collect::<Vec<_>>();
    let menu = plus_menu(Some("mess-d"), true);
    assert_eq!(
        labels(&menu),
        [
            tf("Open Folder on {}…", &[&"mess-d"]),
            t("Open Folder…").into(),
            t("Recent Projects").into(),
            t("Connect to SSH Host…").into(),
            t("Clone Git Repository…").into()
        ]
    );
    let recent = &menu[2].0;
    assert!(recent.submenu && recent.enabled);
    assert_eq!(menu[2].1, RailCmd::RecentProjects);
    assert_eq!(menu.iter().map(|(i, _)| i.separator).collect::<Vec<_>>(), [false, false, false, true, false]);
    let none_left = plus_menu(None, false);
    assert!(!none_left.iter().find(|(_, cmd)| *cmd == RailCmd::RecentProjects).expect("still listed").0.enabled, "dimmed");
}

/// The folders opened before, from the "+" menu: *Recent Projects ▸* opens at the same place with the ones not open now
/// (this window's own folder left out), grouped under this computer; one picked opens as a project of its own in this list
/// through the switcher's way (`open_recent`), and is not offered again. A folder that is gone asks to remove it from Recent
/// here, opening no window; *All Recent Projects…* opens the switcher.
#[gpui::test]
fn recent_projects_open_a_closed_folder_as_a_project_of_this_list(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["recent-here"]);
    let w = w[0];
    let here = w.read_with(cx, |wb, cx| wb.root(cx)).unwrap().expect("a folder");
    let other = ui::local_path(&crate::qa_workbench_tests::project("recent-other"));
    let gone = ui::local_path(&crate::qa_workbench_tests::fresh("recent-gone")) + "/gone";
    w.update(cx, |wb, _, _| {
        let state = wb.persist.state.as_ref().expect("a store");
        state.record_workspace(None, &gone).unwrap();
        state.record_workspace(None, &other).unwrap();
    })
    .unwrap();
    let open_submenu = |cx: &mut TestAppContext| {
        w.update(cx, |wb, window, cx| {
            wb.chrome.rail.menu_on = Some((RailItem::Header, gpui::point(px(10.), px(10.))));
            wb.run_rail_menu(RailCmd::RecentProjects, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    let choose = |cx: &mut TestAppContext, label: &str| {
        w.update(cx, |wb, _, cx| {
            let menu = wb.menu.as_ref().expect("the submenu").menu.clone();
            let ix = menu.read(cx).labels().iter().position(|l| l == label).unwrap_or_else(|| panic!("{label} in {:?}", menu.read(cx).labels()));
            menu.update(cx, |m, cx| m.activate(ix, cx));
        })
        .unwrap();
        cx.run_until_parked();
    };
    open_submenu(cx);
    let name = |p: &str| ui::file_name(p).to_string();
    assert_eq!(menu_labels(w, cx), [t("This computer").to_string(), name(&other), name(&gone), t("All Recent Projects…").to_string()]);
    assert!(!menu_labels(w, cx).contains(&name(&here)), "this window's own folder is not offered");

    choose(cx, &name(&gone));
    assert!(cx.has_pending_prompt(), "asks whether to remove it from Recent");
    let windows = |cx: &mut TestAppContext| cx.update(|cx| cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect::<Vec<_>>());
    assert_eq!(windows(cx).len(), 1, "no window is opened for a folder that is gone");
    cx.simulate_prompt_answer("Keep");
    cx.run_until_parked();

    open_submenu(cx);
    choose(cx, &name(&other));
    let all = windows(cx);
    assert_eq!(all.len(), 2, "a project of its own");
    let opened = all.into_iter().find(|v| *v != w).unwrap();
    assert_eq!(opened.read_with(cx, |wb, cx| wb.root(cx)).unwrap(), Some(other.clone()));
    assert_eq!(ids(w, cx), [w.window_id(), opened.window_id()], "in this window's list");

    // Picked again from the first window: it is open now, so it is no longer offered.
    open_submenu(cx);
    assert!(!menu_labels(w, cx).contains(&name(&other)), "{:?}", menu_labels(w, cx));
    choose(cx, t("All Recent Projects…"));
    assert!(w.read_with(cx, |wb, cx| wb.overlay_labels(cx)).unwrap().is_some(), "the switcher opens");
}

/// *Open Folder on mess-d…* with the path untouched lists mess-d's recent folders first (the open one marked), the cursor on
/// the newest that is not open: Enter opens it as a project of its own in this list, over the same host, through
/// `open_recent`. Picking the open one shows that project; typing a path hides them.
#[gpui::test]
fn open_folder_on_host_offers_that_hosts_recent_folders_first(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    // A host of this run alone: a new project window's store is shared with other tests and runs.
    let alias = &*format!("mess-{}", std::process::id());
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("rail-host-recents"));
    for d in ["mess", "erp", "hr"] {
        std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
    }
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    let first = window_on(cx, alias, &format!("{base}/mess"));
    first
        .update(cx, |wb, _, _| {
            let state = wb.persist.state.as_ref().expect("a store");
            state.record_workspace(Some(alias), &format!("{base}/hr")).unwrap();
            state.record_workspace(Some(alias), &format!("{base}/erp")).unwrap();
            state.record_workspace(None, &format!("{base}/hr")).unwrap();
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    first.update(&mut visual, |wb, window, cx| wb.open_folder_on_host(&OpenFolderOnHost, window, cx)).unwrap();
    visual.run_until_parked();
    let labels = first.read_with(&visual, |wb, cx| wb.overlay_labels(cx)).unwrap().expect("the picker");
    let start = format!("{base}/");
    assert_eq!(labels[..5], [tf("Recent on {}", &[&alias]), "erp".into(), "hr".into(), "mess".into(), tf("In {}", &[&start])], "{labels:?}");
    let read = first.update(&mut visual, |wb, window, cx| wb.overlay.as_ref().unwrap().picker.read(cx).a11y_view(8, window)).unwrap();
    assert!(read.rows[3].1.as_deref().is_some_and(|d| d.ends_with(&format!(" · {}", t("open")))), "the open one says so: {:?}", read.rows);
    assert_eq!(read.selected, Some(1), "the cursor is on the newest that is not open");

    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    let windows: Vec<_> = visual.update(|_, cx| cx.windows()).into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    assert_eq!(windows.len(), 2, "a project of its own");
    let erp = windows.into_iter().find(|w| *w != first).unwrap();
    assert_eq!(erp.read_with(&visual, |wb, cx| wb.workspace_key(cx)).unwrap(), Some((Some(alias.to_string()), format!("{base}/erp"))));
    assert_eq!(ids(first, &mut visual), [first.window_id(), erp.window_id()], "in this window's list");
    assert!(first.read_with(&visual, |wb, _| wb.overlay.is_none()).unwrap(), "the picker closed");

    // From erp, mess is open: picking it shows that project, opening nothing. (Each test window has a store of its own; the
    // app's windows share one.)
    erp.update(&mut visual, |wb, window, cx| {
        wb.persist.state.as_ref().expect("a store").record_workspace(Some(alias), &format!("{base}/mess")).unwrap();
        wb.open_folder_on_host(&OpenFolderOnHost, window, cx);
    })
    .unwrap();
    let mut on_erp = VisualTestContext::from_window(erp.into(), &visual);
    on_erp.run_until_parked();
    let read = erp.update(&mut on_erp, |wb, window, cx| wb.overlay.as_ref().unwrap().picker.read(cx).a11y_view(12, window)).unwrap();
    let open = format!(" · {}", t("open"));
    let mess = read.rows.iter().position(|(l, d)| l == "mess" && d.as_deref().is_some_and(|d| d.ends_with(&open)));
    let mess = mess.unwrap_or_else(|| panic!("the open mess offered: {:?}", read.rows));
    erp.update(&mut on_erp, |wb, _, cx| wb.overlay.as_ref().unwrap().picker.update(cx, |p, cx| p.a11y_choose(mess, true, cx))).unwrap();
    on_erp.run_until_parked();
    let count = on_erp.update(|_, cx| cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).count());
    assert_eq!(count, 2, "nothing new opens");
    assert_eq!(front(cx), Some(first.window_id()), "mess comes forward");
}

/// A window connected to a host but holding no folder yet: *Open Folder on <host>…* opens the folder in this window, while a
/// recent opens as a project of its own (`open_recent`); so no recents are offered there, and nothing is left without a folder.
#[gpui::test]
fn a_host_window_without_a_folder_offers_no_recents(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let alias = &*format!("bare-{}", std::process::id());
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("rail-bare-host"));
    std::fs::create_dir_all(format!("{base}/erp")).unwrap();
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    let w = open_window(cx);
    let alias_owned = alias.to_string();
    w.update(cx, |wb, window, cx| wb.attach_host(crate::container_monitor::tests::FixtureHost::new(), alias_owned, window, cx)).unwrap();
    cx.run_until_parked();
    w.update(cx, |wb, window, cx| {
        wb.close_overlay(window, cx);
        wb.persist.state.as_ref().expect("a store").record_workspace(Some(alias), &format!("{base}/erp")).unwrap();
        assert_eq!(wb.root(cx), None, "no folder yet");
        wb.open_folder_on_host(&OpenFolderOnHost, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let labels = w.read_with(cx, |wb, cx| wb.overlay_labels(cx)).unwrap().expect("the picker");
    assert!(!labels.contains(&tf("Recent on {}", &[&alias])), "{labels:?}");
    let mut visual = VisualTestContext::from_window(w.into(), cx);
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    let windows: Vec<_> = cx.update(|cx| cx.windows().into_iter().filter_map(|v| v.downcast::<Workbench>()).collect());
    assert_eq!(windows.len(), 1, "the folder opens in this window");
}

/// A recent folder of an SSH host no project is connected to, picked from *Recent Projects ▸*: a project of its own connects to
/// that host and opens the folder, in this list.
#[gpui::test]
fn a_recent_on_a_host_not_connected_connects_and_opens_as_a_project(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["recent-ssh-here"])[0];
    let alias = &*format!("far-{}", std::process::id());
    let dir = ui::local_path(&crate::qa_workbench_tests::project("recent-ssh-far"));
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    w.update(cx, |wb, window, cx| {
        wb.persist.state.as_ref().expect("a store").record_workspace(Some(alias), &dir).unwrap();
        wb.chrome.rail.menu_on = Some((RailItem::Header, gpui::point(px(10.), px(10.))));
        wb.run_rail_menu(RailCmd::RecentProjects, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let labels = menu_labels(w, cx);
    assert!(labels.contains(&tf("{} (not connected)", &[&alias])), "{labels:?}");
    let ix = labels.iter().position(|l| *l == ui::file_name(&dir)).expect("offered");
    w.update(cx, |wb, _, cx| {
        let menu = wb.menu.as_ref().expect("the submenu").menu.clone();
        menu.update(cx, |m, cx| m.activate(ix, cx));
    })
    .unwrap();
    cx.run_until_parked();
    let windows: Vec<_> = cx.update(|cx| cx.windows().into_iter().filter_map(|v| v.downcast::<Workbench>()).collect());
    assert_eq!(windows.len(), 2, "a project of its own");
    let far = windows.into_iter().find(|v| *v != w).unwrap();
    assert_eq!(far.read_with(cx, |wb, cx| wb.workspace_key(cx)).unwrap(), Some((Some(alias.to_string()), dir.clone())));
    assert_eq!(ids(w, cx), [w.window_id(), far.window_id()], "in this window's list");
}

/// What drawing the list costs per frame with the most projects it holds, each with a full terminal screen and a saved
/// projects file: `cargo test -p app --bin codeyard rail_render_cost -- --ignored --nocapture` (a measure, not a check).
#[gpui::test]
#[ignore]
fn rail_render_cost(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let config = crate::qa_workbench_tests::fresh("rail-cost-config");
    std::fs::write(config.join("projects.jsonc"), r#"[{ "name": "Saved", "path": "/nowhere", "host": null }]"#).unwrap();
    let screen: Vec<u8> = (0..60).flat_map(|i| format!("line {i}: compiling crate {i} of 60 with some words to read\r\n").into_bytes()).collect();
    let windows: Vec<_> = (0..MAX_PROJECTS)
        .map(|n| {
            let config = config.clone();
            let w = cx.update(|app| {
                app.open_window(gpui::WindowOptions::default(), |window, cx| {
                    cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), Some(config), window, cx))
                })
                .expect("a window")
            });
            cx.update(|app| rail_groups::join(w.window_id(), SET, app));
            let dir = ui::local_path(&crate::qa_workbench_tests::project(&format!("rail-cost-{n}")));
            w.update(cx, |wb, window, cx| {
                wb.open_path(&dir, window, cx);
                wb.set_shell("/bin/cat");
                wb.new_terminal(&NewTerminal, window, cx);
            })
            .unwrap();
            w
        })
        .collect();
    cx.run_until_parked();
    for w in &windows {
        let term = w.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
        term.update(cx, |t, _| t.feed_for_test(&screen));
    }
    windows[0].update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    cx.run_until_parked();
    let frames = 300;
    let mut times: Vec<std::time::Duration> = windows[0]
        .update(cx, |wb, window, cx| {
            let p = *palette(cx);
            (0..frames)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let rail = wb.project_rail(window, &p, cx);
                    let took = start.elapsed();
                    assert!(rail.is_some());
                    took
                })
                .collect()
        })
        .unwrap();
    times.sort();
    let us = |d: std::time::Duration| d.as_secs_f64() * 1e6;
    println!(
        "rail_render_cost: {} projects, {frames} frames: median {:.0} µs, p90 {:.0} µs, min {:.0} µs",
        MAX_PROJECTS,
        us(times[frames / 2]),
        us(times[frames * 9 / 10]),
        us(times[0])
    );
}

/// A project window with a folder and a terminal whose command is running (OSC 133 C, as a shell with integration says).
/// The terminal's program stays alive and prints nothing: a script that runs `cat`, since a shell is started with `-l`
/// and GNU `cat` (Linux) exits at once on that option where BSD `cat` (macOS) takes it.
#[cfg(unix)]
fn running_project(cx: &mut TestAppContext, name: &str) -> gpui::WindowHandle<Workbench> {
    use std::os::unix::fs::PermissionsExt;
    let dir = ui::local_path(&crate::qa_workbench_tests::project(name));
    let shell = crate::qa_workbench_tests::fresh(&format!("{name}-shell")).join("shell");
    std::fs::write(&shell, "#!/bin/sh\nexec cat\n").unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let w = open_window(cx);
    w.update(cx, |wb, window, cx| {
        wb.open_path(&dir, window, cx);
        wb.set_shell(&shell.to_string_lossy());
        wb.new_terminal(&NewTerminal, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let term = w.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, _| t.print_for_test(b"\x1b]133;A\x07$ make\r\n\x1b]133;C\x07"));
    w
}

fn is_open(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.windows().iter().any(|h| h.window_id() == w.window_id()))
}

/// Close Project (the row's ×, the menu, ⇧⌘W) asks first while a command or an agent runs in the project, since closing it
/// ends them; Cancel keeps it, Close Project closes it. A project with nothing running closes without a word.
#[cfg(unix)]
#[gpui::test]
fn closing_a_project_asks_first_while_a_command_runs(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let busy = running_project(cx, "rail-close-busy");
    busy.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "asks before ending the command");
    cx.simulate_prompt_answer(t("Cancel"));
    cx.run_until_parked();
    assert!(is_open(busy, cx), "Cancel keeps the project");
    busy.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer(t("Close Project"));
    cx.run_until_parked();
    assert!(!is_open(busy, cx), "closed once the person said so");

    let idle = open_window(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::project("rail-close-idle"));
    idle.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    idle.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "nothing runs: nothing to ask");
    assert!(!is_open(idle, cx));
}

/// A command that is alive but quiet (`sleep`, a REPL waiting for input) is not shown as running, yet closing still ends it,
/// so the question is still asked.
#[cfg(unix)]
#[gpui::test]
fn closing_asks_while_a_quiet_command_is_alive(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let quiet = running_project(cx, "rail-close-quiet");
    let term = quiet.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, _| t.set_quiet_for_test(std::time::Duration::from_secs(60)));
    let status = quiet.update(cx, |wb, window, cx| {
        let me = window.window_handle().window_id();
        wb.rail_projects(window, cx).into_iter().find(|p| p.id == me).unwrap().status
    });
    assert_eq!(status.unwrap(), Status::Idle, "quiet for a minute: nothing happens");
    quiet.update(cx, |wb, window, cx| wb.close_project(&CloseProject, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "it still runs, and closing ends it");
    cx.simulate_prompt_answer(t("Cancel"));
}

/// The question names the project and how many commands or agents end with it.
#[test]
fn the_close_question_says_what_ends() {
    let q = crate::questions::close_project("erp", 2);
    assert_eq!(q.title, tf("Close {}?", &[&"erp"]));
    assert!(q.detail.as_deref().is_some_and(|d| d.contains('2')), "{:?}", q.detail);
    assert_eq!(q.buttons.first().map(String::as_str), Some(t("Close Project")));
}

/// Windows reuse the places of closed ones: the list still lists them in the order they were opened.
#[gpui::test]
fn a_window_opened_later_is_listed_later_even_in_a_reused_place(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let first: Vec<_> = (0..3).map(|_| open_window(cx)).collect();
    for w in &first[..2] {
        w.update(cx, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
    }
    let (c, d) = (open_window(cx), open_window(cx));
    cx.run_until_parked();
    let order = ids(c, cx);
    let at = |w: gpui::WindowHandle<Workbench>| order.iter().position(|id| *id == w.window_id()).expect("listed");
    assert!(at(c) < at(d), "c was opened before d: {order:?} (c {:?}, d {:?})", c.window_id(), d.window_id());
}

/// The project shown is always an open one: a window that closed is not it any more.
#[gpui::test]
fn a_closed_window_is_never_the_project_shown(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (a, b) = (open_window(cx), open_window(cx));
    cx.update(|cx| {
        set_shown(a.window_id(), cx);
        set_shown(b.window_id(), cx);
    });
    b.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| shown_project(cx)), Some(a.window_id()));
}

/// Saved groups that cannot be read are never written over: the first change keeps them aside, under a key of their own.
#[gpui::test]
fn unreadable_saved_groups_are_kept_aside_before_a_change(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = open_window(cx);
    let saved = |cx: &mut TestAppContext, key: &'static str| w.read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get(key))).unwrap();
    w.update(cx, |wb, _, cx| {
        wb.persist.state.as_ref().expect("state").set(FOLDERS_KEY, "{oops").expect("saved");
        cx.remove_global::<ProjectsOpen>();
        wb.load_projects_state(cx);
        wb.edit_folders(cx, |f| f.toggle_host(None));
    })
    .unwrap();
    assert_eq!(saved(cx, UNREADABLE_FOLDERS_KEY).as_deref(), Some("{oops"), "the damaged value is kept");
    assert!(saved(cx, FOLDERS_KEY).is_some_and(|v| Folders::parse(&v).is_some()), "and the change is saved");
    // A later change does not replace what was kept aside with a readable value.
    w.update(cx, |wb, _, cx| wb.edit_folders(cx, |f| f.toggle_host(None))).unwrap();
    assert_eq!(saved(cx, UNREADABLE_FOLDERS_KEY).as_deref(), Some("{oops"));
}

/// *Reconnect All on <host>* reconnects what its menu counted: the host group's lost projects, not those in a group of yours.
#[test]
fn reconnect_all_reconnects_the_lost_projects_of_the_host_group_only() {
    let lost = |id, folder| Project { link: Some(Link::Lost("gone".into())), folder, ..project(id, Some("box"), Status::Failed) };
    let projects = [lost(1, None), lost(2, Some(9)), project(3, Some("box"), Status::Idle), lost(4, None)];
    let host = Some("box".to_string());
    assert_eq!(super::rail_menu::lost_in_host_group(&projects, &host), vec![gpui::WindowId::from(1), gpui::WindowId::from(4)]);
}

/// Deleting a group says so with Undo, which brings it back where it was with its projects.
#[gpui::test]
fn a_deleted_group_comes_back_with_undo(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = open_window(cx);
    let key: ProjectKey = (None, "/somewhere/erp".into());
    let (first, second) = w
        .update(cx, |wb, _, cx| {
            wb.edit_folders(cx, |f| {
                let a = f.create("Clients");
                let b = f.create("Later");
                f.put(key.clone(), Some(a), &[]);
                (a, b)
            })
        })
        .unwrap();
    let before = cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone());
    w.update(cx, |wb, _, cx| wb.delete_group(first, cx)).unwrap();
    assert!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.folder(first).is_none()));
    assert!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.folder(second).is_some()));
    let entry = w.read_with(cx, |wb, _| wb.history_for_test().remove(0)).unwrap();
    assert_eq!(entry.action.as_ref().map(|a| a.label()), Some("Undo"), "Undo on the notice: {:?}", entry.message);
    w.update(cx, |wb, window, cx| wb.run_notification_action_for_test(entry.serial, window, cx)).unwrap();
    assert_eq!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.clone()), before, "back where it was, with its project");
}

/// The list draws from what was read of every window, yet a folder opened in another project of the list after it was drawn
/// shows at its next frame (a frame reads only its own window again).
#[gpui::test]
fn a_folder_opened_in_another_project_shows_in_the_list_drawn(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-fresh-a"]);
    let later = open_window(cx);
    visual.run_until_parked();
    let dir = ui::local_path(&crate::qa_workbench_tests::project("rail-fresh-b"));
    later.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    w[0].update(cx, |_, _, cx| cx.notify()).unwrap();
    visual.run_until_parked();
    let labels: Vec<String> = rail_controls(&mut visual).into_iter().map(|c| c.label).collect();
    assert!(labels.iter().any(|l| l.starts_with("rail-fresh-b")), "{labels:?}");
}

/// Two switches in quick succession (B, then C before B came forward): the second one wins, whichever window draws first
/// or comes forward late; the project skipped steps back.
#[gpui::test]
fn the_last_of_two_quick_switches_wins(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-quick-a", "rail-quick-b", "rail-quick-c"]);
    let (a, b, c) = (w[0], w[1], w[2]);
    a.update(cx, |wb, window, cx| wb.switch_to_project(b.window_id(), window, cx)).unwrap();
    cx.executor().advance_clock(Duration::from_millis(200));
    a.update(cx, |wb, window, cx| wb.switch_to_project(c.window_id(), window, cx)).unwrap();
    // C draws and comes forward; B, which never drew, comes forward late.
    VisualTestContext::from_window(c.into(), cx).run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(front(cx), Some(c.window_id()), "the last switch wins");
    assert_eq!(cx.update(|cx| shown_project(cx)), Some(c.window_id()));
}

/// Only the last switch of a group may bring its window forward; a switch in another group's list cancels nothing.
#[gpui::test]
fn a_later_switch_of_the_group_supersedes_an_earlier_one(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let first = begin_switch(1, cx);
        let second = begin_switch(1, cx);
        let elsewhere = begin_switch(2, cx);
        assert!(!switch_is_current(1, first, cx), "superseded");
        assert!(switch_is_current(1, second, cx));
        assert!(switch_is_current(2, elsewhere, cx), "another group's switch stands");
    });
}

/// The list's focus ring reads at 3:1 or more in every built-in theme against the list and the rows it may touch (the theme's
/// own ring colour where it does).
#[test]
fn the_focus_ring_reads_in_every_theme() {
    use super::rail_view::ring_color;
    for th in theme::themes::builtin() {
        let p = th.palette;
        let ring = ring_color(&p);
        for (what, back) in [("surface", p.surface), ("surface_hover", p.surface_hover), ("surface_active", p.surface_active)] {
            let ratio = theme::themes::contrast(ring, back);
            assert!(ratio >= 3., "{}: ring {ring:06x} on {what} {back:06x} is {ratio:.2}:1", th.id);
        }
        let own = [p.surface, p.surface_hover, p.surface_active].iter().all(|b| theme::themes::contrast(p.focus_ring, *b) >= 3.);
        if own {
            assert_eq!(ring, p.focus_ring, "{}: the theme's own ring where it reads", th.id);
        }
    }
}

/// From the keyboard the ring is a 2px line 2px outside the item under the cursor (a row or a header), never inside it (a
/// click hides it: `a_click_in_the_list_shows_no_focus_ring_until_a_key_moves_in_it`).
#[gpui::test]
fn the_focus_ring_is_outside_the_item_under_the_cursor(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-outline-a", "rail-outline-b"]);
    w[0].update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    let around = |b: gpui::Bounds<gpui::Pixels>| gpui::Bounds::new(b.origin - gpui::point(px(4.), px(4.)), b.size + gpui::size(px(8.), px(8.)));
    let row = visual.debug_bounds(format!("rail-row-{}", w[1].window_id().as_u64()).leak()).expect("drawn");
    assert_eq!(visual.debug_bounds("project-rail-ring"), Some(around(row)), "around the second row");
    visual.simulate_keystrokes("home");
    visual.run_until_parked();
    let header = visual.debug_bounds("rail-group-host").expect("drawn");
    assert_eq!(visual.debug_bounds("project-rail-ring"), Some(around(header)), "around the header");
}

/// What a screen reader says of a row: its name, what tells it apart, the state of its connection or its status, and whether
/// it is the project on screen.
#[test]
fn a_rows_label_says_its_link_its_hint_and_whether_it_is_current() {
    use super::rail_view::row_label;
    let p = project(1, Some("box"), Status::Idle);
    assert_eq!(row_label(&p, None, false), format!("p1, {}", t("Idle")));
    let connecting = Project { link: Some(Link::Connecting), ..p.clone() };
    assert_eq!(row_label(&connecting, None, false), format!("p1, {}", t("Connecting…")));
    let lost = Project { link: Some(Link::Lost("reset".into())), status: Status::Failed, ..p.clone() };
    assert_eq!(row_label(&lost, None, false), format!("p1, {}", t("Connection lost")));
    assert_eq!(row_label(&p, Some("main"), true), format!("p1, main, {}, {}", t("Idle"), t("current project")));
}

/// A connection being made has a glyph of its own, not the one of a project at work.
#[test]
fn connecting_has_its_own_glyph() {
    let connecting = row_glyph(Status::Idle, Some(&Link::Connecting));
    assert!(connecting.is_some());
    assert_ne!(connecting, row_glyph(Status::Running, None));
}

/// The name keeps room on the narrowest list, and nothing in a row moves when the pointer comes over it or a row is dragged
/// over it; its close button is a target of 20 to 22 px.
#[gpui::test]
fn a_rows_name_keeps_its_place_and_room(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let (w, mut visual) = rail_open_on(cx, &["rail-steady", "rail-steady", "rail-steady-other"]);
    cx.update(|cx| cx.global_mut::<ProjectsOpen>().width = rail_drag::MIN_W);
    w[0].update(cx, |_, _, cx| cx.notify()).unwrap();
    visual.run_until_parked();
    let name = |visual: &mut VisualTestContext, w: gpui::WindowHandle<Workbench>| {
        visual.debug_bounds(format!("rail-name-{}", w.window_id().as_u64()).leak()).expect("the name is drawn")
    };
    let before = name(&mut visual, w[1]);
    assert!(before.size.width >= px(56.), "room for the name at the narrowest: {before:?}");
    let row = row_at(&mut visual, w[1]);
    visual.simulate_mouse_move(row, None, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(name(&mut visual, w[1]), before, "the pointer over the row moves nothing");
    let close = visual.debug_bounds(format!("rail-close-{}", w[1].window_id().as_u64()).leak()).expect("its close button");
    assert!((px(20.)..=px(22.)).contains(&close.size.width) && (px(20.)..=px(22.)).contains(&close.size.height), "{close:?}");
    let target = name(&mut visual, w[2]);
    let from = row_at(&mut visual, w[0]);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(from + point(px(6.), px(4.)), Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    let over = row_at(&mut visual, w[2]);
    visual.simulate_mouse_move(over, Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    assert_eq!(name(&mut visual, w[2]), target, "a row dragged over it moves nothing");
    let to = row_at(&mut visual, w[2]);
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

/// Letters typed in the focused list move its cursor to the first item whose name starts with them (the Turkish İ too).
#[gpui::test]
fn typing_in_the_list_jumps_to_a_name(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["apple", "İstanbul", "berry"]);
    w[0].update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes("b e");
    visual.run_until_parked();
    assert_eq!(list_state(w[0], cx).0, Some(RailItem::Project(w[2].window_id())));
    cx.executor().advance_clock(Duration::from_secs(2));
    visual.simulate_keystrokes("i s");
    visual.run_until_parked();
    assert_eq!(list_state(w[0], cx).0, Some(RailItem::Project(w[1].window_id())), "a fresh start after a pause, İ as i");
}

/// A double click on the list's edge sets its width back to the default.
#[gpui::test]
fn a_double_click_on_the_edge_resets_the_width(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent};
    let (w, mut visual) = rail_open_on(cx, &["rail-reset-width"]);
    cx.update(|cx| cx.global_mut::<ProjectsOpen>().width = 300.);
    w[0].update(cx, |_, _, cx| cx.notify()).unwrap();
    visual.run_until_parked();
    let sash = visual.debug_bounds("project-rail-sash").expect("the edge").center();
    for click_count in [1, 2] {
        visual.simulate_event(MouseDownEvent { button: MouseButton::Left, position: sash, modifiers: Modifiers::none(), click_count, first_mouse: false });
        visual.simulate_event(MouseUpEvent { button: MouseButton::Left, position: sash, modifiers: Modifiers::none(), click_count });
    }
    visual.run_until_parked();
    assert_eq!(cx.update(|cx| cx.global::<ProjectsOpen>().width()), RAIL_W);
    let saved = w[0].read_with(cx, |wb, _| wb.persist.state.as_ref().and_then(|s| s.get("projects_width"))).unwrap();
    assert_eq!(saved.as_deref(), Some("0"), "kept as never dragged");
}

/// A double click on a group's header renames it and leaves its fold as it was (no fold and unfold on the way).
#[gpui::test]
fn a_double_click_on_a_groups_header_renames_it_without_folding(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent};
    let (w, mut visual) = rail_open_on(cx, &["rail-dbl-a"]);
    let id = w[0].update(cx, |wb, _, cx| wb.edit_folders(cx, |f| f.create("Clients"))).unwrap();
    visual.run_until_parked();
    let header = visual.debug_bounds(format!("rail-folder-{id}").leak()).expect("drawn").center();
    let folded = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ProjectsOpen>().folders.folder(id).is_some_and(|f| f.folded));
    for click_count in [1, 2] {
        visual.simulate_event(MouseDownEvent { button: MouseButton::Left, position: header, modifiers: Modifiers::none(), click_count, first_mouse: false });
        visual.simulate_event(MouseUpEvent { button: MouseButton::Left, position: header, modifiers: Modifiers::none(), click_count });
        visual.run_until_parked();
        assert!(!folded(cx), "never folded on the way (click {click_count})");
    }
    assert!(w[0].read_with(cx, |wb, _| wb.chrome.rail.renaming.is_some()).unwrap(), "renaming");
    cx.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    assert!(!folded(cx), "and not folded later");
    // One click folds it.
    visual.simulate_keystrokes("escape");
    visual.simulate_click(header, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    assert!(folded(cx), "a single click folds it");
}

/// A menu's entries that would do nothing are off: *Switch to Project* on the project on screen, *Move Up* at the top of its
/// group and *Move Down* at the bottom.
#[test]
fn entries_that_would_do_nothing_are_off() {
    use super::rail_menu::{Ends, with_place};
    let enabled = |entries: &[(crate::menu::MenuItem, RailCmd)], cmd: RailCmd| entries.iter().find(|(_, c)| *c == cmd).map(|(i, _)| i.enabled);
    let p = keyed(1, None, "/a");
    let menu = with_place(project_menu(&p, &Folders::default()), true, Ends { first: true, last: false });
    assert_eq!(enabled(&menu, RailCmd::Switch), Some(false));
    assert_eq!(enabled(&menu, RailCmd::MoveUp), Some(false));
    assert_eq!(enabled(&menu, RailCmd::MoveDown), Some(true));
    let menu = with_place(host_menu(&None, &Folders::default(), 0), false, Ends { first: false, last: true });
    assert_eq!(enabled(&menu, RailCmd::MoveUp), Some(true));
    assert_eq!(enabled(&menu, RailCmd::MoveDown), Some(false));
}

/// A header's tooltip says its whole name (a long one is cut short in the list).
#[test]
fn a_headers_tooltip_says_its_whole_name() {
    let tip = super::rail_view::header_tip("a-very-long-host-name.example.com", false, false);
    assert!(tip.starts_with("a-very-long-host-name.example.com\n"), "{tip}");
}

/// A saved project written with `~` or a trailing `/` in projects.jsonc is still called by its saved name.
#[gpui::test]
fn a_saved_path_with_tilde_or_slash_still_names_its_project(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let config = crate::qa_workbench_tests::fresh("rail-saved-slash-config");
    let dir = ui::local_path(&std::fs::canonicalize(crate::qa_workbench_tests::project("crm")).unwrap());
    std::fs::write(config.join("projects.jsonc"), format!(r#"[{{ "name": "CRM", "path": "{dir}/", "host": null }}]"#)).unwrap();
    let w = cx.update(|app| {
        app.open_window(gpui::WindowOptions::default(), |window, cx| {
            cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), Some(config.clone()), window, cx))
        })
        .expect("a window")
    });
    w.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    let name = w.update(cx, |wb, window, cx| wb.rail_projects(window, cx).remove(0).name).unwrap();
    assert_eq!(name, "CRM");
}

/// A connection lost with words in another language than the list's (said before the language changed) is not prefixed twice.
#[test]
fn a_lost_connection_is_not_prefixed_twice() {
    let why = tf("Connection lost: {}", &[&"broken pipe"]);
    let _tr = crate::i18n::LangGuard::set("tr");
    let p = Project { link: Some(Link::Lost(why.clone())), ..project(1, Some("box"), Status::Failed) };
    let tip = tooltip_text(&p, "", None);
    assert_eq!(tip.lines().nth(1), Some(why.as_str()), "{tip}");
}

/// The same letter typed again steps to the next name with it, wrapping; a longer prefix stays on a name that has it.
#[test]
fn the_same_letter_again_steps_to_the_next_name() {
    use super::rail_menu::jump_to;
    let names: Vec<(RailItem, String)> =
        ["alpha", "apex", "beta", "Ayvalık"].iter().enumerate().map(|(i, n)| (RailItem::Folder(i as u64), n.to_string())).collect();
    assert_eq!(jump_to(&names, 2, "a"), Some(RailItem::Folder(3)), "the next a-name after the cursor");
    assert_eq!(jump_to(&names, 0, "aa"), Some(RailItem::Folder(1)), "a typed twice: the next a-name");
    assert_eq!(jump_to(&names, 1, "aaa"), Some(RailItem::Folder(3)));
    assert_eq!(jump_to(&names, 3, "aa"), Some(RailItem::Folder(0)), "wrapping");
    assert_eq!(jump_to(&names, 0, "al"), Some(RailItem::Folder(0)), "a longer prefix stays on the name that has it");
    assert_eq!(jump_to(&names, 0, "z"), None);
}

/// A saved path as the list's keys have it: `~` is the home folder on this computer only, a trailing `/` goes, `/` stays.
#[test]
fn saved_paths_read_as_the_lists_keys() {
    use super::saved_path;
    let home = dirs::home_dir().unwrap().to_string_lossy().trim_end_matches('/').to_string();
    assert_eq!(saved_path("~/code/crm/", true), format!("{home}/code/crm"));
    assert_eq!(saved_path("~", true), home);
    assert_eq!(saved_path("~/code", false), "~/code", "on an SSH host `~` is the server's, left as written");
    assert_eq!(saved_path("~other/x", true), "~other/x", "another user's home is not guessed");
    assert_eq!(saved_path("/srv/app//", false), "/srv/app");
    assert_eq!(saved_path("/", true), "/");
}

/// A row's menu turns off what would do nothing where the row is: on the first row *Move Up*, on the project on screen
/// *Switch to Project*; a middle row's *Move Up* is on and moves it.
#[gpui::test]
fn a_rows_menu_turns_off_what_its_place_makes_a_no_op(cx: &mut TestAppContext) {
    let (w, _visual) = rail_open_on(cx, &["rail-place-a", "rail-place-b", "rail-place-c"]);
    let entries = |cx: &mut TestAppContext, row: gpui::WindowHandle<Workbench>| {
        w[0].update(cx, |wb, window, cx| {
            wb.open_rail_menu(RailItem::Project(row.window_id()), None, window, cx);
            let menu = wb.menu.as_ref().expect("a menu").menu.clone();
            menu.read(cx).items().iter().map(|i| (i.label.to_string(), i.enabled)).collect::<Vec<_>>()
        })
        .unwrap()
    };
    let enabled = |items: &[(String, bool)], label: &str| items.iter().find(|(l, _)| l == label).map(|(_, on)| *on);
    let first = entries(cx, w[0]);
    assert_eq!(enabled(&first, t("Switch to Project")), Some(false), "the project on screen");
    assert_eq!(enabled(&first, t("Move Up")), Some(false), "the first row");
    assert_eq!(enabled(&first, t("Move Down")), Some(true));
    let last = entries(cx, w[2]);
    assert_eq!(enabled(&last, t("Switch to Project")), Some(true));
    assert_eq!(enabled(&last, t("Move Down")), Some(false), "the last row");
    let middle = entries(cx, w[1]);
    assert_eq!(enabled(&middle, t("Move Up")), Some(true));
    w[0].update(cx, |wb, _, cx| {
        let menu = wb.menu.as_ref().expect("a menu").menu.clone();
        let ix = menu.read(cx).labels().iter().position(|l| *l == t("Move Up")).unwrap();
        menu.update(cx, |m, cx| m.activate(ix, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(ids(w[0], cx), [w[1].window_id(), w[0].window_id(), w[2].window_id()], "it moved up");
}

/// The ring is outside its item wherever the item is: after a group of your own, an empty group's hint row and a second
/// header, on the last row and on the header above it.
#[gpui::test]
fn the_focus_ring_is_outside_its_item_after_groups_and_hint_rows(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-ring-far-a", "rail-ring-far-b"]);
    let key = key_of(w[1], cx);
    w[0].update(cx, |wb, _, cx| {
        wb.edit_folders(cx, |f| {
            let (clients, empty) = (f.create("Clients"), f.create("Empty"));
            f.put(key, Some(clients), &[]);
            f.put((None, "/closed/project".into()), Some(empty), &[]);
        })
    })
    .unwrap();
    w[0].update(cx, |wb, window, cx| wb.focus_project_list(&FocusProjectList, window, cx)).unwrap();
    visual.run_until_parked();
    let around = |b: gpui::Bounds<gpui::Pixels>| gpui::Bounds::new(b.origin - gpui::point(px(4.), px(4.)), b.size + gpui::size(px(8.), px(8.)));
    visual.simulate_keystrokes("end");
    visual.run_until_parked();
    let last = visual.debug_bounds(format!("rail-row-{}", w[0].window_id().as_u64()).leak()).expect("drawn");
    assert_eq!(visual.debug_bounds("project-rail-ring"), Some(around(last)), "around the last row");
    visual.simulate_keystrokes("up");
    visual.run_until_parked();
    let header = visual.debug_bounds("rail-group-host").expect("drawn");
    assert_eq!(visual.debug_bounds("project-rail-ring"), Some(around(header)), "around the host's header");
}

/// Go to Project's detail says where a project is and the state of its connection while it is not up, else a status that
/// is not idle.
#[test]
fn go_to_projects_detail_says_the_link_state() {
    use super::go_to_detail;
    let p = project(1, Some("box"), Status::Idle);
    assert_eq!(go_to_detail(&p), "box");
    assert_eq!(go_to_detail(&Project { link: Some(Link::Connecting), ..p.clone() }), format!("box · {}", t("Connecting…")));
    let lost = Project { link: Some(Link::Lost("reset".into())), status: Status::Failed, ..p.clone() };
    assert_eq!(go_to_detail(&lost), format!("box · {}", t("Connection lost")));
    assert_eq!(go_to_detail(&project(2, None, Status::Attention)), format!("{} · {}", t("This computer"), Status::Attention.label()));
}

/// A row's status pill: none while idle or connecting (the glyph says it), else the status colour (the lost connection's
/// red first).
#[test]
fn a_status_pill_shows_only_what_needs_a_look() {
    use super::rail_view::status_pill;
    let p = theme::DARK;
    assert_eq!(status_pill(Status::Idle, None, &p), None);
    assert_eq!(status_pill(Status::Idle, Some(&Link::Connecting), &p), None);
    assert_eq!(status_pill(Status::Running, None, &p), Some(p.info));
    assert_eq!(status_pill(Status::Attention, None, &p), Some(p.warning));
    assert_eq!(status_pill(Status::Limit, None, &p), Some(p.warning));
    assert_eq!(status_pill(Status::Done, None, &p), Some(p.success));
    assert_eq!(status_pill(Status::Failed, None, &p), Some(p.danger));
    assert_eq!(status_pill(Status::Idle, Some(&Link::Lost("x".into())), &p), Some(p.danger));
}

/// A pill sits inside its row, short of its top and bottom, so the pills of rows next to each other never touch; the
/// current row is told by its highlight, not by a wider mark.
#[cfg(unix)]
#[gpui::test]
fn a_rows_pill_is_inside_it_and_short_of_its_neighbours(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let w = [running_project(cx, "rail-pill-a"), running_project(cx, "rail-pill-b")];
    w[0].update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(w[0].into(), cx);
    visual.simulate_resize(gpui::size(px(1000.), px(700.)));
    cx.executor().advance_clock(Duration::from_secs(2));
    visual.run_until_parked();
    let bounds =
        |visual: &mut VisualTestContext, what: &str, w: gpui::WindowHandle<Workbench>| visual.debug_bounds(format!("{what}-{}", w.window_id().as_u64()).leak());
    let (row, pill) = (bounds(&mut visual, "rail-row", w[1]).unwrap(), bounds(&mut visual, "rail-pill", w[1]));
    let pill = pill.expect("a pill for a project at work");
    assert!(pill.origin.x > row.origin.x && pill.origin.y > row.origin.y && pill.bottom() < row.bottom(), "{pill:?} in {row:?}");
    assert!(pill.size.height <= px(16.) && pill.size.width <= px(3.), "a short pill: {pill:?}");
}

/// The hint row of an empty group stays inside the list, also at its narrowest.
#[gpui::test]
fn an_empty_groups_hint_stays_inside_the_narrowest_list(cx: &mut TestAppContext) {
    // Turkish says it at length.
    let _tr = crate::i18n::LangGuard::set("tr");
    let (w, mut visual) = rail_open_on(cx, &["rail-hint-narrow"]);
    let id = w[0]
        .update(cx, |wb, _, cx| {
            wb.edit_folders(cx, |f| {
                let id = f.create("Clients");
                f.put((None, "/closed/project".into()), Some(id), &[]);
                id
            })
        })
        .unwrap();
    cx.update(|cx| cx.global_mut::<ProjectsOpen>().width = rail_drag::MIN_W);
    w[0].update(cx, |_, _, cx| cx.notify()).unwrap();
    visual.run_until_parked();
    let header = visual.debug_bounds(format!("rail-folder-{id}").leak()).expect("its header");
    let hint = visual.debug_bounds(format!("rail-folder-hint-{id}").leak()).expect("its hint");
    assert!(hint.right() <= header.right(), "{hint:?} past {header:?}");
}

/// No ring after any use of the pointer in the list: a click on a row or a header, a right click, a drag; a key then shows it.
#[gpui::test]
fn the_pointer_never_shows_the_ring(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let (w, mut visual) = rail_open_on(cx, &["rail-no-ring-a", "rail-no-ring-b", "rail-no-ring-c"]);
    let ring = |cx: &mut TestAppContext| w[0].update(cx, |wb, window, cx| wb.rail_ring_shown(window, cx)).unwrap();
    let header = visual.debug_bounds("rail-group-host").expect("drawn").center();
    visual.simulate_click(header, Modifiers::none());
    visual.run_until_parked();
    assert!(list_state(w[0], cx).1 && !ring(cx), "a header click moves the keyboard there without a ring");
    visual.simulate_keystrokes("down");
    assert!(ring(cx), "a key shows it");
    let row = row_at(&mut visual, w[0]);
    visual.simulate_mouse_down(row, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert!(!ring(cx), "a right click hides it");
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    w[0].update(cx, |wb, window, cx| window.focus(&wb.rail_focus(cx))).unwrap();
    visual.simulate_keystrokes("down");
    assert!(ring(cx));
    let (from, to) = (row_at(&mut visual, w[1]), row_at(&mut visual, w[2]));
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(from + point(px(6.), px(4.)), Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(!ring(cx), "a drag hides it");
}

/// A row's tooltip does not show over the list's menu: while a menu of the list is open, the rows give none (and without a
/// menu, one does).
#[gpui::test]
fn no_row_tooltip_over_an_open_menu(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let (w, mut visual) = rail_open_on(cx, &["rail-tip-menu-a", "rail-tip-menu-b", "rail-tip-menu-c"]);
    let tip = |row: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext| -> &'static str {
        let id = row.window_id();
        w[0].update(cx, |wb, window, cx| {
            let project = wb.rail_projects(window, cx).into_iter().find(|p| p.id == id).expect("listed");
            format!("tooltip:{}", super::rail_view::row_tip_for_test(&project, cx)).leak() as &'static str
        })
        .unwrap()
    };
    let row = row_at(&mut visual, w[1]);
    visual.simulate_mouse_move(row, None, Modifiers::none());
    visual.simulate_mouse_down(row, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert!(w[0].read_with(cx, |wb, _| wb.menu.is_some()).unwrap(), "the menu is open");
    cx.executor().advance_clock(Duration::from_secs(3));
    visual.run_until_parked();
    let over_menu = tip(w[1], cx);
    assert_eq!(visual.debug_bounds(over_menu), None, "no tooltip over the menu");
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let other = row_at(&mut visual, w[2]);
    visual.simulate_mouse_move(other, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(3));
    visual.run_until_parked();
    let shown = tip(w[2], cx);
    assert!(visual.debug_bounds(shown).is_some(), "a row gives its tooltip without a menu");
}

/// Only a running project's row has the turning sign; an idle one draws nothing that moves (no frame is asked for).
#[cfg(unix)]
#[gpui::test]
fn only_a_running_row_has_the_turning_sign(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let busy = running_project(cx, "rail-spin-busy");
    let idle = open_window(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::project("rail-spin-idle"));
    idle.update(cx, |wb, window, cx| wb.open_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    busy.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    busy.update(cx, |_, window, _| window.activate_window()).unwrap();
    let mut visual = VisualTestContext::from_window(busy.into(), cx);
    visual.simulate_resize(gpui::size(px(1000.), px(700.)));
    cx.executor().advance_clock(Duration::from_secs(2));
    visual.run_until_parked();
    let sign =
        |visual: &mut VisualTestContext, w: gpui::WindowHandle<Workbench>| visual.debug_bounds(format!("rail-running-{}", w.window_id().as_u64()).leak());
    let turning = sign(&mut visual, busy).expect("the running row's sign");
    assert_eq!(turning.size, gpui::size(px(12.), px(12.)), "12 px in the 14 px slot");
    assert_eq!(sign(&mut visual, idle), None, "nothing turns in an idle row");
}

/// A turning ring draws its window again at its own steps (`ui::until_next_spinner_step`), not at every frame of the display, since each
/// redraw draws the whole window; with reduced motion, or once nothing runs, it asks for no redraw at all.
#[cfg(unix)]
#[gpui::test]
fn a_turning_ring_redraws_its_window_only_at_its_steps(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    cx.update(|cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.reduce_motion = Some(false)));
    let busy = running_project(cx, "rail-spin-steps");
    busy.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    busy.update(cx, |_, window, _| window.activate_window()).unwrap();
    let mut visual = VisualTestContext::from_window(busy.into(), cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    visual.run_until_parked();
    let drawn = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let wb = busy.update(cx, |_, _, cx| cx.entity()).unwrap();
    let counted = drawn.clone();
    cx.update(|cx| cx.observe(&wb, move |_, _| counted.set(counted.get() + 1)).detach());
    let redraws_in_a_turn = |visual: &mut VisualTestContext| {
        drawn.set(0);
        for _ in 0..60 {
            visual.executor().advance_clock(Duration::from_millis(15));
            visual.run_until_parked();
        }
        drawn.get()
    };
    // 900 ms: one turn, in 24 steps.
    let turning = redraws_in_a_turn(&mut visual);
    assert!((20..=28).contains(&turning), "about one redraw a step: {turning}");
    cx.update(|cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.reduce_motion = Some(true)));
    visual.run_until_parked();
    assert!(redraws_in_a_turn(&mut visual) <= 2, "a still ring: only the list's own second");
    cx.update(|cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.reduce_motion = Some(false)));
    let term = busy.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, _| t.set_quiet_for_test(Duration::from_secs(60)));
    cx.executor().advance_clock(Duration::from_secs(2));
    visual.run_until_parked();
    assert!(redraws_in_a_turn(&mut visual) <= 2, "nothing runs: nothing turns");
}

/// The window's agent with a still screen works while one of its subagents writes its conversation, and stops working once
/// nothing was written for the quiet gap.
#[cfg(unix)]
#[gpui::test]
fn an_agent_with_a_still_screen_works_while_a_subagent_writes(cx: &mut TestAppContext) {
    use std::time::{Duration as Span, SystemTime};
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("rail-subagent-data");
    let dir = crate::qa_workbench_tests::project("rail-subagent");
    let cli = data.join("fake-agent");
    std::fs::write(&cli, "#!/bin/sh\nexec cat\n").unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    wb.update(cx, |wb, _| wb.set_data_dir(data));
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.open_agents(cx);
        wb.use_test_cli(cli.clone());
        wb.launch_test_agent(cli.clone(), window, cx);
    });
    crate::qa_integration_tests::wait_ticking(cx, "the agent runs", |cx| {
        wb.read_with(cx, |wb, cx| wb.agent_terminal().is_some_and(|t| t.read(cx).pty_handle().is_some()))
    });
    let status = |cx: &mut gpui::VisualTestContext| {
        wb.update_in(cx, |wb, window, cx| {
            wb.rail_tick(window, cx);
            let me = window.window_handle().window_id();
            wb.rail_projects(window, cx).into_iter().find(|p| p.id == me).unwrap().status
        })
    };
    assert_eq!(status(cx), Status::Idle, "a still screen and nothing written");
    let transcript = wb.read_with(cx, |wb, _| wb.agent_transcript_for_test()).expect("its conversation");
    let subagent = transcript.with_extension("").join("subagents").join("agent-a1.jsonl");
    std::fs::create_dir_all(subagent.parent().unwrap()).unwrap();
    std::fs::write(&subagent, "{}").unwrap();
    assert_eq!(status(cx), Status::Running, "a subagent wrote a moment ago");
    std::fs::File::options().write(true).open(&subagent).unwrap().set_modified(SystemTime::now() - Span::from_secs(60)).unwrap();
    assert_eq!(status(cx), Status::Idle, "and then nothing for a minute");
    std::fs::File::options().write(true).open(&subagent).unwrap().set_modified(SystemTime::now() + Span::from_secs(3600)).unwrap();
    assert_eq!(status(cx), Status::Idle, "a time ahead of the clock (the clock was set back) says nothing");
}
