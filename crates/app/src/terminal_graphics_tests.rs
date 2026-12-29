use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};

use super::*;
use crate::terminal::TerminalView;

/// What the scanner makes of `reads`: the text for the parser, the commands (header text is not kept) and how many were cut.
fn scan<'a>(reads: impl IntoIterator<Item = &'a [u8]>) -> (Vec<u8>, Vec<Command>, usize) {
    scan_with(&mut Scanner::default(), reads)
}

fn scan_with<'a>(scanner: &mut Scanner, reads: impl IntoIterator<Item = &'a [u8]>) -> (Vec<u8>, Vec<Command>, usize) {
    let (mut text, mut commands, mut cut) = (Vec::new(), Vec::new(), 0);
    for read in reads {
        if scanner.is_plain(read) {
            text.extend_from_slice(read);
            continue;
        }
        let read = scanner.admit(read);
        let mut rest = &read[..];
        while let Some(piece) = scanner.next(&mut rest) {
            match piece {
                Piece::Text(t) => text.extend_from_slice(&t),
                Piece::Command(c) => commands.push(c),
                Piece::Cut => cut += 1,
            }
        }
    }
    (text, commands, cut)
}

/// What Claude Code sends for a picture: two chunks, then text with a colour, other sequences around them.
const STREAM: &[u8] =
    b"a\x1b[2J\x1b_Ga=T,U=1,q=2,f=100,i=7,c=4,r=2,m=1;iVBORw0K\x1b\\\x1b_Gm=0;Ggo=\x1b\\\x1b[38;5;7mb\x1b_other\x1b\\\x1b]0;t\x1b\\\x1b\x1b[0mc";

#[test]
fn commands_are_taken_out_whole_wherever_the_reads_are_cut() {
    let whole = scan([STREAM]);
    assert_eq!(whole.0, b"a\x1b[2J\x1b[38;5;7mb\x1b_other\x1b\\\x1b]0;t\x1b\\\x1b\x1b[0mc");
    assert_eq!(whole.1.iter().map(|c| c.payload.as_slice()).collect::<Vec<_>>(), [&b"iVBORw0K"[..], b"Ggo="]);
    let first = &whole.1[0].header;
    assert_eq!((first.action, first.id, first.format, first.cols, first.rows, first.quiet), (b'T', 7, 100, 4, 2, 2));
    assert!(first.placeholders && first.more && first.starts && !first.invalid);
    assert!(!whole.1[1].header.starts && whole.1[1].header.chunk && !whole.1[1].header.more);
    assert_eq!(whole.2, 0);
    for a in 0..=STREAM.len() {
        assert_eq!(scan([&STREAM[..a], &STREAM[a..]]), whole, "cut at {a}");
        for b in a..=STREAM.len() {
            assert_eq!(scan([&STREAM[..a], &STREAM[a..b], &STREAM[b..]]), whole, "cut at {a} and {b}");
        }
    }
    assert_eq!(scan(STREAM.chunks(1)), whole, "byte by byte");
}

#[test]
fn a_command_that_is_given_up_ends_there_and_the_text_goes_on() {
    for stop in [&b"\x18"[..], b"\x1a"] {
        let stream = [b"a\x1b_Gi=1;AAAA", stop, b"b"].concat();
        assert_eq!(scan([&stream[..]]), (b"ab".to_vec(), vec![], 1));
    }
    // Another sequence starts in the middle of it: it is not lost with the command.
    assert_eq!(scan([&b"\x1b_Gi=1;AA\x1b[1mb"[..]]), (b"\x1b[1mb".to_vec(), vec![], 1));
    let (text, commands, cut) = scan([&b"\x1b_Gi=1;AA\x1b_Gi=2;BB\x1b\\b"[..]]);
    assert_eq!((text, commands.len(), commands[0].header.id, cut), (b"b".to_vec(), 1, 2, 1));
}

#[test]
fn an_endless_command_keeps_a_bounded_part_and_still_ends() {
    let mut scanner = Scanner::default();
    scan_with(&mut scanner, [&b"\x1b_Gi=3;"[..]]);
    let block = vec![b'A'; 1024 * 1024];
    for _ in 0..40 {
        scan_with(&mut scanner, [&block[..]]);
        assert!(scanner.payload.len() <= MAX_PAYLOAD);
    }
    let (text, commands, _) = scan_with(&mut scanner, [&b"\x1b\\after"[..]]);
    assert_eq!(text, b"after");
    assert!(commands[0].too_long && commands[0].payload.is_empty());
    assert_eq!(commands[0].header.id, 3, "the answer can still name the picture");

    let mut scanner = Scanner::default();
    scan_with(&mut scanner, [&b"\x1b_G"[..]]);
    for _ in 0..4 {
        scan_with(&mut scanner, [&block[..]]);
        assert!(scanner.header.len() <= MAX_HEADER);
    }
    assert!(scan_with(&mut scanner, [&b";AAAA\x1b\\"[..]]).1[0].too_long);
}

