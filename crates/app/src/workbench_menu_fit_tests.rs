//! Popup menus in a window too short for them: a menu keeps a margin inside the window, opens upward from the pointer when
//! there is room above, and otherwise scrolls (wheel, keyboard and its scroll arrows) with a cue at the edge that has more,
//! so no item is ever cut in half without a sign. The button that opened it does not keep its tooltip over the menu, and the
//! release of the click that opened it chooses nothing.

use std::time::Duration;

use gpui::{Bounds, Entity, Modifiers, Pixels, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px};

use super::*;
use crate::menu::WINDOW_MARGIN;
use crate::qa_integration_tests::{qa_dir, setup_with};

const WINDOW: gpui::Size<Pixels> = gpui::Size { width: px(1280.), height: px(800.) };

fn git_project(name: &str) -> std::path::PathBuf {
    let dir = qa_dir(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "fn çalışır() {}\n").unwrap();
    let git = std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().expect("git runs");
    assert!(git.success(), "git init");
    dir
}

/// A workbench in a 1280×800 window with the Source Control view open on a git repository.
fn source_control<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let dir = git_project(name);
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    wb.update(cx, |wb, cx| {
        wb.set_root(ui::local_path(&dir), cx);
        wb.chrome.panel = Some(Panel::Scm);
        cx.notify();
    });
    cx.simulate_resize(WINDOW);
    cx.run_until_parked();
    (wb, cx)
}

/// Clicks the Source Control "…" and returns the number of items of the menu it opens.
fn open_more_actions(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    let more = cx.debug_bounds("scm-more").expect("the Source Control \"…\"");
    cx.simulate_click(more.center(), Modifiers::none());
    cx.run_until_parked();
    wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).expect("the menu opens").len()
}

fn item(cx: &mut VisualTestContext, i: usize) -> Bounds<Pixels> {
    // Debug selectors are looked up by a 'static name; a test leaks the few it builds.
    cx.debug_bounds(Box::leak(format!("menu-item-{i}").into_boxed_str())).unwrap_or_else(|| panic!("item {i} is laid out"))
}

fn menu(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("context-menu").expect("the menu is drawn")
}

/// The part of the menu its items scroll in.
fn scroll_area(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("context-menu-items").expect("the menu's items are drawn")
}

/// The menu's scroll arrows drawn in the last frame: (more above, more below).
fn cues(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> (bool, bool) {
    wb.read_with(cx, |wb, cx| wb.menu.as_ref().expect("the menu is open").menu.read(cx).scroll_cues_for_test())
}

fn inside_window_with_margin(bounds: Bounds<Pixels>) -> bool {
    bounds.top() >= px(WINDOW_MARGIN) - px(0.5) && bounds.bottom() <= WINDOW.height - px(WINDOW_MARGIN) + px(0.5)
}

/// The Source Control "…" menu is longer than an 800 pixel window: it keeps a margin inside the window, says there is more
/// below instead of cutting an item in half, and the wheel brings its last item into view, where the cue moves to the top.
#[gpui::test]
fn a_menu_taller_than_the_window_keeps_a_margin_and_scrolls_with_a_cue(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-scm");
    let count = open_more_actions(&wb, cx);
    let bounds = menu(cx);
    assert!(inside_window_with_margin(bounds), "menu {bounds:?} keeps {WINDOW_MARGIN}px inside the {WINDOW:?} window");
    assert_eq!(cues(&wb, cx), (false, true), "a cue says there is more below, none above");
    let (area, below) = (scroll_area(cx), cx.debug_bounds("menu-more-below").unwrap());
    assert!(below.top() >= area.bottom() - px(0.5), "the cue {below:?} is under the items {area:?}, not over one of them");
    assert!(item(cx, count - 1).top() >= area.bottom(), "the last item starts out of view");

    cx.simulate_event(ScrollWheelEvent { position: bounds.center(), delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))), ..Default::default() });
    cx.run_until_parked();
    let (area, last) = (scroll_area(cx), item(cx, count - 1));
    assert!(last.bottom() <= area.bottom() + px(0.5) && last.top() >= area.top(), "the wheel brings the last item into view: {last:?} in {area:?}");
    assert_eq!(cues(&wb, cx), (true, false), "at the end the cue says there is more above");
    assert!(inside_window_with_margin(menu(cx)), "scrolling keeps the menu in place: {:?}", menu(cx));
}

