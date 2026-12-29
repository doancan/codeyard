use gpui::{TestAppContext, VisualTestContext};

use super::*;

/// Row 1, column 0; row 2, column 0 … of a picture, as Claude Code prints them: each cell with its row and column.
const ROW: [char; 3] = ['\u{305}', '\u{30d}', '\u{30e}'];

fn placeholders(id: u8, cols: usize, rows: usize) -> String {
    let row = |r: usize| (0..cols).map(|c| format!("{}{}{}", picture_cells::PLACEHOLDER, ROW[r], ROW[c])).collect::<String>();
    let rows: Vec<String> = (0..rows).map(|r| format!("\x1b[38;5;{id}m{}\x1b[39m", row(r))).collect();
    rows.join("\r\n")
}

/// A picture of `width` × `height` raw pixels in one colour, sent as `id` for a box of 3 × 2 cells.
fn picture(id: u8, width: usize, height: usize) -> String {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(vec![200; width * height * 3]);
    format!("\x1b_Ga=T,U=1,q=2,f=24,s={width},v={height},i={id},c=3,r=2;{data}\x1b\\")
}

fn setup(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "pictures".into(), cx))
}

/// Output as the pump gives it to the view, then everything it started.
fn feed(term: &Entity<TerminalView>, cx: &mut VisualTestContext, output: &str) {
    term.update(cx, |t, cx| {
        t.feed(output.as_bytes());
        t.drain_events(cx);
        cx.notify();
    });
    cx.run_until_parked();
}

/// What the view would draw: for each rectangle of cells its rows, columns and whether there is a picture for it.
fn drawn(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Vec<((usize, usize), (usize, usize), bool)> {
    term.read_with(cx, |t, _| {
        let content = t.term.renderable_content();
        let mut cells = Cells::default();
        for cell in content.display_iter.filter(|c| picture_cells::is_picture(c.c)) {
            let row = (cell.point.line.0 + content.display_offset as i32) as usize;
            cells.push(row, cell.point.column.0, cell.point, &cell, false);
        }
        cells.finish(&t.pictures).parts.iter().map(|p| (p.rows, p.cols, p.shown.image.is_some())).collect()
    })
}

#[gpui::test]
fn a_picture_is_drawn_where_its_placeholders_are(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("before\r\n{}{}\r\nafter", picture(7, 6, 4), placeholders(7, 3, 2)));
    assert_eq!(drawn(&term, cx), [((1, 3), (0, 3), true)]);
    // It moves with its lines, into the history and back, and is whole again when both rows are in view.
    let rows = term.read_with(cx, |t, _| t.term.screen_lines());
    feed(&term, cx, &"\r\nline".repeat(rows + 5));
    assert!(drawn(&term, cx).is_empty());
    term.update(cx, |t, cx| t.scroll_by(Scroll::Top, cx));
    assert_eq!(drawn(&term, cx), [((1, 3), (0, 3), true)]);
}

#[gpui::test]
fn placeholders_without_a_picture_draw_nothing_or_an_empty_frame(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &placeholders(9, 3, 2));
    assert!(drawn(&term, cx).is_empty(), "never sent, or lost with a restart: blank");
    assert_eq!(term.read_with(cx, |t, _| t.screen_text().trim().to_string()), "", "and no odd characters");
    feed(&term, cx, "\x1b_Ga=T,U=1,q=2,f=100,i=9,c=3,r=2;bm8gcGljdHVyZSBhdCBhbGwsIGp1c3QgdGV4dA==\x1b\\");
    assert_eq!(drawn(&term, cx), [((0, 2), (0, 3), false)]);
    feed(&term, cx, "\x1b_Ga=d,d=I,i=9,q=2\x1b\\");
    assert!(drawn(&term, cx).is_empty(), "deleted");
}

#[gpui::test]
fn pictures_leave_no_trace_in_text(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("before\r\n{}{}\r\nafter", picture(7, 6, 4), placeholders(7, 3, 2)));
    let (saved, copied) = term.update_in(cx, |t, window, cx| {
        t.select_all(&TermSelectAll, window, cx);
        (t.scrollback_text(), t.selected_text())
    });
    assert_eq!(copied.as_deref().map(str::trim_end), Some("before\nafter"));
    assert_eq!(saved.trim_end(), "before\n\n\nafter");
    term.update(cx, |t, _| {
        let at = |line| GridPoint::new(Line(line), Column(0));
        let mut selection = Selection::new(SelectionType::Simple, at(1), Side::Left);
        selection.update(at(2), Side::Right);
        t.term.selection = Some(selection);
        assert_eq!(t.selected_text(), None, "only a picture is selected: the clipboard is left alone");
    });
}

#[gpui::test]
fn a_screen_reader_is_told_of_a_picture_on_its_first_row(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("{}ab{}|", picture(7, 6, 4), placeholders(7, 3, 1)));
    // Three cells hold three letters: the text after it stays where it is drawn.
    assert_eq!(term.read_with(cx, |t, _| t.screen_text().trim_end().to_string()), "abPic|");
    let wide: String = (0..3).map(|_| picture_cells::PLACEHOLDER.to_string()).collect::<String>() + &picture_cells::PLACEHOLDER.to_string().repeat(27);
    feed(&term, cx, &format!("\x1b[2J\x1b[H\x1b[38;5;7m{wide}\x1b[39m|"));
    assert_eq!(term.read_with(cx, |t, _| t.screen_text().trim_end().to_string()), format!("{:30}|", "Picture, 6 by 4 pixels"));
}

