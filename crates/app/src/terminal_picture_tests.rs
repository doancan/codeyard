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

fn shown(term: &TerminalView, image: u32) -> Option<Shown> {
    term.pictures.shown(&picture_cells::Block { image, at_cursor: false, placement: 0, origin: (0, 0), rows: (0, 1), cols: (0, 1) })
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
    assert!(term.read_with(cx, |t, _| shown(t, 7).is_none()));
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

/// A picture at the cursor, 3 cells wide and 2 high.
fn at_cursor(keys: &str) -> String {
    picture(7, 6, 4).replace("U=1,", "").replace("i=7,", keys)
}

fn cursor(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> (i32, usize) {
    term.read_with(cx, |t, _| (t.term.grid().cursor.point.line.0, t.term.grid().cursor.point.column.0))
}

#[gpui::test]
fn a_picture_at_the_cursor_moves_it_behind_its_last_row(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("ab{}|", at_cursor("")));
    assert_eq!(drawn(&term, cx), [((0, 2), (2, 5), true)]);
    assert_eq!(cursor(&term, cx), (1, 6));
    assert_eq!(term.read_with(cx, |t, _| t.scrollback_text().trim_end().to_string()), "ab\n     |");
    feed(&term, cx, &format!("\x1b[2J\x1b[H{}|", at_cursor("C=1,")));
    assert_eq!(drawn(&term, cx), [((0, 1), (1, 3), true), ((1, 2), (0, 3), true)], "text over it replaces that part");
    assert_eq!(cursor(&term, cx), (0, 1), "C=1 leaves the cursor where it was");
    // At the bottom the screen scrolls, and with C=1 it does not.
    let last = term.read_with(cx, |t, _| t.term.screen_lines());
    feed(&term, cx, &format!("\x1b[2J\x1b[{last};1H{}", at_cursor("")));
    assert_eq!(drawn(&term, cx), [((last - 2, last), (0, 3), true)]);
    feed(&term, cx, &format!("\x1b[2J\x1b[{last};1H{}", at_cursor("C=1,")));
    assert_eq!(drawn(&term, cx), [((last - 1, last), (0, 3), true)]);
    // At the right edge it is cut, and the next character goes to the next line.
    let width = term.read_with(cx, |t, _| t.term.columns());
    feed(&term, cx, &format!("\x1b[2J\x1b[1;{width}H{}|", at_cursor("")));
    assert_eq!(drawn(&term, cx), [((0, 2), (width - 1, width), true)]);
    assert_eq!(cursor(&term, cx), (2, 1));
}

#[gpui::test]
fn a_picture_at_the_cursor_waits_for_the_text_before_it(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &format!("\x1b[?2026h\x1b[5;10H{}\x1b[?2026l", at_cursor("")));
    assert_eq!(drawn(&term, cx), [((4, 6), (9, 12), true)]);
}

#[gpui::test]
fn pictures_at_the_cursor_are_deleted_and_freed(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let empty = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| t.pictures.is_empty());
    feed(&term, cx, &format!("{}\r\n{}{}", at_cursor(""), picture(8, 6, 4), placeholders(8, 3, 2)));
    feed(&term, cx, "\x1b_Ga=d\x1b\\");
    assert_eq!(drawn(&term, cx), [((2, 4), (0, 3), true)], "only the one at the cursor; placeholders stay");
    feed(&term, cx, "\x1b_Ga=d,d=I,i=8\x1b\\");
    assert!(empty(cx));
    feed(&term, cx, &format!("\x1b[2J\x1b[H{}\x1b[1;2H\x1b_Ga=d,d=C\x1b\\", at_cursor("i=7,")));
    assert!(drawn(&term, cx).is_empty() && empty(cx));
    // Out of the history.
    cx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().terminal_scrollback = 20);
    term.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    feed(&term, cx, &at_cursor(""));
    let search = |cx: &mut VisualTestContext| term.update(cx, |t, _| t.free_pictures_out_of_history());
    let rows = term.read_with(cx, |t, _| t.term.screen_lines());
    feed(&term, cx, &"\r\nx".repeat(rows + 5));
    search(cx);
    assert!(!empty(cx), "still in the history");
    feed(&term, cx, &"\r\nx".repeat(30));
    feed(&term, cx, "\x1b[?1049h");
    search(cx);
    assert!(!empty(cx), "the other screen hides the history");
    feed(&term, cx, "\x1b[?1049l");
    search(cx);
    assert!(empty(cx));
}

