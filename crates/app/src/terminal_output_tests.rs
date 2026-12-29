use super::*;

/// A sequence of three bytes can write the whole screen, so a turn is limited in time too.
#[gpui::test]
fn output_that_takes_long_is_left_for_the_next_turn(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let mut view = || cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
    let (whole, sliced) = (view(), view());
    let output = "\x1b#8\x1b[31mred ğ\x1b]0;title\x07\r\n\x1b[1;1H".repeat(500);
    whole.update(cx, |t, _| t.feed(output.as_bytes()));
    sliced.update(cx, |t, _| {
        let mut rest = output.as_bytes();
        let mut turns = 0;
        while !rest.is_empty() {
            let done = t.feed_for(rest, std::time::Duration::ZERO);
            assert!((1..=FIRST_SLICE + MOST_SEQUENCE).contains(&done), "{done}");
            rest = &rest[done..];
            turns += 1;
        }
        assert_eq!(turns, output.len().div_ceil(FIRST_SLICE));
        assert_eq!(t.feed_for(output.as_bytes(), std::time::Duration::MAX), output.len(), "all of it while there is time");
    });
    whole.update(cx, |t, _| t.feed(output.as_bytes()));
    assert_eq!(whole.read_with(cx, |t, _| t.state_for_test()), sliced.read_with(cx, |t, _| t.state_for_test()));
}

/// A program can hold back megabytes with a synchronized update; what it held is work for more than one turn too.
#[gpui::test]
fn an_update_that_takes_long_is_left_for_the_next_turns(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
    let output = format!("\x1b[?2026h{}\x1b[H\x1b[2Kend\x1b[?2026l", "\x1b#8".repeat(20_000));
    view.update(cx, |t, _| {
        let mut rest = output.as_bytes();
        while !rest.is_empty() {
            let done = t.feed_for(rest, std::time::Duration::ZERO);
            rest = &rest[done..];
        }
        assert!(!t.screen_text().contains("end"), "all of it in one go");
        t.feed(b"");
        assert!(t.screen_text().starts_with("end\nEEE"), "{}", t.screen_text());
    });
}

/// `CSI 65535 b` repeats a character 65,535 times: no more than the screen holds is of use.
#[gpui::test]
fn a_repeated_character_fills_the_screen_at_most(cx: &mut gpui::TestAppContext) {
    use alacritty_terminal::grid::Dimensions as _;
    crate::qa_workbench_tests::globals(cx);
    for repeat in ["x\x1b[65535b", "x\x1b[65\x07535b", "x\x1b[65535;1b"] {
        let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        view.update(cx, |t, _| {
            t.feed(repeat.as_bytes());
            assert!(t.term.grid().history_size() <= 1, "{repeat:?}: {}", t.term.grid().history_size());
            assert!(t.screen_text().starts_with(&"x".repeat(t.term.columns())));
        });
    }
}

#[test]
fn slices_grow_to_a_limit() {
    let slices: Vec<usize> = std::iter::successors(Some(FIRST_SLICE), |&slice| Some(slice_after(slice))).take(6).collect();
    assert_eq!(slices, [1024, 2048, 4096, 8192, 8192, 8192]);
}

#[test]
fn a_slice_writes_a_bounded_number_of_cells() {
    const SCREEN: usize = 200 * 50;
    for (flood, cells) in [
        ("\x1b#8", SCREEN),
        ("\x1b[65535b", SCREEN * TEXT_COST),
        ("\x1b[J", SCREEN),
        ("\x1b[9L", SCREEN),
        ("\x1bc", SCREEN),
        ("\x1b[?3h", SCREEN),
        ("\x1b[\r?3h", SCREEN),
        ("\x1b[?25;1049l", SCREEN),
    ] {
        let output = flood.repeat(10_000);
        let (taken, _) = cut(output.as_bytes(), MOST_SLICE, 200, 50);
        assert_eq!(taken, flood.len() * MOST_CELLS.div_ceil(cells), "{flood:?}");
    }
    for flood in ["\x1b\0#8", "\x1b\r[24S", "\x1b\x7f[65535b"] {
        let (taken, _) = cut(flood.repeat(10_000).as_bytes(), MOST_SLICE, 200, 50);
        assert!(taken <= flood.len(), "one a slice: {flood:?} {taken}");
    }
    let text = "\x1b[1;32mok\x1b[0m text\r\n".repeat(1000);
    let (taken, same) = cut(text.as_bytes(), MOST_SLICE, 200, 50);
    assert!((MOST_SLICE..MOST_SLICE + 8).contains(&taken) && *same == text.as_bytes()[..taken], "{taken}");
}

