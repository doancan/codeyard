//! "Preferences: Settings" and "Preferences: Keyboard Shortcuts" pickers: find a setting
//! in the list and change it; the value is written to `settings.jsonc` with comments preserved and
//! applied immediately. Choosing a command in the shortcuts list adds a line to `keybindings.jsonc`.

use gpui::{AppContext as _, Context, Window};
use serde_json::Value;

use super::notifications_glue::errors::Verb;
use super::{InputPurpose, Notice, NoticeSource, OverlayKind, Page, Workbench};
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::settings::{self, AutoSave, Settings};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Choice(&'static [&'static str]),
    Number { min: f64, max: f64 },
    Text,
}

pub struct Entry {
    pub key: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    /// The feature behind the setting is still being tested: the Settings page shows a "beta" badge (see `docs/settings-help.md`).
    pub beta: bool,
}

const fn e(key: &'static str, about: &'static str, kind: Kind) -> Entry {
    Entry { key, about, kind, beta: false }
}

/// Marks a catalog entry as beta: `beta(e("some.key", …))`. Use it for a feature that is not finished or still being tested, and
/// take it off when the feature is released. No setting is in beta right now.
#[allow(dead_code)]
const fn beta(entry: Entry) -> Entry {
    Entry { beta: true, ..entry }
}