#[gpui::test]
fn a_picture_scrolled_in_a_region_does_not_push_the_view_out_of_the_history(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let rows = term.read_with(cx, |t, _| t.term.screen_lines());
    feed(&term, cx, &format!("{}{}", "x\r\n".repeat(rows + 5), at_cursor("i=7,C=1,")));
    term.update(cx, |t, _| t.term.scroll_display(alacritty_terminal::grid::Scroll::Delta(2)));
    feed(&term, cx, &format!("\x1b[2;{rows}r\x1b[{rows};1H{}", "\x1b_Ga=p,q=2,i=7,c=1,r=297\x1b\\".repeat(20)));
    term.read_with(cx, |t, _| {
        let grid = t.term.grid();
        assert!(grid.display_offset() <= grid.history_size(), "{} of {}", grid.display_offset(), grid.history_size());
        assert_eq!(t.term.renderable_content().display_iter.count(), rows * t.term.columns());
    });
}

#[gpui::test]
fn a_flood_of_placements_writes_a_bounded_number_of_cells(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, &at_cursor("i=7,"));
    term.update(cx, |t, cx| {
        t.feed("\x1b_Ga=p,i=7,c=297,r=297,q=2\x1b\\".repeat(5000).as_bytes());
        let one = 297 * t.term.columns();
        assert!(t.pictures.cells_left < one, "all but the rest of the budget is used: {} of {one}", t.pictures.cells_left);
        t.drain_events(cx);
        assert_eq!(t.pictures.cells_left, pictures::CELLS_PER_TURN, "the next turn has its own");
    });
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
        // Also of those a synchronized update holds back.
        t.pending_input.clear();
        t.feed(b"\x1b[?2026h\x1b[6n\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[?2026l");
        t.drain_events(cx);
        assert_eq!(String::from_utf8(t.pending_input.clone()).unwrap(), "\x1b[1;1R\x1b_Gi=31;OK\x1b\\");
    });
}

#[gpui::test]
fn closing_a_terminal_frees_its_pictures(cx: &mut TestAppContext) {
    let (first, cx) = setup(cx);
    let term = cx.update(|_, cx| cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "other".into(), cx)));
    feed(&first, cx, &picture(1, 6, 4));
    feed(&term, cx, &picture(1, 6, 4));
    let image = term.read_with(cx, |t, _| shown(t, 1).unwrap().image.unwrap());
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
    let (whole, drawn) = fit(frame, (20, 20), [0, 0, 20, 20], false);
    assert_eq!(whole, Bounds::new(point(px(40.), px(10.)), size(px(40.), px(40.))));
    assert_eq!(drawn, whole);
    // The right half of it: the whole is drawn further left and cut.
    let (whole, drawn) = fit(frame, (20, 20), [10, 0, 10, 20], false);
    assert_eq!(drawn, Bounds::new(point(px(50.), px(10.)), size(px(20.), px(40.))));
    assert_eq!(whole, Bounds::new(point(px(30.), px(10.)), size(px(40.), px(40.))));
}

