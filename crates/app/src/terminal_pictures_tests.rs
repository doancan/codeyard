use base64::Engine as _;

use super::super::graphics::{Piece, Scanner};
use super::*;

fn base64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// A PNG of one colour.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut out, data).unwrap();
    out.finish().unwrap()
}

/// Sends `output` and decodes what is to be decoded at once; the answers, without their frame.
fn send(pictures: &mut Pictures, output: &str) -> Vec<String> {
    let mut answers = Vec::new();
    let mut scanner = Scanner::default();
    let mut rest = output.as_bytes();
    while let Some(piece) = scanner.next(&mut rest) {
        if let Piece::Command(command) = piece {
            answers.extend(pictures.apply(command));
        }
        decode_all(pictures);
    }
    answers.iter().map(|a| a.strip_prefix("\x1b_G").and_then(|a| a.strip_suffix("\x1b\\")).expect("a graphics answer").to_string()).collect()
}

fn decode_all(pictures: &mut Pictures) {
    for job in pictures.take_jobs() {
        pictures.decoded(&job, decode::decode(&job.text, job.format, job.compressed));
    }
}

fn command(keys: &str, data: &[u8]) -> String {
    format!("\x1b_G{keys};{}\x1b\\", base64(data))
}

/// What cells of picture `image` with placement `placement` show.
fn show(pictures: &Pictures, image: u32, placement: u32) -> Option<Shown> {
    pictures.shown(&Block { image, at_cursor: false, placement, origin: (0, 0), rows: (0, 1), cols: (0, 1) })
}

fn pictures() -> Pictures {
    let mut pictures = Pictures::new(true);
    pictures.cell = (10., 20.);
    pictures
}

#[test]
fn a_png_in_chunks_is_placed_and_drawn_in_its_box() {
    let mut p = pictures();
    let text = base64(&png(40, 20));
    let (a, b) = text.split_at(text.len() / 8 * 4);
    let answers = send(&mut p, &format!("\x1b_Ga=T,U=1,q=2,f=100,i=7,c=4,r=2,m=1;{a}\x1b\\\x1b_Gm=0;{b}\x1b\\"));
    assert!(answers.is_empty(), "q=2 asks for silence: {answers:?}");
    let shown = show(&p, 7, 0).expect("placed");
    assert!(shown.image.is_some());
    assert_eq!((shown.size, shown.cols, shown.rows, shown.source), ((40, 20), 4, 2, [0, 0, 40, 20]));
    assert_eq!(shown.image.unwrap().as_bytes(0).unwrap()[..4], [30, 20, 10, 255], "BGRA, as GPUI takes it");
    assert_eq!(show(&p, 8, 0), None);
}