/// Settings editable from the UI (theme has its own picker; arrays are in the file).
pub const CATALOG: &[Entry] = &[
    e(
        "editor.fontSize",
        crate::i18n::tr("Font size of the editor"),
        Kind::Number { min: crate::editor_zoom::MIN_FONT_SIZE as f64, max: crate::editor_zoom::MAX_FONT_SIZE as f64 },
    ),
    e("editor.lineHeight", crate::i18n::tr("Line height in pixels"), Kind::Number { min: 10., max: 80. }),
    e("editor.fontFamily", crate::i18n::tr("Editor font (empty: built-in monospace)"), Kind::Text),
    e("editor.tabSize", crate::i18n::tr("Spaces per indent level (empty: detect per file)"), Kind::Number { min: 1., max: 16. }),
    e("editor.insertSpaces", crate::i18n::tr("Indent with spaces instead of tabs"), Kind::Bool),
    e(
        "editor.wordWrap",
        crate::i18n::tr("Wrap long lines: at the window edge (on), at a column (wordWrapColumn) or at whichever comes first (bounded)"),
        Kind::Choice(&["off", "on", "wordWrapColumn", "bounded"]),
    ),
    e("editor.wordWrapColumn", crate::i18n::tr("Column where lines wrap with wordWrapColumn or bounded"), Kind::Number { min: 1., max: 1000. }),
    e("editor.cursorBlinking", crate::i18n::tr("Cursor animation"), Kind::Choice(&["blink", "solid"])),
    e(
        "editor.mouseWheelZoom",
        crate::i18n::tr("Zoom the editor text with Cmd/Ctrl + mouse wheel (the editor zoom commands do the same; a zoom is not saved)"),
        Kind::Bool,
    ),
    e(
        "editor.dragAndDrop",
        crate::i18n::tr("Drag selected text to another place, also to another editor (hold Option on macOS, Ctrl elsewhere, to copy it; Escape cancels)"),
        Kind::Bool,
    ),
    e(
        "editor.multiCursorModifier",
        crate::i18n::tr("The key that adds a cursor when you click: alt (Cmd/Ctrl-click goes to the definition) or ctrlCmd (Alt-click goes to the definition)"),
        Kind::Choice(&crate::multi_cursor::MultiCursorModifier::CHOICES),
    ),
    e("editor.minimap.enabled", crate::i18n::tr("Show the minimap"), Kind::Bool),
    e("editor.wordHighlight", crate::i18n::tr("Highlight other uses of the word under the cursor"), Kind::Bool),
    e("editor.indentGuides", crate::i18n::tr("Show indent guides"), Kind::Bool),
    e("editor.formatOnSave", crate::i18n::tr("Format with the language server when saving"), Kind::Bool),
    e(
        "editor.formatOnSaveMode",
        crate::i18n::tr(
            "What a save formats: the whole file, only the lines changed since the last commit (modifications), or those lines when the file is in a repository and the whole file otherwise (modificationsIfAvailable)",
        ),
        Kind::Choice(&crate::save_format::FormatOnSaveMode::CHOICES),
    ),
    e(
        "editor.refactorPreview",
        crate::i18n::tr(
            "Review a language server's rename or quick fix before it is applied: auto (when it changes several files or moves, creates or deletes files), always or never (file operations are always reviewed)",
        ),
        Kind::Choice(&["auto", "always", "never"]),
    ),
    e("editor.autoClosingBrackets", crate::i18n::tr("Insert the closing bracket or quote"), Kind::Bool),
    e("editor.autoClosingTags", crate::i18n::tr("Insert the closing tag when an HTML/XML/JSX tag is opened"), Kind::Bool),
    e("markdown.editor.listContinuation", crate::i18n::tr("Enter in a Markdown list item starts the next item (an empty item ends the list)"), Kind::Bool),
    e("markdown.editor.pasteUrlAsLink", crate::i18n::tr("Pasting a URL over selected Markdown text makes it a link"), Kind::Bool),
    e("editor.wordBasedSuggestions", crate::i18n::tr("Suggest words from the file when there is no language server"), Kind::Bool),
    e("files.autoSave", crate::i18n::tr("Save files automatically"), Kind::Choice(&["off", "afterDelay", "onFocusChange"])),
    e("files.autoSaveDelay", crate::i18n::tr("Delay for afterDelay (ms)"), Kind::Number { min: 100., max: 600_000. }),
    e("files.trimTrailingWhitespace", crate::i18n::tr("Remove trailing spaces when saving"), Kind::Bool),
    e("files.insertFinalNewline", crate::i18n::tr("End files with a newline when saving"), Kind::Bool),
    e("files.trimFinalNewlines", crate::i18n::tr("Remove blank lines at the end of a file when saving"), Kind::Bool),
    e(
        "screencast.mode",
        crate::i18n::tr(
            "Keystroke display: shortcuts (key combinations and keys like Esc and Enter) or all (every key; a terminal and hidden inputs still only show shortcuts or nothing)",
        ),
        Kind::Choice(&crate::screencast::Mode::CHOICES),
    ),
    e(
        "screencast.duration",
        crate::i18n::tr("Keystroke display: how long keys stay on screen (ms)"),
        Kind::Number { min: crate::screencast::MIN_DURATION_MS as f64, max: crate::screencast::MAX_DURATION_MS as f64 },
    ),
    e("files.hotExit", crate::i18n::tr("Keep unsaved changes across restarts"), Kind::Bool),
    e("localHistory.enabled", crate::i18n::tr("Keep a copy of a file on every save (Local History)"), Kind::Bool),
    e("localHistory.remote", crate::i18n::tr("Keep Local History of files on servers"), Kind::Choice(&["ask", "keep", "off"])),
    e("files.enableTrash", crate::i18n::tr("Keep deleted files so they can be brought back: in the Trash, or on an SSH host for up to 7 days"), Kind::Bool),
    e("files.fallbackEncoding", crate::i18n::tr("Encoding for files that are not UTF-8"), Kind::Choice(&["windows1254", "iso88599", "iso88591", "utf8"])),
    e("explorer.autoReveal", crate::i18n::tr("Select the active file in the explorer"), Kind::Bool),
    e("explorer.compactFolders", crate::i18n::tr("Show folders that only hold one folder as one row"), Kind::Bool),
    e("explorer.fileNesting.enabled", crate::i18n::tr("Show related files under the file they belong to (Cargo.lock under Cargo.toml)"), Kind::Bool),
    e("explorer.sortOrder", crate::i18n::tr("Order of files and folders in the explorer"), Kind::Choice(&["default", "filesFirst", "mixed", "type"])),
    e("explorer.openEditors", crate::i18n::tr("Show the Open Editors list in the explorer"), Kind::Bool),
    e("editor.renderWhitespace", crate::i18n::tr("Show spaces and tabs as marks"), Kind::Choice(&["none", "boundary", "all"])),
    e("editor.lineNumbers", crate::i18n::tr("Line numbers in the gutter"), Kind::Choice(&["on", "off", "relative"])),
    e("editor.cursorStyle", crate::i18n::tr("Shape of the cursor"), Kind::Choice(&["line", "block", "underline"])),
    e("editor.bracketPairColorization", crate::i18n::tr("Color matching brackets by nesting depth"), Kind::Bool),
    e("editor.stickyScroll.enabled", crate::i18n::tr("Pin the enclosing function or class line while scrolling"), Kind::Bool),
    e("editor.formatOnPaste", crate::i18n::tr("Format pasted text with the language server"), Kind::Bool),
    e("editor.formatOnType", crate::i18n::tr("Let the language server format while typing }, ; or Enter"), Kind::Bool),
    e(
        "editor.unicodeHighlight.enabled",
        crate::i18n::tr("Box invisible and look-alike Unicode characters (zero-width spaces, bidi controls, Cyrillic letters inside Latin words)"),
        Kind::Bool,
    ),
    e("editor.colorDecorators", crate::i18n::tr("Show a color swatch next to #rrggbb values"), Kind::Bool),
    e("workbench.iconTheme", crate::i18n::tr("File and folder icons"), Kind::Choice(&["material", "catppuccin", "vscode", "seti", "prism", "line", "none"])),
    e("workbench.fontFamily", crate::i18n::tr("UI font of the whole window (empty: system font)"), Kind::Text),
    e(
        "ui.scale",
        crate::i18n::tr(
            "Interface scale of every window, from 0.75 (75%) to 2 (200%); View: Zoom In and Zoom Out step through 75%, 80% and every 10% from 90% to 200%. Editor and terminal font sizes are scaled with it. Your own settings only; a folder cannot change it",
        ),
        Kind::Number { min: 0.75, max: 2. },
    ),
    e("extensions.enabled", crate::i18n::tr("Load installed extensions (off: Codeyard starts as if none were installed)"), Kind::Bool),
    e(
        "extensions.autoUpdate",
        crate::i18n::tr(
            "Newer versions of extensions from a registry: install (by themselves; versions that run code 48 hours after they are published; a version that asks for more permissions waits for your OK), notify (shown in the Extensions view; you install them) or off (nothing is downloaded until you ask). A withdrawn version is still replaced and a revoked one still stopped. Your own settings only; a folder cannot change it",
        ),
        Kind::Choice(&["install", "notify", "off"]),
    ),
    e("keymap.preset", crate::i18n::tr("Keymap preset from an installed extension, as publisher.name/label (empty: Codeyard's own keys)"), Kind::Text),
    e("workbench.editor.showTabs", crate::i18n::tr("Show the editor tab bar"), Kind::Bool),
    e("workbench.editor.highlightModifiedTabs", crate::i18n::tr("Draw a coloured line on the top edge of a tab that has unsaved changes"), Kind::Bool),
    e(
        "workbench.editor.limit.enabled",
        crate::i18n::tr(
            "Close the least recently used tab when opening one would pass the limit (a tab with unsaved changes, a pinned tab and the tab in front stay open)",
        ),
        Kind::Bool,
    ),
    e(
        "workbench.editor.limit.value",
        crate::i18n::tr("Most tabs one editor group keeps while the limit is on"),
        Kind::Number { min: crate::settings::MIN_EDITOR_LIMIT as f64, max: crate::settings::MAX_EDITOR_LIMIT as f64 },
    ),
    e(
        "workbench.editor.centeredLayout",
        crate::i18n::tr(
            "Center the editor with side margins while a window shows one editor group (the starting value: once View: Toggle Centered Layout is used, its last choice is remembered for all windows instead)",
        ),
        Kind::Bool,
    ),
    e(
        "workbench.editor.centeredLayoutWidth",
        crate::i18n::tr("Width of the centered editor column (px)"),
        Kind::Number { min: crate::centered_layout::MIN_WIDTH as f64, max: crate::centered_layout::MAX_WIDTH as f64 },
    ),
    e("workbench.tabs.showIcons", crate::i18n::tr("Show file icons on tabs"), Kind::Bool),
    e("workbench.tabs.closeButton", crate::i18n::tr("When the close button of a tab shows"), Kind::Choice(&["hover", "always", "off"])),
    e(
        "workbench.reduceMotion",
        crate::i18n::tr("Leave out animations: the blinking cursor, spinners and sliding panels (auto: follow the system setting)"),
        Kind::Choice(&["auto", "on", "off"]),
    ),
    e("workbench.breadcrumbs.enabled", crate::i18n::tr("Show the file path above the editor"), Kind::Bool),
    e("editor.cursorWidth", crate::i18n::tr("Width of the line cursor (px)"), Kind::Number { min: 1., max: 8. }),
    e("editor.hover.enabled", crate::i18n::tr("Show a tooltip when the mouse rests on a word"), Kind::Bool),
    e("editor.quickSuggestions", crate::i18n::tr("Suggestions pop up while typing (off: only Ctrl+Space)"), Kind::Bool),
    e("workbench.statusBar.visible", crate::i18n::tr("Show the status bar"), Kind::Bool),
    e("workbench.activityBar.visible", crate::i18n::tr("Show the activity bar"), Kind::Bool),
    e("workbench.tree.indent", crate::i18n::tr("Indent of each folder level in the explorer (px)"), Kind::Number { min: 8., max: 32. }),
    e("explorer.confirmDelete", crate::i18n::tr("Ask before a delete that can be undone (files.enableTrash)"), Kind::Bool),
    e("search.smartCase", crate::i18n::tr("Ignore case unless the query has capital letters"), Kind::Bool),
    e("search.showLineNumbers", crate::i18n::tr("Show line numbers in search results"), Kind::Bool),
    e("search.collapseResults", crate::i18n::tr("Start search results folded or open"), Kind::Choice(&["auto", "alwaysCollapse", "alwaysExpand"])),
    e("git.graph.limit", crate::i18n::tr("Commits drawn in the Source Control graph"), Kind::Number { min: 20., max: 5000. }),
    e("git.timeline.limit", crate::i18n::tr("Commits listed in the explorer's Timeline"), Kind::Number { min: 5., max: 1000. }),
    e("git.inlineBlame", crate::i18n::tr("Show who last changed the cursor line (and when) at the end of the line"), Kind::Bool),
    e("git.graph.allBranches", crate::i18n::tr("Graph starts with every branch"), Kind::Bool),
    e("editor.renderLineHighlight", crate::i18n::tr("Highlight the line with the cursor"), Kind::Choice(&["line", "none"])),
    e("editor.matchBrackets", crate::i18n::tr("Highlight the matching bracket"), Kind::Bool),
    e("editor.folding", crate::i18n::tr("Show fold arrows in the gutter"), Kind::Bool),
    e("search.maxResults", crate::i18n::tr("Stop a search after this many matches"), Kind::Number { min: 1., max: 100_000. }),
    // --- git-sync ---
    e("git.autofetch", crate::i18n::tr("Fetch from the remote in the background while the window is in front"), Kind::Bool),
    e("git.autofetchPeriod", crate::i18n::tr("Seconds between background fetches"), Kind::Number { min: 30., max: 86_400. }),
    e(
        "git.autoPull",
        crate::i18n::tr(
            "Pull automatically what others pushed when the branch has nothing of its own: never, when a folder opens, or after every fetch. Your own settings only; a folder cannot change it",
        ),
        Kind::Choice(&["off", "open", "always"]),
    ),
    e("git.confirmSync", crate::i18n::tr("Ask before Sync pulls or pushes. Your own settings only; a folder cannot change it"), Kind::Bool),
    e(
        "git.rebaseWhenSync",
        crate::i18n::tr("How a pull joins diverged branches: as git is configured (pull.rebase), with a rebase, or with a merge commit"),
        Kind::Choice(&["git", "rebase", "merge"]),
    ),
    e("git.pruneOnFetch", crate::i18n::tr("Fetch removes remote branches that were deleted on the server"), Kind::Bool),
    e("git.pullTags", crate::i18n::tr("Pull also fetches all tags"), Kind::Bool),
    e("git.fetchOnPull", crate::i18n::tr("Fetch every remote before pulling"), Kind::Bool),
    e(
        "git.postCommitCommand",
        crate::i18n::tr("What runs after a commit: nothing, push or sync. Your own settings only; a folder cannot change it"),
        Kind::Choice(&["none", "push", "sync"]),
    ),
    e("git.enableSmartCommit", crate::i18n::tr("Commit all tracked changes when nothing is staged"), Kind::Bool),
    // --- structural ---
    e("search.structural.maxFiles", crate::i18n::tr("Most files a structural search reads and parses"), Kind::Number { min: 1., max: 100_000. }),
    e(
        "terminal.allowClearHistory",
        crate::i18n::tr("Let programs in the terminal erase its scrollback (some full-screen tools do on every redraw, and the history is lost)"),
        Kind::Bool,
    ),
    e("terminal.images", crate::i18n::tr("Show the pictures programs in the terminal draw. New terminals also tell Claude Code that they can"), Kind::Bool),
    e("terminal.stickyScroll.enabled", crate::i18n::tr("Pin the command whose output you are reading while its prompt is above the view"), Kind::Bool),
    e(
        "terminal.allowClipboardWrite",
        crate::i18n::tr("Let programs in the terminal write to the clipboard: right after you copy in them, always, or never"),
        Kind::Choice(&["copy", "always", "off"]),
    ),
    e(
        "terminal.rightClick",
        crate::i18n::tr("Where a right click goes while a program in the terminal reads the mouse: the terminal's menu or the program (Shift opens the menu)"),
        Kind::Choice(&["menu", "program"]),
    ),
    e(
        "terminal.mouseHover",
        crate::i18n::tr(
            "Tell programs that read the mouse where the pointer moves without a click. Menus in Claude Code then select the line under the pointer",
        ),
        Kind::Bool,
    ),
    e("terminal.fontSize", crate::i18n::tr("Font size of the terminal"), Kind::Number { min: 6., max: 48. }),
    e("terminal.fontFamily", crate::i18n::tr("Terminal font (empty: the editor's font)"), Kind::Text),
    e("terminal.lineHeight", crate::i18n::tr("Terminal row height, as a multiple of the font size"), Kind::Number { min: 1., max: 2. }),
    e(
        "terminal.scrollback",
        crate::i18n::tr("Lines kept in terminal history. More than 50,000 can use a lot of memory and slow down scrolling and search"),
        Kind::Number { min: 0., max: 200_000. },
    ),
    e(
        "terminal.persistentScrollback",
        crate::i18n::tr("Lines of each terminal's history kept for the next start, as plain text on this computer (0: none)"),
        Kind::Number { min: 0., max: 10_000. },
    ),
    e(
        "terminal.persistentSessionTimeout",
        crate::i18n::tr("Minutes the terminals keep running for the next start after Codeyard quits, crashes or is killed (0: not kept)"),
        Kind::Number { min: 0., max: 1_440. },
    ),
    e(
        "terminal.disconnectedSessionTimeout",
        crate::i18n::tr(
            "Minutes an SSH project's terminals keep running on the server when the connection drops, while Codeyard tries to reconnect (0: they end with the connection)",
        ),
        Kind::Number { min: 0., max: 1_440. },
    ),
    e("terminal.scrollSensitivity", crate::i18n::tr("Mouse wheel and trackpad scroll speed multiplier"), Kind::Number { min: 0.1, max: 10. }),
    e("terminal.shellIntegration", crate::i18n::tr("Mark prompts, commands and the folder in zsh, bash, fish and PowerShell"), Kind::Bool),
    e(
        "terminal.notifications",
        crate::i18n::tr(
            "Say in a notice and on the taskbar when a terminal's program rings the bell or asks for you; the terminal and its project are flagged either way",
        ),
        Kind::Bool,
    ),
    e(
        "terminal.history.persist",
        crate::i18n::tr(
            "Keep each workspace's recent terminal commands and folders for the next start (commands starting with a space are never kept). Turning it off does not delete lists already saved; Clear Saved Terminal History clears the open workspace's lists only",
        ),
        Kind::Bool,
    ),
    e(
        "terminal.quickFixes.enabled",
        crate::i18n::tr("Offer quick fixes for a failed terminal command (a light bulb on its mark); a fix is typed, never run"),
        Kind::Bool,
    ),
    e("terminal.notificationSound", crate::i18n::tr("Play a sound when a project starts waiting for you (macOS and Linux)"), Kind::Bool),
    e(
        "terminal.systemNotifications",
        crate::i18n::tr(
            "When a project that needs you or finished shows a system banner: never, only while Codeyard is in the background, or always for a project you are not looking at",
        ),
        Kind::Choice(&crate::workbench::rail_notify::NotifyMode::NAMES),
    ),
    e(
        "workbench.panel.firstTerminalMaximized",
        crate::i18n::tr("The first terminal opened in a window fills the whole editor area; restore it with the panel's maximize button"),
        Kind::Bool,
    ),
    e(
        "workbench.panel.openFromMaximized",
        crate::i18n::tr(
            "When a file, diff or page opens while the panel is maximized: shrink the panel to half, give it back its size, or move the terminal into a tab",
        ),
        Kind::Choice(&["half", "restore", "tab"]),
    ),
    e(
        "terminal.copyOnSelection",
        crate::i18n::tr("Copy text selected with the mouse: while Claude Code or Codex runs, always, or never"),
        Kind::Choice(&["agents", "always", "off"]),
    ),
    e(
        "terminal.confirmOnClose",
        crate::i18n::tr("Ask before closing a terminal, and before closing the window or quitting while a coding agent runs"),
        Kind::Choice(&["agent", "running", "always", "never"]),
    ),
    e("terminal.defaultProfile", crate::i18n::tr("Profile new terminals use"), Kind::Text),
    e("terminal.sanitizePaste", crate::i18n::tr("Remove control characters from pasted text"), Kind::Choice(&["auto", "always", "off"])),
    e("terminal.warnMultilinePaste", crate::i18n::tr("Ask before pasting several lines into the terminal"), Kind::Choice(&["unbracketed", "always", "never"])),
    e("terminal.shell", crate::i18n::tr("Shell for new terminals (empty: login shell)"), Kind::Text),
    e(
        "window.startup",
        crate::i18n::tr("What opens at start: welcome (the start page), continue (where you left off, SSH hosts included) or blank (an empty window)"),
        Kind::Choice(&["welcome", "continue", "blank"]),
    ),
    e("window.stopRuntimeOnQuit", crate::i18n::tr("Stop Codeyard Runtime and its containers when quitting on Linux"), Kind::Bool),
    e(
        "window.restoreSession",
        crate::i18n::tr("Bring a folder's tabs back when you open it (unsaved changes come back either way: files.hotExit)"),
        Kind::Bool,
    ),
    e("ports.autoForward", crate::i18n::tr("Forward ports opened on SSH hosts"), Kind::Bool),
    e("ports.notifyForwards", crate::i18n::tr("Show a message with the address when a port is forwarded"), Kind::Bool),
    e("ports.localBind", crate::i18n::tr("Where forwarded ports listen: this computer only, or every network interface"), Kind::Choice(&["loopback", "all"])),
    e("lsp.enabled", crate::i18n::tr("Start language servers"), Kind::Bool),
    // --- Rust and Cargo (how Run, Debug and Test build; the lists `rust.features` and `rust.semanticModifiers` are in the file) ---
    e(
        "rust.profile",
        crate::i18n::tr("Cargo profile Run, Debug and Test build with: dev, release or a profile of your own (empty: Cargo's default)"),
        Kind::Text,
    ),
    e("rust.target", crate::i18n::tr("Target triple to build for, for example aarch64-unknown-linux-gnu (empty: this computer)"), Kind::Text),
    e("rust.targetDir", crate::i18n::tr("Folder for build output (empty: the project's own target folder)"), Kind::Text),
    e("rust.noDefaultFeatures", crate::i18n::tr("Build without the default Cargo features of the package"), Kind::Bool),
    e(
        "rust.testRunner",
        crate::i18n::tr("What runs the tests: cargo (cargo test), nextest (cargo-nextest) or auto (nextest when it is installed)"),
        Kind::Choice(&crate::rust_toolchain::nextest::TestRunner::CHOICES),
    ),
    e("rust.inlayHints.types", crate::i18n::tr("Show inferred types of Rust variables at the end of the line"), Kind::Bool),
    e("rust.inlayHints.parameters", crate::i18n::tr("Show parameter names in Rust calls"), Kind::Bool),
    e("rust.inlayHints.chaining", crate::i18n::tr("Show the type of each step of a Rust method chain"), Kind::Bool),
    e("rust.cargo.dependencyLookups", crate::i18n::tr("Look up newer versions of the crates in Cargo.toml (asks the registry)"), Kind::Bool),
    e(
        "diagnostics.logLevel",
        crate::i18n::tr("What the log file records: error, warn, info or debug (debug is for bug reports). Your own settings only"),
        Kind::Choice(&crate::diagnostics::log::Level::NAMES),
    ),
    e(
        "compare.folders.maxFiles",
        crate::i18n::tr("Most files Compare: Folders… reads on each side before it stops and says so"),
        Kind::Number { min: 100., max: 5_000_000. },
    ),
    e(
        "http.runOn",
        crate::i18n::tr("Where .http requests are sent from: the workspace host (the server when connected over SSH) or this computer"),
        Kind::Choice(&["workspace", "local"]),
    ),
    e(
        "ui.language",
        crate::i18n::tr(
            "Language of the menus, command palette, Welcome screen, status bar, Source Control, Explorer, Settings page chrome, file operations and Git prompts (the user guide lists exactly what is translated; the rest stays English): auto (the system language) or a language code, en or tr. Your own settings only; a folder cannot change it",
        ),
        Kind::Choice(crate::i18n::SETTING_CHOICES),
    ),
    e(
        "update.check",
        crate::i18n::tr(
            "Look for new Codeyard versions: ask (not decided yet; nothing is checked), daily (once a day, downloads two small files from github.com, the checksum list of the latest release and its signature; GitHub sees your IP address and that the request comes from curl, nothing about your files) or manual (only when you choose Check for Updates). Your own settings only; a folder cannot change it",
        ),
        Kind::Choice(&["ask", "daily", "manual"]),
    ),
    e(
        "http.confirmRequests",
        crate::i18n::tr(
            "Ask before .http requests and schema downloads leave this computer: never, remote (the first request to each new host per session) or always. Your own settings only; a folder cannot change it",
        ),
        Kind::Choice(&["never", "remote", "always"]),
    ),
    e("spelling.enabled", crate::i18n::tr("Underline misspelled words in prose files and in code comments"), Kind::Bool),
    e("spelling.checkComments", crate::i18n::tr("Check comments in code files too (prose files are always checked)"), Kind::Bool),
    // --- data ---
    e("data.indent", crate::i18n::tr("Spaces per level in the JSON and YAML written by Data: Convert To… and Data: Query…"), Kind::Number { min: 1., max: 8. }),
    e(
        "data.sortKeys",
        crate::i18n::tr("Sort object keys alphabetically in the output of Data: Convert To… and Data: Query… (off: keep the file's order)"),
        Kind::Bool,
    ),
    e("json.validate.enable", crate::i18n::tr("Check JSON and YAML files against their schema (problems, hover, suggestions)"), Kind::Bool),
    e("json.schemaDownload.enable", crate::i18n::tr("Download schemas from SchemaStore and cache them (off: only local and cached schemas)"), Kind::Bool),
    e("explorer.confirmDragAndDrop", crate::i18n::tr("Ask before moving a file or folder by dragging it in the explorer"), Kind::Bool),
    e("workbench.tree.guides", crate::i18n::tr("Draw the folder hierarchy lines in the explorer"), Kind::Bool),
    e("git.graph.showAuthor", crate::i18n::tr("Show the author name on Source Control graph rows"), Kind::Bool),
    e(
        "git.graph.view",
        crate::i18n::tr("Source Control graph view: graph (branch lanes), compact (one line per commit) or dates (grouped by day)"),
        Kind::Choice(&["graph", "compact", "dates"]),
    ),
    e("git.graph.showHash", crate::i18n::tr("Show the short commit hash on Source Control graph rows"), Kind::Bool),
    e("editor.editorconfig", crate::i18n::tr("Apply .editorconfig files (indent, line endings, final newline…)"), Kind::Bool),
    e("editor.inlayHints.enabled", crate::i18n::tr("Show type and parameter name hints from the language server"), Kind::Bool),
    e("editor.linkedEditing", crate::i18n::tr("Rename the matching HTML/XML tag while you edit one"), Kind::Bool),
    e("editor.codeLens", crate::i18n::tr("Show code lenses (reference counts, run/debug) above symbols"), Kind::Bool),
    e("editor.semanticHighlighting.enabled", crate::i18n::tr("Color symbols by their meaning, from the language server"), Kind::Bool),
    e(
        "editor.caseLocale",
        crate::i18n::tr("Language of Uppercase / Lowercase / Title Case: auto (Turkish rules when the text has ı İ ş ğ), tr (i ↔ İ, ı ↔ I) or en"),
        Kind::Choice(&["auto", "tr", "en"]),
    ),
    e("editor.fontLigatures", crate::i18n::tr("Draw programming ligatures (=>, !=, …) in the editor font"), Kind::Bool),
    e("emmet.triggerExpansionOnTab", crate::i18n::tr("Expand Emmet abbreviations (div.box>ul>li*3) with Tab"), Kind::Bool),
    e("diffEditor.renderSideBySide", crate::i18n::tr("Diff view side by side (off: inline)"), Kind::Bool),
    e("security.workspaceTrust.enabled", crate::i18n::tr("Ask before running tasks, tests or the debugger of an untrusted folder"), Kind::Bool),
    e(
        "security.workspaceTrust.startupPrompt",
        crate::i18n::tr("Ask whether to trust a folder when it opens: once, every time, or never"),
        Kind::Choice(&["once", "always", "never"]),
    ),
    e("modules.containers.enabled", crate::i18n::tr("Enable container environments (user settings only; disconnect containers before disabling)"), Kind::Bool),
    e(
        "modules.webPreview.enabled",
        crate::i18n::tr("Enable Web Preview for HTML, CSS and JavaScript (user settings only; stops servers when disabled)"),
        Kind::Bool,
    ),
    e("webPreview.port", crate::i18n::tr("Preview port (0: choose a free port automatically)"), Kind::Number { min: 0., max: 65535. }),
    e(
        "webPreview.host",
        crate::i18n::tr("Listen address (local: 127.0.0.1 or ::1; network: 0.0.0.0 or ::)"),
        Kind::Choice(&["127.0.0.1", "::1", "0.0.0.0", "::"]),
    ),
    e("webPreview.liveReload", crate::i18n::tr("Refresh the browser when saved preview files change"), Kind::Bool),
    e("webPreview.reloadInterval", crate::i18n::tr("Milliseconds between live preview checks"), Kind::Number { min: 250., max: 60000. }),
    e("webPreview.root", crate::i18n::tr("Served folder (empty: automatic; relative to the workspace, or an absolute path on the active host)"), Kind::Text),
];

