//! What is drawn for the grid: letters with their marks, and the lines under and through the text.

use gpui::TestAppContext;

use super::cells::{Style as LineStyle, TextLine, leaves_the_grid};
use super::*;

/// The terminal after `data`, and what is drawn for it.
fn drawn(data: &str, cx: &mut TestAppContext) -> (Entity<TerminalView>, Frame, Palette) {
    crate::qa_workbench_tests::globals(cx);
    let (view, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "paint".into(), cx));
    view.update(cx, |t, _| t.feed(data.as_bytes()));
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(900.), px(400.)));
    let (frame, palette) = cx.update(|window, cx| {
        let palette = *palette(cx);
        let mut element = TerminalElement { view: view.clone(), palette, focused: true };
        (element.prepaint(None, None, bounds, &mut (), window, cx).unwrap(), palette)
    });
    (view, frame, palette)
}

fn runs(frame: &Frame) -> Vec<(usize, &str)> {
    frame.rows[0].iter().filter(|run| !run.text.trim().is_empty()).map(|run| (run.col, run.text.trim_end())).collect()
}

#[gpui::test]
fn a_decomposed_letter_keeps_its_marks_and_its_column(cx: &mut TestAppContext) {
    // What macOS gives for the file names "ağaç" and "şu".
    let (view, frame, _) = drawn("ag\u{306}ac\u{327} s\u{327}u ok\r\n", cx);
    assert_eq!(runs(&frame), [(0, "a"), (1, "g\u{306}"), (2, "a"), (3, "c\u{327}"), (5, "s\u{327}"), (6, "u ok")]);
    view.read_with(cx, |t, _| {
        let text = "ag\u{306}ac\u{327} s\u{327}u ok";
        assert_eq!(t.screen_text().lines().next(), Some(text), "for a screen reader");
        assert_eq!(t.scrollback_text().lines().next(), Some(text));
    });
}

#[gpui::test]
fn text_is_underlined_in_its_style_and_colour_and_struck_through(cx: &mut TestAppContext) {
    let data = "\x1b[4mone two\x1b[0m \x1b[4:2mab\x1b[4:3;58;2;255;0;0mcd\x1b[4:4mef\x1b[4:5mgh\x1b[0m \x1b[9mgone\x1b[4mboth\x1b[0m \x1b[4;8mhidden";
    let (_, frame, p) = drawn(data, cx);
    let line = |start, end, style, color| TextLine { row: 0, start, end, style, color };
    let expected = [
        line(0, 7, LineStyle::Single, p.text),
        line(8, 10, LineStyle::Double, p.text),
        line(10, 12, LineStyle::Curly, 0xff0000),
        line(12, 14, LineStyle::Dotted, 0xff0000),
        line(14, 16, LineStyle::Dashed, 0xff0000),
        line(17, 25, LineStyle::Through, p.text),
        line(21, 25, LineStyle::Single, p.text),
    ];
    assert_eq!(frame.lines, expected);
}

#[gpui::test]
fn a_line_goes_on_under_wide_characters_and_ends_with_its_row(cx: &mut TestAppContext) {
    let (_, frame, _) = drawn("\x1b[4m日本 x\r\nnext", cx);
    assert_eq!(frame.lines.iter().map(|l| (l.row, l.start, l.end)).collect::<Vec<_>>(), [(0, 0, 6), (1, 0, 4)]);
}

#[test]
fn only_text_of_another_width_is_put_into_its_cells_one_by_one() {
    let cell = px(7.8);
    assert!(!leaves_the_grid(20, cell * 20., cell));
    assert!(leaves_the_grid(20, cell * 19. + px(12.), cell), "a symbol of a wider font");
    assert!(!leaves_the_grid(1, px(12.), cell), "alone it starts where it should");
}