#[test]
fn commands_get_the_answers_programs_wait_for() {
    let (good, raw) = (png(3, 2), vec![7; 3 * 2 * 4]);
    let huge = {
        let mut png = png(3, 2);
        png[16..24].copy_from_slice(&[0, 0, 0x75, 0x30, 0, 0, 0x75, 0x30]);
        png
    };
    let cases: Vec<(String, &[&str])> = vec![
        (command("i=1,f=100", &good), &["i=1;OK"]),
        (command("i=1,f=100,q=1", &good), &[]),
        (command("f=100,a=T,U=1", &good), &[]),
        (command("f=100,a=T", &good), &[]),
        (command("i=1,f=100,a=T", &good), &["i=1;OK"]),
        ("\x1b_Ga=T,i=1,f=100,P=2,Q=1;AAAA\x1b\\".into(), &["i=1;EINVAL:Unsupported key or value"]),
        (command("i=1,s=3,v=2", &raw), &["i=1;OK"]),
        (command("i=1,s=2,v=4,f=24", &raw), &["i=1;OK"]),
        (command("i=1,s=3,v=2,o=z", &zlib(&raw)), &["i=1;OK"]),
        (command("i=1,f=100,o=z", &zlib(&good)), &["i=1;OK"]),
        (command("i=1,p=4,a=T,U=1,f=100", &good), &["i=1,p=4;OK"]),
        (command("i=1,s=3,v=3", &raw), &["i=1;EINVAL:Image data has the wrong length"]),
        (command("i=1,s=0,v=2", &raw), &["i=1;EINVAL:Invalid image size"]),
        (command("i=1,s=4294967295,v=4294967295", &raw), &["i=1;EFBIG:Image is too large"]),
        (command("i=1,f=100", &huge), &["i=1;EFBIG:Image is too large"]),
        (command("i=1,f=100,o=z", &zlib(&huge)), &["i=1;EFBIG:Image is too large"]),
        (command("i=1,f=100", &good[..10]), &["i=1;EBADF:Failed to read image data"]),
        (command("i=1,f=100,q=1", b"no picture at all, only a long line of text"), &["i=1;EBADF:Failed to read image data"]),
        ("\x1b_Gi=1,f=100;\x1b\\".into(), &["i=1;EBADF:Failed to read image data"]),
        ("\x1b_Gi=1,s=1,v=1;%%%%\x1b\\".into(), &["i=1;EBADF:Failed to read image data"]),
        (command("i=1,f=99", &good), &["i=1;EINVAL:Unsupported format"]),
        (command("i=1,f=100,o=x", &good), &["i=1;EINVAL:Unsupported format"]),
        // A file is never opened, and the answer does not say whether it is there.
        (command("i=1,f=100,t=f", b"/etc/hosts"), &["i=1;EBADF:Failed to read image file"]),
        (command("i=1,f=100,t=t", b"/tmp/tty-graphics-protocol-none"), &["i=1;EBADF:Failed to read image file"]),
        (command("i=1,f=100,t=s,q=2", b"/shm"), &[]),
        (command("i=31,s=1,v=1,a=q,t=d,f=24", b"AAA"), &["i=31;OK"]),
        (command("i=31,s=1,v=1,a=q,t=d,f=24", b"AAAA"), &["i=31;EINVAL:Image data has the wrong length"]),
        (command("i=31,a=q,t=f", b"/etc/hosts"), &["i=31;EBADF:Failed to read image file"]),
        (command("i=1,a=f", &good), &["i=1;EINVAL:Unsupported action"]),
        ("\x1b_Ga=p,U=1,i=9\x1b\\".into(), &["i=9;ENOENT:Image not found"]),
        ("\x1b_Ga=d,d=i,i=9\x1b\\".into(), &[]),
        ("\x1b_Ga=d,d=z,i=9\x1b\\".into(), &["i=9;EINVAL:Unsupported delete"]),
        ("\x1b_Gi=x;AAAA\x1b\\".into(), &[]),
        // The rest of a picture whose start is gone.
        (command("m=0", &good), &[]),
    ];
    for (sent, answers) in cases {
        let mut p = pictures();
        assert_eq!(send(&mut p, &sent), answers, "{}", sent.escape_debug().take(60).collect::<String>());
        assert_eq!(p.waiting, 0, "nothing is counted as waiting afterwards");
    }
}

#[test]
fn a_query_keeps_nothing() {
    let mut p = pictures();
    send(&mut p, &command("i=31,s=1,v=1,a=q,f=24", b"AAA"));
    assert!(p.is_empty());
}

#[test]
fn a_picture_sent_by_number_is_given_an_id() {
    let mut p = pictures();
    let answers = send(&mut p, &command("I=5,f=100", &png(1, 1)));
    assert_eq!(answers, ["i=2147483648,I=5;OK"]);
    assert_eq!(send(&mut p, &command("I=5,f=100", &png(2, 1))), ["i=2147483649,I=5;OK"]);
    assert_eq!(send(&mut p, "\x1b_Ga=p,U=1,I=5,c=1,r=1\x1b\\"), ["I=5;OK"]);
    assert_eq!(show(&p, OWN_IDS + 1, 0).unwrap().size, (2, 1), "the newest one with the number");
    send(&mut p, "\x1b_Ga=d,d=N,I=5\x1b\\");
    assert_eq!((show(&p, OWN_IDS + 1, 0), p.pictures.len()), (None, 1));
}

