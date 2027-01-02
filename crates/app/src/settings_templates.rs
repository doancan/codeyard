//! The files created on first launch: every setting with its comment, and the keyboard shortcuts file.

use std::path::PathBuf;

pub fn config_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("CODEYARD_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    if cfg!(windows) { dirs::config_dir().map(|d| d.join(host::ssh::APP_DIR)) } else { dirs::home_dir().map(|d| d.join(".config").join(host::ssh::APP_DIR)) }
}

/// Create from the template if the file does not exist.
pub fn ensure_file(path: &PathBuf, template: &str) -> std::io::Result<()> {
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, template)?;
    }
    Ok(())
}

/// File created on first launch: every setting with its comment.
pub const TEMPLATE: &str = r##"// codeyard settings. Saved changes apply immediately.
// Comments and trailing commas are fine.
{
  // "auto" follows the system (Codeyard Dark / Codeyard Light), or a theme id:
  // codeyard-dark, codeyard-light, midnight, daylight, dracula, one-dark, nord, solarized-dark, solarized-light,
  // github-dark, github-light, catppuccin-mocha, catppuccin-latte, tokyo-night, gruvbox-dark, rose-pine, rose-pine-dawn,
  // everforest-dark, kanagawa-wave, high-contrast-dark, high-contrast-light,
  // user:<file name>
  "theme": "auto",
  // Optional HTML/CSS/JS preview. No server runs until explicitly started.
  "modules.webPreview.enabled": false,
  // Web Preview options (user settings only). A running preview restarts when changed.
  // 0 selects a free port. A fixed port must be available.
  "webPreview.port": 0,
  // 127.0.0.1 or ::1: this computer. 0.0.0.0 or :: also allow network connections.
  "webPreview.host": "127.0.0.1",
  "webPreview.liveReload": true,
  // Milliseconds between browser checks (250–60000).
  "webPreview.reloadInterval": 1000,
  // Empty: automatic. Relative to the workspace, or an absolute path on the active host.
  "webPreview.root": "",

  // "editor.fontFamily": "JetBrains Mono",
  // Default: 12 (line 18) on macOS, 14 (line 20) on Windows and Linux.
  // "editor.fontSize": 12,
  // "editor.lineHeight": 18,
  // Leave out to detect from each file.
  // "editor.tabSize": 4,
  // "editor.insertSpaces": true,
  // Only for the files of one language (Preferences: Configure Language Settings…).
  // "[rust]": { "editor.tabSize": 4, "editor.formatOnSave": true },
  "editor.wordHighlight": true,
  "editor.indentGuides": true,
  // "on" wraps long lines at the window edge (toggle with ⌥Z).
  "editor.wordWrap": "off",
  // "solid" stops the cursor from blinking (it also settles after ~5 s idle, which lets
  // the GPU release its frame buffers).
  "editor.cursorBlinking": "blink",
  // Cmd/Ctrl + mouse wheel zooms the editor text (View: Editor Font Zoom In / Out / Reset do the same; a zoom is not saved).
  "editor.mouseWheelZoom": false,
  // Drag selected text to move it (hold Alt on macOS, Ctrl elsewhere, to copy); Escape cancels.
  "editor.dragAndDrop": true,
  // "alt": Alt-click adds a cursor, Cmd/Ctrl-click goes to the definition. "ctrlCmd": the other way round.
  "editor.multiCursorModifier": "alt",
  // Files without a language server suggest words from the file (after two letters).
  "editor.wordBasedSuggestions": true,
  // Vertical rulers at these columns, e.g. [80, 120].
  "editor.rulers": [],
  // "none", "boundary" (all but single spaces between words), "all"
  "editor.renderWhitespace": "none",
  // "on", "off", "relative" (distance from the cursor line)
  "editor.lineNumbers": "on",
  // "line", "block", "underline"
  "editor.cursorStyle": "line",
  // Matching brackets are colored by nesting depth.
  "editor.bracketPairColorization": true,
  // The line of the enclosing function or class stays pinned at the top while you scroll.
  "editor.stickyScroll.enabled": true,
  // A color swatch next to #rrggbb values.
  "editor.colorDecorators": true,

  // The line with the cursor is highlighted: "line" or "none".
  "editor.renderLineHighlight": "line",
  // The bracket matching the one at the cursor is highlighted.
  "editor.matchBrackets": true,
  // Fold arrows in the gutter.
  "editor.folding": true,
  // Width of the line cursor (px).
  "editor.cursorWidth": 2,
  // Tooltips when the mouse rests on a word (language server).
  "editor.hover.enabled": true,
  // Suggestions pop up while you type (false: only on Ctrl+Space).
  "editor.quickSuggestions": true,
  // Treat files as another language: { "*.tpl": "html", "Jenkinsfile": "groovy" }.
  // "files.associations": {},
  // Extra globs skipped by search (on top of files.exclude).
  // "search.exclude": ["**/dist", "*.min.js"],

  // File and folder icons: "material", "catppuccin", "vscode", "seti", "prism", "line", "none"
  "workbench.iconTheme": "material",
  "workbench.statusBar.visible": true,
  "workbench.activityBar.visible": true,
  // UI font for the whole window (the editor has its own "editor.fontFamily").
  // "workbench.fontFamily": "Inter",
  "workbench.editor.showTabs": true,
  // A coloured line on the top edge of a tab with unsaved changes.
  "workbench.editor.highlightModifiedTabs": false,
  // Keep at most "value" tabs (1-100) in a group: opening another closes the least recently used saved, unpinned tab.
  "workbench.editor.limit.enabled": false,
  "workbench.editor.limit.value": 10,
  // Center the editor while one editor group is shown; the width of the column (400-3000 px).
  "workbench.editor.centeredLayout": false,
  "workbench.editor.centeredLayoutWidth": 900,
  "workbench.tabs.showIcons": true,
  // "hover" (the x shows on the active tab or on hover), "always", "off"
  "workbench.tabs.closeButton": "hover",
  // "on" leaves out animations (blinking cursor, spinners, sliding panels); "auto" follows the system's
  // Reduce motion setting (macOS, Windows).
  "workbench.reduceMotion": "auto",
  "workbench.breadcrumbs.enabled": true,
  // Override any color of the theme (roles: bg, surface, accent, text, syntax-keyword …).
  // "[theme name]": { … } applies to that theme only.
  // "workbench.colorCustomizations": { "accent": "#ff8800", "[Quarry]": { "syntax-string": "#a6e22e" } },
  // Indent of each folder level in the explorer (px).
  "workbench.tree.indent": 16,

  // Ask before moving a file to the Trash (permanent deletes always ask).
  "explorer.confirmDelete": true,
  // Ask before moving a file or folder by dragging it in the explorer.
  "explorer.confirmDragAndDrop": true,
  // Vertical hierarchy lines under every folder arrow in the explorer.
  "workbench.tree.guides": true,
  // Source Control graph rows: show the author name and the short hash.
  "git.graph.showAuthor": true,
  "git.graph.showHash": false,
  // Source Control graph view: "graph" (lanes), "compact" (one line per commit) or "dates" (grouped by day).
  "git.graph.view": "graph",
  // A query without capital letters ignores case; one with capitals matches case.
  "search.smartCase": false,
  "search.showLineNumbers": true,
  // "auto", "alwaysCollapse", "alwaysExpand": results start folded or open.
  "search.collapseResults": "auto",

  // Data: Convert To… and Data: Query…: spaces per level in JSON and YAML, and sorted keys (false keeps file order).
  "data.indent": 2,
  "data.sortKeys": false,

  // Commits drawn in the Source Control graph, and listed in the explorer's Timeline.
  "git.graph.limit": 300,
  "git.timeline.limit": 100,
  // Who last changed the cursor line, and when, shown faintly at the end of the line.
  "git.inlineBlame": true,
  // The graph starts with every branch (false: only the current branch).
  "git.graph.allBranches": true,

  // What "editor.formatOnSave" formats: "file", "modifications" (only the lines changed since the last commit; a new
  // file counts as changed) or "modificationsIfAvailable" (those lines in a repository, else the whole file).
  "editor.formatOnSaveMode": "file",
  // Language-server actions run on save, before formatting (e.g. sort and drop unused imports).
  // "editor.codeActionsOnSave": { "source.organizeImports": "explicit", "source.fixAll": "explicit" },
  "files.trimTrailingWhitespace": false,
  "files.insertFinalNewline": false,
  "files.trimFinalNewlines": false,
  // "off", "afterDelay", "onFocusChange"
  "files.autoSave": "off",
  "files.autoSaveDelay": 1000,
  // Keystroke display (Help: Toggle Keystroke Display): "shortcuts" (key combinations, Esc, Enter, F-keys) or "all"; how long keys
  // stay on screen in ms (500-10000). Nothing is shown in a password prompt, and a terminal only shows shortcuts.
  "screencast.mode": "shortcuts",
  "screencast.duration": 1500,
  // The active file is selected (and its folders opened) in the file tree.
  "explorer.autoReveal": true,
  // Folders that only hold one folder show as one row: "src/main/java".
  "explorer.compactFolders": true,
  // "default" (folders first), "filesFirst", "mixed", "type" (by extension)
  "explorer.sortOrder": "default",
  // The list of open files above the folder tree.
  "explorer.openEditors": true,
  // Hidden in the file tree, skipped by search and Go to File.
  "files.exclude": [".git", ".DS_Store"],
  // Unsaved changes survive quitting and crashes.
  "files.hotExit": true,
  // A copy of a file is kept on every save, so a change that never reached Git can be brought back. Secret files (.env,
  // private keys, certificates) are never copied; "localHistory.exclude" adds more.
  "localHistory.enabled": true,
  // "localHistory.exclude": ["*.secret.yaml", "**/private/**"],
  // Copies of a server's files on this computer: "ask" (once per server), "keep" or "off".
  "localHistory.remote": "ask",
  // Deleted local files go to the Trash instead of being deleted for good (SSH hosts have none: deletes there are
  // always permanent). Off by default: a delete is permanent and asks first.
  "files.enableTrash": false,
  // Files that are not UTF-8 (and have no BOM) are read as: "windows1254"
  // (Turkish), "iso88599" or "iso88591". They are saved back the same way.
  "files.fallbackEncoding": "windows1254",

  "search.maxResults": 2000,
  // --- git-sync ---
  // Fetch in the background while the window is in front, every this many seconds (30 or more). Not in folders you have not trusted.
  "git.autofetch": true,
  "git.autofetchPeriod": 180,
  // Fast-forward a branch that is only behind its upstream, by itself, after a fetch: "off", "open" (a repository's first fetch
  // in a session) or "always". Never with changes in tracked files, commits of its own, or a merge or rebase half done. Your own
  // settings only: a folder cannot change it.
  "git.autoPull": "off",
  // Ask before Sync pulls or pushes (your own settings only: a folder cannot change it).
  "git.confirmSync": false,
  // How a pull joins diverged branches: "git" (as git is configured: pull.rebase, branch.<name>.rebase, pull.ff; a merge
  // when none is set), "rebase" or "merge".
  "git.rebaseWhenSync": "git",
  // Fetch drops remote branches that no longer exist, pull also fetches all tags, and fetchOnPull fetches every remote first.
  "git.pruneOnFetch": true,
  "git.pullTags": true,
  "git.fetchOnPull": false,
  // "none", "push" or "sync" after every commit (your own settings only).
  "git.postCommitCommand": "none",
  // Commit all tracked changes when nothing is staged (false: stage first).
  "git.enableSmartCommit": true,
  // --- structural ---
  // Most files a structural search reads and parses (the rest are left out and the results say so).
  "search.structural.maxFiles": 5000,

  // Compare Folders: globs skipped on both sides, and how many entries per side before it stops.
  // "compare.folders.ignore": [".git", "node_modules", "target"],
  // "compare.folders.maxFiles": 50000,

  // "terminal.shell": "/bin/zsh",
  // Default: 12 on macOS, 14 on Windows and Linux.
  // "terminal.fontSize": 12,
  // Empty: the editor's font. Name a patched font here if the shell prompt draws icons.
  // "terminal.fontFamily": "MesloLGS NF",
  // Row height as a multiple of the font size (1 to 2).
  "terminal.lineHeight": 1.2,
  "terminal.scrollback": 50000,
  // Lines of each terminal's history kept for the next start, as plain text (0: none). Terminals always come back as
  // new shells: nothing is run again.
  // "terminal.persistentScrollback": 0,
  // Minutes the terminals of a window keep running after Codeyard quits, crashes or is killed, so the next start takes
  // them back (0: they end with the app; at most 1440).
  // "terminal.persistentSessionTimeout": 5,
  // Minutes an SSH project's terminals keep running on the server when the connection drops, and Codeyard keeps trying to
  // reconnect (at least 5). The server cannot tell a lost network from a crash of this computer, so what you ran goes on
  // that long after one too (0: terminals end when the connection drops; at most 1440).
  // "terminal.disconnectedSessionTimeout": 180,
  "terminal.scrollSensitivity": 2,
  // When programs in the terminal may write to the clipboard (OSC 52). "copy": only right after you copy in the program (let go
  // of a drag or a double-click in it, or press Ctrl+C), as Claude Code does over SSH; a file you cat cannot replace what you
  // copied. "always" or "off".
  // "terminal.allowClipboardWrite": "copy",
  // A right click opens the terminal's menu, also in programs that read the mouse (Claude Code, vim, tmux, htop); "program"
  // gives it to such a program instead (Shift or ⌥ still opens the menu). A middle click goes to such a program anyway.
  // "terminal.rightClick": "menu",
  // true: programs that read the mouse are also told where the pointer moves without a click (menus in Claude Code then
  // select the line under the pointer).
  // "terminal.mouseHover": false,
  // Pasting: "auto" and "always" remove control characters (a pasted Ctrl+C would run the line behind it), "off" keeps
  // them; bracketed-paste markers inside pasted text are always removed. A paste of several lines asks first
  // ("unbracketed": when the shell would run each line at once, then also for one line with its line break; "always" or "never").
  // Closing a terminal, its window or Codeyard asks first while a coding agent runs in it ("agent"). For a single terminal,
  // "running" also asks when any program other than the shell is in the foreground, and "always" every time; "never" asks nothing.
  // "terminal.confirmOnClose": "agent",
  // Profiles for new terminals, per operating system of the machine they run on; "args" replace the login flag.
  // "terminal.profiles.macos": { "zsh": { "path": "/bin/zsh" }, "bash": { "path": "/bin/bash", "args": ["-l"], "env": { "LANG": "en_US.UTF-8" }, "color": "info" } },
  // "terminal.defaultProfile": "zsh",
  // Recent commands and folders (Terminal: Run Recent Command…, Go to Recent Directory…) are kept per workspace for the
  // next start; false keeps them for the session only. Commands starting with a space are never kept.
  // "terminal.history.persist": true,
  // A failed command with a usual way out gets a light bulb on its mark (Terminal: Show Quick Fixes); a fix is typed, never run.
  // "terminal.quickFixes.enabled": true,
  // Pictures programs draw in the terminal (Kitty's graphics protocol: Claude Code, chafa, timg); false shows blanks instead.
  // "terminal.images": true,
  // The command whose output you are reading stays pinned at the top while its prompt is above the view; a click scrolls to it.
  // "terminal.stickyScroll.enabled": true,
  // While a terminal has the focus, function keys, Ctrl+letter and Alt+letter go to its program. Commands listed here keep
  // their shortcut there too (command ids as in keybindings.jsonc).
  // "terminal.commandsToSkipShell": ["workbench.quickOpen", "debug.start"],
  // "terminal.sanitizePaste": "auto",
  // "terminal.warnMultilinePaste": "unbracketed",

  // true: a message with the address when a port of an SSH host is forwarded. The Ports tab lists the addresses either way.
  // "ports.notifyForwards": false,
  // Ports forwarded from SSH hosts listen on this computer only ("loopback") or on every network interface ("all",
  // reachable from other computers).
  // "ports.localBind": "loopback",
  // Per port or range: a label, the protocol ("http", "https" or "tcp") and what happens when the port is detected
  // ("notify", "silent", "openBrowser" or "ignore").
  // "ports.rules": { "3000": { "label": "web", "onForward": "openBrowser" }, "9000-9100": { "onForward": "ignore" } },

  // What opens when you start the app without a folder: "welcome" (the start page; recent folders and SSH
  // hosts are listed, nothing reconnects by itself), "continue" (like a browser: the last folder or SSH
  // host and its tabs come back) or "blank" (an empty window).
  "window.startup": "welcome",
  // Bring a folder's tabs back whenever you open that folder. Unsaved changes come back either way (files.hotExit).
  "window.restoreSession": true,

  // Language servers run where the files are (locally or on the SSH host).
  // Defaults: rust-analyzer, clangd, gopls, pyright-langserver, typescript-language-server, jdtls, csharp-ls, intelephense,
  // ruby-lsp, kotlin-language-server, sourcekit-lsp, lua-language-server, bash-language-server, vscode-html/css-language-server.
  // Keys: rust c go python typescript java csharp php ruby kotlin swift lua bash html css (opt-in: json yaml toml).
  // "lsp.servers": { "python": { "command": "pylsp", "args": [] }, "go": null },
  // Server settings, without replacing the server: "lsp.servers": { "rust": { "settings": { "rust-analyzer.check.command": "clippy" } } },
  // "Preferences: Apply Rust Setup…" writes a common Rust setup here after showing the exact changes; "Preferences:
  // Reset Rust Setup…" removes it again.
  "lsp.enabled": true,
}
"##;