/// The escape sequences of the common tools, written by hand after their source code (December 2026), not recorded: kitty's
/// `icat`, `timg`, `chafa` and `yazi`. Only the pieces are shorter than theirs, so that a small picture has several.
#[gpui::test]
fn the_output_of_common_tools_is_drawn(cx: &mut TestAppContext) {
    use base64::Engine as _;
    let (term, cx) = setup(cx);
    feed(&term, cx, "");
    let (cell_w, cell_h) = term.read_with(cx, |t, _| t.pictures.cell);
    // Three cells wide and two high, as a tool that asked for the size of a cell sends it.
    let (width, height) = ((cell_w * 3.) as u32, (cell_h * 2.) as u32);
    let pixels = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 90]));
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut packed, &pixels).unwrap();
    let (raw, png, packed) = (pixels.into_raw(), png.into_inner(), packed.finish().unwrap());
    // `first` and `next` hold the keys of the first piece and of those after it; `M` is where the "more follows" goes.
    let pieces = |data: &[u8], size: usize, first: &str, next: &str| {
        let count = data.len().div_ceil(size);
        assert!(count > 1, "{first}");
        let piece = |(i, piece): (usize, &[u8])| {
            let keys = if i == 0 { first } else { next }.replace('M', if i + 1 < count { "1" } else { "0" });
            format!("\x1b_G{keys};{}\x1b\\", String::from_utf8_lossy(piece))
        };
        data.chunks(size).enumerate().map(piece).collect::<String>()
    };
    let standard = |data: &[u8]| base64::engine::general_purpose::STANDARD.encode(data).into_bytes();
    // kittens/icat/transmit.go, tools/tui/graphics/command.go: one base64 without padding, packed with zlib. It writes no key
    // that has its default, so the last piece has no `m` at all. (Cut at 101, between two groups of four, where `icat` cuts at 128 KiB.)
    let unpadded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&packed).into_bytes();
    let icat = pieces(&unpadded, 101, &format!("a=T,q=2,f=24,o=z,m=M,s={width},v={height}"), "a=T,q=2,m=M").replace("a=T,q=2,m=0;", "a=T,q=2;");
    // src/kitty-canvas.cc: PNG, and a new line after it.
    let timg = pieces(&standard(&png), 100, "a=T,i=77,q=2,f=100,m=M", "q=2,m=M") + "\n";
    // chafa/chafa-term-db.c: the keys come without data, and the end is an empty piece.
    let chafa = format!("\x1b_Ga=T,f=24,s={width},v={height},c=3,r=2,m=1,q=2\x1b\\{}\x1b_Gm=0\x1b\\", pieces(&standard(&raw), 512, "m=1", "m=1"));
    for (tool, output) in [("icat", icat), ("timg", timg), ("chafa", chafa)] {
        feed(&term, cx, &format!("\x1bc{output}"));
        assert_eq!(drawn(&term, cx), [((0, 2), (0, 3), true)], "{tool}");
    }
    // yazi-adapter/src/drivers/kgp.rs: placeholders at an area of its own, the number as a 24-bit colour.
    let id = 0x01_02_03;
    let sent = pieces(&standard(&raw), 512, &format!("q=2,a=T,C=1,U=1,f=24,s={width},v={height},i={id},m=M"), "m=M");
    let place = |row: usize| {
        let cells: String = (0..3).map(|col| format!("{}{}{}", picture_cells::PLACEHOLDER, ROW[row], ROW[col])).collect();
        format!("\x1b[{};5H{cells}", 3 + row)
    };
    feed(&term, cx, &format!("\x1bc\x1b[?1049h{sent}\x1b[38;2;1;2;3m{}{}\x1b[0m", place(0), place(1)));
    assert_eq!(drawn(&term, cx), [((2, 4), (4, 7), true)], "yazi");
    // It takes the picture away by printing blanks over it.
    feed(&term, cx, "\x1b[3;5H   \x1b[4;5H   \x1b[0m\x1b_Gq=2,a=d,d=A\x1b\\");
    assert!(drawn(&term, cx).is_empty(), "yazi is done with it");
}

#[gpui::test]
fn a_flood_of_deletions_looks_at_a_bounded_number_of_cells(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let (rows, cells) = term.read_with(cx, |t, _| (t.term.screen_lines(), t.term.screen_lines() * t.term.columns()));
    // One picture is in the history, so there is always something that could be deleted.
    feed(&term, cx, &format!("{}{}", at_cursor("i=7,"), "\r\n".repeat(rows + 5)));
    let flood = "\x1b_Ga=d\x1b\\".repeat(20_000);
    term.update(cx, |t, cx| {
        t.pictures.looked_at = 0;
        t.feed(flood.as_bytes());
        t.drain_events(cx);
        assert!(t.pictures.looked_at <= pictures::CELLS_PER_TURN + cells, "{}", t.pictures.looked_at);
        assert!(t.pictures.has_at_cursor(), "the one in the history stays");
    });
    // What is on screen goes also at the end of a flood, and what comes after it stays.
    let (before, after) = (at_cursor("i=8,q=2,").replace("a=T", "a=T,C=1"), at_cursor("i=9,q=2,").replace("a=T", "a=T,C=1"));
    feed(&term, cx, &format!("{flood}\x1b[1;1H{before}\x1b_Ga=d\x1b\\\x1b[4;1H{after}"));
    assert_eq!(drawn(&term, cx).iter().map(|(rows, _, picture)| (rows.0, *picture)).collect::<Vec<_>>(), [(3, true)]);
}

#[gpui::test]
fn switched_off_the_memory_of_a_hidden_terminal_is_free_at_once(cx: &mut TestAppContext) {
    let (_shown, cx) = setup(cx);
    let hidden = cx.update(|_, cx| cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "hidden".into(), cx)));
    feed(&hidden, cx, &picture(1, 6, 4));
    assert!(hidden.read_with(cx, |t, _| t.pictures.bytes() > 0));
    cx.update(|_, cx| cx.set_global(crate::settings::Settings { terminal_images: false, ..Default::default() }));
    cx.run_until_parked();
    assert_eq!(hidden.read_with(cx, |t, _| t.pictures.bytes()), 0);
}