#[test]
fn deleting_takes_what_it_names() {
    let mut p = pictures();
    send(&mut p, &command("a=T,U=1,q=2,i=1,p=1,f=100", &png(1, 1)));
    send(&mut p, "\x1b_Ga=p,U=1,q=2,i=1,p=2\x1b\\");
    // Claude Code clears the screen's pictures this way and keeps its placeholders.
    send(&mut p, "\x1b_Ga=d,d=a\x1b\\\x1b_Ga=d\x1b\\\x1b_Ga=d,d=A\x1b\\");
    assert!(show(&p, 1, 1).is_some() && show(&p, 1, 2).is_some());
    send(&mut p, "\x1b_Ga=d,d=I,i=1,p=1\x1b\\");
    assert!(show(&p, 1, 1).is_none() && show(&p, 1, 2).is_some());
    send(&mut p, "\x1b_Ga=d,d=i,i=1\x1b\\");
    assert_eq!((show(&p, 1, 0), p.pictures.len()), (None, 1), "the data stays for another placement");
    assert_eq!(send(&mut p, "\x1b_Ga=p,U=1,i=1\x1b\\"), ["i=1;OK"]);
    send(&mut p, "\x1b_Ga=d,d=I,i=1\x1b\\");
    assert!(p.is_empty() && p.take_released().len() == 1, "the texture goes with it");
}

#[test]
fn a_box_is_worked_out_from_the_picture_when_it_is_not_given() {
    let size = (100, 100);
    let cell = (10., 20.);
    assert_eq!(box_of(0, 0, size, cell), (10, 5));
    assert_eq!(box_of(0, 0, (101, 101), cell), (11, 6));
    assert_eq!(box_of(20, 0, size, cell), (20, 10));
    assert_eq!(box_of(0, 10, size, cell), (20, 10));
    assert_eq!(box_of(3, 4, size, cell), (3, 4));
    assert_eq!(box_of(0, 0, (0, 0), cell), (1, 1));
    assert_eq!(box_of(0, 0, (16_384, 1), cell), (MAX_CELLS, 1));
    assert_eq!(source_in([0, 0, 0, 0], size), [0, 0, 100, 100]);
    assert_eq!(source_in([10, 90, 50, 50], size), [10, 90, 50, 10]);
    assert_eq!(source_in([100, u32::MAX, u32::MAX, 0], size), [0, 0, 100, 100], "outside of the picture");
}

#[test]
fn a_picture_sent_again_replaces_the_old_one_without_a_blank_between() {
    let mut p = pictures();
    send(&mut p, &command("a=T,U=1,q=2,i=1,p=3,f=100", &png(1, 1)));
    let mut scanner = Scanner::default();
    let again = command("a=T,U=1,q=2,i=1,f=100", &png(2, 2));
    let Some(Piece::Command(c)) = scanner.next(&mut again.as_bytes()) else { panic!() };
    p.apply(c);
    assert!(show(&p, 1, 0).unwrap().image.is_some(), "the old one stays until the new one is decoded");
    assert!(show(&p, 1, 3).is_none(), "its placements are gone");
    decode_all(&mut p);
    assert_eq!((show(&p, 1, 0).unwrap().size, p.take_released().len()), ((2, 2), 1));
}

#[test]
fn a_late_result_is_dropped() {
    let mut p = pictures();
    for end in ["\x1b_Ga=d,d=I,i=1\x1b\\", "clear"] {
        let sent = command("a=T,U=1,i=1,f=100", &png(1, 1));
        let Some(Piece::Command(c)) = Scanner::default().next(&mut sent.as_bytes()) else { panic!() };
        p.apply(c);
        let jobs = p.take_jobs();
        if end == "clear" {
            p.clear();
        } else {
            send(&mut p, end);
        }
        let job = &jobs[0];
        assert!(!p.wants(job));
        p.decoded(job, decode::decode(&job.text, job.format, job.compressed));
        assert!(p.is_empty() && p.waiting == 0);
    }
}