/// The optional Rust setup: (path into settings.jsonc, value). Clippy for checks, rustfmt (through rust-analyzer) on save, and an output folder of its own for
/// checks (inside the target directory, `rust.targetDir` or Cargo's) so they do not wait for builds. Reset removes these.
pub fn rust_setup(s: &crate::settings::Settings) -> Vec<(Vec<&'static str>, serde_json::Value)> {
    use serde_json::json;
    let ra = |key| vec!["lsp.servers", "rust", "settings", key];
    let mut setup = vec![
        (ra("rust-analyzer.check.command"), json!("clippy")),
        (ra("rust-analyzer.cargo.targetDir"), json!(true)),
        (vec!["editor.formatters", "rust"], json!("lsp")),
        (vec!["editor.formatOnSave"], json!(true)),
    ];
    // Analysis and checks follow the target Run and Debug build for (`rust.target`).
    if let Some(target) = &s.rust_build.target {
        setup.push((ra("rust-analyzer.cargo.target"), json!(target)));
    }
    setup
}

/// The rust-analyzer settings Reset removes although the setup does not always write them: the target when `rust.target` is
/// set (even after it was cleared), and the Cargo features older versions copied from `rust.features` (rust-analyzer follows
/// `rust.features` on its own now).
pub const RUST_ANALYZER_RETIRED: [[&str; 4]; 3] = [
    ["lsp.servers", "rust", "settings", "rust-analyzer.cargo.target"],
    ["lsp.servers", "rust", "settings", "rust-analyzer.cargo.features"],
    ["lsp.servers", "rust", "settings", "rust-analyzer.cargo.noDefaultFeatures"],
];

pub const KEYBINDINGS_TEMPLATE: &str = r#"// codeyard keyboard shortcuts. These are added on top of the defaults.
// "when" is optional: Editor, FileTree, Terminal, Picker, Workbench...
// Use "command": null to turn a default shortcut off.
// Commands: run "Preferences: Open Keyboard Shortcuts" to see this file; the full
// list is in the command palette (⇧⌘P) and in README.md.
[
  // { "key": "cmd-shift-d", "command": "editor.selectAll", "when": "Editor" },
  // { "key": "ctrl-g", "command": null, "when": "Workbench" },
]
"#;
