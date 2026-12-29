//! The window's chrome and the controls views declare where they draw them (`a11y_controls.rs`): the activity bar,
//! the status bar's items, the editor tabs' large-file, diff and page tabs and their buttons, another group's tabs,
//! the panel's buttons and terminals, breadcrumbs, the error card, the Run and Debug selector and
//! a breakpoint's place. Each has its frame, and a press does what a click does.

use accesskit::{Action, ActionRequest, Node, NodeId, Role, TreeId};
use accesskit_consumer::{FilterResult, Tree};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_workbench_tests::{fresh, open, setup};

fn snapshot(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Snapshot {
    wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx))
}

fn find(snap: &Snapshot, role: Role, label: &str) -> Option<(NodeId, Node)> {
    snap.to_tree().nodes.into_iter().find(|(_, n)| n.role() == role && n.label() == Some(label))
}

fn get(snap: &Snapshot, role: Role, label: &str) -> (NodeId, Node) {
    find(snap, role, label).unwrap_or_else(|| panic!("{role:?} {label:?} is in the tree"))
}

/// A button named `label` whose description is `of` (a tab's Close, a breakpoint's Go to Breakpoint).
fn button_of(snap: &Snapshot, label: &str, of: &str) -> NodeId {
    snap.to_tree()
        .nodes
        .into_iter()
        .find(|(_, n)| n.role() == Role::Button && n.label() == Some(label) && n.description() == Some(of))
        .unwrap_or_else(|| panic!("{label} of {of}"))
        .0
}

fn press(wb: &Entity<Workbench>, cx: &mut VisualTestContext, snap: &Snapshot, id: NodeId) {
    let req = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: id, data: None };
    wb.update_in(cx, |wb, window, cx| wb.a11y_action_for_test(&req, snap, window, cx));
    cx.run_until_parked();
}

/// AccessKit's hit test at the centre of `id`'s frame finds it.
fn hit(snap: &Snapshot, id: NodeId) {
    let update = snap.to_tree();
    let b = update.nodes.iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.bounds()).unwrap_or_else(|| panic!("{id:?} has a frame"));
    let tree = Tree::new(update, true);
    let at = accesskit::Point::new((b.x0 + b.x1) / 2., (b.y0 + b.y1) / 2.);
    assert_eq!(tree.state().root().node_at_point(at, &|_| FilterResult::Include).map(|n| n.locate().0), Some(id));
}

#[gpui::test]
fn the_activity_bar_and_status_bar_act_like_their_clicks(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("a11y-chrome-bars");
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir.join("a.txt"), cx);
    let snap = snapshot(&wb, cx);
    let (explorer, tab) = get(&snap, Role::Tab, "Explorer (⇧⌘E)");
    assert_eq!(tab.is_selected(), Some(true));
    hit(&snap, explorer);
    let (search, _) = get(&snap, Role::Tab, "Search (⇧⌘F)");
    press(&wb, cx, &snap, search);
    assert!(wb.read_with(cx, |wb, _| wb.view_shown(Panel::Search)), "the Search view is shown");
    // The same press from the old tree (Search was hidden then) does not hide it again.
    press(&wb, cx, &snap, search);
    assert!(wb.read_with(cx, |wb, _| wb.view_shown(Panel::Search)));

    // Status bar: the items are buttons; the problems item opens the panel's Problems, the terminal button the panel.
    let snap = snapshot(&wb, cx);
    let (problems, _) = get(&snap, Role::Button, "0 errors, 0 warnings");
    hit(&snap, problems);
    press(&wb, cx, &snap, problems);
    assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_open && wb.chrome.bottom == Bottom::Problems));
    let snap = snapshot(&wb, cx);
    // The shortcut in the label is written for the platform (⌘J, Ctrl+J): the button is found by its name.
    let (toggle, _) = snap
        .to_tree()
        .nodes
        .into_iter()
        .find(|(_, n)| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Toggle Panel (")))
        .expect("the Toggle Panel button is in the tree");
    hit(&snap, toggle);
    press(&wb, cx, &snap, toggle);
    assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_open), "the panel is hidden");
}