/// The settings reference covers every platform. The page and picker share the same visible order.
pub fn platform_entries() -> impl Iterator<Item = &'static Entry> {
    CATALOG.iter().filter(|entry| cfg!(target_os = "linux") || entry.key != "window.stopRuntimeOnQuit")
}

pub fn entry(key: &str) -> Option<&'static Entry> {
    CATALOG.iter().find(|e| e.key == key)
}

/// The current (effective) value; with the user file and project layers applied.
pub fn current(s: &Settings, key: &str) -> Value {
    use serde_json::json;
    match key {
        "editor.fontSize" => json!(s.editor_font_size),
        "editor.lineHeight" => json!(s.editor_line_height),
        "editor.fontFamily" => json!(s.editor_font_family.clone().unwrap_or_default()),
        "editor.tabSize" => s.tab_size.map_or(Value::Null, |n| json!(n)),
        "editor.insertSpaces" => json!(s.insert_spaces.unwrap_or(true)),
        "editor.wordWrap" => json!(match (s.word_wrap, s.word_wrap_limit) {
            (false, _) => "off",
            (true, None) => "on",
            (true, Some((_, false))) => "wordWrapColumn",
            (true, Some((_, true))) => "bounded",
        }),
        "editor.wordWrapColumn" => json!(s.word_wrap_limit.map_or(80, |(c, _)| c)),
        "editor.cursorBlinking" => json!(if s.cursor_blinking { "blink" } else { "solid" }),
        "editor.mouseWheelZoom" => json!(s.mouse_wheel_zoom),
        "editor.dragAndDrop" => json!(s.drag_and_drop),
        "editor.multiCursorModifier" => json!(s.multi_cursor_modifier.as_str()),
        "editor.minimap.enabled" => json!(s.minimap),
        "editor.wordHighlight" => json!(s.word_highlight),
        "editor.indentGuides" => json!(s.indent_guides),
        "editor.formatOnSave" => json!(s.format_on_save),
        "editor.formatOnSaveMode" => json!(s.format_on_save_mode.as_str()),
        "editor.refactorPreview" => json!(s.refactor_preview.as_str()),
        "editor.formatOnPaste" => json!(s.format_on_paste),
        "editor.formatOnType" => json!(s.format_on_type),
        "editor.editorconfig" => json!(s.editorconfig),
        "editor.inlayHints.enabled" => json!(s.inlay_hints),
        "editor.linkedEditing" => json!(s.linked_editing),
        "security.workspaceTrust.enabled" => json!(s.workspace_trust),
        "security.workspaceTrust.startupPrompt" => json!(s.workspace_trust_prompt),
        "modules.containers.enabled" => json!(s.docker_enabled),
        "modules.webPreview.enabled" => json!(s.web_preview_enabled),
        "webPreview.port" => json!(s.web_preview.port),
        "webPreview.host" => json!(s.web_preview.host.to_string()),
        "webPreview.liveReload" => json!(s.web_preview.live_reload),
        "webPreview.reloadInterval" => json!(s.web_preview.reload_interval),
        "webPreview.root" => json!(s.web_preview.root),
        "editor.codeLens" => json!(s.code_lens),
        "editor.unicodeHighlight.enabled" => json!(s.unicode_highlight),
        "editor.semanticHighlighting.enabled" => json!(s.semantic_highlighting),
        "emmet.triggerExpansionOnTab" => json!(s.emmet),
        "editor.caseLocale" => json!(s.case_locale),
        "editor.fontLigatures" => json!(s.font_ligatures),
        "diffEditor.renderSideBySide" => json!(!s.diff_inline),
        "editor.autoClosingBrackets" => json!(s.auto_close_brackets),
        "editor.autoClosingTags" => json!(s.auto_close_tags),
        "markdown.editor.listContinuation" => json!(s.markdown_list_continuation),
        "markdown.editor.pasteUrlAsLink" => json!(s.markdown_paste_url_as_link),
        "editor.wordBasedSuggestions" => json!(s.word_based_suggestions),
        "files.autoSave" => json!(match s.auto_save {
            AutoSave::Off => "off",
            AutoSave::AfterDelay(_) => "afterDelay",
            AutoSave::OnFocusChange => "onFocusChange",
        }),
        "files.autoSaveDelay" => json!(match s.auto_save {
            AutoSave::AfterDelay(ms) => ms,
            _ => 1000,
        }),
        "files.trimTrailingWhitespace" => json!(s.trim_trailing_whitespace),
        "files.insertFinalNewline" => json!(s.insert_final_newline),
        "files.trimFinalNewlines" => json!(s.trim_final_newlines),
        "screencast.mode" => json!(s.screencast_mode.as_str()),
        "screencast.duration" => json!(s.screencast_duration),
        "files.hotExit" => json!(s.hot_exit),
        "localHistory.enabled" => json!(s.local_history),
        "localHistory.remote" => json!(s.local_history_remote.as_str()),
        "files.enableTrash" => json!(s.enable_trash),
        "files.fallbackEncoding" => json!(s.fallback_encoding.setting_name()),
        "explorer.autoReveal" => json!(s.auto_reveal),
        "explorer.compactFolders" => json!(s.compact_folders),
        "explorer.fileNesting.enabled" => json!(s.explorer_nesting.enabled),
        "explorer.sortOrder" => json!(s.sort_order),
        "explorer.openEditors" => json!(s.open_editors),
        "editor.renderWhitespace" => json!(s.render_whitespace),
        "editor.lineNumbers" => json!(s.line_numbers),
        "editor.cursorStyle" => json!(s.cursor_style),
        "editor.bracketPairColorization" => json!(s.bracket_colors),
        "editor.stickyScroll.enabled" => json!(s.sticky_scroll),
        "editor.colorDecorators" => json!(s.color_decorators),
        "workbench.iconTheme" => json!(s.icon_theme),
        "workbench.fontFamily" => json!(s.ui_font.clone().unwrap_or_default()),
        "keymap.preset" => json!(s.keymap_preset),
        "extensions.enabled" => json!(s.extensions_enabled),
        "extensions.autoUpdate" => json!(match s.extension_auto_update {
            ext_core::update::AutoUpdate::Off => "off",
            ext_core::update::AutoUpdate::Notify => "notify",
            ext_core::update::AutoUpdate::Install => "install",
        }),
        "workbench.editor.showTabs" => json!(s.show_tabs),
        "workbench.editor.highlightModifiedTabs" => json!(s.highlight_modified_tabs),
        "workbench.editor.limit.enabled" => json!(s.editor_limit_enabled),
        "workbench.editor.limit.value" => json!(s.editor_limit),
        "workbench.editor.centeredLayout" => json!(s.centered_layout),
        "workbench.editor.centeredLayoutWidth" => json!(s.centered_layout_width),
        "workbench.tabs.showIcons" => json!(s.tab_icons),
        "workbench.tabs.closeButton" => json!(s.tab_close),
        "workbench.reduceMotion" => json!(match s.reduce_motion {
            Some(true) => "on",
            Some(false) => "off",
            None => "auto",
        }),
        "workbench.breadcrumbs.enabled" => json!(s.breadcrumbs),
        "editor.cursorWidth" => json!(s.cursor_width),
        "editor.hover.enabled" => json!(s.hover_enabled),
        "editor.quickSuggestions" => json!(s.quick_suggestions),
        "workbench.statusBar.visible" => json!(s.status_bar),
        "workbench.activityBar.visible" => json!(s.activity_bar),
        "workbench.tree.indent" => json!(s.tree_indent),
        "explorer.confirmDelete" => json!(s.confirm_delete),
        "explorer.confirmDragAndDrop" => json!(s.confirm_drag_and_drop),
        "http.runOn" => json!(s.http_run_on),
        "http.confirmRequests" => json!(s.http_confirm),
        "ui.language" => json!(s.ui_language),
        "ui.scale" => settings::ui_scale_value(s.ui_scale),
        "update.check" => json!(s.update_check.as_str()),
        "spelling.enabled" => json!(s.spelling),
        "spelling.checkComments" => json!(s.spelling_comments),
        // --- data ---
        "data.indent" => json!(s.data_indent),
        "data.sortKeys" => json!(s.data_sort_keys),
        "json.validate.enable" => json!(s.schema_validate),
        "json.schemaDownload.enable" => json!(s.schema_download),
        "workbench.tree.guides" => json!(s.tree_guides),
        "git.graph.showAuthor" => json!(s.graph_show_author),
        "git.graph.showHash" => json!(s.graph_show_hash),
        "git.graph.view" => json!(s.graph_view),
        "search.smartCase" => json!(s.search_smart_case),
        "search.showLineNumbers" => json!(s.search_line_numbers),
        "search.collapseResults" => json!(s.search_collapse),
        "git.graph.limit" => json!(s.graph_limit),
        "git.timeline.limit" => json!(s.timeline_limit),
        "git.inlineBlame" => json!(s.inline_blame),
        "git.graph.allBranches" => json!(s.graph_all_branches),
        "editor.renderLineHighlight" => json!(if s.render_line_highlight { "line" } else { "none" }),
        "editor.matchBrackets" => json!(s.match_brackets),
        "editor.folding" => json!(s.folding),
        "search.maxResults" => json!(s.search_max_results),
        // --- git-sync ---
        "git.autofetch" => json!(s.git_autofetch),
        "git.autofetchPeriod" => json!(s.git_autofetch_period),
        "git.autoPull" => json!(s.git_auto_pull),
        "git.confirmSync" => json!(s.git_confirm_sync),
        "git.rebaseWhenSync" => json!(s.git_rebase_when_sync.setting_value()),
        "git.pruneOnFetch" => json!(s.git_prune_on_fetch),
        "git.pullTags" => json!(s.git_pull_tags),
        "git.fetchOnPull" => json!(s.git_fetch_on_pull),
        "git.postCommitCommand" => json!(s.git_post_commit),
        "git.enableSmartCommit" => json!(s.git_smart_commit),
        // --- structural ---
        "search.structural.maxFiles" => json!(s.search_structural_max_files),
        "terminal.allowClipboardWrite" => json!(s.terminal_allow_clipboard_write),
        "terminal.rightClick" => json!(s.terminal_right_click),
        "terminal.mouseHover" => json!(s.terminal_mouse_hover),
        "terminal.allowClearHistory" => json!(s.terminal_allow_clear_history),
        "terminal.images" => json!(s.terminal_images),
        "terminal.stickyScroll.enabled" => json!(s.terminal_sticky_scroll),
        "terminal.fontSize" => json!(s.terminal_font_size),
        "terminal.fontFamily" => json!(s.terminal_font_family.clone().unwrap_or_default()),
        // Through f64 an f32 1.2 would read 1.2000000476837158: two decimals are all the setting means.
        "terminal.lineHeight" => json!((f64::from(s.terminal_line_height) * 100.).round() / 100.),
        "terminal.scrollback" => json!(s.terminal_scrollback),
        "terminal.persistentScrollback" => json!(s.terminal_persistent_scrollback),
        "terminal.persistentSessionTimeout" => json!(s.terminal_persistent_session_timeout),
        "terminal.disconnectedSessionTimeout" => json!(s.terminal_disconnected_session_timeout),
        "terminal.scrollSensitivity" => json!(s.terminal_scroll_sensitivity),
        "terminal.sanitizePaste" => json!(s.terminal_sanitize_paste.as_str()),
        "terminal.confirmOnClose" => json!(s.terminal_confirm_close),
        "terminal.shellIntegration" => json!(s.terminal_shell_integration),
        "terminal.notifications" => json!(s.terminal_notifications),
        "terminal.history.persist" => json!(s.terminal_history_persist),
        "terminal.quickFixes.enabled" => json!(s.terminal_quick_fixes),
        "terminal.notificationSound" => json!(s.terminal_notification_sound),
        "terminal.systemNotifications" => json!(s.terminal_system_notifications.as_str()),
        "terminal.copyOnSelection" => json!(s.terminal_copy_on_selection),
        "workbench.panel.openFromMaximized" => json!(s.panel_open_from_maximized),
        "workbench.panel.firstTerminalMaximized" => json!(s.panel_first_terminal_maximized),
        "terminal.defaultProfile" => json!(s.terminal_default_profile.clone().unwrap_or_default()),
        "terminal.warnMultilinePaste" => json!(s.terminal_warn_multiline.as_str()),
        "terminal.shell" => json!(s.terminal_shell.clone().unwrap_or_default()),
        "window.stopRuntimeOnQuit" => json!(s.stop_runtime_on_quit),
        "window.restoreSession" => json!(s.restore_session),
        "window.startup" => json!(s.startup.id()),
        "ports.autoForward" => json!(s.ports_auto_forward),
        "ports.notifyForwards" => json!(s.ports_notify_forwards),
        "ports.localBind" => json!(if s.ports_local_bind == host::forward::LocalBind::All { "all" } else { "loopback" }),
        "lsp.enabled" => json!(s.lsp_enabled),
        "rust.profile" => json!(s.rust_build.profile.clone().unwrap_or_default()),
        "rust.target" => json!(s.rust_build.target.clone().unwrap_or_default()),
        "rust.targetDir" => json!(s.rust_build.target_dir.clone().unwrap_or_default()),
        "rust.noDefaultFeatures" => json!(s.rust_build.no_default_features),
        "rust.testRunner" => json!(s.rust_build.test_runner.name()),
        "rust.inlayHints.types" => json!(s.rust_build.hints.types),
        "rust.inlayHints.parameters" => json!(s.rust_build.hints.parameters),
        "rust.inlayHints.chaining" => json!(s.rust_build.hints.chaining),
        "rust.cargo.dependencyLookups" => json!(s.rust_dependency_lookups),
        "diagnostics.logLevel" => json!(s.log_level.name()),
        "compare.folders.maxFiles" => json!(s.compare_max_files),
        _ => Value::Null,
    }
}