#[test]
fn headers_are_read_leniently_and_nonsense_is_marked() {
    let parse = |text: &str| Header::parse(text.as_bytes());
    assert_eq!(parse(""), Header::default());
    assert_eq!(parse(",,=,a,x=,"), Header { starts: true, invalid: true, ..Header::default() });
    assert_eq!(parse("z=-1,X=3,Y=2,N=1,%=5").invalid, false, "unknown keys and offsets are ignored");
    for bad in ["i=-1", "i=4294967296", "s=1.5", "a=TT", "c=", "P=3", "i=\u{661}"] {
        assert!(parse(bad).invalid, "{bad}");
    }
    assert_eq!(parse("i=4294967295").id, u32::MAX);
}

#[test]
fn after_a_gap_the_rest_of_a_picture_is_dropped_and_nothing_else() {
    let after = |reads: &[&[u8]]| {
        let mut scanner = Scanner::default();
        scanner.note_gap();
        scan_with(&mut scanner, reads.iter().copied())
    };
    let base64 = vec![b'Q'; 100 * 1024];
    let rest = [&base64[..], b"==\x1b\\$ ls"].concat();
    assert_eq!(after(&[&rest]).0, b"$ ls");
    for cut in [1, 700, base64.len(), rest.len() - 5, rest.len() - 4] {
        let shown = after(&[&rest[..cut], &rest[cut..]]).0;
        // A first read too short to tell is shown: it could be a prompt.
        if cut >= MIN_CUT {
            assert_eq!(shown, b"$ ls", "cut at {cut}");
        }
    }
    assert_eq!(after(&[b"=100,m=1;QQQQ\x1b\\ok"]).0, b"ok", "cut in the header");
    let (text, commands, _) = after(&[b"\\\x1b_Gm=0;AAAA\x1b\\ok"]);
    assert_eq!((text, commands.len()), (b"ok".to_vec(), 1), "cut in the end of a chunk");
    // Text is neither dropped nor held back.
    for text in [&b"$"[..], b"total", b"hello world\r\n", b"abc\x1b[0m", b"\x1b[1mx", b"\\path", b"\r\n", b"a\x1b_X\x1b\\"] {
        assert_eq!(after(&[text]).0, text);
    }
    // One long word (`base64 -w0`) comes out whole once it is clear that no picture ends here.
    assert_eq!(after(&[&base64, b"\r\n$ "]).0, [&base64[..], b"\r\n$ "].concat());
    let long = vec![b'Q'; MAX_CUT + 1];
    assert_eq!(after(&[&long]).0, long, "longer than any picture's rest can be");
}

#[test]
fn random_streams_are_read_the_same_in_any_pieces() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    const PARTS: [&[u8]; 14] = [b"\x1b", b"_", b"G", b";", b"\\", b"\x18", b"\x1a", b"a=T,i=1", b"AAAA", b"text", b"\x1b_G", b"\x1b\\", b"[2J", b"\xff\x00"];
    for _ in 0..3000 {
        let stream: Vec<u8> = (0..random(24)).flat_map(|_| PARTS[random(PARTS.len())]).copied().collect();
        let whole = scan([&stream[..]]);
        let mut reads = Vec::new();
        let mut rest = &stream[..];
        while !rest.is_empty() {
            let (read, after) = rest.split_at(1 + random(rest.len()));
            reads.push(read);
            rest = after;
        }
        assert_eq!(scan(reads), whole, "{:?}", stream.escape_ascii().to_string());
    }
}

fn terminal(cx: &mut TestAppContext) -> gpui::Entity<TerminalView> {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "pictures".into(), cx))
}

#[gpui::test]
fn a_picture_inside_a_synchronized_update_does_not_end_it_early(cx: &mut TestAppContext) {
    let term = terminal(cx);
    let shown = term.update(cx, |t, _| {
        t.feed(b"\x1b[?2026hnew frame");
        // The parser would apply the update once it holds 2 MiB.
        t.feed(&[&b"\x1b_Gf=100;"[..], &vec![b'A'; 3 * 1024 * 1024], b"\x1b\\"].concat());
        t.screen_text()
    });
    assert_eq!(shown.trim(), "", "the update is still held back");
    term.update(cx, |t, _| t.feed(b"\x1b[?2026l"));
    assert_eq!(term.read_with(cx, |t, _| t.screen_text().trim().to_string()), "new frame");
}

#[gpui::test]
fn output_lost_inside_a_picture_leaves_no_base64_on_the_screen(cx: &mut TestAppContext) {
    let term = terminal(cx);
    let shown = term.update(cx, |t, _| {
        t.feed(b"before\x1b_Gf=100,m=1;iVBOR");
        t.lose_output_for_test(4096);
        t.feed(b"w0KGgoAAAANSUhEUg==\x1b\\after");
        t.screen_text()
    });
    assert!(shown.starts_with("before\n"), "{shown}");
    assert!(shown.contains("4096 bytes") && shown.trim_end().ends_with("\nafter"), "{shown}");
}
