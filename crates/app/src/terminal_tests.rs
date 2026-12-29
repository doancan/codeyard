use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

use super::*;
use crate::ui::text;

#[gpui::test]
fn wrapped_link_opens_from_every_row_and_stops_at_newlines(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "links".into(), cx));
    view.update(cx, |t, _| {
        t.set_size(16, 5);
        let uri = "sandbox:/mnt/data/hesap-hareketleri.html";
        t.feed(format!("  {uri}\r\nnext.rs:2").as_bytes());
        for (row, range) in [(0, 2..16), (1, 0..16), (2, 0..uri.len() + 2 - 32)] {
            assert_eq!(t.link_text_under(t.cell_center(row, 4)).as_deref(), Some(uri));
            let hit = t.link_under(t.cell_center(row, 4));
            assert_eq!(hit, Some((row, range, crate::links::parse(uri).unwrap())));
        }
        assert_eq!(t.link_under(t.cell_center(3, 2)).unwrap().2, crate::links::parse("next.rs:2").unwrap());
    });
}

/// Real VT queries must reach the PTY response path. This is how a TUI discovers light mode;
/// testing the palette alone would miss a dropped ColorRequest event.
#[gpui::test]
fn terminal_reports_its_active_theme_to_programs(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "colour probe".into(), cx));
    for theme in theme::themes::builtin() {
        cx.update(|cx| cx.set_global(crate::ui::ActiveTheme(theme.palette)));
        view.update(cx, |t, cx| {
            t.starting = true;
            t.pending_input.clear();
            t.feed(b"\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07\x1b]4;2;?\x07");
            t.drain_events(cx);
            let replies = String::from_utf8(t.pending_input.clone()).unwrap();
            let rgb = |c: u32| format!("rgb:{:04x}/{:04x}/{:04x}", ((c >> 16) & 255) * 257, ((c >> 8) & 255) * 257, (c & 255) * 257);
            for (osc, color) in [("10", theme.palette.text), ("11", theme.palette.bg), ("12", theme.palette.accent)] {
                assert!(replies.contains(&format!("]{osc};{}", rgb(color))), "{}: {osc} reply missing in {replies:?}", theme.id);
            }
            assert!(replies.contains("]4;2;rgb:"), "{}: indexed palette reply missing", theme.id);
        });
    }
    view.update(cx, |t, cx| {
        t.pending_input.clear();
        t.feed(b"\x1b]11;#123456\x07\x1b]11;?\x07");
        t.drain_events(cx);
        assert!(String::from_utf8_lossy(&t.pending_input).contains("]11;rgb:1212/3434/5656"), "program background overrides are reported");
    });
}

/// Pale true colour, xterm greys and ANSI faint text must remain readable in every theme,
/// even when a selection or search match replaces the original background.
#[test]
fn terminal_text_has_aa_contrast_in_every_theme() {
    let overrides = alacritty_terminal::term::color::Colors::default();
    for theme in theme::themes::builtin() {
        let p = theme.palette;
        for bg in [p.bg, p.selection, mix(p.bg, p.warning, 0.45), 0x424242, 0xffffff, 0x000000] {
            for fg in (0..=255).map(|i| resolve(&p, Color::Indexed(i), &overrides)).chain([0xcba6f7, 0xa6e3a1, 0x808080, p.text, p.text_muted]) {
                for dim in [false, true] {
                    let fixed = colors::readable(fg, bg, dim);
                    if fg == bg {
                        assert_eq!(fixed, fg, "deliberately hidden pairs stay hidden");
                    } else {
                        assert!(theme::themes::contrast(fixed, bg) >= 4.5, "{}: {fg:06x} on {bg:06x}, dim={dim} became {fixed:06x}", theme.id);
                    }
                }
            }
        }
    }
    assert_eq!(colors::readable(0x202630, 0xfdfdfe, false), 0x202630, "readable true colours are unchanged");
}

/// The six ANSI colours stay apart in every theme. Blue, magenta and cyan once came straight from syntax roles, so Dracula's
/// blue was its green, GitHub's magenta its red and Solarized's magenta its green.
#[test]
fn the_six_ansi_colours_are_distinct_in_every_theme() {
    let overrides = alacritty_terminal::term::color::Colors::default();
    let six = [NamedColor::Red, NamedColor::Green, NamedColor::Yellow, NamedColor::Blue, NamedColor::Magenta, NamedColor::Cyan];
    for theme in theme::themes::builtin() {
        let c: Vec<u32> = six.iter().map(|n| resolve(&theme.palette, Color::Named(*n), &overrides)).collect();
        for i in 0..c.len() {
            for j in i + 1..c.len() {
                assert!(!colors::alike(c[i], c[j]), "{}: {:?} {:06x} and {:?} {:06x} look the same", theme.id, six[i], c[i], six[j], c[j]);
            }
        }
        assert_eq!(c[0], theme.palette.danger, "{}: red stays the danger colour", theme.id);
    }
    // A theme whose syntax roles already have the right hues keeps them.
    let p = theme::DARK;
    let named = |n| resolve(&p, Color::Named(n), &overrides);
    assert_eq!((named(NamedColor::Blue), named(NamedColor::Magenta), named(NamedColor::Cyan)), (p.syntax_function, p.syntax_keyword, p.syntax_type));
}

