//! `editor.formatOnSaveMode` end to end: a project (in a git repository or not) served by the scriptable fake server.
//! What a save asks the server for, what is written to disk, and that one undo takes the formatting back.

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::editor::EditorView;
use crate::qa_integration_tests::{git_in, notice, setup_with, wait_ticking};
use crate::qa_lsp_settings_tests::{dir, open_project};
use crate::save_format::FormatOnSaveMode;
use crate::settings::Settings;
use crate::test_lsp::FakeServer;
use crate::workbench::Workbench;

const ORIGINAL: &str = "fn  a() {}\nfn  b() {}\nfn  c() {}\nfn  d() {}\nfn  e() {}\n";

fn range(from: (u32, u32), to: (u32, u32)) -> Value {
    json!({ "start": { "line": from.0, "character": from.1 }, "end": { "line": to.0, "character": to.1 } })
}

/// The formatter's edit for one line: its doubled space after `fn` becomes one.
fn tidy(line: u32) -> Value {
    json!({ "range": range((line, 0), (line, 4)), "newText": "fn " })
}

/// The server's answers do not depend on the request: `rangeFormatting` always tidies lines 1 and 3 (the lines the
/// tests change), `formatting` every line.
fn server(d: &Path, ranges: bool) -> Option<FakeServer> {
    let responses = json!({
        "textDocument/rangeFormatting": { "result": [tidy(1), tidy(3)] },
        "textDocument/formatting": { "result": (0..5).map(tidy).collect::<Vec<_>>() },
    });
    server_answering(d, ranges, responses)
}

/// A server with both kinds of formatting that answers them with `responses`.
fn server_answering(d: &Path, ranges: bool, responses: Value) -> Option<FakeServer> {
    let mut capabilities = json!({ "textDocumentSync": { "openClose": true, "change": 1, "save": true }, "documentFormattingProvider": true });
    if ranges {
        capabilities["documentRangeFormattingProvider"] = json!(true);
    }
    FakeServer::new(&d.join("server"), &json!({ "capabilities": capabilities, "responses": responses }))
}

/// Where the file is: committed, added to the repository after the commit (untracked), or in no repository.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Committed,
    Untracked,
    NoRepository,
}

struct Project<'a> {
    cx: &'a mut VisualTestContext,
    wb: Entity<Workbench>,
    ed: Entity<EditorView>,
    file: PathBuf,
    fake: FakeServer,
}

fn project<'a>(cx: &'a mut TestAppContext, name: &str, text: &str, place: Place, mode: FormatOnSaveMode, ranges: bool) -> Option<Project<'a>> {
    project_served(cx, name, text, place, mode, |d| server(d, ranges))
}

fn project_served<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    text: &str,
    place: Place,
    mode: FormatOnSaveMode,
    server: impl FnOnce(&Path) -> Option<FakeServer>,
) -> Option<Project<'a>> {
    let d = dir(&format!("format-mode-{name}"));
    let root = d.join("project");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let file = root.join("src/lib.rs");
    if place == Place::Untracked {
        std::fs::write(root.join("README.md"), "# proje\n").unwrap();
    } else {
        std::fs::write(&file, text).unwrap();
    }
    if place != Place::NoRepository {
        git_in(&root, &["init", "-q"]);
        git_in(&root, &["add", "-A"]);
        git_in(&root, &["commit", "-q", "-m", "ilk"]);
    }
    if place == Place::Untracked {
        std::fs::write(&file, text).unwrap();
    }
    let fake = server(&d)?;
    let settings = Settings {
        lsp_enabled: true,
        lsp_servers: vec![("rust".into(), Some(fake.command().into()))],
        format_on_save: true,
        format_on_save_mode: mode,
        ..Settings::default()
    };
    let (wb, cx) = setup_with(cx, settings);
    open_project(&wb, cx, &root);
    wait_ticking(cx, "the editor", |cx| wb.read_with(cx, |wb, _| wb.active_editor_entity().is_some()));
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wait_ticking(cx, "the server", |cx| ed.read_with(cx, |e, _| e.lsp_client().is_some()));
    if place != Place::NoRepository {
        wait_ticking(cx, "the repository", |cx| ed.read_with(cx, |e, _| e.git_root_for_test().is_some()));
    }
    Some(Project { cx, wb, ed, file, fake })
}

impl Project<'_> {
    /// Type `x` at the start of the names on lines 1 and 3: two separate changes.
    fn change_two_lines(&mut self) {
        self.ed.update(self.cx, |e, cx| {
            e.apply_buffer_edits(|b| [1, 3].map(|l| (b.line_to_char(l) + 4..b.line_to_char(l) + 4, "x".to_string())).to_vec(), cx);
        });
    }

    /// Wait until the gutter knows the change on `line`: the original was read.
    fn wait_for_marks(&mut self, line: usize) {
        let ed = self.ed.clone();
        wait_ticking(self.cx, "the gutter's marks", |cx| ed.read_with(cx, |e, _| e.git_marks().get(line).copied().flatten().is_some()));
    }

    /// Save with ⌘S and wait until the server hears that the file was written.
    fn save(&mut self) {
        let saves = self.fake.received("textDocument/didSave").len();
        self.cx.simulate_keystrokes("cmd-s");
        let fake = &self.fake;
        wait_ticking(self.cx, "the save", |_| fake.received("textDocument/didSave").len() > saves);
    }

    fn disk(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap()
    }

    fn requested_ranges(&self) -> Vec<Value> {
        self.fake.received("textDocument/rangeFormatting").iter().map(|m| m["params"]["range"].clone()).collect()
    }
}

