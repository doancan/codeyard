use super::rail_view::RAIL_W;
use super::*;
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
    assert_eq!(other.note.as_deref(), Some("Claude needs your permission"), "the banner's body: what the program said");
    assert!(!other.note.as_deref().unwrap_or_default().contains("hunter2"), "never the terminal's text");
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
        terminals: 0,
        status,
        last_line: String::new(),
        note: None,
        key: None,
        urgent_tab: None,
        limit: None,
        link: None,
    }
}

#[test]
fn the_rail_lists_this_computer_first_then_hosts_in_opening_order_and_never_moves_a_waiting_project() {
    let list = ordered(vec![
        project(5, Some("prod"), Status::Idle),
        project(2, Some("dev"), Status::Attention),
        project(4, None, Status::Idle),
        project(1, None, Status::Running),
        project(3, Some("prod"), Status::Idle),
    ]);
    let ids: Vec<gpui::WindowId> = list.iter().map(|p| p.id).collect();
    assert_eq!(ids, [1, 4, 2, 3, 5].map(gpui::WindowId::from));
}

#[test]
fn stepping_wraps_and_the_urgent_step_skips_to_a_project_that_needs_you() {
    let list = ordered(vec![project(1, None, Status::Idle), project(2, None, Status::Limit), project(3, None, Status::Idle)]);
    let id = |n| gpui::WindowId::from(n);
    assert_eq!(step_from(&list, id(3), 1, false), Some(id(1)));
    assert_eq!(step_from(&list, id(1), -1, false), Some(id(3)));
    assert_eq!(step_from(&list, id(3), 1, true), Some(id(2)));
    assert_eq!(step_from(&list, id(2), 1, true), None, "only itself needs you");
}

#[test]
fn go_to_project_offers_the_most_recent_first_then_the_list() {
    let list = ordered(vec![project(1, None, Status::Idle), project(2, None, Status::Idle), project(3, Some("box"), Status::Idle)]);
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
    let term = |unseen, activity| TermSnapshot { exited: false, exit_code: None, launcher: false, unseen, activity, quiet_for: None };
    let (waiting, running) = (term(Some(Finished::Attention), Activity::Idle), term(None, Activity::Running("make".into())));
    assert_eq!(project_status(&[running, waiting], None, false), (Status::Attention, Some(1)));
    assert!(Status::Attention < Status::Running);
}