/// Page, diff and large-file tabs are tabs of the list; their Close buttons close them; a breadcrumb shows the file
/// in the Explorer; another group's tabs are listed under that group and bring it forward.
#[gpui::test]
fn tabs_breadcrumbs_and_other_groups(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("a11y-chrome-tabs");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.txt"), "a\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    // Opened inside the root, so the folder stays the root and `src` is one of the file's folders.
    wb.update_in(cx, |wb, window, cx| wb.open_in_root(&dir.join("src/a.txt").to_string_lossy(), window, cx));
    cx.run_until_parked();
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Preferences: Open Settings", window, cx));
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let list = snap.to_tree().nodes.into_iter().find(|(_, n)| n.role() == Role::TabList && n.label() == Some("Editor tabs")).unwrap().1;
    let (settings, tab) = get(&snap, Role::Tab, "Settings");
    assert!(list.children().contains(&settings), "the page tab is in the list");
    assert_eq!(tab.is_selected(), Some(true));
    hit(&snap, settings);
    // Back to the editor, then the page from the tree.
    wb.update_in(cx, |wb, window, cx| wb.activate(0, window, cx));
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    press(&wb, cx, &snap, settings);
    assert!(wb.read_with(cx, |wb, _| wb.tabs.page_active), "the page is in front again");
    let snap = snapshot(&wb, cx);
    let close = button_of(&snap, "Close", "Settings");
    press(&wb, cx, &snap, close);
    assert!(wb.read_with(cx, |wb, _| wb.tabs.page.is_none()), "closed");

    // A breadcrumb: the folder is shown in the Explorer.
    wb.update(cx, |wb, cx| {
        wb.chrome.panel = Some(Panel::Search);
        cx.notify();
    });
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    assert!(find(&snap, Role::Link, "a.txt").is_none(), "the file's own name is on its tab, not repeated in the breadcrumbs");
    let (crumb, _) = get(&snap, Role::Link, "src");
    press(&wb, cx, &snap, crumb);
    assert!(wb.read_with(cx, |wb, _| wb.view_shown(Panel::Explorer)));

    // Another group: its tab is listed as "Editor group 1" once the second group has the focus.
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("View: Split Editor", window, cx));
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let group = snap.to_tree().nodes.into_iter().find(|(_, n)| n.role() == Role::Group && n.label() == Some("Editor group 1")).expect("the first group");
    let tab = group.1.children()[0];
    press(&wb, cx, &snap, tab);
    let focused = wb.read_with(cx, |wb, _| wb.tabs.layout.focused());
    let first = wb.read_with(cx, |wb, _| wb.tabs.layout.groups()[0]);
    assert_eq!(focused, first, "the first group has the focus");
}

/// The panel's buttons (the first terminal opens maximized, so the size button offers to restore): New Terminal adds one,
/// which is a tab of the strip under "Terminals" with its Kill button; the tab in front is the selected one and pressing
/// another brings it to the front.
#[gpui::test]
fn panel_buttons_and_the_terminal_tabs(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let (new, _) = get(&snap, Role::Button, "New Terminal (⌃⇧`)");
    hit(&snap, new);
    press(&wb, cx, &snap, new);
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.len()), 2);
    let snap = snapshot(&wb, cx);
    let nodes = snap.to_tree().nodes;
    let terms = nodes.iter().find(|(_, n)| n.role() == Role::Group && n.label() == Some("Terminals")).expect("the terminal strip");
    let tabs: Vec<&(NodeId, Node)> =
        terms.1.children().iter().filter_map(|id| nodes.iter().find(|(n, _)| n == id)).filter(|(_, n)| n.role() == Role::Tab).collect();
    assert_eq!(tabs.len(), 2, "a tab per terminal");
    let selected: Vec<Option<bool>> = tabs.iter().map(|(_, n)| n.is_selected()).collect();
    assert_eq!(selected, [Some(false), Some(true)], "the newest terminal is in front");
    assert_eq!(terms.1.children().iter().filter(|id| nodes.iter().any(|(n, node)| n == *id && node.role() == Role::Button)).count(), 2, "each with Kill");
    for name in ["Split Terminal", "Kill Terminal", "Restore Panel Size", "Hide Panel (⌘J)"] {
        assert!(find(&snap, Role::Button, name).is_some(), "{name}");
    }
    let first = tabs[0].0;
    hit(&snap, first);
    press(&wb, cx, &snap, first);
    assert_eq!(wb.read_with(cx, |wb, _| wb.active_terminal), 0, "pressing a tab selects its terminal");
}

