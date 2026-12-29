//! Clearing the screen the way programs that redraw in place expect it.
//!
//! The emulator moves what is on the screen into the history when a program clears it (`CSI 2 J`). A program that clears
//! and redraws a frame each time (a coding assistant, a progress display) would then leave a copy of every old frame
//! and a run of blank lines in the history, and scrolling up shows the leftovers instead of what was printed before.
//! The screen is erased in place instead, as the other terminals of this kind do.

use super::*;

/// The sequence for "erase the whole screen".
const CLEAR_SCREEN: &[u8] = b"\x1b[2J";

/// "Erase the saved lines": the history.
const CLEAR_HISTORY: &[u8] = b"\x1b[3J";

/// `data` without the sequences that erase the history.
fn without_history_clears(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let mut clears = memchr::memmem::find_iter(data, CLEAR_HISTORY).peekable();
    if clears.peek().is_none() {
        return std::borrow::Cow::Borrowed(data);
    }
    let mut out = Vec::with_capacity(data.len());
    let mut start = 0;
    for at in clears {
        out.extend_from_slice(&data[start..at]);
        start = at + CLEAR_HISTORY.len();
    }
    out.extend_from_slice(&data[start..]);
    std::borrow::Cow::Owned(out)
}

/// Where the next full-screen clear starts in `data`.
fn find_clear(data: &[u8]) -> Option<usize> {
    memchr::memmem::find(data, CLEAR_SCREEN)
}

/// How many bytes at the end of `data` start an erase sequence (`ESC [`, `ESC [ 2`, `ESC [ 3`) that the next read completes.
/// A lone ESC does not get here: it could start a graphics command, so terminal_graphics.rs waits for what follows it.
fn partial_erase_at_end(data: &[u8]) -> usize {
    match data {
        [.., 0x1b, b'[', b'2' | b'3'] => 3,
        [.., 0x1b, b'['] => 2,
        _ => 0,
    }
}

/// How many bytes at the end of `data` begin a character that the next read completes. The parser would take them, but then it
/// can drop the letter after that character (vte 0.15). Bytes that no character begins with are left to it.
pub(super) fn partial_character_at_end(data: &[u8]) -> usize {
    let tail = &data[data.len().saturating_sub(3)..];
    let Some(start) = tail.iter().rposition(|byte| *byte >= 0xc0) else { return 0 };
    match std::str::from_utf8(&tail[start..]) {
        Err(error) if error.error_len().is_none() => tail.len() - start,
        _ => 0,
    }
}

impl TerminalView {
    /// Bytes from the program: graphics commands are taken out (terminal_graphics.rs), the text between them goes on.
    pub(super) fn feed_slice(&mut self, data: &[u8]) {
        if self.graphics.is_plain(data) {
            return self.feed_text(data);
        }
        let data = self.graphics.admit(data);
        let mut rest = &data[..];
        while let Some(piece) = self.graphics.next(&mut rest) {
            self.on_graphics(piece);
        }
    }