#[test]
fn the_terminal_font_size_setting_sets_the_cell_size() {
    let (_, base) = metrics(text::CODE.0, LINE_HEIGHT);
    assert_eq!(base, (text::CODE.0 * LINE_HEIGHT).round(), "rows are 1.2 × the font size by default");
    let (size, line) = metrics(20., LINE_HEIGHT);
    assert_eq!((size, line), (20., 24.));
    assert!(line > base && line.fract() == 0., "a bigger font gets taller, whole-pixel rows: {line}");
    assert_eq!(metrics(2., LINE_HEIGHT).0, 6., "absurd sizes are clamped");
    assert_eq!(metrics(500., LINE_HEIGHT).0, 48.);
    assert_eq!(metrics(13., 1.5).1, 20., "terminal.lineHeight widens the rows");
    assert_eq!(metrics(13., 0.2).1, 13., "never shorter than the font");
    assert_eq!(metrics(13., f32::NAN).1, 16., "a broken value falls back to the default");
}

#[test]
fn a_terminal_that_cannot_keep_up_drops_output_instead_of_growing_without_bound() {
    let b = OutputBacklog::default();
    assert!(b.admit(MAX_BACKLOG - 10));
    assert!(b.admit(10), "exactly at the limit is fine");
    assert!(!b.admit(1), "over the limit is dropped");
    assert!(!b.admit(1_000_000));
    assert!(b.take_dropped(), "the user is told once");
    assert!(!b.take_dropped());
    // After the UI catches up, output flows again.
    b.consumed(MAX_BACKLOG);
    assert!(b.admit(4096));
}

/// Fault injection, slow consumer, through the real gate: 256 MB of output arrives while the UI reads nothing. At most
/// `MAX_BACKLOG` bytes are held, the UI is told output was dropped, and the exit event still arrives after the output.
#[test]
fn a_flood_behind_a_stalled_terminal_is_capped_and_the_exit_is_kept() {
    let (tx, rx) = std::sync::mpsc::channel::<PtyEvent>();
    let backlog = Arc::new(OutputBacklog::default());
    let gate = backlog.clone();
    let mut out = crate::ui::bridge_with(rx, move |ev| match ev {
        PtyEvent::Output(d) => gate.admit(d.len()),
        PtyEvent::Exit(_) => true,
    });
    let chunk = vec![b'y'; 64 * 1024];
    for _ in 0..4096 {
        tx.send(PtyEvent::Output(chunk.clone())).unwrap();
    }
    tx.send(PtyEvent::Exit(Some(0))).unwrap();
    drop(tx);
    // The UI reads nothing until the gate has started refusing output (it must, 256 MB > 32 MB).
    let start = std::time::Instant::now();
    while !backlog.dropped.load(std::sync::atomic::Ordering::Relaxed) && start.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(backlog.dropped.load(std::sync::atomic::Ordering::Relaxed), "the gate never refused anything");
    let peak = backlog.pending.load(std::sync::atomic::Ordering::Relaxed);
    assert!(peak <= MAX_BACKLOG, "{peak} bytes were held while the UI stalled");
    let (mut held, mut exit) = (0usize, None);
    while exit.is_none() && start.elapsed() < std::time::Duration::from_secs(30) {
        match out.try_recv() {
            Ok(PtyEvent::Output(d)) => {
                held += d.len();
                backlog.consumed(d.len());
            }
            Ok(PtyEvent::Exit(code)) => exit = Some(code),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(2)),
        }
    }
    assert_eq!(exit, Some(Some(0)), "the exit event is never dropped");
    assert!(held >= MAX_BACKLOG - chunk.len(), "output up to the cap is delivered ({held})");
    assert!(backlog.take_dropped(), "the user is told");
}

#[test]
fn osc_52_reaches_the_clipboard_only_when_allowed() {
    let events = Listener::default();
    let mut term = Term::new(Config::default(), &TermSize { cols: 80, rows: 24 }, events.clone());
    let mut parser = Processor::<output::HoldsNothing>::default();
    parser.advance(&mut term, b"\x1b]52;c;Zm9v\x07");
    let queued = std::mem::take(&mut *events.0.borrow_mut());
    assert!(queued.iter().any(|e| matches!(e, TermEvent::ClipboardStore(..))), "the terminal reports the store request");
    let texts = |allowed| queued.iter().cloned().filter_map(|e| clipboard_text(e, allowed)).collect::<Vec<_>>();
    assert!(texts(false).is_empty(), "refused: nothing is written");
    assert_eq!(texts(true), ["foo"]);
}

