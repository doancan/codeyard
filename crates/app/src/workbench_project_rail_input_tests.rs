//! The list by keyboard and pointer: focus and its ring, the menus, typing to a name, dragging, and the width.
use super::*;

#[gpui::test]
fn project_round_trip_preserves_editor_and_terminal_focus(cx: &mut TestAppContext) {
    let (windows, mut first) = rail_open_on(cx, &["rail-return-editor", "rail-return-terminal"]);
    let (a, b) = (windows[0], windows[1]);
    let path = format!("{}/src/main.rs", key_of(a, cx).1);
    a.update(cx, |wb, window, cx| wb.open_path(&path, window, cx)).unwrap();
    b.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    let mut second = VisualTestContext::from_window(b.into(), cx);
    second.simulate_resize(gpui::size(px(1000.), px(700.)));
    second.run_until_parked();
    let editor_focused = |cx: &mut TestAppContext| a.update(cx, |wb, window, cx| wb.active_editor().unwrap().focus_handle(cx).is_focused(window)).unwrap();
    let terminal_focused =
        |cx: &mut TestAppContext| b.update(cx, |wb, window, cx| wb.terminals[wb.active_terminal].focus_handle(cx).is_focused(window)).unwrap();
    assert!(editor_focused(cx));
    assert!(terminal_focused(cx));
    for _ in 0..2 {
        let at = row_at(&mut first, b);
        first.simulate_click(at, gpui::Modifiers::none());
        first.run_until_parked();
        assert_eq!(front(cx), Some(b.window_id()));
        assert!(terminal_focused(cx), "returning to the terminal should leave it ready for typing");
        let at = row_at(&mut second, a);
        second.simulate_click(at, gpui::Modifiers::none());
        second.run_until_parked();
        assert_eq!(front(cx), Some(a.window_id()));
        assert!(editor_focused(cx), "returning to the editor should leave it ready for typing");
    }
    first.simulate_input("roundtrip");
    first.run_until_parked();
    assert!(a.read_with(cx, |wb, cx| wb.active_editor().unwrap().read(cx).text().contains("roundtrip")).unwrap());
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
    let expected: Vec<String> = host_menu(&None, &Folders::default(), &[]).into_iter().map(|(item, _)| item.label.to_string()).collect();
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
    let file = crate::test_tmp::root().join(format!("codeyard-goto-{}.jsonc", std::process::id()));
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
        (RailItem::Host(None), host_menu(&None, &folders, &[])),
        (RailItem::Host(Some("box".into())), host_menu(&Some("box".into()), &folders, &[project(2, Some("box"), Status::Idle)])),
        (RailItem::Project(p.id), project_menu(&Project { host: Some("box".into()), link: Some(Link::Lost("x".into())), ..p.clone() }, &folders)),
        (RailItem::Header, plus_menu(None, true)),
        (RailItem::Header, plus_menu(Some("box"), false)),
        (RailItem::Header, recent_submenu_for_test()),
        (RailItem::Project(p.id), project_menu(&Project { host: Some("box".into()), ..p.clone() }, &folders)),
        (RailItem::Header, more_menu(Default::default())),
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
    assert_eq!(menu_labels(w[0], cx), more_menu(Default::default()).into_iter().map(|(i, _)| i.label.to_string()).collect::<Vec<_>>());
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

#[gpui::test]
fn ssh_header_add_opens_a_sibling_on_the_chosen_host(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("rail-host-add"));
    for name in ["first", "second"] {
        std::fs::create_dir_all(format!("{base}/{name}")).unwrap();
    }
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    let remote = window_on(cx, "build", &format!("{base}/first"));
    let other = window_on(cx, "other", &format!("{base}/first"));
    other.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(other.into(), cx);
    visual.run_until_parked();
    let label = tf("Open Folder on {}…", &[&"build"]);
    assert!(rail_controls(&mut visual).iter().any(|c| c.label == label && c.pressable));
    let add = visual.debug_bounds("rail-host-add-build").expect("the SSH header's plus").center();
    visual.simulate_click(add, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(!cx.update(|cx| cx.global::<ProjectsOpen>().folders.host_folded(&Some("build".into()))));
    assert!(!other.read_with(cx, |wb, _| wb.remote_folder_open()).unwrap());
    assert!(remote.read_with(cx, |wb, _| wb.remote_folder_open()).unwrap());
    let mut on_host = VisualTestContext::from_window(remote.into(), cx);
    remote.update(&mut on_host, |wb, _, cx| wb.set_overlay_query_for_test(format!("{base}/second"), cx)).unwrap();
    on_host.simulate_keystrokes("enter");
    on_host.run_until_parked();
    let projects = remote.update(cx, |wb, window, cx| wb.rail_projects(window, cx)).unwrap();
    assert_eq!(projects.len(), 3);
    assert!(projects.iter().any(|p| p.key == Some((Some("build".into()), format!("{base}/second")))));
    assert_eq!(remote.read_with(cx, |wb, cx| wb.root(cx)).unwrap(), Some(format!("{base}/first")));
}

#[gpui::test]
fn ssh_header_menu_uses_the_connected_project_in_its_group(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("rail-host-menu"));
    let lost = window_on(cx, "box", &base);
    lost.update(cx, |wb, _, _| wb.remote.conn = Conn::Failed { alias: "box".into(), message: "lost".into() }).unwrap();
    std::fs::create_dir_all(format!("{base}/live")).unwrap();
    let live = window_on(cx, "box", &format!("{base}/live"));
    let local = open_window(cx);
    local.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(local.into(), cx);
    visual.run_until_parked();
    let header = visual.debug_bounds("rail-group-host-box").unwrap().center();
    visual.simulate_mouse_down(header, gpui::MouseButton::Right, gpui::Modifiers::none());
    visual.run_until_parked();
    let labels = menu_labels(local, cx);
    assert!(labels.contains(&tf("Reconnect All on {}", &[&"box"])));
    let index = labels.iter().position(|s| s == &tf("Open Folder on {}…", &[&"box"])).expect("open on box");
    local.update(cx, |wb, _, cx| wb.menu.as_ref().unwrap().menu.update(cx, |m, cx| m.activate(index, cx))).unwrap();
    visual.run_until_parked();
    assert!(live.read_with(cx, |wb, _| wb.remote_folder_open()).unwrap());
    assert!(!lost.read_with(cx, |wb, _| wb.remote_folder_open()).unwrap());
    assert!(!local.read_with(cx, |wb, _| wb.remote_folder_open()).unwrap());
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

/// The pointer chooses which side of the row to insert on, independent of the direction of travel.
#[gpui::test]
fn dropping_between_rows_reorders(cx: &mut TestAppContext) {
    let (w, mut visual) = rail_open_on(cx, &["rail-drop-order-a", "rail-drop-order-b", "rail-drop-order-c"]);
    let ids: Vec<_> = w.iter().map(|w| w.window_id()).collect();
    let order = |cx: &mut TestAppContext| w[0].update(cx, |wb, window, cx| wb.rail_projects(window, cx).iter().map(|p| p.id).collect::<Vec<_>>()).unwrap();
    let mut place = |from: usize, on: usize, offset| {
        let start = row_at(&mut visual, w[from]);
        let end = row_at(&mut visual, w[on]) + gpui::point(px(0.), px(offset));
        drag_to(&mut visual, start, end);
    };
    place(2, 0, -5.);
    assert_eq!(order(cx), [ids[2], ids[0], ids[1]]);
    place(2, 1, 5.);
    assert_eq!(order(cx), ids);
    place(2, 0, 5.);
    assert_eq!(order(cx), [ids[0], ids[2], ids[1]], "after a row above the source");
    place(0, 1, -5.);
    assert_eq!(order(cx), [ids[2], ids[0], ids[1]], "before a row below the source");
    assert_eq!(front(cx), Some(ids[0]));
    w[0].update(cx, |wb, window, cx| window.focus(&wb.focus_handle(cx))).unwrap();
    visual.run_until_parked();
    visual.simulate_keystrokes("secondary-shift-1");
    visual.run_until_parked();
    assert_eq!(front(cx), Some(ids[2]), "number shortcuts use the new order");
}

#[gpui::test]
fn numbered_terminals_follow_the_strip_and_projects_work_with_the_panel_focused(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-number-a", "rail-number-b"]);
    let (a, b) = (w[0], w[1]);
    let path = format!("{}/src/main.rs", key_of(a, cx).1);
    let terms = a
        .update(cx, |wb, window, cx| {
            wb.new_terminal(&NewTerminal, window, cx);
            wb.new_terminal(&NewTerminal, window, cx);
            wb.chrome.panel_open = false;
            wb.open_path(&path, window, cx);
            wb.terminals_for_test()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(a.into(), cx);
    visual.run_until_parked();
    let selected = |cx: &mut TestAppContext| {
        a.update(cx, |wb, window, cx| {
            let term = wb.active_terminal().unwrap();
            assert!(wb.chrome.panel_open && wb.chrome.bottom == Bottom::Terminal && term.focus_handle(cx).is_focused(window));
            term
        })
        .unwrap()
    };
    visual.simulate_keystrokes("secondary-1");
    assert_eq!(selected(cx), terms[0]);
    visual.simulate_keystrokes("secondary-2 secondary-9");
    assert_eq!(selected(cx), terms[1]);
    a.update(cx, |wb, _, cx| wb.move_terminal(&terms[1], 0, cx)).unwrap();
    visual.simulate_keystrokes("secondary-2");
    assert_eq!(selected(cx), terms[0]);
    visual.simulate_keystrokes("secondary-shift-9");
    assert_eq!(front(cx), Some(a.window_id()));
    visual.simulate_keystrokes("secondary-shift-2");
    visual.run_until_parked();
    assert_eq!(front(cx), Some(b.window_id()));
    b.update(cx, |wb, window, cx| window.focus(&wb.focus_handle(cx))).unwrap();
    let mut second = VisualTestContext::from_window(b.into(), cx);
    second.run_until_parked();
    second.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-alt-1" } else { "secondary-shift-1" });
    second.run_until_parked();
    assert_eq!(front(cx), Some(a.window_id()));
    assert_eq!(selected(cx), terms[0]);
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

#[gpui::test]
fn project_rows_stay_free_of_tooltips_with_or_without_a_menu(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let (w, mut visual) = rail_open_on(cx, &["rail-tip-menu-a", "rail-tip-menu-b", "rail-tip-menu-c"]);
    let controls = rail_controls(&mut visual);
    let tip = |name: &str| -> &'static str {
        let description = controls.iter().filter_map(|c| c.description.as_deref()).find(|s| s.starts_with(name) && s.contains('\n')).unwrap();
        format!("tooltip:{description}").leak()
    };
    let row = row_at(&mut visual, w[1]);
    visual.simulate_mouse_move(row, None, Modifiers::none());
    visual.simulate_mouse_down(row, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert!(w[0].read_with(cx, |wb, _| wb.menu.is_some()).unwrap(), "the menu is open");
    cx.executor().advance_clock(Duration::from_secs(3));
    visual.run_until_parked();
    let over_menu = tip("rail-tip-menu-b");
    assert_eq!(visual.debug_bounds(over_menu), None, "no tooltip over the menu");
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let other = row_at(&mut visual, w[2]);
    visual.simulate_mouse_move(other, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(3));
    visual.run_until_parked();
    assert!(visual.debug_bounds(tip("rail-tip-menu-c")).is_none(), "no project tooltip after closing the menu");
}

#[gpui::test]
fn hovering_an_ssh_host_still_shows_connection_details(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let path = ui::local_path(&crate::qa_workbench_tests::fresh("rail-host-hover"));
    let w = window_on(cx, "build", &path);
    w.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut visual = VisualTestContext::from_window(w.into(), cx);
    visual.run_until_parked();
    let header = visual.debug_bounds("rail-group-host-build").unwrap();
    let controls = rail_controls(&mut visual);
    let host = controls.iter().find(|c| c.expanded == Some(true) && c.label.contains("build")).unwrap();
    let tip = format!("tooltip:{}", super::rail_view::header_tip(&host.label, false, false)).leak();
    visual.simulate_mouse_move(header.center(), None, gpui::Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(3));
    visual.run_until_parked();
    assert!(visual.debug_bounds(tip).is_some());
}

#[gpui::test]
fn remote_browser_browses_pins_creates_and_opens_multiple_siblings(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let base = ui::local_path(&crate::qa_workbench_tests::fresh("remote-browser"));
    for name in ["first", ".private", "second"] {
        std::fs::create_dir_all(format!("{base}/{name}")).unwrap();
    }
    cx.update(|cx| cx.set_global(crate::workbench::connect_glue::TestSsh(crate::container_monitor::tests::FixtureHost::new())));
    let w = window_on(cx, "build", &format!("{base}/first"));
    w.update(cx, |wb, window, cx| wb.open_folder_on_host(&OpenFolderOnHost, window, cx)).unwrap();
    let mut v = VisualTestContext::from_window(w.into(), cx);
    let tick = |v: &mut VisualTestContext| {
        v.run_until_parked();
        v.executor().advance_clock(std::time::Duration::from_millis(150));
        v.run_until_parked();
    };
    let click = |v: &mut VisualTestContext, key: &'static str| {
        let point = v.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}")).center();
        v.simulate_click(point, gpui::Modifiers::none());
        tick(v);
    };
    tick(&mut v);
    click(&mut v, "dir-hidden");
    assert!(w.read_with(cx, |wb, cx| wb.overlay_labels(cx).unwrap()).unwrap().contains(&".private/".into()));
    click(&mut v, "dir-pin");
    assert!(w.read_with(cx, |wb, _| wb.persist.pinned.contains(&(Some("build".into()), base.clone()))).unwrap());
    click(&mut v, "dir-create");
    v.simulate_input("new");
    v.simulate_keystrokes("enter");
    tick(&mut v);
    assert!(std::path::Path::new(&format!("{base}/new")).is_dir());
    assert_eq!(w.read_with(cx, |wb, cx| wb.overlay_query(cx)).unwrap(), Some(format!("{base}/new/")));
    click(&mut v, "dir-up");
    click(&mut v, "dir-many");
    for label in ["new/", "second/"] {
        w.update(cx, |wb, _, cx| {
            let ix = wb.overlay_labels(cx).unwrap().iter().position(|l| l == label).unwrap();
            wb.overlay.as_ref().unwrap().picker.update(cx, |p, cx| p.a11y_choose(ix, true, cx));
        })
        .unwrap();
    }
    v.simulate_keystrokes("enter");
    v.run_until_parked();
    assert_eq!(ids(w, cx).len(), 3);
}

#[gpui::test]
fn project_menu_opens_a_terminal_in_the_selected_local_or_ssh_folder(cx: &mut TestAppContext) {
    let windows = projects_on(cx, &["rail-source", "rail-terminal"]);
    let source = windows[0];
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-ssh-terminal"));
    let remote = window_on(cx, "build", &dir);
    for target in [windows[1], remote, source] {
        source
            .update(cx, |wb, window, cx| {
                window.activate_window();
                wb.open_rail_menu(RailItem::Project(target.window_id()), None, window, cx);
            })
            .unwrap();
        let ix = menu_labels(source, cx).iter().position(|label| label == t("New Terminal")).unwrap();
        source.update(cx, |wb, _, cx| wb.menu.as_ref().unwrap().menu.update(cx, |m, cx| m.activate(ix, cx))).unwrap();
        cx.run_until_parked();
        assert_eq!(front(cx), Some(target.window_id()));
        target
            .read_with(cx, |wb, cx| {
                assert_eq!(wb.terminals.len(), 1);
                assert_eq!(wb.terminals[0].read(cx).cwd_for_test(), wb.root(cx));
            })
            .unwrap();
    }
    let lost = Project { key: Some(key_of(remote, cx)), link: Some(Link::Lost("lost".into())), ..project(1, Some("build"), Status::Idle) };
    assert!(!project_menu(&lost, &Folders::default()).iter().any(|(item, _)| item.label == t("New Terminal")));
}

#[gpui::test]
fn project_menu_display_name_survives_reload_and_clears_without_changing_the_path(cx: &mut TestAppContext) {
    let source = projects_on(cx, &["rail-alias"])[0];
    let dir = key_of(source, cx).1;
    let remote = window_on(cx, "build", &dir);
    let key = key_of(remote, cx);
    let mut v = VisualTestContext::from_window(source.into(), cx);
    let rename = |name: &str, cx: &mut TestAppContext, v: &mut VisualTestContext| {
        source
            .update(cx, |wb, window, cx| {
                wb.chrome.rail.menu_on = Some((RailItem::Project(remote.window_id()), gpui::point(px(0.), px(0.))));
                wb.run_rail_menu(RailCmd::Customize, window, cx);
            })
            .unwrap();
        v.run_until_parked();
        v.simulate_keystrokes("enter");
        v.run_until_parked();
        source.update(cx, |wb, _, cx| wb.set_overlay_query_for_test(name.into(), cx)).unwrap();
        v.simulate_keystrokes("enter");
        v.run_until_parked();
    };
    rename("  Firma API  ", cx, &mut v);
    source
        .update(cx, |wb, window, cx| {
            cx.remove_global::<ProjectsOpen>();
            let projects = wb.rail_projects(window, cx);
            assert_eq!(projects.iter().find(|p| p.id == remote.window_id()).unwrap().name, "Firma API");
            assert_eq!(projects.iter().find(|p| p.id == source.window_id()).unwrap().name, "rail-alias");
            wb.search_projects(&SearchProjects, window, cx);
            assert!(wb.overlay_labels(cx).unwrap().contains(&"Firma API".into()));
            wb.close_overlay(window, cx);
        })
        .unwrap();
    assert_eq!(key_of(remote, cx), key);
    rename("", cx, &mut v);
    let name = source.update(cx, |wb, window, cx| wb.rail_projects(window, cx).into_iter().find(|p| p.id == remote.window_id()).unwrap().name).unwrap();
    assert_eq!(name, "rail-alias");
}

#[gpui::test]
fn host_commands_open_a_remote_terminal_and_confirm_closing_only_that_host(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-host-commands"));
    let remote = window_on(cx, "build", &dir);
    let local = open_window(cx);
    let run = |cx: &mut TestAppContext, cmd| {
        local
            .update(cx, |wb, window, cx| {
                wb.chrome.rail.menu_on = Some((RailItem::Host(Some("build".into())), gpui::point(px(0.), px(0.))));
                wb.run_rail_menu(cmd, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
    };
    run(cx, RailCmd::Terminal);
    assert_eq!(remote.read_with(cx, |wb, _| wb.terminals.len()).unwrap(), 1);
    assert!(local.read_with(cx, |wb, _| wb.terminals.is_empty()).unwrap());
    run(cx, RailCmd::CloseHost);
    cx.simulate_prompt_answer(t("Cancel"));
    cx.run_until_parked();
    assert_eq!(ids(local, cx).len(), 2);
    run(cx, RailCmd::CloseHost);
    cx.simulate_prompt_answer(t("Close"));
    cx.run_until_parked();
    assert_eq!(ids(local, cx), [local.window_id()]);
}

#[gpui::test]
fn search_pin_drop_and_reopen_in_the_project_list(cx: &mut TestAppContext) {
    let (windows, mut v) = rail_open_on(cx, &["rail-apple", "rail-banana"]);
    let (a, b) = (windows[0], windows[1]);
    let key = key_of(b, cx);
    a.update(cx, |wb, w, cx| {
        wb.rail_pin(key.clone(), cx);
        wb.focus_project_list(&FocusProjectList, w, cx);
    })
    .unwrap();
    v.run_until_parked();
    assert_eq!(ids(a, cx), [b.window_id(), a.window_id()]);
    v.simulate_keystrokes("secondary-f");
    v.run_until_parked();
    v.simulate_input("banana");
    v.run_until_parked();
    assert_eq!(a.read_with(cx, |wb, cx| wb.overlay_labels(cx).unwrap().len()).unwrap(), 1);
    v.simulate_keystrokes("escape");
    a.update(cx, |wb, w, cx| wb.rail_close(b.window_id(), w, cx)).unwrap();
    v.run_until_parked();
    assert_eq!(ids(a, cx).len(), 1);
    a.update(cx, |wb, w, cx| wb.focus_project_list(&FocusProjectList, w, cx)).unwrap();
    v.run_until_parked();
    assert!(list_state(a, cx).1);
    v.simulate_keystrokes("secondary-shift-t");
    v.run_until_parked();
    assert_eq!(ids(a, cx).len(), 2);
    let folder = crate::qa_workbench_tests::project("rail-dropped");
    a.update(cx, |wb, w, cx| wb.rail_drop_paths(&[folder.clone(), folder], w, cx)).unwrap();
    v.run_until_parked();
    assert_eq!(ids(a, cx).len(), 3);
}

#[gpui::test]
fn branch_details_remain_accessible_in_one_line_rows(cx: &mut TestAppContext) {
    let (ws, mut v) = rail_open_on(cx, &["rail-git"]);
    let w = ws[0];
    w.update(cx, |wb, _, cx| {
        wb.vcs.branch = Some("feature/test".into());
        wb.vcs.status = Some(std::sync::Arc::new(crate::git::Status { ahead: 2, behind: 3, ..Default::default() }));
        cx.notify();
    })
    .unwrap();
    v.run_until_parked();
    let controls = rail_controls(&mut v);
    assert!(controls.iter().any(|c| c.label.contains("feature/test") && c.label.contains("↓3 ↑2")));
    assert!(controls.iter().any(|c| c.description.as_deref().is_some_and(|d| d.contains("feature/test"))));
    let row: &'static str = format!("rail-row-{}", w.window_id().as_u64()).leak();
    assert_eq!(v.debug_bounds(row).unwrap().size.height, px(28.), "a branch does not make the row taller");
}

#[gpui::test]
fn custom_host_header_keeps_its_ssh_target_and_opens_the_terminal(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("rail-custom-host"));
    let w = window_on(cx, "build", &dir);
    w.update(cx, |wb, window, cx| {
        wb.toggle_project_rail(&ToggleProjectRail, window, cx);
        cx.global_mut::<ProjectsOpen>().width = 270.;
        wb.chrome.rail.menu_on = Some((RailItem::Host(Some("build".into())), gpui::point(px(0.), px(0.))));
        wb.run_rail_menu(RailCmd::Customize, window, cx);
    })
    .unwrap();
    let mut v = VisualTestContext::from_window(w.into(), cx);
    v.run_until_parked();
    v.simulate_keystrokes("enter");
    v.run_until_parked();
    w.update(cx, |wb, _, cx| wb.set_overlay_query_for_test("Production".into(), cx)).unwrap();
    v.simulate_keystrokes("enter");
    v.run_until_parked();
    let target = project_folders::Target::Host("build".into());
    assert_eq!(cx.update(|cx| cx.global::<ProjectsOpen>().folders.decoration(&target).name).as_deref(), Some("Production"));
    assert_eq!(key_of(w, cx).0.as_deref(), Some("build"));
    let terminal = v.debug_bounds("rail-host-terminal-build").unwrap().center();
    v.simulate_click(terminal, gpui::Modifiers::none());
    v.run_until_parked();
    assert_eq!(w.read_with(cx, |wb, _| wb.terminals.len()).unwrap(), 1);
    assert!(!cx.update(|cx| cx.global::<ProjectsOpen>().folders.host_folded(&Some("build".into()))));
}

#[gpui::test]
fn view_menu_and_collapse_keep_density_width_and_keyboard_navigation(cx: &mut TestAppContext) {
    let (ws, mut visual) = rail_open_on(cx, &["view-a", "view-b"]);
    let w = ws[0];
    let row: &'static str = format!("rail-row-{}", w.window_id().as_u64()).leak();
    let click = |v: &mut VisualTestContext, key: &'static str| {
        let pos = v.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}")).center();
        v.simulate_click(pos, gpui::Modifiers::none());
        v.run_until_parked();
    };
    w.update(cx, |wb, _, cx| {
        cx.global_mut::<ProjectsOpen>().width = 276.;
        wb.persist.state.as_ref().unwrap().set("projects_width", "276").unwrap();
        wb.vcs.branch = Some("main".into());
        cx.notify();
    })
    .unwrap();
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds(row).unwrap().size.height, px(28.));
    assert!(rail_controls(&mut visual).iter().any(|c| c.selected == Some(true) && c.label.starts_with("view-a")));
    click(&mut visual, "project-rail-more");
    w.update(cx, |wb, _, cx| {
        let menu = wb.menu.as_ref().unwrap().menu.clone();
        let ix = menu.read(cx).labels().iter().position(|l| l == t("Compact View")).unwrap();
        menu.update(cx, |m, cx| m.activate(ix, cx));
    })
    .unwrap();
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds(row).unwrap().size.height, px(24.));
    click(&mut visual, "project-rail-collapse");
    assert_eq!(visual.debug_bounds("project-rail").unwrap().size.width, px(rail_layout::ICON_WIDTH));
    assert_eq!(visual.debug_bounds(row).unwrap().size.height, px(36.));
    for button in ["collapse", "search", "new-folder", "add", "more"] {
        let bounds = visual.debug_bounds(format!("project-rail-{button}").leak()).unwrap();
        assert!(visual.debug_bounds("project-rail-header").unwrap().contains(&bounds.center()));
    }
    cx.update(|cx| cx.remove_global::<ProjectsOpen>());
    w.update(cx, |wb, window, cx| {
        wb.load_projects_state(cx);
        assert!(cx.global::<ProjectsOpen>().layout.icons);
        wb.focus_project_list(&FocusProjectList, window, cx);
    })
    .unwrap();
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    let b = row_at(&mut visual, ws[1]);
    assert_eq!(visual.debug_bounds("project-rail-ring").unwrap().center(), b);
    click(&mut visual, "project-rail-collapse");
    assert_eq!(visual.debug_bounds("project-rail").unwrap().size.width, px(276.));
    assert_eq!(visual.debug_bounds(row).unwrap().size.height, px(24.));
    w.update(cx, |wb, window, cx| wb.detailed_project_list(&DetailedProjectList, window, cx)).unwrap();
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds(row).unwrap().size.height, px(28.));
    click(&mut visual, "project-rail-collapse");
    let b = row_at(&mut visual, ws[1]);
    visual.simulate_mouse_move(b, None, gpui::Modifiers::none());
    visual.simulate_click(b, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(front(cx), Some(ws[1].window_id()));
    assert_eq!(ids(ws[1], cx).len(), 2);
}