/// More terminals than the strip shows: a "+N" button counts those out of sight and lists every terminal; choosing one
/// brings it to the front.
#[gpui::test]
fn the_strip_lists_the_terminals_it_cannot_show(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(600.)));
    wb.update_in(cx, |wb, window, cx| {
        for _ in 0..8 {
            wb.new_terminal(&NewTerminal, window, cx);
        }
        wb.select_terminal_for_test(0, window, cx);
    });
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let (more, node) = snap
        .to_tree()
        .nodes
        .into_iter()
        .find(|(_, n)| n.role() == Role::Button && n.label().is_some_and(|l| l.ends_with("more terminals")))
        .expect("the +N button");
    let hidden: usize = node.label().unwrap().split(' ').next().unwrap().parse().unwrap();
    assert!((1..8).contains(&hidden), "some terminals are out of sight, not all: {hidden}");
    hit(&snap, more);
    press(&wb, cx, &snap, more);
    let labels = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).expect("the menu of all terminals");
    assert_eq!(labels.len(), 8, "every terminal is listed: {labels:?}");
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu.as_ref().map(|m| m.menu.read(cx).items()[0].checked)), Some(Some(true)), "the one in front is ticked");
    wb.update(cx, |wb, cx| {
        let menu = wb.menu.as_ref().expect("open").menu.clone();
        menu.update(cx, |_, cx| cx.emit(crate::menu::MenuEvent::Select(7)));
    });
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.active_terminal), 7, "the chosen terminal is in front");
    assert!(!wb.read_with(cx, |wb, _| wb.strip_hidden_for_test()).contains(&7), "and scrolled into view");
}

/// The error card's Close button clears it.
#[gpui::test]
fn the_error_card_closes_from_the_tree(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    wb.update(cx, |wb, cx| {
        wb.notify(NoticeSource::App, Notice::Error("Something failed".into()));
        cx.notify();
    });
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let group = snap.to_tree().nodes.into_iter().find(|(_, n)| n.role() == Role::Group && n.label() == Some("Error")).expect("the card's buttons");
    press(&wb, cx, &snap, group.1.children()[0]);
    assert!(wb.read_with(cx, |wb, _| wb.notice().is_none()));
}

/// Run and Debug: the selector opens its menu; a line breakpoint has Go to Breakpoint, which opens its place.
#[gpui::test]
fn the_configuration_selector_and_a_breakpoints_place(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("a11y-chrome-debug");
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir.join("a.txt"), cx);
    cx.simulate_keystrokes("down");
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Debug: Toggle Breakpoint", window, cx));
    cx.simulate_keystrokes("cmd-down");
    wb.update(cx, |wb, cx| {
        wb.chrome.panel = Some(Panel::Debug);
        cx.notify();
    });
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let go = button_of(&snap, "Go to Breakpoint", "a.txt, line 2");
    press(&wb, cx, &snap, go);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position().0), 2, "the breakpoint's line");
    let snap = snapshot(&wb, cx);
    let chooser =
        snap.to_tree().nodes.into_iter().find(|(_, n)| n.role() == Role::Button && n.description() == Some("Launch configuration")).expect("the selector");
    press(&wb, cx, &snap, chooser.0);
    assert!(wb.read_with(cx, |wb, _| wb.menu.is_some()), "the menu opened");
    assert!(snapshot(&wb, cx).to_tree().nodes.iter().any(|(_, n)| n.role() == Role::Menu), "its menu is open");
}