/// Up from no highlight goes to the last item: it is scrolled whole into view, not under the cue; Down then wraps to the
/// first one, which comes back into view.
#[gpui::test]
fn keyboard_navigation_keeps_the_highlighted_item_in_view(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-keys");
    let count = open_more_actions(&wb, cx);
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    let (area, last) = (scroll_area(cx), item(cx, count - 1));
    assert!(last.top() >= area.top() && last.bottom() <= area.bottom() + px(0.5), "the last item {last:?} is whole in {area:?}");
    assert_eq!(cues(&wb, cx), (true, false), "nothing is left below");
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let (area, first) = (scroll_area(cx), item(cx, 0));
    assert!(first.top() >= area.top() - px(0.5) && first.bottom() <= area.bottom(), "the first item {first:?} is whole in {area:?}");
    assert_eq!(cues(&wb, cx), (false, true), "nothing is left above");
}

/// The wheel turned with the pointer resting on the Source Control "…" menu moves the highlight to the item now under the
/// pointer, so Enter runs what the user sees there rather than an item scrolled out of view.
#[gpui::test]
fn the_wheel_moves_the_highlight_to_the_item_under_the_pointer(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-wheel-highlight");
    open_more_actions(&wb, cx);
    let selected =
        |wb: &Entity<Workbench>, cx: &mut VisualTestContext| wb.read_with(cx, |wb, cx| wb.menu.as_ref().expect("the menu is open").menu.read(cx).selected());
    let at = item(cx, 1).center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(selected(&wb, cx), Some(1), "hover highlights");
    let rows = item(cx, 0).size.height * 6.5;
    cx.simulate_event(ScrollWheelEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), -rows)), ..Default::default() });
    cx.run_until_parked();
    let area = scroll_area(cx);
    let highlighted = selected(&wb, cx).expect("an item is highlighted");
    let bounds = item(cx, highlighted);
    assert!(bounds.contains(&at) && area.contains(&at), "the highlighted item {highlighted} at {bounds:?} is the one under the pointer {at:?} in {area:?}");
    assert!(highlighted > 1, "the items moved: {highlighted}");
}

/// A click on the "more below" arrow scrolls the menu by a page: a mouse without a wheel reaches every item.
#[gpui::test]
fn the_scroll_arrow_pages_the_menu(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-arrow");
    let count = open_more_actions(&wb, cx);
    let below = cx.debug_bounds("menu-more-below").expect("the arrow");
    cx.simulate_click(below.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_some(), "the menu stays open");
    assert!(cues(&wb, cx).0, "it scrolled");
    let (area, last) = (scroll_area(cx), item(cx, count - 1));
    assert!(last.bottom() <= area.bottom() + px(0.5), "one page reaches the last item of this menu: {last:?} in {area:?}");
}

/// A right click near the bottom of the window opens the menu upward from the pointer, its corner at the pointer, so the
/// pointer is not over an item.
#[gpui::test]
fn a_context_menu_near_the_bottom_opens_upward_from_the_pointer(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-flip");
    let at = point(px(600.), WINDOW.height - px(60.));
    wb.update_in(cx, |wb, window, cx| wb.open_scm_file_menu("src/lib.rs", false, at, window, cx));
    cx.run_until_parked();
    let bounds = menu(cx);
    assert!((f32::from(bounds.bottom() - at.y)).abs() < 1., "the menu {bounds:?} ends at the pointer {at:?}");
    assert!((f32::from(bounds.left() - at.x)).abs() < 1., "and starts at it: {bounds:?}");
    assert!(inside_window_with_margin(bounds), "{bounds:?}");
}

/// The press that opens a menu over its own button is not a choice when it is released: the menu stays open (a shake
/// with the button held is covered in `menu.rs`).
#[gpui::test]
fn the_release_of_the_opening_click_chooses_nothing(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-release");
    open_more_actions(&wb, cx);
    let first = item(cx, 0);
    // The menu has opened; the button is released over its first item without the pointer having moved over the menu.
    cx.simulate_event(gpui::MouseUpEvent { position: first.center(), modifiers: Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_some(), "the menu stays open");
    // A real click on an item still chooses it.
    let label = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).unwrap()[0].clone();
    assert_eq!(label, crate::i18n::t("Open All Changes"));
    cx.simulate_click(first.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_none(), "a click on an item chooses it and closes the menu");
}

