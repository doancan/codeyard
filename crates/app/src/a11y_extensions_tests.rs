use super::*;
use crate::market_tests::{dir, open_market, registry, setup};
use gpui::{TestAppContext, VisualTestContext};

fn snapshot(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Snapshot {
    wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx))
}

#[gpui::test]
fn registry_details_toggle_without_fetching_or_changing_results(cx: &mut TestAppContext) {
    let root = dir("registry-details");
    let (_registry, fetch) = registry(&root, "details", crate::ext_registry::now());
    let (wb, cx) = setup(cx, &root.join("cfg"));
    open_market(&wb, cx);
    let requests = fetch.count();
    let before = snapshot(&wb, cx);
    assert_eq!(before.exts.as_ref().unwrap().registries.as_deref(), Some(""));
    act(&wb, cx, &before, EXT_REGISTRIES, Action::Click);
    cx.update(|window, cx| window.draw(cx).clear());
    let expanded = snapshot(&wb, cx);
    let tree = accesskit_consumer::Tree::new(expanded.to_tree(), true);
    let node = find(tree.state().root(), &|n| n.role() == Role::Label && n.label().is_some_and(|text| text.contains("Signed index"))).unwrap();
    let info = node.label().unwrap();
    assert!(info.contains("details · 3 extensions") && info.contains("Signed index") && info.contains("Signing key expires"), "{info}");
    act(&wb, cx, &expanded, EXT_REGISTRIES, Action::Click);
    let after = snapshot(&wb, cx);
    assert_eq!(after.exts.as_ref().unwrap().registries.as_deref(), Some(""));
    assert_eq!(after.exts.as_ref().unwrap().keys, before.exts.as_ref().unwrap().keys);
    assert_eq!(fetch.count(), requests);
}

/// A failed registry remains discoverable to assistive technology without hiding healthy results.
#[gpui::test]
fn partial_market_errors_are_announced_with_the_available_results(cx: &mut TestAppContext) {
    let root = dir("a11y-partial-market");
    let now = crate::ext_registry::now();
    let (healthy, _) = registry(&root, "a11y-healthy", now);
    let (unavailable, _) = registry(&root, "a11y-unavailable", now);
    let cfg = root.join("cfg");
    std::fs::write(cfg.join("settings.jsonc"), serde_json::json!({ "extensions.registries": [healthy.setting(), unavailable.setting()] }).to_string()).unwrap();
    std::fs::rename(&unavailable.dir, root.join("temporarily-offline")).unwrap();
    let (wb, cx) = setup(cx, &cfg);
    open_market(&wb, cx);
    let snap = snapshot(&wb, cx);
    let view = snap.exts.as_ref().expect("Extensions view");
    assert_eq!(view.list.rows.len(), 3, "healthy registry results remain usable");
    assert!(
        view.error && view.status.contains("3 extensions") && view.status.contains("a11y-unavailable"),
        "the status retains count and failure: {}",
        view.status
    );
    let tree = accesskit_consumer::Tree::new(snap.to_tree(), true);
    let state = tree.state();
    let alert = find(state.root(), &|n| n.role() == Role::Alert && n.label().is_some_and(|s| s.contains("a11y-unavailable")))
        .expect("the registry failure is announced");
    assert_eq!(alert.live(), Live::Assertive);
}

/// The first node under `node` (itself included) that `pred` accepts.
fn find<'a>(node: accesskit_consumer::NodeRef<'a>, pred: &dyn Fn(&accesskit_consumer::NodeRef<'a>) -> bool) -> Option<accesskit_consumer::NodeRef<'a>> {
    if pred(&node) {
        return Some(node);
    }
    node.children().find_map(|c| find(c, pred))
}

fn act(wb: &Entity<Workbench>, cx: &mut VisualTestContext, snap: &Snapshot, id: NodeId, action: Action) {
    let request = ActionRequest { action, target_tree: TreeId::ROOT, target_node: id, data: None };
    wb.update_in(cx, |wb, window, cx| wb.a11y_action_for_test(&request, snap, window, cx));
    cx.run_until_parked();
}

/// AC4: the result count is a live status a screen reader speaks while typing, the search field has the focus, rows
/// are options of the list it controls, and the tabs, rows and Install button act like clicks.
#[gpui::test]
fn the_market_is_announced_and_driven_by_a_screen_reader(cx: &mut TestAppContext) {
    let root = dir("a11y");
    let (_r, _fetch) = registry(&root, "a11y", crate::ext_registry::now());
    let (wb, cx) = setup(cx, &root.join("cfg"));
    let snap = snapshot(&wb, cx);
    assert!(!snap.exts.as_ref().unwrap().market, "the Installed tab first");
    act(&wb, cx, &snap, EXT_TAB_MARKET, Action::Click);
    cx.simulate_input("light");
    cx.run_until_parked();

    let snap = snapshot(&wb, cx);
    let view = snap.exts.as_ref().unwrap();
    assert!(view.market && view.search_focused);
    assert_eq!((view.query.as_str(), view.status.as_str()), ("light", "1 extension"));
    assert_eq!(view.list.rows[0].0, "Dawn");
    assert!(view.list.frames[0].is_some_and(|f| f.width() > 0. && f.height() > 0.), "the Market row has its painted frame");
    let update = snap.to_tree();
    assert_eq!(update.focus, EXT_SEARCH);
    let tree = accesskit_consumer::Tree::new(update, true);
    let state = tree.state();
    // The field keeps the keys; a screen reader is told about the row it highlights (its active descendant).
    let focus = state.focus().unwrap();
    assert_eq!((focus.role(), focus.label().as_deref()), (Role::ListBoxOption, Some("Dawn")));
    let status = find(state.root(), &|n| n.role() == Role::Status && n.label().as_deref() == Some("1 extension")).expect("the live status");
    assert_eq!(status.live(), Live::Polite);
    let option = find(state.root(), &|n| n.role() == Role::ListBoxOption).expect("a result row");
    assert_eq!(option.label().as_deref(), Some("Dawn"));
    assert_eq!(option.is_selected(), Some(true), "the highlighted row");

    // A click on the row opens its page; the page's Install button opens the consent sheet.
    act(&wb, cx, &snap, NodeId(EXT_ROW), Action::Click);
    let snap = snapshot(&wb, cx);
    let page = snap.ext_page.as_ref().expect("the page is in front");
    assert_eq!((page.title.as_str(), page.install.as_deref()), ("Dawn", Some("Install")));
    act(&wb, cx, &snap, EXT_PAGE_INSTALL, Action::Click);
    assert!(wb.read_with(cx, |wb, _| wb.consent_source_for_test()).is_some(), "the consent sheet");

    // A row that is no longer the same extension does nothing (opening a page would drop the sheet).
    open_market(&wb, cx);
    wb.update_in(cx, |wb, _, cx| wb.market_search_for_test("forest", cx));
    cx.run_until_parked();
    let stale = snapshot(&wb, cx);
    wb.update_in(cx, |wb, _, cx| wb.market_search_for_test("night", cx));
    cx.run_until_parked();
    act(&wb, cx, &stale, NodeId(EXT_ROW), Action::Click);
    assert!(wb.read_with(cx, |wb, _| wb.consent_source_for_test()).is_some(), "still the sheet: the stale click was ignored");
}