fn show(v: &Value) -> String {
    match v {
        Value::Null => crate::i18n::t("auto").into(),
        Value::String(s) if s.is_empty() => crate::i18n::t("default").into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map_or(n.to_string(), |f| if f.fract() == 0. { format!("{}", f as i64) } else { format!("{f}") }),
        other => other.to_string(),
    }
}

/// Convert the entered text to the setting's type. Empty text: a value meaning "default"
/// instead of removing the key (empty string is ignored for strings, `null` for numbers).
pub fn parse_input(kind: Kind, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match kind {
        Kind::Number { min, max } => {
            if text.is_empty() {
                return Ok(Value::Null);
            }
            let n: f64 = text.parse().map_err(|_| format!("“{text}” is not a number"))?;
            if !(min..=max).contains(&n) {
                return Err(format!("Must be between {min} and {max}"));
            }
            Ok(if n.fract() == 0. { Value::from(n as i64) } else { Value::from(n) })
        }
        Kind::Text => Ok(if text.is_empty() { Value::Null } else { Value::String(text.to_string()) }),
        Kind::Bool => match text {
            "true" | "on" => Ok(Value::Bool(true)),
            "false" | "off" => Ok(Value::Bool(false)),
            _ => Err("true or false".into()),
        },
        Kind::Choice(opts) => opts.iter().find(|o| **o == text).map(|o| Value::String(o.to_string())).ok_or_else(|| format!("One of: {}", opts.join(", "))),
    }
}