#[gpui::test]
fn remote_project_technology_follows_root_reloads_and_host_stripe_is_visible(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let dir = crate::qa_workbench_tests::fresh("rail-technology");
    std::fs::write(dir.join("package.json"), "{}").unwrap();
    std::fs::write(dir.join("tsconfig.json"), "{}").unwrap();
    let path = ui::local_path(&dir);
    let w = window_on(cx, "build", &path);
    w.update(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx)).unwrap();
    let mut v = VisualTestContext::from_window(w.into(), cx);
    v.run_until_parked();
    let technology = |cx: &mut TestAppContext| w.read_with(cx, |wb, cx| wb.rail_project(w.window_id(), cx).technology.map(|t| t.name)).unwrap();
    assert_eq!(technology(cx), Some("TypeScript"));
    assert!(rail_controls(&mut v).iter().any(|c| c.label.contains("TypeScript")));
    let icon = v.debug_bounds(format!("rail-tech-{}", w.window_id().as_u64()).leak()).expect("the automatic project icon");
    assert!(icon.size.width > px(0.));
    let header = v.debug_bounds("rail-group-host-build").unwrap();
    let stripe = v.debug_bounds("rail-host-stripe").unwrap();
    assert!(stripe.right() <= header.left() && stripe.size.height == header.size.height);
    let reload = |cx: &mut TestAppContext| {
        w.update(cx, |wb, _, cx| wb.roots.primary.update(cx, |tree, cx| tree.reload(&path, cx))).unwrap();
        cx.run_until_parked();
    };
    std::fs::write(dir.join("Cargo.toml"), "").unwrap();
    reload(cx);
    assert_eq!(technology(cx), Some("Rust"));
    for file in ["Cargo.toml", "package.json", "tsconfig.json"] {
        std::fs::remove_file(dir.join(file)).unwrap();
    }
    std::fs::create_dir(dir.join("package.json")).unwrap();
    reload(cx);
    assert_eq!(technology(cx), None, "a directory alone is not a manifest");
}