/// Press on the "…", drag onto an item and release there: the item is chosen, as in a native menu.
#[gpui::test]
fn press_drag_and_release_chooses_an_item(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-drag");
    let more = cx.debug_bounds("scm-more").expect("the Source Control \"…\"");
    cx.simulate_mouse_down(more.center(), gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_some(), "the press opens the menu");
    let first = item(cx, 0);
    for x in [0., 3., 6., 9.] {
        cx.simulate_mouse_move(first.center() + point(px(x), px(0.)), gpui::MouseButton::Left, Modifiers::none());
    }
    cx.simulate_mouse_up(first.center() + point(px(9.), px(0.)), gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_none(), "the release after the drag chose the item");
}

/// Resting the pointer on the "more below" arrow scrolls the menu a row at a time; leaving it stops the scrolling.
#[gpui::test]
fn resting_on_a_scroll_arrow_scrolls_until_the_pointer_leaves(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-hover");
    open_more_actions(&wb, cx);
    let below = cx.debug_bounds("menu-more-below").expect("the arrow");
    let top = item(cx, 0).top();
    cx.simulate_mouse_move(below.center(), None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
    let scrolled = item(cx, 0).top();
    assert!(scrolled < top, "resting on the arrow scrolled the menu: {scrolled:?} from {top:?}");
    assert!(cues(&wb, cx).0, "the arrow above shows");
    let away = item(cx, 5).center();
    cx.simulate_mouse_move(away, None, Modifiers::none());
    cx.run_until_parked();
    let left_at = item(cx, 0).top();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(item(cx, 0).top(), left_at, "it stops when the pointer leaves the arrow");
}

/// A menu under a title of the in-window menu bar, near the window's right edge, moves back inside the window and stays
/// under its title instead of opening to the title's left.
#[gpui::test]
fn a_menu_bar_menu_near_the_right_edge_shifts_instead_of_flipping(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-bar");
    let at = point(WINDOW.width - px(40.), px(32.));
    let last = crate::menus::desktop_menus(&[]).len() - 1;
    wb.update_in(cx, |wb, window, cx| wb.open_application_menu(vec![last], at, window, cx));
    cx.run_until_parked();
    let bounds = menu(cx);
    assert!(bounds.right() <= WINDOW.width - px(WINDOW_MARGIN) + px(0.5), "inside the window: {bounds:?}");
    assert!(bounds.right() > at.x + px(1.), "not flipped to the left of the title's edge {at:?}: {bounds:?}");
    assert!(bounds.top() >= at.y - px(0.5), "still under the bar: {bounds:?}");
}

/// Rests the pointer on the Source Control "…" for `hover`, clicks it there (the menu opens at the pointer) and waits longer
/// than a tooltip takes to show, the pointer still.
fn rest_on_more_and_click(cx: &mut VisualTestContext, hover: Duration) {
    let more = cx.debug_bounds("scm-more").expect("the Source Control \"…\"");
    cx.simulate_mouse_move(more.center(), None, Modifiers::none());
    cx.executor().advance_clock(hover);
    cx.run_until_parked();
    cx.simulate_click(more.center(), Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
}

/// A click sooner than the tooltip's delay: the tooltip that was waiting to show does not show over the menu.
#[gpui::test]
fn a_tooltip_waiting_to_show_is_dropped_when_its_button_opens_a_menu(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-tooltip-waiting");
    rest_on_more_and_click(cx, Duration::from_millis(100));
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_some(), "the menu is open");
    assert!(!cx.tooltip_shown(), "no tooltip over the open menu");
}

/// A tooltip already shown goes away when its button opens a menu, and does not come back while the pointer rests on the
/// button beside the menu.
#[gpui::test]
fn a_shown_tooltip_does_not_come_back_over_the_menu_its_button_opened(cx: &mut TestAppContext) {
    let (wb, cx) = source_control(cx, "menu-fit-tooltip-shown");
    rest_on_more_and_click(cx, Duration::from_millis(600));
    assert!(cx.debug_bounds("tooltip:More Actions…").is_some(), "the tooltip showed while hovering");
    assert!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).is_some(), "the menu is open");
    assert!(!cx.tooltip_shown(), "the click hid it");
    let more = cx.debug_bounds("scm-more").unwrap();
    let at = point(more.left() + px(3.), more.center().y);
    assert!(menu(cx).left() > at.x, "the pointer can rest on the button beside the menu");
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert!(!cx.tooltip_shown(), "it does not come back over the open menu");
}