    /// Full-screen clears are carried out here, the rest goes to the parser (`feed_chunk`). What a read or a slice
    /// cuts in two waits for the next one: a character, an erase sequence.
    pub(super) fn feed_text(&mut self, data: &[u8]) {
        self.forget_pictures_on_reset(data);
        // Plain output cannot start an erase sequence, but it can complete one split across reads.
        if self.read_carry.is_empty() && memchr::memchr(0x1b, data).is_none() && partial_character_at_end(data) == 0 {
            return self.feed_chunk(data);
        }
        let mut joined;
        let mut data = data;
        if !self.read_carry.is_empty() {
            joined = std::mem::take(&mut self.read_carry);
            joined.extend_from_slice(data);
            data = &joined;
        }
        let held = partial_erase_at_end(data).max(partial_character_at_end(data));
        if held > 0 {
            self.read_carry = data[data.len() - held..].to_vec();
            data = &data[..data.len() - held];
        }
        let kept;
        let data = if self.allow_clear_history {
            data
        } else {
            kept = without_history_clears(data);
            &kept
        };
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return self.feed_chunk(data);
        }
        let mut rest = data;
        while let Some(at) = find_clear(rest) {
            self.feed_chunk(&rest[..at]);
            self.erase_screen();
            rest = &rest[at + CLEAR_SCREEN.len()..];
        }
        self.feed_chunk(rest);
    }

    /// Every visible row becomes blank (in the current background); the cursor, the history and the modes stay. What pointed
    /// at the rows (a selection, the prompt marks, the messages) goes with them, as it did when the rows moved into the history.
    fn erase_screen(&mut self) {
        let template = self.term.grid().cursor.template.clone();
        let rows = self.term.screen_lines();
        let first_visible = self.term.grid().history_size() as i64 + self.marks.shift;
        self.marks.list.retain(|m| m.prompt < first_visible);
        self.marks.doubt_output_from(first_visible);
        self.marks.steps.forget_from(first_visible);
        self.term.selection = None;
        let grid = self.term.grid_mut();
        for line in 0..rows {
            grid[Line(line as i32)].reset(&template);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn strip_adjacent_history_clears_without_changing_other_escape_sequences() {
        assert_eq!(without_history_clears(b"a\x1b[3J\x1b[3Jb\x1b[2Jc\x1b[3J").as_ref(), b"ab\x1b[2Jc");
        assert!(matches!(without_history_clears(b"\x1b[33mtext\x1b[0m"), std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn finds_the_clear_sequence_anywhere_in_the_data() {
        assert_eq!(find_clear(b"abc\x1b[2Jdef"), Some(3));
        assert_eq!(find_clear(b"\x1b[2J"), Some(0));
        assert_eq!(find_clear(b"\x1b[J\x1b[3J\x1b[1J"), None, "other erase sequences are not a full clear");
        assert_eq!(find_clear(b""), None);
    }

    #[test]
    fn history_clears_are_cut_out_and_nothing_else() {
        assert_eq!(without_history_clears(b"a\x1b[3Jb").as_ref(), b"ab");
        assert_eq!(without_history_clears(b"\x1b[H\x1b[2J\x1b[3J").as_ref(), b"\x1b[H\x1b[2J");
        assert_eq!(without_history_clears(b"\x1b[3J\x1b[3J").as_ref(), b"");
        assert!(matches!(without_history_clears(b"plain \x1b[1m"), std::borrow::Cow::Borrowed(_)));
    }

    #[gpui::test]
    fn a_program_cannot_erase_the_history_unless_the_setting_allows_it(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let rows = term.read_with(cx, |t, _| t.term.screen_lines());
        term.update(cx, |t, _| t.feed("line\r\n".repeat(rows + 20).as_bytes()));
        let kept = term.update(cx, |t, _| {
            t.feed(b"\x1b[3J");
            t.a11y_scroll().1
        });
        assert!(kept >= 20, "the history survived: {kept}");
        term.update(cx, |t, _| t.allow_clear_history = true);
        let erased = term.update(cx, |t, _| {
            t.feed(b"\x1b[3J");
            t.a11y_scroll().1
        });
        assert_eq!(erased, 0, "with the setting on a program may erase it");
    }

    fn setup(cx: &mut TestAppContext) -> (gpui::Entity<TerminalView>, &mut gpui::VisualTestContext) {
        crate::qa_workbench_tests::globals(cx);
        cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx))
    }

    fn frame(n: usize) -> String {
        (1..=n).map(|i| format!("frame {i}")).collect::<Vec<_>>().join("\r\n")
    }

    #[gpui::test]
    fn redrawing_after_a_clear_does_not_fill_the_history_with_old_frames(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let history = term.update(cx, |t, _| {
            t.feed(b"before\r\n");
            for _ in 0..20 {
                t.feed(format!("\x1b[2J\x1b[H{}", frame(5)).as_bytes());
            }
            t.a11y_scroll().1
        });
        assert_eq!(history, 0, "nothing was pushed up: the frames replaced each other");
        let lines = term.read_with(cx, |t, _| t.screen_text());
        assert!(lines.starts_with("frame 1\nframe 2"), "{lines:?}");
        assert!(!lines.contains("before"), "the clear wiped the screen");
    }

    #[gpui::test]
    fn the_cursor_stays_where_it_was_after_a_clear(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        term.update(cx, |t, _| t.feed(b"one\r\ntwo\x1b[2Jx"));
        let lines = term.read_with(cx, |t, _| t.screen_text());
        assert_eq!(lines.lines().nth(1), Some("   x"), "ED 2 does not move the cursor: {lines:?}");
    }

    #[gpui::test]
    fn old_lines_that_already_scrolled_up_stay_in_the_history(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let rows = term.read_with(cx, |t, _| t.term.screen_lines());
        let history = term.update(cx, |t, _| {
            t.feed("old\r\n".repeat(rows + 30).as_bytes());
            let before = t.a11y_scroll().1;
            t.feed(b"\x1b[2J\x1b[Hnew");
            (before, t.a11y_scroll().1)
        });
        assert_eq!(history.0, history.1, "a clear keeps what had scrolled off already");
        assert!(history.0 >= 30);
    }

    #[gpui::test]
    fn a_clear_inside_a_synchronized_update_still_applies_in_order(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        term.update(cx, |t, _| {
            t.feed(b"stale\r\n");
            t.feed(format!("\x1b[?2026h\x1b[2J\x1b[H{}\x1b[?2026l", frame(3)).as_bytes());
        });
        let lines = term.read_with(cx, |t, _| t.screen_text());
        assert!(lines.starts_with("frame 1\nframe 2\nframe 3"), "{lines:?}");
        assert!(!lines.contains("stale"));
    }

    #[test]
    fn an_incomplete_erase_at_the_end_of_a_read_is_held_back() {
        assert_eq!(partial_erase_at_end(b"abc\x1b["), 2);
        assert_eq!(partial_erase_at_end(b"abc\x1b[3"), 3);
        assert_eq!(partial_erase_at_end(b"\x1b[2"), 3);
        assert_eq!(partial_erase_at_end(b"abc\x1b"), 0);
        assert_eq!(partial_erase_at_end(b"\x1b[1"), 0, "another sequence is not ours");
        assert_eq!(partial_erase_at_end(b"abc"), 0);
    }

    #[test]
    fn only_the_start_of_a_character_is_held_back() {
        for (text, held) in [("ç", 1), ("€", 2), ("😀", 3)] {
            let data = format!("a{text}").into_bytes();
            assert_eq!(partial_character_at_end(&data), 0, "{text}");
            (1..=held).for_each(|bytes| assert_eq!(partial_character_at_end(&data[..1 + bytes]), bytes, "{text}"));
        }
        for data in [&b""[..], b"a", b"a\x80\x80", b"\xff", b"\xc3a", b"\xc0", b"\xe2\x28", b"\xed\xa0", b"\xf0\x9f\x98\x80\x80"] {
            assert_eq!(partial_character_at_end(data), 0, "{data:x?}");
        }
    }

    #[gpui::test]
    fn a_character_split_between_reads_loses_nothing_after_it(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let text = "çağı €çü 😀ğ 日本ı";
        for size in 1..text.len() {
            let shown = term.update(cx, |t, _| {
                t.feed(b"\x1b[H\x1b[2J");
                text.as_bytes().chunks(size).for_each(|read| t.feed(read));
                t.screen_text()
            });
            assert_eq!(shown.lines().next().unwrap().replace("日 本 ", "日本"), text, "{size} bytes a read");
        }
    }

    #[gpui::test]
    fn bytes_that_are_no_text_show_as_such_and_hold_nothing_back(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let first = |t: &TerminalView| t.screen_text().lines().next().unwrap().to_string();
        term.update(cx, |t, cx| {
            t.feed(b"a\xff");
            assert_eq!(first(t), "a\u{fffd}", "at once");
            t.feed(b"\xc3");
            t.feed(b"b\xe2\x82");
            assert_eq!(first(t), "a\u{fffd}\u{fffd}b");
            t.on_exit(Some(0), cx);
            assert_eq!(first(t), "a\u{fffd}\u{fffd}b\u{fffd}", "the output ended in the middle of a character");
        });
    }

    /// The parser would carry them out itself: the frame would go into the history, or the history would go.
    #[gpui::test]
    fn a_clear_works_the_same_wherever_a_read_ends(cx: &mut TestAppContext) {
        for clear in [&b"\x1b[2J"[..], b"\x1b[3J"] {
            for split in 1..clear.len() {
                let (term, cx) = setup(cx);
                term.update(cx, |t, _| {
                    t.feed(&b"line\r\n".repeat(100));
                    let history = t.a11y_scroll().1;
                    t.feed(&clear[..split]);
                    t.feed(&clear[split..]);
                    assert_eq!(t.a11y_scroll().1, history, "{clear:?} after {split}");
                    // A lone ESC does not keep what follows it from being shown.
                    t.feed(b"\x1b");
                    t.feed(b"[Hhome");
                    assert!(t.screen_text().starts_with("home"));
                });
            }
        }
    }

    #[gpui::test]
    fn a_clear_in_an_update_forgets_the_marks_of_the_rows_it_erases(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        for clear in ["\x1b[2J", "\x1b[?2026h\x1b[2J\x1b[?2026l"] {
            term.update(cx, |t, _| {
                t.feed(b"\x1b[H\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07file\r\n\x1b]133;D;0\x07");
                assert!(!t.marks.list.is_empty());
                t.feed(clear.as_bytes());
                assert!(t.marks.list.is_empty() && !t.can_step(true), "{clear:?}");
            });
        }
    }

    /// A run that ended in the middle of a character, a sequence or an update leaves nothing for the next one.
    #[gpui::test]
    fn a_new_run_starts_without_the_rest_of_the_last(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        for rest in [&b"\xc3"[..], b"\x1b[2", b"\x1b", b"\x1b[?2026hheld", b"\x1b_Ga=T;AAAA"] {
            term.update(cx, |t, cx| {
                t.append(rest, cx);
                t.reset_output(cx);
                t.append(b"Jnext", cx);
                assert_eq!(t.screen_text().trim_end(), "Jnext", "{rest:?}");
            });
        }
    }

    #[gpui::test]
    fn an_erase_split_between_two_reads_still_counts(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let rows = term.read_with(cx, |t, _| t.term.screen_lines());
        term.update(cx, |t, _| t.feed("line\r\n".repeat(rows + 20).as_bytes()));
        let history = term.update(cx, |t, _| {
            t.feed(b"\x1b[");
            t.feed(b"3J");
            t.a11y_scroll().1
        });
        assert!(history >= 20, "the history clear split in two is still refused: {history}");
        let history = term.update(cx, |t, _| {
            t.feed(b"\x1b[2");
            t.feed(b"Jx");
            t.a11y_scroll().1
        });
        assert!(history >= 20, "and a split screen clear does not push the screen up either: {history}");
        let lines = term.read_with(cx, |t, _| t.screen_text());
        assert!(lines.contains('x') && !lines.contains("line"), "{lines:?}");
    }

    #[gpui::test]
    fn a_synchronized_clear_leaves_the_history_alone(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let history = term.update(cx, |t, _| {
            t.feed(b"stale\r\n");
            for _ in 0..10 {
                t.feed(format!("\x1b[?2026h\x1b[2J\x1b[H{}\x1b[?2026l", frame(5)).as_bytes());
            }
            t.a11y_scroll().1
        });
        assert_eq!(history, 0, "ten synchronized redraws added nothing to the history");
    }

    #[gpui::test]
    fn a_clear_drops_the_selection_and_the_marks_of_the_rows_it_erased(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        term.update_in(cx, |t, window, cx| {
            t.feed(b"\x1b]133;A\x07$ ls\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
            t.select_all(&TermSelectAll, window, cx);
        });
        assert!(term.read_with(cx, |t, _| t.selected_text()).is_some(), "something is selected before the clear");
        assert_eq!(term.read_with(cx, |t, _| t.command_count_for_test()), 1);
        term.update(cx, |t, _| t.feed(b"\x1b[2J"));
        assert_eq!(term.read_with(cx, |t, _| t.command_count_for_test()), 0, "the erased prompt is not marked any more");
        assert_eq!(term.read_with(cx, |t, _| t.selected_text()), None, "nothing stays selected over blank rows");
    }

    #[gpui::test]
    fn erasing_the_history_forgets_the_marks_that_pointed_into_it(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let rows = term.read_with(cx, |t, _| t.term.screen_lines());
        term.update(cx, |t, _| {
            t.feed(b"\x1b]133;A\x07$ ls\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
            t.feed("fill\r\n".repeat(rows + 5).as_bytes());
        });
        assert!(term.read_with(cx, |t, _| t.a11y_scroll().1) > 0 && term.read_with(cx, |t, _| t.command_count_for_test()) == 1);
        // A reset empties the history: lines are numbered from the top of it, so every recorded one would now be wrong.
        term.update(cx, |t, _| t.feed(b"\x1bc"));
        assert_eq!(term.read_with(cx, |t, _| t.command_count_for_test()), 0);
        assert!(term.read_with(cx, |t, _| t.visible_marks_for_test()).is_empty(), "no dot on a row that never held a prompt");
        // New commands are marked again from there.
        term.update(cx, |t, _| t.feed(b"\x1b]133;A\x07$ pwd\r\n\x1b]133;C\x07x\r\n\x1b]133;D;0\x07"));
        assert_eq!(term.read_with(cx, |t, _| t.command_count_for_test()), 1);
    }

    #[gpui::test]
    fn a_selection_of_the_whole_history_is_not_noted_for_every_chunk_of_output(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let rows = term.read_with(cx, |t, _| t.term.screen_lines());
        term.update_in(cx, |t, window, cx| {
            t.feed(b"on screen\r\n");
            t.select_all(&TermSelectAll, window, cx);
        });
        assert!(term.read_with(cx, |t, _| t.keep_selection().is_some()), "what fits a screen is followed across redraws");
        term.update_in(cx, |t, window, cx| {
            t.feed("history\r\n".repeat(rows * 4).as_bytes());
            t.select_all(&TermSelectAll, window, cx);
        });
        assert!(term.read_with(cx, |t, _| t.keep_selection().is_none()), "Select All over the scrollback would copy it per chunk");
    }

    #[gpui::test]
    fn a_marked_link_shows_where_it_really_goes(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        term.update(cx, |t, _| t.feed(b"\x1b]8;;https://evil.example/login\x07your bank\x1b]8;;\x07 plain"));
        let at = |col: usize| alacritty_terminal::index::Point::new(Line(0), alacritty_terminal::index::Column(col));
        assert_eq!(term.read_with(cx, |t, _| t.uri_at(at(2))).as_deref(), Some("https://evil.example/login"), "over the words, not the address");
        assert_eq!(term.read_with(cx, |t, _| t.uri_at(at(15))), None, "plain text has no target to show");
    }

    #[gpui::test]
    fn resetting_an_output_terminal_leaves_no_history_behind(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        let rows = term.read_with(cx, |t, _| t.term.screen_lines());
        term.update(cx, |t, _| t.feed("run one\r\n".repeat(rows + 10).as_bytes()));
        let history = term.update_in(cx, |t, _, cx| {
            t.reset_output(cx);
            t.a11y_scroll().1
        });
        assert_eq!(history, 0, "a new run starts with an empty history");
    }

    #[gpui::test]
    fn the_alternate_screen_is_left_to_the_parser(cx: &mut TestAppContext) {
        let (term, cx) = setup(cx);
        term.update(cx, |t, _| {
            t.feed(b"shell text\r\n\x1b[?1049h\x1b[2J\x1b[Hfull screen app\x1b[?1049l");
        });
        let lines = term.read_with(cx, |t, _| t.screen_text());
        assert!(lines.contains("shell text"), "leaving the alternate screen brings the shell back: {lines:?}");
    }
}
