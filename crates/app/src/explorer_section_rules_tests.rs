//! The Explorer's sections are divided by one 1 px rule each, whether a section is open or folded (`sections::header`).

use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, px};

use crate::qa_workbench_tests::{open, project, setup};

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// One pixel tall, as wide as the header, and ending where the header starts.
fn assert_rule_above(cx: &mut VisualTestContext, id: &'static str) {
    let head = bounds(cx, format!("sec-{id}").leak());
    let rule = bounds(cx, format!("rule-sec-{id}").leak());
    assert_eq!(rule.size.height, px(1.), "{id}: one pixel");
    assert_eq!(rule.bottom(), head.top(), "{id}: right above the header, outside its focus edge");
    assert_eq!((rule.left(), rule.right()), (head.left(), head.right()), "{id}: full width");
}

#[gpui::test]
fn folded_and_open_sections_are_divided_by_one_thin_rule(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = project("explorer-section-rules");
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &dir.join("src/main.rs"), cx);

    // Folds or unfolds Outline the way a person does: a click on its header.
    let set_outline = |open: bool, cx: &mut VisualTestContext| {
        if wb.read_with(cx, |wb, _| wb.sections.is_open("outline", true)) != open {
            let at = bounds(cx, "sec-outline").center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        }
        assert_eq!(wb.read_with(cx, |wb, _| wb.sections.is_open("outline", true)), open);
    };

    set_outline(false, cx);
    // Selectors stay in the map once drawn, so this says no frame ever drew a rule above the first section.
    assert!(cx.debug_bounds("rule-sec-folders").is_none(), "the first section sits flush under the view header");
    assert_rule_above(cx, "outline");

    set_outline(true, cx);
    assert_rule_above(cx, "outline");
    let sash = bounds(cx, "sash-outline");
    assert_eq!(sash.bottom(), bounds(cx, "sec-outline").top(), "the edge to drag sits on the rule, which is the only line there");
}

/// A key pressed and let go: a focused control takes Space as a click when the key comes up.
fn press(cx: &mut VisualTestContext, key: &str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.update(|window, cx| {
        window.dispatch_event(gpui::PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false }), cx);
        window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
    });
    cx.run_until_parked();
}

/// Tab leaves the file tree for the next control, a section header, which then draws its keyboard ring (Space presses it);
/// Shift+Tab goes back. A click presses a header without taking the keyboard, and hides the ring of the one it was on.
#[gpui::test]
fn tab_reaches_a_section_header_and_a_click_does_not_focus_it(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = project("explorer-section-tab");
    let (wb, cx) = setup(cx);
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    open(&wb, &dir, cx);
    open(&wb, &dir.join("src/main.rs"), cx);
    let outline_open = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.sections.is_open("outline", true));
    let keyboard = |cx: &mut VisualTestContext| cx.update(|_, cx| crate::ui::keyboard_focus(cx));

    // The file tree has the keyboard, as after a click on one of its rows.
    wb.update_in(cx, |wb, window, cx| wb.focus_file_tree_for_test(window, cx));
    cx.run_until_parked();
    assert!(wb.update_in(cx, |wb, window, cx| wb.file_tree_focused_for_test(window, cx)));

    let before = outline_open(cx);
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(keyboard(cx), "the keyboard moved the focus, so the focused control draws its ring");
    assert!(!wb.update_in(cx, |wb, window, cx| wb.file_tree_focused_for_test(window, cx)), "Tab left the tree");
    press(cx, "space");
    assert_ne!(outline_open(cx), before, "Tab reached the Outline header: Space pressed it");

    // Shift+Tab goes back to the Folders header (the tree itself is not a tab stop).
    let folders_open = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.sections.is_open("folders", true));
    let folders = folders_open(cx);
    cx.simulate_keystrokes("shift-tab");
    cx.run_until_parked();
    press(cx, "space");
    assert_ne!(folders_open(cx), folders, "Shift+Tab reached the Folders header");
    press(cx, "space");
    assert_eq!(folders_open(cx), folders);

    // A click on the header the keyboard is on presses it and hides its ring: the pointer was used last.
    let at = bounds(cx, "sec-folders").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_ne!(folders_open(cx), folders, "the click pressed the header");
    assert!(!keyboard(cx), "after a click the focused header draws no ring");

    // Back in the tree, a click on another header presses it but leaves the keyboard where it was.
    wb.update_in(cx, |wb, window, cx| wb.focus_file_tree_for_test(window, cx));
    cx.run_until_parked();
    let at = bounds(cx, "sec-outline").center();
    let before = outline_open(cx);
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_ne!(outline_open(cx), before, "the click pressed the header");
    assert!(wb.update_in(cx, |wb, window, cx| wb.file_tree_focused_for_test(window, cx)), "the keyboard stayed in the tree");
    let clicked = outline_open(cx);
    press(cx, "space");
    assert_eq!(outline_open(cx), clicked, "the clicked header did not take the keyboard");
}