#[test]
fn bridge_with_discards_what_the_gate_refuses() {
    let (tx, rx) = std::sync::mpsc::channel::<u32>();
    let mut out = crate::ui::bridge_with(rx, |n| n % 2 == 0);
    for i in 0..6 {
        tx.send(i).unwrap();
    }
    drop(tx);
    let got: Vec<u32> = futures::executor::block_on(async {
        use futures::StreamExt;
        out.by_ref().collect().await
    });
    assert_eq!(got, [0, 2, 4]);
}
use gpui::Keystroke;

fn bytes(k: &str, mode: TermMode) -> Option<Vec<u8>> {
    key_to_bytes(&Keystroke::parse(k).unwrap(), mode)
}

fn mac(k: &str, mode: TermMode) -> Option<&'static [u8]> {
    macos_line_editing(&Keystroke::parse(k).unwrap(), mode)
}

#[test]
fn macos_line_editing_keys_are_readline_keys() {
    let m = TermMode::empty();
    assert_eq!(mac("cmd-left", m), Some(&b"\x01"[..]), "start of line");
    assert_eq!(mac("cmd-right", m), Some(&b"\x05"[..]), "end of line");
    assert_eq!(mac("alt-left", m), Some(&b"\x1bb"[..]), "word left");
    assert_eq!(mac("alt-right", m), Some(&b"\x1bf"[..]), "word right");
    assert_eq!(mac("cmd-backspace", m), Some(&b"\x15"[..]), "delete to line start");
    assert_eq!(mac("cmd-delete", m), Some(&b"\x0b"[..]), "delete to line end");
    assert_eq!(mac("alt-delete", m), Some(&b"\x1bd"[..]), "delete word right");
    // Selections and other combinations keep their xterm meaning; ⌘C / ⌘V stay with the app.
    for k in ["shift-cmd-left", "alt-shift-left", "ctrl-left", "cmd-c", "cmd-up"] {
        assert_eq!(mac(k, m), None, "{k}");
    }
    // vim, less: Home / End (Ctrl+A would increment a number in vim); the word keys stay plain xterm keys.
    assert_eq!(mac("cmd-left", TermMode::ALT_SCREEN), Some(&b"\x1b[H"[..]));
    assert_eq!(mac("cmd-right", TermMode::ALT_SCREEN), Some(&b"\x1b[F"[..]));
    assert_eq!(mac("cmd-left", TermMode::ALT_SCREEN | TermMode::APP_CURSOR), Some(&b"\x1bOH"[..]));
    assert_eq!(mac("cmd-backspace", TermMode::ALT_SCREEN), None);
    assert_eq!(mac("alt-left", TermMode::ALT_SCREEN), None);
}

#[test]
fn keys_map_to_xterm_sequences() {
    let m = TermMode::empty();
    assert_eq!(bytes("enter", m).unwrap(), b"\r");
    assert_eq!(bytes("ctrl-c", m).unwrap(), [3]);
    assert_eq!(bytes("up", m).unwrap(), b"\x1b[A");
    assert_eq!(bytes("up", TermMode::APP_CURSOR).unwrap(), b"\x1bOA", "vim/less uygulama modu");
    assert_eq!(bytes("shift-right", m).unwrap(), b"\x1b[1;2C");
    assert_eq!(bytes("ctrl-delete", m).unwrap(), b"\x1b[3;5~");
    assert_eq!(bytes("alt-backspace", m).unwrap(), b"\x1b\x7f");
    assert!(bytes("cmd-v", m).is_none(), "⌘ keys are left to the app");
}

#[test]
fn alt_letters_are_the_meta_key_unless_alt_composed_another_character() {
    let m = TermMode::empty();
    // readline, emacs, vim: Alt+f, Alt+b, Alt+d.
    for (k, want) in [("alt-f", b"\x1bf".as_slice()), ("alt-b", b"\x1bb"), ("alt-d", b"\x1bd"), ("alt-shift-f", b"\x1bF")] {
        let mut key = Keystroke::parse(k).unwrap();
        key.key_char = Some(if k.contains("shift") { want[1..].to_ascii_uppercase() } else { want[1..].to_vec() }.iter().map(|b| *b as char).collect());
        assert_eq!(key_to_bytes(&key, m).unwrap(), want, "{k}");
    }
    // ⌥ on macOS composed another character: it is typed as it is.
    let mut key = Keystroke::parse("alt-f").unwrap();
    key.key_char = Some("ƒ".into());
    assert_eq!(key_to_bytes(&key, m).unwrap(), "ƒ".as_bytes());
}

#[test]
fn space_keys_are_sent_to_the_terminal() {
    let m = TermMode::empty();
    assert_eq!(bytes("space", m), Some(b" ".to_vec()));
    assert_eq!(bytes("shift-space", m), Some(b" ".to_vec()));
    assert_eq!(bytes("ctrl-space", m), Some(vec![0]));
}