#[test]
fn a_cut_transfer_does_not_run_into_the_next_picture() {
    let mut p = pictures();
    send(&mut p, "\x1b_Ga=T,U=1,i=1,f=100,m=1;iVBORw0K\x1b\\");
    assert_eq!(send(&mut p, &command("a=T,U=1,i=2,f=100", &png(1, 1))), ["i=2;OK"]);
    assert!(show(&p, 1, 0).is_none() && show(&p, 2, 0).is_some());
    send(&mut p, "\x1b_Ga=T,U=1,i=1,f=100,m=1;iVBORw0K\x1b\\");
    p.forget_transfer();
    assert!(send(&mut p, "\x1b_Gm=0;Ggo=\x1b\\").is_empty());
    assert!(show(&p, 1, 0).is_none());
}

#[test]
fn a_refused_picture_leaves_an_empty_frame_of_its_size() {
    let mut p = pictures();
    send(&mut p, &command("a=T,U=1,q=2,i=1,c=5,r=3,f=100", b"not a picture, but long enough to be looked at"));
    let shown = show(&p, 1, 0).expect("the frame");
    assert_eq!((shown.image, shown.cols, shown.rows), (None, 5, 3));
}

#[test]
fn nothing_grows_without_end() {
    let mut p = pictures();
    let small = png(1, 1);
    for i in 1..=(MAX_PICTURES as u32 + 50) {
        send(&mut p, &command(&format!("a=T,U=1,q=2,i={i},f=100"), &small));
    }
    assert_eq!(p.pictures.len(), MAX_PICTURES);
    assert!(show(&p, 1, 0).is_none() && show(&p, MAX_PICTURES as u32 + 50, 0).is_some(), "the oldest went");
    for i in 1..=(MAX_PLACEMENTS as u32 + 50) {
        send(&mut p, &format!("\x1b_Ga=p,U=1,q=2,i=300,p={i}\x1b\\"));
    }
    assert!(p.pictures.values().map(|p| p.placements.len()).sum::<usize>() <= MAX_PLACEMENTS);

    // Chunks without an end, and pictures that arrive faster than they are decoded.
    let mut p = pictures();
    let chunk = "A".repeat(4 << 20);
    for i in 0..20 {
        let keys = if i == 0 { "i=1,s=9,v=9,m=1" } else { "m=1" };
        let sent = format!("\x1b_G{keys};{chunk}\x1b\\");
        let Some(Piece::Command(c)) = Scanner::default().next(&mut sent.as_bytes()) else { panic!() };
        p.apply(c);
        assert!(p.transfer.as_ref().unwrap().text.len() <= MAX_PAYLOAD);
    }
    assert_eq!(send(&mut p, "\x1b_Gm=0;\x1b\\"), ["i=1;EFBIG:Image is too large"]);
    for i in 1..40 {
        let sent = format!("\x1b_Gi={i},s=9,v=9;{chunk}\x1b\\");
        let Some(Piece::Command(c)) = Scanner::default().next(&mut sent.as_bytes()) else { panic!() };
        p.apply(c);
        assert!(p.waiting <= MAX_WAITING);
    }
}

#[test]
fn over_the_memory_limit_the_picture_shown_least_recently_becomes_a_frame() {
    let mut p = pictures();
    let raw = zlib(&vec![200; 2560 * 2560 * 4]);
    let each = 2560 * 2560 * 4;
    let fit = MAX_BYTES / each;
    for i in 1..=fit as u32 {
        send(&mut p, &command(&format!("a=T,U=1,q=2,i={i},s=2560,v=2560,o=z"), &raw));
    }
    assert!(show(&p, 1, 0).unwrap().image.is_some());
    send(&mut p, &command("a=T,U=1,q=2,i=99,s=2560,v=2560,o=z", &raw));
    assert!(p.bytes() <= MAX_BYTES);
    assert!(show(&p, 1, 0).unwrap().image.is_some() && show(&p, 99, 0).unwrap().image.is_some());
    assert!(show(&p, 2, 0).unwrap().image.is_none());
    assert_eq!(p.take_released().len(), 1);
}