/// Apply constraints specific to a setting before it is written from either settings UI.
pub fn parse_setting_input(key: &str, kind: Kind, text: &str) -> Result<Value, String> {
    let value = match parse_input(kind, text) {
        Err(_) if key == "ui.scale" => return Err(crate::i18n::t(settings::UI_SCALE_ERROR).into()),
        other => other?,
    };
    if matches!(key, "webPreview.port" | "webPreview.reloadInterval") && value.as_f64().is_some_and(|n| n.fract() != 0.) {
        return Err(crate::i18n::tf("{}: expected a whole number", &[&key]));
    }
    if key == "webPreview.root" && value.as_str().is_some_and(|s| s.chars().any(char::is_control)) {
        return Err(crate::i18n::tf("{}: path must not contain control characters", &[&key]));
    }
    Ok(value)
}

impl Workbench {
    /// "Preferences: Settings": the settings list (key, value, description).
    pub(super) fn show_settings_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_paths().is_none() {
            self.notify(NoticeSource::Settings, Notice::Info(crate::i18n::t("No settings folder on this machine.").to_string().into()));
            cx.notify();
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let s = cx.global::<Settings>().clone();
        let mut items = vec![PickItem {
            label: "theme".into(),
            detail: Some(crate::i18n::tf("{} · Color theme (opens the theme picker)", &[&s.theme]).into()),
            keys: None,
        }];
        items.extend(platform_entries().map(|e| {
            let v = current(&s, e.key);
            PickItem { label: e.key.into(), detail: Some(format!("{} · {}", show(&v), crate::i18n::t(e.about)).into()), keys: None }
        }));
        items.push(PickItem {
            label: crate::i18n::t("Open settings.jsonc").into(),
            detail: Some(crate::i18n::t("Every setting, with comments").into()),
            keys: None,
        });
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Search settings"), "", None, cx));
        self.show_overlay(picker, OverlayKind::Settings, window, cx);
    }