/// Each new terminal comes to the front in view, also when it is the one that makes the strip overflow (the +N button
/// then takes room from the strip).
#[gpui::test]
fn a_new_terminal_is_in_view_when_the_strip_starts_to_overflow(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(600.)));
    for n in 1..=9 {
        wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
        cx.run_until_parked();
        let (active, hidden) = wb.read_with(cx, |wb, _| (wb.active_terminal, wb.strip_hidden_for_test()));
        assert!(!hidden.contains(&active), "terminal {n}: the new one is out of sight ({hidden:?})");
    }
}

/// A title that arrives after a terminal opened (a Windows console sends the shell's path; a prompt may set its own) widens
/// its tab and pushes the ones after it along: the tab in front stays in view.
#[gpui::test]
fn the_tab_in_front_stays_in_view_when_a_title_widens_a_tab(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(600.)));
    for _ in 0..5 {
        wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
        cx.run_until_parked();
    }
    let in_view = |wb: &Entity<Workbench>, cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| (wb.active_terminal, wb.strip_hidden_for_test()));
    let (active, hidden) = in_view(&wb, cx);
    assert!(!hidden.is_empty() && !hidden.contains(&active), "the strip overflows with the new tab in view ({hidden:?})");
    let terms = wb.read_with(cx, |wb, _| wb.terminals_for_test());
    for ix in [active, 0] {
        let title = format!("\x1b]0;C:\\Program Files\\PowerShell\\7\\pwsh.exe çalışıyor {ix}\x07");
        terms[ix].update(cx, |t, cx| t.feed_and_report_for_test(title.as_bytes(), cx));
        cx.run_until_parked();
        let (now, hidden) = in_view(&wb, cx);
        assert!(!hidden.contains(&now), "after tab {ix} got its title the tab in front is out of sight ({hidden:?})");
    }
}

/// The strip scrolled away from the tab in front stays where it was when a title widens a tab.
#[gpui::test]
fn a_title_does_not_scroll_back_a_strip_scrolled_away_from_the_tab_in_front(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(600.)));
    for _ in 0..5 {
        wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
        cx.run_until_parked();
    }
    wb.update(cx, |wb, cx| {
        wb.chrome.term_strip.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
    let (active, hidden) = wb.read_with(cx, |wb, _| (wb.active_terminal, wb.strip_hidden_for_test()));
    assert!(hidden.contains(&active), "scrolled to the start, the tab in front is out of sight ({hidden:?})");
    let first = wb.read_with(cx, |wb, _| wb.terminals_for_test()[0].clone());
    first.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]0;C:\\Windows\\System32\\cmd.exe\x07", cx));
    cx.run_until_parked();
    let offset = wb.read_with(cx, |wb, _| wb.chrome.term_strip.offset().x);
    assert_eq!(offset, gpui::px(0.), "the strip stays at its start");
}

/// The command pinned over a terminal's output is a link that says what it does; pressing it scrolls to the command.
#[gpui::test]
fn the_pinned_terminal_command_is_a_link_that_scrolls_to_it(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    wb.update_in(cx, |wb, window, cx| {
        let host: std::sync::Arc<dyn host::Host> = std::sync::Arc::new(host::local());
        let term = cx.new(|cx| crate::terminal::TerminalView::output_only(host, "build".into(), cx));
        wb.terminals.push(term);
        wb.chrome.panel_open = true;
        wb.chrome.bottom = Bottom::Terminal;
        wb.focus_terminal(window, cx);
    });
    cx.run_until_parked();
    let term = wb.read_with(cx, |wb, _| wb.terminals[0].clone());
    let output = "ok\r\n".repeat(200);
    term.update(cx, |t, cx| {
        t.feed_for_test(format!("\x1b]133;A\x07$ \x1b]133;B\x07cargo test\r\n\x1b]133;C\x07{output}").as_bytes());
        cx.notify();
    });
    cx.run_until_parked();
    let snap = snapshot(&wb, cx);
    let (link, _) = get(&snap, Role::Link, "Scroll to command: cargo test");
    hit(&snap, link);
    press(&wb, cx, &snap, link);
    assert!(term.read_with(cx, |t, _| t.screen_text()).starts_with("$ cargo test\nok\n"));
    assert!(find(&snapshot(&wb, cx), Role::Link, "Scroll to command: cargo test").is_none(), "its own row is there now");
}