#[test]
fn large_pictures_are_scaled_down_and_keep_their_shape() {
    let mut p = pictures();
    let raw = zlib(&vec![90; 5120 * 400 * 3]);
    send(&mut p, &command("a=T,U=1,q=2,i=1,s=5120,v=400,f=24,o=z", &raw));
    let shown = show(&p, 1, 0).unwrap();
    assert_eq!(shown.size, (5120, 400), "the size is still the picture's own");
    let kept = shown.image.unwrap().size(0);
    assert_eq!((kept.width.0, kept.height.0), (2560, 200));
}

#[test]
fn small_pictures_are_enlarged_so_that_their_edges_stay_sharp() {
    let mut p = pictures();
    for (id, size, kept) in [(1, (1, 1), (128, 128)), (2, (300, 2), (300, 128)), (3, (130, 128), (130, 128)), (4, (1, 20), (128, 128))] {
        let raw = zlib(&vec![200; (size.0 * size.1 * 3) as usize]);
        send(&mut p, &command(&format!("a=T,U=1,q=2,i={id},s={},v={},f=24,o=z", size.0, size.1), &raw));
        let shown = show(&p, id, 0).unwrap();
        assert_eq!(shown.size, size, "the size is still the picture's own");
        let image = shown.image.unwrap();
        assert_eq!((image.size(0).width.0, image.size(0).height.0), kept);
        assert!(image.as_bytes(0).unwrap().as_chunks::<4>().0.iter().all(|pixel| *pixel == [200, 200, 200, 255]));
    }
}

#[test]
fn a_bomb_stops_at_the_size_it_announced() {
    // 200 MB of zeros in 200 KB.
    let bomb = zlib(&vec![0; 200 << 20]);
    assert!(bomb.len() < 1 << 20);
    let mut p = pictures();
    let tried = |p: &mut Pictures, keys: &str, data: &[u8]| {
        send(p, &format!("{}\x1b_Ga=p,U=1,q=2,i=1\x1b\\", command(keys, data)));
        show(p, 1, 0).expect("a frame").image.is_some()
    };
    assert!(!tried(&mut p, "i=1,s=10,v=10,o=z", &bomb));
    let behind_a_picture = zlib(&[png(1, 1), vec![0; 200 << 20]].concat());
    assert!(!tried(&mut p, "i=1,f=100,o=z", &behind_a_picture));
    // Broken data that only decoding can find is an empty frame too.
    let raw = [7; 3 * 2 * 4];
    assert!(!tried(&mut p, "i=1,s=3,v=1,o=z", &zlib(&raw)));
    assert!(!tried(&mut p, "i=1,s=3,v=2,o=z", &raw));
    let good = png(3, 2);
    assert!(!tried(&mut p, "i=1,f=100", &good[..good.len() / 2]));
    assert!(tried(&mut p, "i=1,f=100", &good));
}

#[test]
fn switched_off_nothing_is_kept_or_answered() {
    let mut p = Pictures::new(false);
    assert!(send(&mut p, &command("i=31,s=1,v=1,a=q,f=24", b"AAA")).is_empty());
    assert!(send(&mut p, &command("a=T,U=1,i=1,f=100", &png(1, 1))).is_empty());
    assert!(p.is_empty());
}