    /// The row chosen from the list (`index` 0: theme, then the catalog, the file last).
    pub(super) fn pick_setting(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == 0 {
            return self.select_theme(&super::SelectTheme, window, cx);
        }
        let Some(entry) = platform_entries().nth(index - 1) else {
            return self.open_settings(&super::OpenSettings, window, cx);
        };
        let now = current(cx.global::<Settings>(), entry.key);
        match entry.kind {
            Kind::Bool => self.write_setting(entry.key, Value::Bool(!now.as_bool().unwrap_or(false)), window, cx),
            Kind::Choice(opts) => {
                let items = opts
                    .iter()
                    .map(|o| PickItem { label: (*o).into(), detail: (now.as_str() == Some(*o)).then(|| crate::i18n::t("current").into()), keys: None })
                    .collect();
                let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], entry.key, "", None, cx));
                self.show_overlay(picker, OverlayKind::SettingChoice { key: entry.key, options: opts }, window, cx);
            }
            Kind::Number { .. } | Kind::Text => {
                let initial = match &now {
                    Value::Null => String::new(),
                    Value::String(s) => s.clone(),
                    v => show(v),
                };
                self.show_input(InputPurpose::Setting { key: entry.key }, crate::i18n::t("Set"), crate::i18n::t(entry.about), &initial, window, cx);
            }
        }
    }

    /// Write to the settings file (comments preserved) and apply immediately. `null`: back to default.
    pub(super) fn write_setting(&mut self, key: &str, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        if key == "modules.containers.enabled" && value != Value::Bool(true) && self.any_container_connected(cx) {
            self.notify(
                NoticeSource::Settings,
                Notice::Info(crate::i18n::t("Disconnect the container before disabling the container module. Your open files are kept.").into()),
            );
            cx.notify();
            return;
        }
        let Some((spath, _)) = self.config_paths() else { return };
        let result = settings::ensure_file(&spath, settings::TEMPLATE)
            .and_then(|_| std::fs::read_to_string(&spath))
            .and_then(|text| settings::set_value_in(&text, key, &value))
            .and_then(|new| crate::fsutil::write_atomic(&spath, new));
        match result {
            Ok(()) => {
                self.settings_file_written(&spath);
                // A stale message from the previous setting must not hide the new one; a reload warning wins.
                self.dismiss_notice();
                self.reload_config(window, cx);
                if self.toast_is_none() {
                    let shown = if value.is_null() { crate::i18n::t("default").into() } else { show(&value) };
                    self.notify(NoticeSource::Settings, Notice::Info(format!("{key}: {shown}").into()));
                }
            }
            Err(e) => {
                // A file refused for what is in it stays refused until it is edited: it is shown instead of offering to try again.
                let retry = (e.kind() != std::io::ErrorKind::InvalidData).then(|| Self::write_setting_retry(&spath, key, &value));
                self.report_settings_file_failed(&spath, &e, Verb::Write, retry);
            }
        }
        cx.notify();
    }

    /// The value entered after the picker closed.
    pub(super) fn finish_setting_input(&mut self, key: &'static str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = entry(key) else { return };
        match parse_setting_input(key, entry.kind, &text) {
            Ok(v) => self.write_setting(key, v, window, cx),
            Err(e) => {
                self.notify(NoticeSource::Settings, Notice::Error(format!("{key}: {e}").into()));
                cx.notify();
            }
        }
    }

    pub(super) fn apply_rust_setup(&mut self, _: &ApplyRustSetup, window: &mut Window, cx: &mut Context<Self>) {
        self.change_rust_setup(false, window, cx);
    }

    pub(super) fn reset_rust_setup(&mut self, _: &ResetRustSetup, window: &mut Window, cx: &mut Context<Self>) {
        self.change_rust_setup(true, window, cx);
    }

    /// Replaces `settings.jsonc` with the current template once confirmed, keeping the old file next to it as a backup.
    pub(super) fn reset_settings(&mut self, _: &ResetSettings, window: &mut Window, cx: &mut Context<Self>) {
        let Some((spath, _)) = self.config_paths() else { return };
        let answer = crate::questions::reset_settings(&spath.display().to_string()).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                match write_default_settings(&spath) {
                    Ok(backup) => {
                        if let Some(Page::Settings(page)) = &this.tabs.page {
                            page.update(cx, |page, _| page.discard_drafts());
                        }
                        match backup {
                            Some(b) => this.notify(
                                NoticeSource::Settings,
                                Notice::Info(crate::i18n::tf("Settings reset. The old file is kept as {}", &[&b.display()]).into()),
                            ),
                            None => this.dismiss_notice(),
                        }
                        this.reload_config(window, cx);
                    }
                    Err(e) => this.report_settings_file_failed(&spath, &e, Verb::Write, None),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows the exact change to `settings.jsonc` and writes it once confirmed, if the file did not change meanwhile.
    fn change_rust_setup(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((spath, _)) = self.config_paths() else { return };
        let text = match settings::ensure_file(&spath, settings::TEMPLATE).and_then(|_| std::fs::read_to_string(&spath)) {
            Ok(text) => text,
            Err(e) => {
                self.report_settings_file_failed(&spath, &e, Verb::Read, None);
                return cx.notify();
            }
        };
        let (new, diff) = match rust_setup_change(&text, cx.global::<Settings>(), reset) {
            Ok(change) => change,
            Err(e) => {
                self.report_settings_file_failed(&spath, &e, Verb::Write, None);
                return cx.notify();
            }
        };
        if diff.is_empty() {
            let done =
                if reset { crate::i18n::t("settings.jsonc has no Rust setup to reset.") } else { crate::i18n::t("settings.jsonc already has the Rust setup.") };
            self.notify(NoticeSource::Settings, Notice::Info(done.into()));
            return cx.notify();
        }
        let answer = crate::questions::rust_setup(reset, &diff).ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let unchanged = std::fs::read_to_string(&spath).is_ok_and(|now| now == text);
                match if unchanged {
                    crate::fsutil::write_atomic(&spath, new)
                } else {
                    Err(std::io::Error::other(crate::i18n::t("the file changed; try again")))
                } {
                    Ok(()) => {
                        this.dismiss_notice();
                        this.reload_config(window, cx);
                    }
                    Err(e) => this.report_settings_file_failed(&spath, &e, Verb::Write, None),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

gpui::actions!(workbench, [ApplyRustSetup, ResetRustSetup, ResetSettings]);

/// Writes the template over `path`, first copying an existing file to `settings.backup-<unix seconds>.jsonc` beside it
/// (`-<n>` added when that name is taken, so a second reset never overwrites the first backup).
pub fn write_default_settings(path: &std::path::Path) -> std::io::Result<Option<std::path::PathBuf>> {
    let backup = if path.exists() {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let name = |n: u32| if n == 0 { format!("settings.backup-{secs}.jsonc") } else { format!("settings.backup-{secs}-{n}.jsonc") };
        let backup = (0..).map(|n| path.with_file_name(name(n))).find(|p| !p.exists()).expect("a free backup name");
        std::fs::copy(path, &backup)?;
        Some(backup)
    } else {
        None
    };
    crate::fsutil::write_atomic(path, settings::TEMPLATE)?;
    Ok(backup)
}

/// `text` with the Rust setup written (`reset`: removed), and the unified diff of that change (empty: no change).
/// Text that is not an object is refused, as by `set_path_in`.
pub fn rust_setup_change(text: &str, s: &Settings, reset: bool) -> std::io::Result<(String, String)> {
    let mut new = text.to_string();
    for (path, v) in settings::rust_setup(s).iter() {
        new = settings::set_path_in(&new, path, (!reset).then_some(v))?;
    }
    if reset {
        for path in &settings::RUST_ANALYZER_RETIRED {
            new = settings::set_path_in(&new, path, None)?;
        }
    }
    if new == text {
        return Ok((new, String::new()));
    }
    let diff = similar::TextDiff::from_lines(text, &new).unified_diff().context_radius(1).to_string();
    Ok((new, diff))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_entry_has_a_current_value_and_parses_back() {
        let s = Settings::default();
        for e in CATALOG {
            let v = current(&s, e.key);
            assert!(!v.is_null() || matches!(e.kind, Kind::Number { .. }), "{} yields no value", e.key);
            // The settings file must read this value and produce the same setting.
            if !v.is_null() {
                let text = settings::set_value_in("{}", e.key, &v).unwrap();
                let (parsed, warnings) = settings::parse_layers(&text, &[]).unwrap();
                assert!(warnings.is_empty(), "{}: {warnings:?}", e.key);
                assert_eq!(current(&parsed, e.key), v, "{}", e.key);
            }
        }
    }

    #[test]
    fn input_is_checked_against_the_kind() {
        let n = Kind::Number { min: 6., max: 48. };
        assert_eq!(parse_input(n, "14"), Ok(Value::from(14)));
        assert_eq!(parse_input(n, "13.5"), Ok(Value::from(13.5)));
        assert!(parse_input(n, "99").is_err());
        assert!(parse_input(n, "büyük").is_err());
        assert_eq!(parse_input(n, ""), Ok(Value::Null));
        assert_eq!(parse_input(Kind::Text, " /bin/zsh "), Ok(Value::from("/bin/zsh")));
        assert!(parse_input(Kind::Choice(&["a", "b"]), "c").is_err());
    }
}

#[path = "workbench_profiles.rs"]
pub(crate) mod profiles_glue;

#[cfg(test)]
#[path = "rust_setup_tests.rs"]
mod rust_setup_tests;