/// The history has room for so many rows past its limit until those that leave it are counted.
#[test]
fn a_slice_moves_a_bounded_number_of_rows() {
    for (flood, moved) in [
        ("\n", 1),
        ("y\r\n", 1),
        ("\x0b", 1),
        ("\x1bD", 1),
        ("\x1bE", 1),
        ("\x1b[9S", 9),
        ("\x1b[99S", 24),
        ("\x1b[99M", 24),
        ("\x1b[02J", 24),
        ("\x1b[160b", 2),
        ("\x1b[\n\nm", 2),
    ] {
        let output = flood.repeat(10_000);
        let (taken, _) = cut(output.as_bytes(), MOST_SLICE, 80, 24);
        assert_eq!(taken, flood.len() * rows::ROWS_AT_ONCE.div_ceil(moved), "{flood:?}");
    }
}

/// The parser can drop the letter after a character that comes in two parts.
#[test]
fn no_slice_ends_inside_a_character() {
    let text = "aç€😀日ı\x1b[1mğ";
    for most in 4..text.len() {
        let (mut done, mut parts) = (0, String::new());
        while done < text.len() {
            let (taken, bytes) = cut(&text.as_bytes()[done..], most, 80, 24);
            parts.push_str(std::str::from_utf8(&bytes).unwrap_or_else(|_| panic!("{most} bytes a slice: {bytes:x?}")));
            done += taken;
        }
        assert_eq!(parts, text);
    }
}

/// Thousands of lines: plain, in a synchronized update, and with a full history; in reads that end between characters and in
/// ones that end inside.
#[gpui::test]
fn no_letter_of_long_output_is_lost(cx: &mut gpui::TestAppContext) {
    const LINES: usize = 10_000;
    const READ: usize = 4093;
    crate::qa_workbench_tests::globals(cx);
    let line = |i: usize| format!("{i} çağrı €ç 😀ğü şöyle böyle ıİ");
    let text: String = (0..LINES).map(|i| line(i) + "\r\n").collect();
    let cases = [("plain", "", "", 2 * LINES), ("in an update", "\x1b[?2026h", "\x1b[?2026l", 2 * LINES), ("with a full history", "", "", LINES / 2)];
    let mut wrong_lines = Vec::new();
    for ((case, begin, end, scrollback), inside) in cases.into_iter().flat_map(|case| [(case, false), (case, true)]) {
        let output = format!("{begin}{text}{end}");
        let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        view.update(cx, |t, _| {
            t.set_scrollback(scrollback);
            let mut done = 0;
            while done < output.len() {
                let end = done + if inside { READ } else { output[done..].floor_char_boundary(READ) };
                let end = end.min(output.len());
                t.feed(&output.as_bytes()[done..end]);
                done = end;
            }
            let shown = t.scrollback_text();
            let shown: Vec<&str> = shown.trim_end().lines().collect();
            assert!(shown.len() >= LINES.min(scrollback), "{case}: {} lines", shown.len());
            let wrong = shown.iter().zip(LINES - shown.len()..).filter(|(shown, i)| **shown != line(*i)).count();
            wrong_lines.push((case, inside, wrong));
        });
    }
    assert!(wrong_lines.iter().all(|(_, _, wrong)| *wrong == 0), "case, reads that end inside a character, wrong lines: {wrong_lines:?}");
}

#[test]
fn repeat_counts_are_limited_to_what_is_of_use() {
    let limited = |sequence: &str| {
        let output = format!("a{sequence}z");
        let (taken, bytes) = cut(output.as_bytes(), MOST_SLICE, 80, 24);
        assert_eq!(taken, output.len());
        String::from_utf8_lossy(&bytes).into_owned()
    };
    for (sequence, wanted) in [
        ("\x1b[65535b", "\x1b[1920b"),
        ("\x1b[99999999999999999999999b", "\x1b[1920b"),
        ("\x1b[65535;7b", "\x1b[1920;7b"),
        ("\x1b[65535:7b", "\x1b[1920:7b"),
        ("\x1b[655\r35b", "\r\x1b[1920b"),
        ("\x1b[655\x7f35b", "\x1b[1920b"),
        ("\x1b#\x1b[65535b", "\x1b#\x1b[1920b"),
        ("\x1b[65535I", "\x1b[80I"),
        ("\x1b[65535Z", "\x1b[80Z"),
    ] {
        assert_eq!(limited(sequence), format!("a{wanted}z"));
    }
    assert_eq!(limited("\x1b[655\r\x1b[35m\x1b\x1b[1m"), "a\r\x1b[35m\x1b[1mz", "a cancelled one is left out");
    for sequence in ["\x1b[1920b", "\x1b[b", "\x1b[;65535b", "\x1b[65535C", "\x1b[?65535b", "\x1b[65535 b", "\x1b[655"] {
        assert_eq!(limited(sequence), format!("a{sequence}z"), "as it came");
    }
}

/// An escape cancels the sequence it comes in. Graphics commands are taken out later, which must not join its halves.
#[gpui::test]
fn a_repeat_count_is_not_hidden_from_the_limit_by_a_graphics_command(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    for repeat in ["x\x1b[655\x1b_G;\x1b\\35b", "x\x1b\x1b_G;\x1b\\[65535b", "x\x1b[65\x1b[\x1b_G;\x1b\\65535b"] {
        let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        view.update(cx, |t, _| {
            t.feed(repeat.as_bytes());
            assert!(t.term.grid().history_size() == 0, "{repeat:?}: {}", t.term.grid().history_size());
        });
    }
}