#[gpui::test]
fn a_picture_over_half_a_wide_character_takes_both_halves(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    // The picture covers columns 1 to 3 of the first row and 2 to 4 of the third: each time half a character is outside.
    let small = at_cursor("i=7,C=1,").replace("r=2", "r=1");
    feed(&term, cx, &format!("漢\u{301}字漢字\r\n\r\n漢字漢字\x1b[1;2H{small}\x1b[3;3H{small}"));
    term.read_with(cx, |t, _| {
        let row = |line: i32| {
            let cell = |c: usize| &t.term.grid()[Line(line)][Column(c)];
            let wide = Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER;
            (0..8)
                .map(|c| {
                    if picture_cells::is_picture(cell(c).c) {
                        '#'
                    } else if cell(c).flags.intersects(wide) {
                        'w'
                    } else {
                        cell(c).c
                    }
                })
                .collect::<String>()
        };
        assert_eq!([row(0), row(2)], [" ###wwww", "ww### ww"]);
        assert!(t.term.grid()[Line(0)][Column(0)].zerowidth().is_none(), "its accent goes too");
    });
}

/// U+10EEEE is a character like any other in a terminal that never showed a picture.
#[gpui::test]
fn the_placeholder_character_is_copied_where_no_picture_was(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let text = format!("a{}b", picture_cells::PLACEHOLDER);
    let copied = |cx: &mut VisualTestContext| {
        term.update_in(cx, |t, window, cx| {
            t.select_all(&TermSelectAll, window, cx);
            t.selection_text().unwrap().trim().to_string()
        })
    };
    feed(&term, cx, &text);
    assert_eq!(copied(cx), text);
    // After a restart the cells of a picture are still there, and the picture is not.
    feed(&term, cx, &format!("\x1b[2J\x1b[Ha{}b", placeholders(7, 3, 1)));
    assert_eq!(copied(cx), "ab");
    feed(&term, cx, &format!("\x1b[2J\x1b[H{text}"));
    feed(&term, cx, &picture(7, 6, 4));
    assert_eq!(copied(cx), "ab");
}

#[gpui::test]
fn a_shell_is_told_of_pictures_except_in_tmux_and_on_windows(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    for (os, shell, told) in
        [("linux", "/bin/zsh", true), ("linux", "/opt/homebrew/bin/tmux", false), ("linux", "screen", false), ("windows", "pwsh.exe", false)]
    {
        let host = super::super::scroll_tests::ImagePasteHost::on(os, false, true);
        let term = cx.new(|cx| TerminalView::output_only(host, "pictures".into(), cx));
        term.update(cx, |t, _| t.launched = (Some(shell.into()), None));
        assert_eq!(term.read_with(cx, |t, cx| t.with_picture_support(Vec::new(), cx)).len(), usize::from(told), "{os} {shell}");
    }
}

/// A letter with its mark is two characters of the row's text and one cell; the marks of a picture's own cells are not text.
#[gpui::test]
fn a_picture_beside_a_letter_with_a_mark_is_said_over_its_own_cells(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    let cells = placeholders(7, 1, 1).replace("\x1b[39m", &picture_cells::PLACEHOLDER.to_string().repeat(29));
    feed(&term, cx, &format!("s\u{327} {}{cells}\x1b[39m|", picture(7, 6, 4)));
    let label = format!("{:30}", "Picture, 6 by 4 pixels");
    assert_eq!(term.read_with(cx, |t, _| t.screen_text().trim_end().to_string()), format!("s\u{327} {label}|"));
    assert_eq!(term.read_with(cx, |t, _| t.scrollback_text().trim_end().to_string()), format!("s\u{327} {:30}|", ""));
}

/// Letters before a picture that take more or fewer characters than cells do not make its rows different pictures.
#[gpui::test]
fn a_picture_is_said_once_whatever_is_before_its_rows(cx: &mut TestAppContext) {
    for before in ["s\u{327} ", "日"] {
        let (term, cx) = setup(cx);
        feed(&term, cx, &format!("{before}\r\n\x1b[H\x1b[2C{}", at_cursor("")));
        let text = term.read_with(cx, |t, _| t.screen_text());
        assert_eq!(text.matches("Pic").count(), 1, "{text}");
    }
}

/// Raw pixels placed at the cursor as picture `id`.
fn raw(id: u8, width: usize, height: usize, keys: &str) -> String {
    picture(id, width, height).replace("U=1,", "").replace(",c=3,r=2", keys)
}