/// Two changed lines: each is asked for on its own, only they are formatted, and one undo takes both back.
#[gpui::test]
fn modifications_formats_only_the_changed_lines_in_one_undo_step(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "lines", ORIGINAL, Place::Committed, FormatOnSaveMode::Modifications, true) else { return };
    p.change_two_lines();
    p.wait_for_marks(3);
    p.save();
    assert_eq!(p.requested_ranges(), vec![range((1, 0), (2, 0)), range((3, 0), (4, 0))]);
    assert!(p.fake.received("textDocument/formatting").is_empty(), "the whole file is not asked for");
    let changed = "fn  a() {}\nfn  xb() {}\nfn  c() {}\nfn  xd() {}\nfn  e() {}\n";
    assert_eq!(p.disk(), "fn  a() {}\nfn xb() {}\nfn  c() {}\nfn xd() {}\nfn  e() {}\n");
    p.ed.update_in(p.cx, |e, window, cx| e.undo_edit(window, cx));
    assert_eq!(p.ed.read_with(p.cx, |e, _| e.text()), changed, "one undo takes back the formatting of both lines");
    p.ed.update_in(p.cx, |e, window, cx| e.undo_edit(window, cx));
    assert_eq!(p.ed.read_with(p.cx, |e, _| e.text()), ORIGINAL);
}

/// The answer of a formatter that fails: rustfmt cannot parse the file.
fn failing_server(d: &Path) -> Option<FakeServer> {
    let failed = json!({ "error": { "code": -32603, "message": "rustfmt could not parse the file" } });
    server_answering(d, true, json!({ "textDocument/formatting": failed, "textDocument/rangeFormatting": failed }))
}

/// A formatter that fails does not stop the save: the text is written as it is and the user hears why.
#[gpui::test]
fn a_failing_formatter_saves_the_file_unformatted_and_says_why(cx: &mut TestAppContext) {
    let Some(mut p) = project_served(cx, "failing-file", ORIGINAL, Place::Committed, FormatOnSaveMode::File, failing_server) else { return };
    p.change_two_lines();
    p.save();
    assert_eq!(p.fake.received("textDocument/formatting").len(), 1, "the whole file was asked for");
    assert_eq!(p.disk(), "fn  a() {}\nfn  xb() {}\nfn  c() {}\nfn  xd() {}\nfn  e() {}\n");
    let said = notice(&p.wb, p.cx);
    assert!(said.contains("Saved without formatting") && said.contains("rustfmt could not parse the file"), "{said}");
}

/// The same for the changed lines only: one range failing leaves the file as it is, and says why.
#[gpui::test]
fn a_failing_range_formatter_saves_the_lines_unformatted_and_says_why(cx: &mut TestAppContext) {
    let Some(mut p) = project_served(cx, "failing-lines", ORIGINAL, Place::Committed, FormatOnSaveMode::Modifications, failing_server) else { return };
    p.change_two_lines();
    p.wait_for_marks(3);
    p.save();
    assert!(!p.requested_ranges().is_empty(), "the changed lines were asked for");
    assert_eq!(p.disk(), "fn  a() {}\nfn  xb() {}\nfn  c() {}\nfn  xd() {}\nfn  e() {}\n");
    let said = notice(&p.wb, p.cx);
    assert!(said.contains("Saved without formatting") && said.contains("rustfmt could not parse the file"), "{said}");
}

/// A server without range formatting: `modifications` saves the text as it is and says why, once.
#[gpui::test]
fn modifications_without_range_formatting_saves_unformatted(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "noranges", ORIGINAL, Place::Committed, FormatOnSaveMode::Modifications, false) else { return };
    p.change_two_lines();
    p.wait_for_marks(3);
    p.save();
    assert_eq!(p.disk(), "fn  a() {}\nfn  xb() {}\nfn  c() {}\nfn  xd() {}\nfn  e() {}\n");
    assert!(p.fake.received("textDocument/formatting").is_empty() && p.requested_ranges().is_empty());
    assert!(notice(&p.wb, p.cx).contains("the formatter cannot format only the modified lines"), "{}", notice(&p.wb, p.cx));
}

/// The same server under `modificationsIfAvailable`: the whole file is formatted instead.
#[gpui::test]
fn if_available_without_range_formatting_formats_the_file(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "noranges-whole", ORIGINAL, Place::Committed, FormatOnSaveMode::ModificationsIfAvailable, false) else { return };
    p.change_two_lines();
    p.wait_for_marks(3);
    p.save();
    assert_eq!(p.fake.received("textDocument/formatting").len(), 1);
    assert_eq!(p.disk(), "fn a() {}\nfn xb() {}\nfn c() {}\nfn xd() {}\nfn e() {}\n");
}