/// A click on the project's own row gives the list the keyboard. Going to another project and back returns it to the terminal:
/// kept by the list, what was typed went to its jump to a name.
#[gpui::test]
fn a_project_come_back_to_has_its_terminal_typing_again(cx: &mut TestAppContext) {
    let (w, mut first) = rail_open_on(cx, &["rail-back-a", "rail-back-b"]);
    let mut second = VisualTestContext::from_window(w[1].into(), cx);
    second.simulate_resize(gpui::size(px(1000.), px(700.)));
    for w in &w {
        w.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    }
    cx.run_until_parked();
    let typing =
        |w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext| w.update(cx, |wb, window, cx| wb.terminals[0].focus_handle(cx).is_focused(window)).unwrap();
    assert!(typing(w[0], cx) && typing(w[1], cx), "a new terminal has the keyboard");
    let own_row = row_at(&mut first, w[0]);
    first.simulate_click(own_row, gpui::Modifiers::none());
    assert!(!typing(w[0], cx), "the list has the keyboard");
    let to_second = row_at(&mut first, w[1]);
    first.simulate_click(to_second, gpui::Modifiers::none());
    first.run_until_parked();
    assert_eq!(front(cx), Some(w[1].window_id()));
    assert!(typing(w[1], cx), "the project gone to takes what is typed");
    let to_first = row_at(&mut second, w[0]);
    second.simulate_click(to_first, gpui::Modifiers::none());
    second.run_until_parked();
    assert_eq!(front(cx), Some(w[0].window_id()));
    assert!(typing(w[0], cx), "the project come back to takes what is typed");
}