/// The shell can end, or the connection, or nothing comes any more, while an update is open: what it held is shown.
#[gpui::test]
fn an_open_update_is_shown_when_nothing_ends_it(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    for end in ["exit", "end of the events", "time"] {
        let host = scroll_tests::ImagePasteHost::new(false);
        let (events, received) = std::sync::mpsc::channel();
        *host.output.lock().unwrap() = Some(received);
        let view = cx.new(|cx| TerminalView::new(host.clone(), None, None, cx));
        events.send(PtyEvent::Output(b"\x1b[?2026hheld back".to_vec())).unwrap();
        let mut events = Some(events);
        match end {
            "exit" => events.as_ref().unwrap().send(PtyEvent::Exit(Some(0))).unwrap(),
            "time" => {}
            _ => events = None,
        }
        let started = Instant::now();
        while !view.read_with(cx, |t, _| t.screen_text().contains("held back")) {
            assert!(started.elapsed() < Duration::from_secs(10), "{end}: never shown");
            std::thread::sleep(Duration::from_millis(5));
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
        }
        drop(events);
    }
}

/// A terminal is taken back in the middle of an update: what the program asked before then is not answered, in however many
/// turns it is shown, and what it asks after it is.
#[gpui::test]
fn output_from_before_the_connection_is_told_from_new_output(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let old = format!("\x1b[c\x1b[?2026h{}\x1b[6n", "\x1b#8".repeat(20_000));
    let output = format!("{old}\x1b[?2026l\x1b[H\x1b[2Knew\x1b[5n");
    let host = scroll_tests::ImagePasteHost::new(false);
    let (events, received) = std::sync::mpsc::channel();
    events.send(PtyEvent::Output(output.into_bytes())).unwrap();
    let back = host::TakenBack { pty: host::Pty { id: 7, events: received }, dropped: 0, from: 0, replayed: old.len() as u64 };
    let view = cx.new(|cx| TerminalView::reattached(host.clone(), back, &Default::default(), cx));
    let started = Instant::now();
    while host.inputs.lock().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(60), "never answered: {}", view.read_with(cx, |t, _| t.screen_text()));
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    assert_eq!(*host.inputs.lock().unwrap(), [b"\x1b[0n"]);
    assert!(view.read_with(cx, |t, _| t.screen_text().starts_with("new\n")));
}

/// However the output is split, what a program sends as one update appears at once, and the rest as it comes.
#[gpui::test]
fn an_update_is_held_back_until_its_end_wherever_reads_split_it(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let output = b"one \x1b[?2026l\x1b[?2026htwo \x1b[?2026h\x1b[31mthree\x1b[?2026l four";
    for split in 1..output.len() {
        let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        view.update(cx, |t, _| {
            let mut shown = Vec::new();
            for part in [&output[..split], &output[split..]] {
                t.feed(part);
                shown.push(t.screen_text().trim().to_string());
            }
            let whole = ["one two three four", "one two three", "one two three f", "one two three fo", "one two three fou"];
            assert!("one".starts_with(&shown[0]) || whole.contains(&shown[0].as_str()), "{split}: {shown:?}");
            assert_eq!(shown[1], "one two three four", "{split}");
            assert!(t.updates.until.is_none() && t.updates.held.is_empty());
        });
    }
}

#[gpui::test]
fn the_screen_is_not_drawn_in_the_middle_of_an_update_before_its_time_is_up(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
    view.update(cx, |t, _| {
        let begun = Instant::now();
        let output = format!("\x1b[?2026h{}\x1b[?2026l", "\x1b#8".repeat(1000));
        t.feed_for(output.as_bytes(), Duration::ZERO);
        while !t.updates.is_due() {
            t.feed_for(&output.as_bytes()[8..], Duration::ZERO);
        }
        assert!(!t.updates.can_show(begun));
        assert!(t.updates.can_show(Instant::now() + UPDATE_TIME));
        t.feed(b"");
        assert!(t.updates.can_show(begun) && !t.updates.is_due());
    });
}

/// Output is dropped in the middle of a picture that is part of an open update: the rest of its data is not text.
#[gpui::test]
fn a_gap_in_an_open_update_does_not_show_the_rest_of_a_picture(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    for begin in ["", "\x1b[?2026h"] {
        let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        view.update(cx, |t, _| {
            t.feed(format!("{begin}before\x1b_Ga=T,f=24,s=99,v=99;AAAA").as_bytes());
            t.show_output_gap("dropped");
            t.feed(format!("{}\x1b\\after", "A".repeat(4000)).as_bytes());
            assert_eq!(t.screen_text().trim_end(), "before\n[dropped]\nafter", "{begin:?}");
        });
    }
}