/// `file` (the default) formats the whole file, as before the setting existed.
#[gpui::test]
fn file_mode_formats_the_whole_file(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "file", ORIGINAL, Place::Committed, FormatOnSaveMode::File, true) else { return };
    p.change_two_lines();
    p.save();
    assert!(p.requested_ranges().is_empty());
    assert_eq!(p.disk(), "fn a() {}\nfn xb() {}\nfn c() {}\nfn xd() {}\nfn e() {}\n");
}

/// A new file the repository does not have yet is modified as a whole.
#[gpui::test]
fn an_untracked_file_is_formatted_whole(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "untracked", ORIGINAL, Place::Untracked, FormatOnSaveMode::Modifications, true) else { return };
    p.change_two_lines();
    p.save();
    assert!(p.requested_ranges().is_empty());
    assert_eq!(p.fake.received("textDocument/formatting").len(), 1);
    assert_eq!(p.disk(), "fn a() {}\nfn xb() {}\nfn c() {}\nfn xd() {}\nfn e() {}\n");
}

/// Outside a repository nothing is known to be modified: `modifications` does not format, and says why.
#[gpui::test]
fn modifications_outside_a_repository_does_not_format(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "norepo", ORIGINAL, Place::NoRepository, FormatOnSaveMode::Modifications, true) else { return };
    p.change_two_lines();
    p.save();
    assert!(p.fake.received("textDocument/formatting").is_empty() && p.requested_ranges().is_empty());
    assert_eq!(p.disk(), "fn  a() {}\nfn  xb() {}\nfn  c() {}\nfn  xd() {}\nfn  e() {}\n");
    assert!(notice(&p.wb, p.cx).contains("no original of this file"), "{}", notice(&p.wb, p.cx));
}

/// The same notice on every save of one file would only nag: it is said once.
#[gpui::test]
fn the_no_original_notice_is_said_once_per_file(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "norepo-once", ORIGINAL, Place::NoRepository, FormatOnSaveMode::Modifications, true) else { return };
    p.change_two_lines();
    p.save();
    assert!(notice(&p.wb, p.cx).contains("no original of this file"), "{}", notice(&p.wb, p.cx));
    p.wb.update(p.cx, |wb, _| wb.dismiss_notice());
    p.ed.update(p.cx, |e, cx| e.apply_buffer_edits(|b| vec![(b.len_chars()..b.len_chars(), "// more\n".to_string())], cx));
    p.save();
    assert!(!notice(&p.wb, p.cx).contains("no original of this file"), "{}", notice(&p.wb, p.cx));
}

/// Saving an unchanged file asks the formatter for nothing.
#[gpui::test]
fn an_unchanged_file_is_not_formatted(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "unchanged", ORIGINAL, Place::Committed, FormatOnSaveMode::Modifications, true) else { return };
    p.save();
    assert!(p.fake.received("textDocument/formatting").is_empty() && p.requested_ranges().is_empty());
    assert_eq!(p.disk(), ORIGINAL);
}

/// CRLF line ends and a last line without a newline that holds Turkish letters and an emoji: the ranges are by line
/// (lines 3 and 4 changed together are one range), the last one ends at the line's end in UTF-16 (🙂 is two units), and
/// the file keeps its CRLF.
#[gpui::test]
fn crlf_and_unicode_lines_give_the_right_ranges(cx: &mut TestAppContext) {
    let original = "fn  a() {}\r\nfn  b() {}\r\nfn  c() {}\r\nfn  d() {}\r\n// ğüş 🙂";
    let Some(mut p) = project(cx, "crlf", original, Place::Committed, FormatOnSaveMode::Modifications, true) else { return };
    p.change_two_lines();
    p.ed.update(p.cx, |e, cx| {
        e.apply_buffer_edits(|b| vec![(b.len_chars()..b.len_chars(), "!".to_string())], cx);
    });
    p.wait_for_marks(4);
    p.save();
    assert_eq!(p.requested_ranges(), vec![range((1, 0), (2, 0)), range((3, 0), (4, 10))]);
    assert_eq!(p.disk(), "fn  a() {}\r\nfn xb() {}\r\nfn  c() {}\r\nfn xd() {}\r\n// ğüş 🙂!");
}

/// `editor.formatOnSave` off: the mode changes nothing, no formatter is asked.
#[gpui::test]
fn nothing_is_formatted_with_format_on_save_off(cx: &mut TestAppContext) {
    let Some(mut p) = project(cx, "off", ORIGINAL, Place::Committed, FormatOnSaveMode::Modifications, true) else { return };
    p.cx.update(|_, cx| {
        let settings = Settings { format_on_save: false, ..cx.global::<Settings>().clone() };
        cx.set_global(settings);
    });
    p.change_two_lines();
    p.wait_for_marks(3);
    p.save();
    assert!(p.fake.received("textDocument/formatting").is_empty() && p.requested_ranges().is_empty());
    assert_eq!(p.disk(), "fn  a() {}\nfn  xb() {}\nfn  c() {}\nfn  xd() {}\nfn  e() {}\n");
}