/// What had the keyboard before the list may be gone, or not be the last thing used: it goes to what is drawn and was used last.
#[gpui::test]
fn the_list_gives_the_keyboard_back_to_what_is_on_screen_and_was_used_last(cx: &mut TestAppContext) {
    let (w, mut first) = rail_open_on(cx, &["rail-stale-a", "rail-stale-b"]);
    let path = format!("{}/src/main.rs", key_of(w[0], cx).1);
    w[0].update(cx, |wb, window, cx| wb.open_path(&path, window, cx)).unwrap();
    w[0].update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    first.run_until_parked();
    let editing = |cx: &mut TestAppContext| w[0].update(cx, |wb, window, cx| wb.active_editor().unwrap().focus_handle(cx).is_focused(window)).unwrap();
    let there_and_back = |first: &mut VisualTestContext, cx: &mut TestAppContext| {
        w[0].update(cx, |wb, window, cx| wb.switch_to_project(w[1].window_id(), window, cx)).unwrap();
        first.run_until_parked();
        assert_eq!(front(cx), Some(w[1].window_id()));
        w[1].update(cx, |wb, window, cx| wb.switch_to_project(w[0].window_id(), window, cx)).unwrap();
        first.run_until_parked();
    };
    let own_row = row_at(&mut first, w[0]);
    first.simulate_click(own_row, gpui::Modifiers::none());
    first.run_until_parked();
    w[0].update(cx, |wb, _, cx| {
        wb.chrome.panel_open = false;
        cx.notify();
    })
    .unwrap();
    first.run_until_parked();
    there_and_back(&mut first, cx);
    assert!(editing(cx), "a terminal that is not on screen does not get the keyboard");

    w[0].update(cx, |wb, _, cx| {
        wb.chrome.panel_open = true;
        cx.notify();
    })
    .unwrap();
    first.run_until_parked();
    w[0].update(cx, |wb, window, cx| window.focus(&wb.terminals[0].focus_handle(cx))).unwrap();
    first.run_until_parked();
    let own_row = row_at(&mut first, w[0]);
    first.simulate_click(own_row, gpui::Modifiers::none());
    first.run_until_parked();
    w[0].update(cx, |wb, window, cx| window.focus(&wb.active_editor().unwrap().focus_handle(cx))).unwrap();
    first.run_until_parked();
    // As Tab does: the list gets the keyboard with no press in it.
    w[0].update(cx, |wb, window, cx| window.focus(&wb.rail_focus(cx))).unwrap();
    first.run_until_parked();
    there_and_back(&mut first, cx);
    assert!(editing(cx), "the editor was used last, not the terminal");
}