#[test]
fn windows_turkish_characters_are_sent_as_utf8() {
    for ch in ['ı', 'İ', 'ş', 'ğ', 'ü', 'ö', 'ç', '@', '{', '}', '[', ']', '\\', '|', '€'] {
        // GPUI resolves AltGr to a text character before dispatching the key.
        let mut key = Keystroke::parse("a").unwrap();
        key.key_char = Some(ch.to_string());
        assert_eq!(key_to_bytes(&key, TermMode::empty()).unwrap(), ch.to_string().as_bytes());
    }
}

#[test]
fn ansi_cube_and_grayscale() {
    let p = theme::DARK;
    let o = alacritty_terminal::term::color::Colors::default();
    assert_eq!(resolve(&p, Color::Indexed(196), &o), 0xff0000);
    assert_eq!(resolve(&p, Color::Indexed(232), &o), 0x080808);
    assert_eq!(resolve(&p, Color::Spec(Rgb { r: 1, g: 2, b: 3 }), &o), 0x010203);
    assert_eq!(resolve(&p, Color::Named(NamedColor::Red), &o), p.danger);
}

/// What a program like Claude Code sends: many redraws of a screen of long, multi-coloured, wrapping lines.
fn tui_stream(frames: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for frame in 0..frames {
        out.extend_from_slice(b"\x1b[40A");
        for row in 0..40 {
            out.extend_from_slice(b"\x1b[2K");
            for word in 0..60 {
                let color = 31 + (word + row + frame) % 7;
                out.extend_from_slice(format!("\x1b[{color}mword{word:02}\x1b[0m ").as_bytes());
            }
            out.extend_from_slice(b"\r\n");
        }
    }
    out
}

/// Feeding a long TUI stream in one piece gives the screen that the chunks the pty delivers it in give (the pump batches
/// the chunks of one turn). How long parsing takes depends on the machine, so no duration is asserted.
#[gpui::test]
fn feeding_a_tui_stream_in_one_piece_or_in_chunks_gives_the_same_screen(cx: &mut gpui::TestAppContext) {
    let data = tui_stream(300);
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let make = |cx: &mut gpui::TestAppContext| {
        let view = cx.new(|cx| TerminalView::output_only(std::sync::Arc::new(host::local()), "bench".into(), cx));
        view.update(cx, |t, _| t.set_size(200, 50));
        view
    };
    let chunked = make(cx);
    chunked.update(cx, |t, _| data.chunks(16 * 1024).for_each(|c| t.feed(c)));
    let whole = make(cx);
    whole.update(cx, |t, _| t.feed(&data));
    let (a, b) = (chunked.read_with(cx, |t, _| t.scrollback_text()), whole.read_with(cx, |t, _| t.scrollback_text()));
    assert!(a == b, "the pump feeds a turn's chunks as one piece: the screen must come out the same");
}

/// A program that animates its title (a spinner) must not make the window rebuild for every frame: the first change is told
/// at once, the ones after it are gathered, and only the last title is kept.
#[gpui::test]
fn an_animated_title_tells_the_window_at_most_every_quarter_second(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(std::sync::Arc::new(host::local()), "t".into(), cx));
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = told.clone();
    let _sub = cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &TerminalEvent, _| {
            if matches!(event, TerminalEvent::TitleChanged) {
                counter.set(counter.get() + 1)
            }
        })
    });
    view.update(cx, |t, cx| {
        for frame in "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".chars().cycle().take(100) {
            t.set_title(format!("{frame} working").into(), cx);
        }
        t.set_title("working".into(), cx);
        t.set_title("working".into(), cx);
    });
    assert_eq!(told.get(), 1, "one telling, not one per frame");
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(told.get(), 2, "the changes since are told once the pause is over");
    assert_eq!(view.read_with(cx, |t, _| t.title.to_string()), "working");
    view.update(cx, |t, cx| t.set_title("working".into(), cx));
    assert_eq!(told.get(), 2, "the same title is not news");
}

/// What the late end of an update applies can push the view past the history like any other output, and drawing that panics.
#[gpui::test]
fn an_update_applied_after_its_time_limit_keeps_the_view_in_the_history(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(std::sync::Arc::new(host::local()), "t".into(), cx));
    view.update(cx, |t, _| {
        let rows = t.term.screen_lines();
        t.feed("x\r\n".repeat(rows + 5).as_bytes());
        t.term.scroll_display(Scroll::Delta(2));
        t.feed(format!("\x1b[?2026h\x1b[2;{rows}r\x1b[{rows};1H{}", "\n".repeat(200)).as_bytes());
        t.end_late_update(std::time::Instant::now() + std::time::Duration::from_millis(200));
        t.feed(b"");
        let grid = t.term.grid();
        assert!(grid.display_offset() <= grid.history_size(), "{} of {}", grid.display_offset(), grid.history_size());
        assert_eq!(t.term.renderable_content().display_iter.count(), rows * t.term.columns());
    });
}