#[gpui::test]
fn a_big_picture_is_a_preview_in_the_shell_only(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    cx.run_until_parked();
    feed(&term, cx, &raw(1, 6, 4, ",c=40,r=10"));
    assert_eq!(drawn(&term, cx), [((0, 8), (0, 32), true)], "in the shape that was asked for");
    assert_eq!(cursor(&term, cx), (7, 32), "text goes on behind what is drawn");
    feed(&term, cx, &format!("\x1b[2J\x1b[H{}", raw(2, 6, 4, ",c=5,r=20")));
    assert_eq!(drawn(&term, cx), [((0, 8), (0, 2), true)]);
    feed(&term, cx, &format!("\x1b[2J\x1b[H{}", raw(3, 6, 4, ",c=32,r=8")));
    assert_eq!(drawn(&term, cx), [((0, 8), (0, 32), true)], "one that fits stays");
    feed(&term, cx, &format!("\x1b[2J\x1b[H{}", raw(4, 6, 4, ",c=40,r=10,C=1")));
    assert_eq!(drawn(&term, cx), [((0, 10), (0, 40), true)], "the program moves the cursor by the size it asked for");
    feed(&term, cx, &format!("\x1b[?1049h\x1b[H{}", raw(5, 6, 4, ",c=40,r=10")));
    assert_eq!(drawn(&term, cx), [((0, 10), (0, 40), true)], "a full-screen program gets what it asks for");
}

#[gpui::test]
fn a_click_opens_a_picture_drawn_smaller_and_a_click_or_escape_closes_it(cx: &mut TestAppContext) {
    use gpui::Modifiers;
    let (term, cx) = setup(cx);
    term.update_in(cx, |t, window, _| {
        // What is typed is kept until a shell has started.
        t.starting = true;
        window.focus(&t.focus_handle);
    });
    cx.run_until_parked();
    feed(&term, cx, &format!("{}\r\n{}", raw(1, 600, 600, ""), raw(2, 4, 4, "")));
    let at = |cx: &mut VisualTestContext, row, col| term.read_with(cx, |t, _| t.cell_center(row, col));
    let open = |cx: &mut VisualTestContext| term.read_with(cx, |t, _| t.open_picture_size());
    let (inside, further, text) = (at(cx, 1, 1), at(cx, 1, 5), at(cx, 10, 20));
    assert_eq!(term.read_with(cx, |t, _| t.openable_pictures()), 1, "one shown in full has nothing to open");

    cx.simulate_click(text, Modifiers::none());
    assert_eq!(open(cx), None);
    cx.simulate_mouse_down(inside, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(further, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(further, MouseButton::Left, Modifiers::none());
    assert_eq!(open(cx), None, "a drag selects");

    cx.simulate_click(inside, Modifiers::none());
    assert_eq!(open(cx), Some((600, 600)));
    let backdrop = cx.debug_bounds("terminal-picture").expect("drawn");
    assert_eq!(backdrop.size, cx.update(|window, _| window.viewport_size()), "over the whole window");
    cx.simulate_click(text, Modifiers::none());
    assert_eq!(open(cx), None, "a click closes it");

    let typed = |cx: &mut VisualTestContext| term.update(cx, |t, _| std::mem::take(&mut t.pending_input));
    typed(cx);
    cx.simulate_click(inside, Modifiers::none());
    cx.simulate_keystrokes("escape");
    assert_eq!((open(cx), typed(cx)), (None, vec![]), "Escape only closes it");
    cx.simulate_keystrokes("escape");
    assert_eq!(typed(cx), b"\x1b", "and is the program's again");
    cx.simulate_click(inside, Modifiers::none());
    cx.simulate_keystrokes("enter");
    assert_eq!((open(cx), typed(cx)), (None, b"\r".to_vec()), "another key closes it and is not lost");

    cx.simulate_click(inside, Modifiers::none());
    assert!(open(cx).is_some());
    feed(&term, cx, "\x1b_Ga=d,d=I,i=1\x1b\\");
    assert_eq!(open(cx), None, "deleted by the program");
}

#[gpui::test]
fn placeholders_open_in_the_shell_and_not_in_a_full_screen_program(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    cx.run_until_parked();
    feed(&term, cx, &format!("{}{}", picture(7, 300, 200), placeholders(7, 3, 2)));
    assert_eq!(term.read_with(cx, |t, _| t.openable_pictures()), 1);
    feed(&term, cx, &format!("\x1b[?1049h\x1b[H{}", placeholders(7, 3, 2)));
    assert_eq!(drawn(&term, cx).len(), 1);
    assert_eq!(term.read_with(cx, |t, _| t.openable_pictures()), 0);
}