/// The fills of the current row and of the one under the pointer stay apart, and the focus ring is still around its row.
#[gpui::test]
fn projects_have_a_space_between_them_in_every_view(cx: &mut TestAppContext) {
    let (w, mut v) = rail_open_on(cx, &["rail-space-a", "rail-space-b", "rail-space-c"]);
    let rows: Vec<&'static str> = w.iter().map(|w| &*format!("rail-row-{}", w.window_id().as_u64()).leak()).collect();
    for view in [RailCmd::Detailed, RailCmd::Compact, RailCmd::Icons] {
        w[0].update(cx, |wb, window, cx| {
            match view {
                RailCmd::Detailed => wb.detailed_project_list(&DetailedProjectList, window, cx),
                RailCmd::Compact => wb.compact_project_list(&CompactProjectList, window, cx),
                _ => wb.toggle_project_icons(&ToggleProjectIcons, window, cx),
            }
            wb.focus_project_list(&FocusProjectList, window, cx);
        })
        .unwrap();
        v.run_until_parked();
        let mut boxes: Vec<_> = rows.iter().map(|row| v.debug_bounds(row).unwrap()).collect();
        let ring = v.debug_bounds("project-rail-ring").expect("the list has the keyboard");
        assert_eq!(ring.center().y, boxes[0].center().y, "the ring is around the current row");
        boxes.sort_by(|a, b| a.top().partial_cmp(&b.top()).unwrap());
        assert!(boxes.windows(2).all(|two| two[1].top() - two[0].bottom() == px(theme::SPACE[1])), "{boxes:?}");
    }
}