/// A program that begins a synchronized update and never ends it must not freeze the screen: after the time limit what it drew
/// is applied, and until then it is held back.
#[gpui::test]
fn a_synchronized_update_that_never_ends_is_shown_after_its_time_limit(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(std::sync::Arc::new(host::local()), "t".into(), cx));
    view.update(cx, |t, _| {
        t.feed(b"\x1b[?2026hdrawn in a frame");
        assert!(!t.screen_text().contains("drawn in a frame"), "held back while the update is open");
        let left = t.updates.left(std::time::Instant::now()).expect("an update is pending");
        assert!(left <= std::time::Duration::from_millis(150), "{left:?}");
    });
    view.update(cx, |t, _| {
        let later = std::time::Instant::now() + std::time::Duration::from_millis(200);
        t.end_late_update(later);
        t.feed(b"");
        assert_eq!(t.updates.left(later), None, "nothing pending once it is applied");
        assert!(t.screen_text().contains("drawn in a frame"));
    });
}

#[test]
fn clipboard_writes_follow_the_setting_and_the_copy_gesture() {
    use super::mouse::clipboard_write_allowed;
    let now = std::time::Instant::now();
    let just = Some(now);
    let stale = now.checked_sub(std::time::Duration::from_secs(6));
    assert!(clipboard_write_allowed("copy", just, now));
    assert!(!clipboard_write_allowed("copy", stale, now), "a copy long ago does not open the clipboard");
    assert!(!clipboard_write_allowed("copy", None, now));
    assert!(clipboard_write_allowed("always", None, now));
    assert!(!clipboard_write_allowed("off", just, now));
    assert_eq!(crate::settings::Settings::default().terminal_allow_clipboard_write, "copy");
}

/// The prompt state is `Unknown` until a prompt is seen (an end or a start without one says nothing), then follows A and C,
/// and a clear that empties the marks keeps it.
#[gpui::test]
fn the_prompt_state_follows_shell_integration(cx: &mut gpui::TestAppContext) {
    use marks::PromptState;
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "prompt".into(), cx));
    view.update(cx, |t, cx| {
        assert_eq!(t.prompt_state(), PromptState::Unknown);
        t.feed(b"\x1b]133;C\x07\x1b]133;D;0\x07");
        assert_eq!(t.prompt_state(), PromptState::Unknown, "no prompt seen yet");
        t.feed(b"\x1b]133;A\x07$ ");
        assert_eq!(t.prompt_state(), PromptState::AtPrompt);
        t.feed(b"ls\r\n\x1b]133;C\x07");
        assert_eq!(t.prompt_state(), PromptState::Running);
        t.feed(b"\x1b]133;D;0\x07");
        assert_eq!(t.prompt_state(), PromptState::Running, "until the next prompt");
        t.feed(b"\x1b]133;A\x07$ ");
        t.clear_all(cx);
        assert_eq!(t.prompt_state(), PromptState::AtPrompt, "a clear keeps it");
    });
}

// A terminal that records writes on its normal pre-attachment path without starting a shell.
impl TerminalView {
    pub(crate) fn input_probe(cx: &mut Context<Self>) -> Self {
        let mut term = Self::output_only(Arc::new(host::local()), "input probe".into(), cx);
        term.starting = true;
        term
    }

    pub(crate) fn recorded_input(&self) -> &[u8] {
        &self.pending_input
    }
}

// ---- The command as typed (OSC 133;B to 133;C), from real shell output ----

/// A terminal of `cols` columns fed `chunks` one read at a time.
fn typed_terminal(cx: &mut gpui::TestAppContext, cols: usize, chunks: &[&[u8]]) -> Entity<TerminalView> {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "typed".into(), cx));
    view.update(cx, |t, _| {
        t.set_size(cols, 24);
        for chunk in chunks {
            t.feed(chunk);
        }
    });
    view
}

fn last_command(view: &Entity<TerminalView>, cx: &mut gpui::TestAppContext) -> Option<String> {
    view.read_with(cx, |t, _| t.last_command_for_test())
}

/// zsh 5.9 with `RPROMPT='[R]'` at 40 columns: the prompt wraps, the right prompt is on the input row, and Enter comes
/// after a left arrow.
const ZSH_RPROMPT: [&[u8]; 4] = [
    b"\x1b]133;A\x07\r\x1b[0m\x1b[27m\x1b[24m\x1b[J/home/dev/projects/codeyard-example/src/terminals \x1b[K\x1b[26C[R]\x1b[29D\x1b]133;B\x07\x1b[?2004h",
    b"e\x08echo hi",
    b"\x08",
    b"\x1b[?2004l\r\r\n\x1b]133;C\x07hi\r\n\x1b]133;D;0\x07",
];

