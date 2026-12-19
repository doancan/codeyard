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