fn typing_probe(w: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> Entity<TerminalView> {
    let term = cx.new(TerminalView::input_probe);
    w.update(cx, |wb, window, cx| {
        wb.terminals.push(term.clone());
        wb.chrome.panel_open = true;
        wb.select_terminal(wb.terminals.len() - 1, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    term
}

// TestWindow changes its native active handle immediately, but activation observers run on the
// next foreground turn. Dispatch directly so that no simulated event waits for that turn.
fn type_before_activation(w: gpui::WindowHandle<Workbench>, key: &str, cx: &mut TestAppContext) {
    let handle: gpui::AnyWindowHandle = w.into();
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                assert!(window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx), "{key}");
            })
            .unwrap()
    });
}

#[gpui::test]
fn only_printable_text_follows_the_same_terminal_on_activation(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-input-a", "rail-input-b"]);
    let a = typing_probe(w[0], cx);
    let b = typing_probe(w[1], cx);
    cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("not for either shell".into())));
    w[0].update(cx, |wb, window, cx| wb.next_project(&NextProject, window, cx)).unwrap();
    for key in ["x", "enter", "ctrl-c", "space", "y"] {
        type_before_activation(w[0], key, cx);
    }
    let handle: gpui::AnyWindowHandle = w[0].into();
    cx.update(|cx| handle.update(cx, |_, window, cx| window.dispatch_action(Box::new(crate::terminal::TermPaste), cx)).unwrap());
    assert!(a.read_with(cx, |t, _| t.recorded_input().is_empty()));
    assert!(b.read_with(cx, |t, _| t.recorded_input().is_empty()));
    cx.run_until_parked();
    assert!(a.read_with(cx, |t, _| t.recorded_input().is_empty()));
    assert_eq!(b.read_with(cx, |t, _| t.recorded_input().to_vec()), b"x y");
    type_before_activation(w[1], "z", cx);
    assert_eq!(b.read_with(cx, |t, _| t.recorded_input().to_vec()), b"x yz");
}