#[test]
fn random_commands_never_panic_and_stay_within_the_limits() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let good = png(5, 4);
    let mut p = pictures();
    for _ in 0..4000 {
        let mut keys = Vec::new();
        for _ in 0..random(8) {
            let key = b"atodqiIpfmsvcrUCxywhz"[random(21)] as char;
            let value = match random(4) {
                0 => ["t", "T", "p", "d", "q", "z", "a", "I", "i", "n"][random(10)].to_string(),
                1 => ["24", "32", "100", "4294967295", "16384", "-1", ""][random(7)].to_string(),
                _ => random(6).to_string(),
            };
            keys.push(format!("{key}={value}"));
        }
        let mut data = good.clone();
        if random(2) == 0 {
            let at = random(data.len());
            data[at] ^= 1 << random(8);
            data.truncate(1 + random(data.len()));
        }
        send(&mut p, &command(&keys.join(","), &data));
        for i in 0..6 {
            if let Some(s) = show(&p, i, 0) {
                assert!((1..=MAX_CELLS).contains(&s.cols) && (1..=MAX_CELLS).contains(&s.rows));
                assert!(s.size == (0, 0) || (s.source[0] + s.source[2] <= s.size.0 && s.source[1] + s.source[3] <= s.size.1));
            }
        }
        assert_eq!(p.waiting, 0);
    }
    assert!(p.pictures.len() <= MAX_PICTURES && p.bytes() <= MAX_BYTES);
}

#[test]
fn a_picture_at_the_cursor_gets_cells_of_its_own_size() {
    let mut p = pictures();
    send(&mut p, &command("a=T,q=2,i=1,f=100", &png(35, 50)));
    assert_eq!(p.take_draw(), Some(Draw { serial: 1, cols: 4, rows: 3, cursor_stays: false }));
    send(&mut p, "\x1b_Ga=p,q=2,i=1,c=2,C=1\x1b\\");
    assert_eq!(p.take_draw(), Some(Draw { serial: 2, cols: 2, rows: 2, cursor_stays: true }));
    send(&mut p, "\x1b_Ga=p,q=2,i=1,p=9,c=1,r=1\x1b\\\x1b_Ga=p,q=2,i=1,p=9,c=5,r=5\x1b\\");
    assert_eq!(p.at_cursor.keys().collect::<HashSet<_>>(), HashSet::from([&1, &2, &4]), "a numbered placement moves");
    p.remove_at_cursor(|_| true, false);
    assert_eq!(p.pictures.len(), 1, "it has a name: it can be placed again");
    send(&mut p, "\x1b_Ga=p,q=2,i=1\x1b\\\x1b_Ga=d,d=I,i=1\x1b\\");
    assert!(p.is_empty() && !p.has_at_cursor());
    send(&mut p, &command("a=T,f=100", &png(1, 1)));
    p.remove_at_cursor(|_| true, false);
    assert!(p.is_empty(), "nobody can ask for one without a name");
}

#[test]
fn every_picture_is_answered_once_and_at_once() {
    let mut p = pictures();
    let scan = |p: &mut Pictures, output: &str| {
        let (mut scanner, mut rest, mut answers) = (Scanner::default(), output.as_bytes(), Vec::new());
        while let Some(piece) = scanner.next(&mut rest) {
            let Piece::Command(command) = piece else { continue };
            answers.extend(p.apply(command));
        }
        answers
    };
    // Nothing is decoded in between: sent again, deleted and shown before that, each still gets its answer.
    let one = command("i=1,f=100", &png(2, 2));
    let answers = scan(&mut p, &format!("{one}{one}\x1b_Ga=p,i=1,c=1\x1b\\\x1b_Ga=d,d=I,i=1\x1b\\"));
    assert_eq!(answers, ["\x1b_Gi=1;OK\x1b\\"; 3]);
    for id in 1..=MAX_PLACEMENTS {
        scan(&mut p, &format!("{}\x1b_Ga=p,U=1,q=2,i=1,p={id}\x1b\\", if id == 1 { &one } else { "" }));
    }
    assert_eq!(scan(&mut p, &command("a=T,U=1,i=2,f=100", &png(2, 2))), ["\x1b_Gi=2;ENOSPC:Too many images\x1b\\"]);
    decode_all(&mut p);
}