#[gpui::test]
fn the_alternate_screen_has_pictures_of_its_own(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("{}{}", picture(7, 6, 4), placeholders(7, 3, 2)));
    feed(&term, cx, &format!("\x1b[?1049h\x1b[H{}{}", picture(8, 6, 4), placeholders(8, 3, 1)));
    assert_eq!(drawn(&term, cx), [((0, 1), (0, 3), true)]);
    feed(&term, cx, "\x1b[?1049l");
    assert_eq!(drawn(&term, cx), [((0, 2), (0, 3), true)]);
}

#[gpui::test]
fn a_reset_forgets_the_pictures_before_it(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("{}\x1bc{}{}", picture(7, 6, 4), picture(8, 6, 4), placeholders(8, 3, 2)));
    assert_eq!(drawn(&term, cx), [((0, 2), (0, 3), true)]);
    assert!(term.read_with(cx, |t, _| t.pictures.shown(7, 0).is_none()));
}

#[gpui::test]
fn switched_off_the_cells_are_blank_and_the_memory_is_free(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("{}{}", picture(7, 6, 4), placeholders(7, 3, 2)));
    let set = |on: bool, cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().terminal_images = on);
        term.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    };
    set(false, cx);
    assert!(drawn(&term, cx).is_empty() && term.read_with(cx, |t, _| t.pictures.is_empty()));
    feed(&term, cx, &picture(7, 6, 4));
    assert!(term.read_with(cx, |t, _| t.pictures.is_empty()), "nothing is taken while it is off");
    set(true, cx);
    feed(&term, cx, &picture(7, 6, 4));
    assert_eq!(drawn(&term, cx), [((0, 2), (0, 3), true)], "on again, a picture sent again is back");
}

#[gpui::test]
fn answers_come_in_the_order_of_the_questions(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    term.update(cx, |t, cx| {
        t.starting = true;
        // `kitten icat` asks this way: a graphics answer before the one to `CSI c` means that pictures work.
        t.feed(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c");
        t.drain_events(cx);
        let answers = String::from_utf8(t.pending_input.clone()).unwrap();
        assert!(answers.starts_with("\x1b_Gi=31;OK\x1b\\\x1b[?"), "{answers:?}");
    });
}

#[gpui::test]
fn closing_a_terminal_frees_its_pictures(cx: &mut TestAppContext) {
    let (first, cx) = setup(cx);
    let term = cx.update(|_, cx| cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "other".into(), cx)));
    feed(&first, cx, &picture(1, 6, 4));
    feed(&term, cx, &picture(1, 6, 4));
    let image = term.read_with(cx, |t, _| t.pictures.shown(1, 0).unwrap().image.unwrap());
    let weak = Arc::downgrade(&image);
    drop(image);
    assert_eq!(cx.update(|_, cx| picture_view::terminals_with_pictures(cx)), 2);
    // Closed while another picture of it is being decoded.
    term.update(cx, |t, cx| {
        t.feed(picture(2, 6, 4).as_bytes());
        t.drain_events(cx);
    });
    drop(term);
    cx.run_until_parked();
    assert!(weak.upgrade().is_none(), "the pixels are gone");
    assert_eq!(cx.update(|_, cx| picture_view::terminals_with_pictures(cx)), 1);
}

#[gpui::test]
fn new_shells_are_told_that_pictures_work_unless_they_are_off(cx: &mut TestAppContext) {
    const NAME: &str = "CLAUDE_CODE_FORCE_TERMINAL_IMAGES";
    let (term, cx) = setup(cx);
    let env = |given: &[(&str, &str)], cx: &mut VisualTestContext| {
        let given = given.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        term.read_with(cx, |t, cx| t.with_picture_support(given, cx))
    };
    let told = if cfg!(windows) { vec![] } else { vec![(NAME.to_string(), "1".to_string())] };
    assert_eq!(env(&[], cx), told);
    assert_eq!(env(&[(NAME, "0")], cx), [(NAME.to_string(), "0".to_string())], "the profile's own value wins");
    cx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().terminal_images = false);
    assert_eq!(env(&[], cx), []);
}

#[test]
fn a_picture_keeps_its_shape_in_the_middle_of_its_box() {
    let frame = Bounds::new(point(px(10.), px(10.)), size(px(100.), px(40.)));
    let (whole, drawn) = fit(frame, (20, 20), [0, 0, 20, 20]);
    assert_eq!(whole, Bounds::new(point(px(40.), px(10.)), size(px(40.), px(40.))));
    assert_eq!(drawn, whole);
    // The right half of it: the whole is drawn further left and cut.
    let (whole, drawn) = fit(frame, (20, 20), [10, 0, 10, 20]);
    assert_eq!(drawn, Bounds::new(point(px(50.), px(10.)), size(px(20.), px(40.))));
    assert_eq!(whole, Bounds::new(point(px(30.), px(10.)), size(px(40.), px(40.))));
}
