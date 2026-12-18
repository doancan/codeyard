//! A bullet is a small round dot centred on the first line of its item, not a glyph on the baseline.

use gpui::{Bounds, IntoElement, Pixels, Render, TestAppContext, VisualTestContext, div, prelude::*, px};

use crate::ui::{ActiveTheme, palette};

/// The document as the release notes show it.
struct Page(Vec<crate::markdown::Block>);

impl Render for Page {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        div().w(px(400.)).children(crate::markdown::document_view(&self.0, "md", &p))
    }
}

fn page<'a>(cx: &'a mut TestAppContext, markdown: &str) -> &'a mut VisualTestContext {
    cx.update(|cx| cx.set_global(ActiveTheme(theme::DARK)));
    let blocks = crate::markdown::parse(markdown);
    let (_, cx) = cx.add_window_view(|_, _| Page(blocks));
    cx.run_until_parked();
    cx
}

fn bounds(cx: &mut VisualTestContext, selector: String) -> Bounds<Pixels> {
    cx.debug_bounds(selector.clone().leak() as &'static str).unwrap_or_else(|| panic!("{selector} is drawn"))
}

#[gpui::test]
fn a_bullet_is_a_round_dot_centred_on_the_first_line(cx: &mut TestAppContext) {
    let cx = page(cx, "- one\n- two\n");
    for ix in 0..2 {
        let marker = bounds(cx, format!("md0-marker-{ix}"));
        let dot = bounds(cx, format!("md0-dot-{ix}"));
        let row = bounds(cx, format!("md0-row-{ix}"));
        assert_eq!(marker.top(), row.top(), "item {ix}: the marker box starts with the item");
        assert_eq!(marker.size.height, px(22.), "item {ix}: the marker box is one paragraph line tall");
        assert_eq!((dot.size.width, dot.size.height), (px(5.), px(5.)), "item {ix}: a small dot");
        assert_eq!(dot.center().y, marker.center().y, "item {ix}: centred on the first line");
    }
}

#[gpui::test]
fn numbers_keep_their_text_marker(cx: &mut TestAppContext) {
    let cx = page(cx, "1. one\n2. two\n");
    assert!(cx.debug_bounds("md0-dot-0").is_none(), "a numbered item has no dot");
}

#[gpui::test]
fn task_boxes_keep_their_text_marker(cx: &mut TestAppContext) {
    let cx = page(cx, "- [ ] todo\n- [x] done\n");
    assert!(cx.debug_bounds("md0-dot-0").is_none(), "a task item has no dot");
}