#[gpui::test]
fn repeated_project_switches_keep_input_in_each_projects_selected_terminal(cx: &mut TestAppContext) {
    let windows = projects_on(cx, &["typing-a", "typing-b", "typing-c"]);
    let tabs: Vec<_> = windows.iter().map(|w| [typing_probe(*w, cx), typing_probe(*w, cx)]).collect();
    let mut expected = vec![[Vec::new(), Vec::new()]; windows.len()];
    for step in 0..30 {
        let from = step % windows.len();
        let to = (step + 1) % windows.len();
        let tab = step % 2;
        windows[to].update(cx, |wb, window, cx| wb.select_terminal(tab, window, cx)).unwrap();
        windows[from].update(cx, |wb, window, cx| wb.next_project(&NextProject, window, cx)).unwrap();
        type_before_activation(windows[from], "x", cx);
        cx.run_until_parked();
        assert_eq!(front(cx), Some(windows[to].window_id()));
        type_before_activation(windows[to], "y", cx);
        expected[to][tab].extend_from_slice(b"xy");
    }
    for (pair, wanted) in tabs.iter().zip(expected) {
        for (terminal, bytes) in pair.iter().zip(wanted) {
            assert_eq!(terminal.read_with(cx, |t, _| t.recorded_input().to_vec()), bytes);
        }
    }
}