#[gpui::test]
fn the_command_is_read_from_the_prompt_end_without_the_right_prompt(cx: &mut gpui::TestAppContext) {
    let view = typed_terminal(cx, 40, &ZSH_RPROMPT);
    assert_eq!(last_command(&view, cx).as_deref(), Some("echo hi"));
    // The echo of the last keys and the Enter in one read: the cursor passed the end of the command on the way.
    let view = typed_terminal(cx, 40, &[&ZSH_RPROMPT.concat()]);
    assert_eq!(last_command(&view, cx).as_deref(), Some("echo hi"), "in one read");
    let (entries, failure) = view.update(cx, |t, _| (t.take_recorded_for_test(), t.take_failure_for_test()));
    assert_eq!(entries, [crate::terminal_history::Entry::Command("echo hi".into())]);
    assert_eq!(failure, None, "it succeeded");
}

/// zsh at 30 columns: a command with Turkish letters wraps (zsh rewrites the row start with `\r`), then one starting with a
/// space, which is kept out.
#[gpui::test]
fn a_wrapped_unicode_command_is_read_whole_and_a_leading_space_keeps_one_out(cx: &mut gpui::TestAppContext) {
    let prompt: &[u8] = b"\x1b]133;A\x07\r\x1b[0m\x1b[27m\x1b[24m\x1b[J% \x1b[K\x1b[24C[R]\x1b[27D\x1b]133;B\x07\x1b[?2004h";
    let chunks: [&[u8]; 3] = [
        prompt,
        "e\x08echo ğüşİ-0123456789-012\x1b[K3456 \r\x1b[K7\r789-end".as_bytes(),
        "\x1b[?2004l\r\r\n\x1b]133;C\x07ğüşİ-0123456789-0123456789-end\r\n\x1b]133;D;0\x07".as_bytes(),
    ];
    let view = typed_terminal(cx, 30, &chunks);
    assert_eq!(last_command(&view, cx).as_deref(), Some("echo ğüşİ-0123456789-0123456789-end"));
    view.update(cx, |t, _| {
        t.feed(prompt);
        t.feed(b"\x1b[?2004h \x08 echo secret");
        t.feed(b"\x1b[?2004l\r\r\n\x1b]133;C\x07secret\r\n\x1b]133;D;0\x07");
        assert_eq!(t.last_command_for_test(), None, "a command starting with a space is not recorded");
        let entries = t.take_recorded_for_test();
        assert_eq!(entries, [crate::terminal_history::Entry::Command("echo ğüşİ-0123456789-0123456789-end".into())]);
    });
}

/// bash 5.2 (its prompt ends with the zero-width 133;B, PS0 sends 133;C) at 30 columns: a wrapped command, then a failure.
#[gpui::test]
fn bash_marks_wrapped_commands_and_failures(cx: &mut gpui::TestAppContext) {
    let prompt: &[u8] = b"\x1b]133;D;0\x07\x1b]7;file://f7a6258de39c/\x07\x1b]133;A\x07\x1b[?2004hf7a6258de39c:/# \x1b]133;B\x07";
    let view = typed_terminal(
        cx,
        30,
        &[prompt, "echo ğüşİ-0123456789-0123456789-end".as_bytes(), "\r\n\x1b[?2004l\r\x01\x1b]133;C\x07\x02ğüşİ-0123456789-0123456789-end\r\n".as_bytes()],
    );
    assert_eq!(last_command(&view, cx).as_deref(), Some("echo ğüşİ-0123456789-0123456789-end"));
    view.update(cx, |t, _| {
        t.feed(prompt);
        t.feed(b"false");
        t.feed(b"\r\n\x1b[?2004l\r\x01\x1b]133;C\x07\x02\x1b]133;D;1\x07");
        let (entries, failure) = (t.take_recorded_for_test(), t.take_failure_for_test());
        assert_eq!(entries.last(), Some(&crate::terminal_history::Entry::Command("false".into())));
        assert!(entries.contains(&crate::terminal_history::Entry::Dir("/".into())), "the folder from OSC 7: {entries:?}");
        assert_eq!(failure, Some(crate::terminal_fixes::Failure { command: "false".into(), code: 1, tail: String::new() }));
    });
}

/// An older remote agent's scripts send no 133;B: no command is recorded rather than a guess from the row.
#[gpui::test]
fn without_a_prompt_end_no_command_is_recorded(cx: &mut gpui::TestAppContext) {
    let view = typed_terminal(cx, 80, &[b"\x1b]133;A\x07$ ", b"ls -la", b"\r\n\x1b]133;C\x07total 0\r\n\x1b]133;D;2\x07"]);
    view.update(cx, |t, _| {
        assert_eq!(t.command_count_for_test(), 1, "the command still has its mark");
        assert_eq!(t.last_command_for_test(), None);
        assert_eq!((t.take_recorded_for_test(), t.take_failure_for_test()), (Vec::new(), None), "no history entry and no quick fix without the text");
    });
}