#[gpui::test]
fn superseded_and_refocused_switches_do_not_replay_text(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-skip-a", "rail-skip-b", "rail-skip-c"]);
    let probes: Vec<_> = w.iter().map(|w| typing_probe(*w, cx)).collect();
    w[0].update(cx, |wb, window, cx| wb.next_project(&NextProject, window, cx)).unwrap();
    type_before_activation(w[0], "x", cx);
    w[0].update(cx, |wb, window, cx| wb.next_project(&NextProject, window, cx)).unwrap();
    type_before_activation(w[0], "y", cx);
    w[2].update(cx, |wb, window, _| window.focus(&wb.focus_handle)).unwrap();
    cx.run_until_parked();
    assert_eq!(front(cx), Some(w[2].window_id()));
    for term in probes {
        assert!(term.read_with(cx, |t, _| t.recorded_input().is_empty()));
    }
}

#[gpui::test]
fn a_call_in_another_editor_group_reveals_its_terminal(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-editor-a", "rail-editor-b"]);
    let term = typing_probe(w[1], cx);
    let home = w[1]
        .update(cx, |wb, window, cx| {
            wb.move_terminal_into_editor(window, cx);
            let home = wb.tabs.current_key();
            wb.tabs.split(crate::editor_layout::Direction::Right).unwrap();
            wb.sync_slots(cx);
            window.focus(&wb.focus_handle);
            home
        })
        .unwrap();
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Please respond\x07", cx));
    cx.run_until_parked();
    w[0].update(cx, |wb, window, cx| wb.switch_to_project(w[1].window_id(), window, cx)).unwrap();
    cx.run_until_parked();
    w[1].update(cx, |wb, window, cx| {
        assert_eq!(wb.tabs.current_key(), home);
        assert_eq!(wb.front_editor_terminal(), Some(term.clone()));
        assert!(term.focus_handle(cx).is_focused(window));
    })
    .unwrap();
}

#[gpui::test]
fn a_detached_call_brings_its_own_window_forward(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-detached-a", "rail-detached-b"]);
    let term = typing_probe(w[1], cx);
    let detached = w[1]
        .update(cx, |wb, window, cx| {
            wb.detach_terminal(window, cx);
            wb.chrome.detached[0].window
        })
        .unwrap();
    cx.run_until_parked();
    w[0].update(cx, |_, window, _| window.activate_window()).unwrap();
    cx.run_until_parked();
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Please respond\x07", cx));
    cx.run_until_parked();
    w[0].update(cx, |wb, window, cx| wb.switch_to_project(w[1].window_id(), window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(front(cx), Some(detached.window_id()));
    assert!(detached.update(cx, |_, window, cx| term.focus_handle(cx).is_focused(window)).unwrap());
    let mut visual = VisualTestContext::from_window(detached.into(), cx);
    assert!(visual.simulate_close());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn closing_the_requested_project_drops_text_and_releases_the_source(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-close-source", "rail-close-target"]);
    let a = typing_probe(w[0], cx);
    let b = typing_probe(w[1], cx);
    w[0].update(cx, |wb, window, cx| wb.next_project(&NextProject, window, cx)).unwrap();
    type_before_activation(w[0], "x", cx);
    w[1].update(cx, |_, window, _| window.remove_window()).unwrap();
    type_before_activation(w[0], "y", cx);
    cx.run_until_parked();
    assert_eq!(a.read_with(cx, |t, _| t.recorded_input().to_vec()), b"y");
    assert!(b.read_with(cx, |t, _| t.recorded_input().is_empty()));
}

#[gpui::test]
fn pending_steps_and_cancellation_are_local_to_their_window_group(cx: &mut TestAppContext) {
    let w = projects_on(cx, &["rail-set-a", "rail-set-b", "rail-set-c", "rail-set-d"]);
    cx.update(|cx| {
        rail_groups::join(w[2].window_id(), SET + 1, cx);
        rail_groups::join(w[3].window_id(), SET + 1, cx);
    });
    let ids: Vec<_> = w.iter().map(|w| w.window_id()).collect();
    w[0].update(cx, |wb, window, cx| wb.switch_to_project(ids[1], window, cx)).unwrap();
    w[2].update(cx, |wb, window, cx| wb.switch_to_project(ids[3], window, cx)).unwrap();
    cx.update(|cx| {
        assert_eq!(rail_switch::step_origin(ids[0], cx), ids[1]);
        assert_eq!(rail_switch::step_origin(ids[2], cx), ids[3]);
    });
    w[0].update(cx, |wb, window, cx| wb.switch_to_project(ids[0], window, cx)).unwrap();
    cx.update(|cx| {
        assert_eq!(rail_switch::step_origin(ids[0], cx), ids[0]);
        assert_eq!(rail_switch::step_origin(ids[2], cx), ids[3]);
    });
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| shown_in_group(SET + 1, cx)), Some(ids[3]));
}