/// zsh's continuation prompt sends 133;B again: the lines cannot be told apart from the prompts, so nothing is recorded.
#[gpui::test]
fn a_command_over_continuation_lines_is_not_recorded(cx: &mut gpui::TestAppContext) {
    let view = typed_terminal(
        cx,
        40,
        &[
            b"\x1b]133;A\x07\r\x1b[J% \x1b]133;B\x07\x1b[?2004h",
            b"f\x08for i in 1\x1b[?2004l\r\r\n\r\x1b[0m\x1b[27m\x1b[24m\x1b[Jfor> \x1b[K\x1b]133;B\x07\x1b[?2004h",
            b"d\x08do echo x\x1b[?2004l\r\r\n\r\x1b[Jfor> \x1b[K\x1b]133;B\x07\x1b[?2004h",
            b"d\x08done\x1b[?2004l\r\r\n\x1b]133;C\x07x\r\n\x1b]133;D;0\x07",
        ],
    );
    assert_eq!(view.read_with(cx, |t, _| t.command_count_for_test()), 1);
    assert_eq!(last_command(&view, cx), None);
}

/// The cells stop holding what was typed when the screen is cleared or the terminal resized before the command starts.
#[gpui::test]
fn a_clear_or_resize_while_typing_drops_the_command(cx: &mut gpui::TestAppContext) {
    let prompt: &[u8] = b"\x1b]133;A\x07$ \x1b]133;B\x07";
    // Ctrl+L in zsh: the screen is cleared and the prompt drawn again at the top, without a new 133;B.
    let view = typed_terminal(cx, 40, &[b"x\r\ny\r\n", prompt, b"ls", b"\x1b[H\x1b[2J$ ls", b"\r\n\x1b]133;C\x07"]);
    assert_eq!(last_command(&view, cx), None, "cleared");
    let view = typed_terminal(cx, 40, &[prompt, b"ls"]);
    view.update(cx, |t, _| {
        t.set_size(50, 24);
        t.feed(b"\r\n\x1b]133;C\x07");
        assert_eq!(t.last_command_for_test(), None, "resized");
    });
    let view = typed_terminal(cx, 40, &[prompt, b"git status", b"\r\n\x1b]133;C\x07"]);
    assert_eq!(last_command(&view, cx).as_deref(), Some("git status"), "otherwise it is read");
}

/// A failed command hands over at most the last 8 KB of its output, cut on a character boundary, wrapped rows joined.
#[gpui::test]
fn a_failure_reports_the_end_of_its_output(cx: &mut gpui::TestAppContext) {
    let view = typed_terminal(cx, 40, &[b"\x1b]133;A\x07$ \x1b]133;B\x07", b"cargo biuld", b"\r\n\x1b]133;C\x07"]);
    view.update(cx, |t, _| {
        for i in 0..400 {
            t.feed(format!("satır {i} ğüşİ çok uzun bir çıktı satırı burada\r\n").as_bytes());
        }
        t.feed(b"error: no such command: `biuld`\r\n\r\n\tDid you mean `build`?\r\n\x1b]133;D;101\x07\x1b]133;A\x07$ ");
        let failure = t.take_failure_for_test().expect("a failure");
        assert!(failure.tail.len() <= quick_fixes::MAX_TAIL, "{}", failure.tail.len());
        assert!(failure.tail.ends_with("Did you mean `build`?"), "{:?}", &failure.tail[failure.tail.len() - 40..]);
        assert!(failure.tail.contains("satır 399 ğüşİ çok uzun bir çıktı satırı burada"), "a wrapped row is one line");
        assert_eq!((failure.command.as_str(), failure.code), ("cargo biuld", 101));
    });
}

/// The light bulb belongs to the newest command: fixes that arrive after another command started are dropped, and the next
/// command takes them away.
#[gpui::test]
fn quick_fixes_stay_with_the_newest_failed_command(cx: &mut gpui::TestAppContext) {
    let fix = || {
        crate::terminal_fixes::fixes(
            &crate::terminal_fixes::Failure { command: "git push".into(), code: 128, tail: "    git push --set-upstream origin main".into() },
            crate::terminal_fixes::Context { platform: crate::terminal_fixes::Platform::Linux, remote: false, programs: &[] },
        )
    };
    let view = typed_terminal(cx, 40, &[b"\x1b]133;A\x07$ \x1b]133;B\x07", b"git push", b"\r\n\x1b]133;C\x07fatal\r\n\x1b]133;D;128\x07"]);
    view.update(cx, |t, cx| {
        assert!(t.take_failure_for_test().is_some());
        t.set_quick_fixes(0, fix(), cx);
        assert_eq!(t.quick_fixes().map(<[_]>::len), Some(1));
        assert_eq!(t.quick_fix_row_for_test(), Some(0), "on the failed command's row");
        t.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07");
        assert_eq!(t.quick_fixes(), None, "the next command takes the light bulb away");
        t.set_quick_fixes(0, fix(), cx);
        assert_eq!(t.quick_fixes(), None, "late fixes for an older command are dropped");
    });
}

/// A pick is typed (bracketed when the shell asked for it) and never sent with Enter; nothing is typed while a command runs.
#[gpui::test]
fn a_pick_is_typed_at_the_prompt_and_not_run(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(TerminalView::input_probe);
    view.update(cx, |t, _| {
        t.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07\x1b[?2004h");
        assert!(t.type_at_prompt("git push --set-upstream origin ğ"));
        assert_eq!(String::from_utf8_lossy(t.recorded_input()), "\x1b[200~git push --set-upstream origin ğ\x1b[201~");
        assert!(!t.type_at_prompt("ls\nrm -rf ~"), "a line break would run it");
        t.feed(b"\r\n\x1b]133;C\x07");
        assert!(!t.type_at_prompt("ls"), "a program runs: it would read the text");
        assert!(!String::from_utf8_lossy(t.recorded_input()).contains(['\r', '\n']));
    });
}

/// Without a 133;C (bash 3.2) the state stays at the prompt while a full-screen program runs, and without integration the
/// prompt is unknown: letters typed there could be the program's commands.
#[gpui::test]
fn nothing_is_typed_into_a_full_screen_program_or_without_a_known_prompt(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let view = cx.new(TerminalView::input_probe);
    view.update(cx, |t, _| {
        assert!(!t.type_at_prompt("ls"), "no prompt seen yet");
        t.feed(b"\x1b]133;A\x07$ vim\r\n\x1b[?1049h");
        assert!(!t.type_at_prompt("ls"), "vim on the alternate screen");
        t.feed(b"\x1b[?1049l\x1b]133;A\x07$ ");
        assert!(t.type_at_prompt("ls"), "back at the prompt");
    });
}

/// zsh 5.9 at 40 columns with `RPROMPT='[R]'` and a theme that redraws the prompt while you type (`zle reset-prompt` from
/// a timer, as powerlevel10k does): the redraw after 133;B takes the cursor past the right prompt, so the command is left
/// out rather than recorded with `[R]` in it. Without a redraw the same command is read.
#[gpui::test]
fn a_right_prompt_drawn_after_the_prompt_end_keeps_the_command_out(cx: &mut gpui::TestAppContext) {
    let redrawn: [&[u8]; 5] = [
        b"\x1b]133;A\x07\r\x1b[0m\x1b[27m\x1b[24m\x1b[J% \x1b[K\x1b[34C[R]\x1b[37D\x1b]133;B\x07\x1b[?2004h",
        b"\r\r\x1b[0m\x1b[27m\x1b[24m\x1b[J% \x1b[K\x1b[34C[R]\x1b[37De\x08echo",
        b"\r\r\x1b[0m\x1b[27m\x1b[24m\x1b[J% echo\x1b[K\x1b[30C[R]\x1b[33D",
        b"\r\r\x1b[0m\x1b[27m\x1b[24m\x1b[J% echo\x1b[K\x1b[30C[R]\x1b[33D hi",
        b"\r\r\x1b[0m\x1b[27m\x1b[24m\x1b[J% echo hi\x1b[K\x1b[27C[R]\x1b[30D\x1b[?2004l\r\r\n\x1b]133;C\x07hi\r\n",
    ];
    let view = typed_terminal(cx, 40, &redrawn);
    assert_eq!(last_command(&view, cx), None);
    let view = typed_terminal(cx, 40, &[redrawn[0], b"e\x08echo hi", b"\x1b[?2004l\r\r\n\x1b]133;C\x07hi\r\n"]);
    assert_eq!(last_command(&view, cx).as_deref(), Some("echo hi"));
    // Typed to the right edge with no blank: a command, not a right prompt.
    let long = "x".repeat(37);
    let view = typed_terminal(cx, 40, &[redrawn[0], long.as_bytes(), b"\r\r\n\x1b]133;C\x07"]);
    assert_eq!(last_command(&view, cx), Some(long));
}

/// Once the history is full, rows leave at the top without it growing: a command that wraps on the bottom row and comes
/// with its Enter in one read is still read whole, not cut at the row that scrolled.
#[gpui::test]
fn a_command_typed_on_the_bottom_row_of_a_full_history_is_read_whole(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(crate::settings::Settings { terminal_scrollback: 10, ..Default::default() }));
    let view = cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "typed".into(), cx));
    let command = format!("echo {}", "ğ".repeat(35));
    view.update(cx, |t, _| {
        t.set_size(30, 5);
        for i in 0..20 {
            t.feed(format!("\x1b]133;A\x07$ \x1b]133;B\x07echo {i}\r\n\x1b]133;C\x07{i}\r\n\x1b]133;D;0\x07").as_bytes());
        }
        t.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        t.feed(format!("{command}\r\n\x1b]133;C\x07").as_bytes());
    });
    assert_eq!(last_command(&view, cx), Some(command));
}
