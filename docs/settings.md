# Settings reference

<!-- Generated from crates/app/src/workbench_settings.rs and settings_docs.rs. Do not edit by hand:
run `UPDATE_DOCS=1 cargo test -p app docs_reference` after changing a setting. -->

Settings live in `~/.config/codeyard/settings.jsonc` (comments and trailing commas are fine); a folder can override them in
`.codeyard/settings.jsonc` or `.vscode/settings.json`. Every setting below can also be changed in the Settings page (⌘,)
unless it is listed under *File-only settings*. A wrong value never breaks the app: that key keeps its default and the
status bar reports it.

## `compare`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `compare.folders.maxFiles` | number 100–5000000 | `50000` | Most files Compare: Folders… reads on each side before it stops and says so |

## `data`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `data.indent` | number 1–8 | `2` | Spaces per level in the JSON and YAML written by Data: Convert To… and Data: Query… |
| `data.sortKeys` | `true` / `false` | `false` | Sort object keys alphabetically in the output of Data: Convert To… and Data: Query… (off: keep the file's order) |

## `diagnostics`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `diagnostics.logLevel` | `error`, `warn`, `info`, `debug` | `info` | What the log file records: error, warn, info or debug (debug is for bug reports). Your own settings only |

## `diffEditor`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `diffEditor.renderSideBySide` | `true` / `false` | `true` | Diff view side by side (off: inline) |

## `editor`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `editor.autoClosingBrackets` | `true` / `false` | `true` | Insert the closing bracket or quote |
| `editor.autoClosingTags` | `true` / `false` | `true` | Insert the closing tag when an HTML/XML/JSX tag is opened |
| `editor.bracketPairColorization` | `true` / `false` | `true` | Color matching brackets by nesting depth |
| `editor.caseLocale` | `auto`, `tr`, `en` | `auto` | Language of Uppercase / Lowercase / Title Case: auto (Turkish rules when the text has ı İ ş ğ), tr (i ↔ İ, ı ↔ I) or en |
| `editor.codeLens` | `true` / `false` | `true` | Show code lenses (reference counts, run/debug) above symbols |
| `editor.colorDecorators` | `true` / `false` | `true` | Show a color swatch next to #rrggbb values |
| `editor.cursorBlinking` | `blink`, `solid` | `blink` | Cursor animation |
| `editor.cursorStyle` | `line`, `block`, `underline` | `line` | Shape of the cursor |
| `editor.cursorWidth` | number 1–8 | `2` | Width of the line cursor (px) |
| `editor.dragAndDrop` | `true` / `false` | `true` | Drag selected text to another place, also to another editor (hold Option on macOS, Ctrl elsewhere, to copy it; Escape cancels) |
| `editor.editorconfig` | `true` / `false` | `true` | Apply .editorconfig files (indent, line endings, final newline…) |
| `editor.folding` | `true` / `false` | `true` | Show fold arrows in the gutter |
| `editor.fontFamily` | text | empty | Editor font (empty: built-in monospace) |
| `editor.fontLigatures` | `true` / `false` | `false` | Draw programming ligatures (=>, !=, …) in the editor font |
| `editor.fontSize` | number 6–48 | `13` on macOS, `14` on Windows and Linux | Font size of the editor |
| `editor.formatOnPaste` | `true` / `false` | `false` | Format pasted text with the language server |
| `editor.formatOnSave` | `true` / `false` | `false` | Format with the language server when saving |
| `editor.formatOnSaveMode` | `file`, `modifications`, `modificationsIfAvailable` | `file` | What a save formats: the whole file, only the lines changed since the last commit (modifications), or those lines when the file is in a repository and the whole file otherwise (modificationsIfAvailable) |
| `editor.formatOnType` | `true` / `false` | `false` | Let the language server format while typing }, ; or Enter |
| `editor.hover.enabled` | `true` / `false` | `true` | Show a tooltip when the mouse rests on a word |
| `editor.indentGuides` | `true` / `false` | `true` | Show indent guides |
| `editor.inlayHints.enabled` | `true` / `false` | `true` | Show type and parameter name hints from the language server |
| `editor.insertSpaces` | `true` / `false` | `true` | Indent with spaces instead of tabs |
| `editor.lineHeight` | number 10–80 | `20` on macOS, `20` on Windows and Linux | Line height in pixels |
| `editor.lineNumbers` | `on`, `off`, `relative` | `on` | Line numbers in the gutter |
| `editor.linkedEditing` | `true` / `false` | `true` | Rename the matching HTML/XML tag while you edit one |
| `editor.matchBrackets` | `true` / `false` | `true` | Highlight the matching bracket |
| `editor.minimap.enabled` | `true` / `false` | `true` | Show the minimap |
| `editor.mouseWheelZoom` | `true` / `false` | `false` | Zoom the editor text with Cmd/Ctrl + mouse wheel (the editor zoom commands do the same; a zoom is not saved) |
| `editor.multiCursorModifier` | `alt`, `ctrlCmd` | `alt` | The key that adds a cursor when you click: alt (Cmd/Ctrl-click goes to the definition) or ctrlCmd (Alt-click goes to the definition) |
| `editor.quickSuggestions` | `true` / `false` | `true` | Suggestions pop up while typing (off: only Ctrl+Space) |
| `editor.refactorPreview` | `auto`, `always`, `never` | `auto` | Review a language server's rename or quick fix before it is applied: auto (when it changes several files or moves, creates or deletes files), always or never (file operations are always reviewed) |
| `editor.renderLineHighlight` | `line`, `none` | `line` | Highlight the line with the cursor |
| `editor.renderWhitespace` | `none`, `boundary`, `all` | `none` | Show spaces and tabs as marks |
| `editor.semanticHighlighting.enabled` | `true` / `false` | `true` | Color symbols by their meaning, from the language server |
| `editor.stickyScroll.enabled` | `true` / `false` | `true` | Pin the enclosing function or class line while scrolling |
| `editor.tabSize` | number 1–16 | detected | Spaces per indent level (empty: detect per file) |
| `editor.unicodeHighlight.enabled` | `true` / `false` | `true` | Box invisible and look-alike Unicode characters (zero-width spaces, bidi controls, Cyrillic letters inside Latin words) |
| `editor.wordBasedSuggestions` | `true` / `false` | `true` | Suggest words from the file when there is no language server |
| `editor.wordHighlight` | `true` / `false` | `true` | Highlight other uses of the word under the cursor |
| `editor.wordWrap` | `off`, `on`, `wordWrapColumn`, `bounded` | `off` | Wrap long lines: at the window edge (on), at a column (wordWrapColumn) or at whichever comes first (bounded) |
| `editor.wordWrapColumn` | number 1–1000 | `80` | Column where lines wrap with wordWrapColumn or bounded |

## `emmet`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `emmet.triggerExpansionOnTab` | `true` / `false` | `true` | Expand Emmet abbreviations (div.box>ul>li*3) with Tab |

## `explorer`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `explorer.autoReveal` | `true` / `false` | `true` | Select the active file in the explorer |
| `explorer.compactFolders` | `true` / `false` | `true` | Show folders that only hold one folder as one row |
| `explorer.confirmDelete` | `true` / `false` | `true` | Ask before a delete that can be undone (files.enableTrash) |
| `explorer.confirmDragAndDrop` | `true` / `false` | `true` | Ask before moving a file or folder by dragging it in the explorer |
| `explorer.fileNesting.enabled` | `true` / `false` | `false` | Show related files under the file they belong to (Cargo.lock under Cargo.toml) |
| `explorer.openEditors` | `true` / `false` | `true` | Show the Open Editors list in the explorer |
| `explorer.sortOrder` | `default`, `filesFirst`, `mixed`, `type` | `default` | Order of files and folders in the explorer |

## `extensions`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `extensions.autoUpdate` | `install`, `notify`, `off` | `install` | Newer versions of extensions from a registry: install (by themselves; versions that run code 48 hours after they are published; a version that asks for more permissions waits for your OK), notify (shown in the Extensions view; you install them) or off (nothing is downloaded until you ask). A withdrawn version is still replaced and a revoked one still stopped. Your own settings only; a folder cannot change it |
| `extensions.enabled` | `true` / `false` | `true` | Load installed extensions (off: Codeyard starts as if none were installed) |

## `files`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `files.autoSave` | `off`, `afterDelay`, `onFocusChange` | `off` | Save files automatically |
| `files.autoSaveDelay` | number 100–600000 | `1000` | Delay for afterDelay (ms) |
| `files.enableTrash` | `true` / `false` | `false` | Keep deleted files so they can be brought back: in the Trash, or on an SSH host for up to 7 days |
| `files.fallbackEncoding` | `windows1254`, `iso88599`, `iso88591`, `utf8` | `windows1254` | Encoding for files that are not UTF-8 |
| `files.hotExit` | `true` / `false` | `true` | Keep unsaved changes across restarts |
| `files.insertFinalNewline` | `true` / `false` | `false` | End files with a newline when saving |
| `files.trimFinalNewlines` | `true` / `false` | `false` | Remove blank lines at the end of a file when saving |
| `files.trimTrailingWhitespace` | `true` / `false` | `false` | Remove trailing spaces when saving |

## `git`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `git.autoPull` | `off`, `open`, `always` | `off` | Pull automatically what others pushed when the branch has nothing of its own: never, when a folder opens, or after every fetch. Your own settings only; a folder cannot change it |
| `git.autofetch` | `true` / `false` | `true` | Fetch from the remote in the background while the window is in front |
| `git.autofetchPeriod` | number 30–86400 | `180` | Seconds between background fetches |
| `git.confirmSync` | `true` / `false` | `false` | Ask before Sync pulls or pushes. Your own settings only; a folder cannot change it |
| `git.enableSmartCommit` | `true` / `false` | `true` | Commit all tracked changes when nothing is staged |
| `git.fetchOnPull` | `true` / `false` | `false` | Fetch every remote before pulling |
| `git.graph.allBranches` | `true` / `false` | `true` | Graph starts with every branch |
| `git.graph.limit` | number 20–5000 | `300` | Commits drawn in the Source Control graph |
| `git.graph.showAuthor` | `true` / `false` | `true` | Show the author name on Source Control graph rows |
| `git.graph.showHash` | `true` / `false` | `false` | Show the short commit hash on Source Control graph rows |
| `git.graph.view` | `graph`, `compact`, `dates` | `graph` | Source Control graph view: graph (branch lanes), compact (one line per commit) or dates (grouped by day) |
| `git.inlineBlame` | `true` / `false` | `true` | Show who last changed the cursor line (and when) at the end of the line |
| `git.postCommitCommand` | `none`, `push`, `sync` | `none` | What runs after a commit: nothing, push or sync. Your own settings only; a folder cannot change it |
| `git.pruneOnFetch` | `true` / `false` | `true` | Fetch removes remote branches that were deleted on the server |
| `git.pullTags` | `true` / `false` | `true` | Pull also fetches all tags |
| `git.rebaseWhenSync` | `git`, `rebase`, `merge` | `git` | How a pull joins diverged branches: as git is configured (pull.rebase), with a rebase, or with a merge commit |
| `git.timeline.limit` | number 5–1000 | `100` | Commits listed in the explorer's Timeline |

## `http`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `http.confirmRequests` | `never`, `remote`, `always` | `remote` | Ask before .http requests and schema downloads leave this computer: never, remote (the first request to each new host per session) or always. Your own settings only; a folder cannot change it |
| `http.runOn` | `workspace`, `local` | `workspace` | Where .http requests are sent from: the workspace host (the server when connected over SSH) or this computer |

## `json`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `json.schemaDownload.enable` | `true` / `false` | `true` | Download schemas from SchemaStore and cache them (off: only local and cached schemas) |
| `json.validate.enable` | `true` / `false` | `true` | Check JSON and YAML files against their schema (problems, hover, suggestions) |

## `keymap`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `keymap.preset` | text | empty | Keymap preset from an installed extension, as publisher.name/label (empty: Codeyard's own keys) |

## `localHistory`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `localHistory.enabled` | `true` / `false` | `true` | Keep a copy of a file on every save (Local History) |
| `localHistory.remote` | `ask`, `keep`, `off` | `ask` | Keep Local History of files on servers |

## `lsp`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `lsp.enabled` | `true` / `false` | `true` | Start language servers |

## `markdown`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `markdown.editor.listContinuation` | `true` / `false` | `true` | Enter in a Markdown list item starts the next item (an empty item ends the list) |
| `markdown.editor.pasteUrlAsLink` | `true` / `false` | `true` | Pasting a URL over selected Markdown text makes it a link |

## `modules`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `modules.containers.enabled` | `true` / `false` | `false` | Enable container environments (user settings only; disconnect containers before disabling) |
| `modules.webPreview.enabled` | `true` / `false` | `false` | Enable Web Preview for HTML, CSS and JavaScript (user settings only; stops servers when disabled) |

## `ports`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `ports.autoForward` | `true` / `false` | `true` | Forward ports opened on SSH hosts |
| `ports.localBind` | `loopback`, `all` | `loopback` | Where forwarded ports listen: this computer only, or every network interface |
| `ports.notifyForwards` | `true` / `false` | `false` | Show a message with the address when a port is forwarded |

## `rust`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `rust.cargo.dependencyLookups` | `true` / `false` | `false` | Look up newer versions of the crates in Cargo.toml (asks the registry) |
| `rust.inlayHints.chaining` | `true` / `false` | `true` | Show the type of each step of a Rust method chain |
| `rust.inlayHints.parameters` | `true` / `false` | `true` | Show parameter names in Rust calls |
| `rust.inlayHints.types` | `true` / `false` | `true` | Show inferred types of Rust variables at the end of the line |
| `rust.noDefaultFeatures` | `true` / `false` | `false` | Build without the default Cargo features of the package |
| `rust.profile` | text | empty | Cargo profile Run, Debug and Test build with: dev, release or a profile of your own (empty: Cargo's default) |
| `rust.target` | text | empty | Target triple to build for, for example aarch64-unknown-linux-gnu (empty: this computer) |
| `rust.targetDir` | text | empty | Folder for build output (empty: the project's own target folder) |
| `rust.testRunner` | `auto`, `cargo`, `nextest` | `cargo` | What runs the tests: cargo (cargo test), nextest (cargo-nextest) or auto (nextest when it is installed) |

## `screencast`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `screencast.duration` | number 500–10000 | `1500` | Keystroke display: how long keys stay on screen (ms) |
| `screencast.mode` | `shortcuts`, `all` | `shortcuts` | Keystroke display: shortcuts (key combinations and keys like Esc and Enter) or all (every key; a terminal and hidden inputs still only show shortcuts or nothing) |

## `search`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `search.collapseResults` | `auto`, `alwaysCollapse`, `alwaysExpand` | `auto` | Start search results folded or open |
| `search.maxResults` | number 1–100000 | `2000` | Stop a search after this many matches |
| `search.showLineNumbers` | `true` / `false` | `true` | Show line numbers in search results |
| `search.smartCase` | `true` / `false` | `false` | Ignore case unless the query has capital letters |
| `search.structural.maxFiles` | number 1–100000 | `5000` | Most files a structural search reads and parses |

## `security`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `security.workspaceTrust.enabled` | `true` / `false` | `true` | Ask before running tasks, tests or the debugger of an untrusted folder |
| `security.workspaceTrust.startupPrompt` | `once`, `always`, `never` | `once` | Ask whether to trust a folder when it opens: once, every time, or never |

## `spelling`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `spelling.checkComments` | `true` / `false` | `true` | Check comments in code files too (prose files are always checked) |
| `spelling.enabled` | `true` / `false` | `true` | Underline misspelled words in prose files and in code comments |

## `terminal`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `terminal.allowClearHistory` | `true` / `false` | `false` | Let programs in the terminal erase its scrollback (some full-screen tools do on every redraw, and the history is lost) |
| `terminal.allowClipboardWrite` | `copy`, `always`, `off` | `copy` | Let programs in the terminal write to the clipboard: right after you copy in them, always, or never |
| `terminal.confirmOnClose` | `agent`, `running`, `always`, `never` | `agent` | Ask before closing a terminal, and before closing the window or quitting while a coding agent runs |
| `terminal.copyOnSelection` | `agents`, `always`, `off` | `agents` | Copy text selected with the mouse: while Claude Code or Codex runs, always, or never |
| `terminal.defaultProfile` | text | empty | Profile new terminals use |
| `terminal.disconnectedSessionTimeout` | number 0–1440 | `180` | Minutes an SSH project's terminals keep running on the server when the connection drops, while Codeyard tries to reconnect (0: they end with the connection) |
| `terminal.fontFamily` | text | empty | Terminal font (empty: the editor's font) |
| `terminal.fontSize` | number 6–48 | `13` on macOS, `14` on Windows and Linux | Font size of the terminal |
| `terminal.history.persist` | `true` / `false` | `true` | Keep each workspace's recent terminal commands and folders for the next start (commands starting with a space are never kept). Turning it off does not delete lists already saved; Clear Saved Terminal History clears the open workspace's lists only |
| `terminal.images` | `true` / `false` | `true` | Show the pictures programs in the terminal draw. New terminals also tell Claude Code that they can |
| `terminal.lineHeight` | number 1–2 | `1.2` | Terminal row height, as a multiple of the font size |
| `terminal.mouseHover` | `true` / `false` | `false` | Tell programs that read the mouse where the pointer moves without a click. Menus in Claude Code then select the line under the pointer |
| `terminal.notificationSound` | `true` / `false` | `false` | Play a sound when a project starts waiting for you (macOS and Linux) |
| `terminal.notifications` | `true` / `false` | `true` | Say in a notice and on the taskbar when a terminal's program rings the bell or asks for you; the terminal and its project are flagged either way |
| `terminal.persistentScrollback` | number 0–10000 | `0` | Lines of each terminal's history kept for the next start, as plain text on this computer (0: none) |
| `terminal.persistentSessionTimeout` | number 0–1440 | `5` | Minutes the terminals keep running for the next start after Codeyard quits, crashes or is killed (0: not kept) |
| `terminal.quickFixes.enabled` | `true` / `false` | `true` | Offer quick fixes for a failed terminal command (a light bulb on its mark); a fix is typed, never run |
| `terminal.rightClick` | `menu`, `program` | `menu` | Where a right click goes while a program in the terminal reads the mouse: the terminal's menu or the program (Shift opens the menu) |
| `terminal.sanitizePaste` | `auto`, `always`, `off` | `auto` | Remove control characters from pasted text |
| `terminal.scrollSensitivity` | number 0.1–10 | `2` | Mouse wheel and trackpad scroll speed multiplier |
| `terminal.scrollback` | number 0–200000 | `50000` | Lines kept in terminal history. More than 50,000 can use a lot of memory and slow down scrolling and search |
| `terminal.shell` | text | empty | Shell for new terminals (empty: login shell) |
| `terminal.shellIntegration` | `true` / `false` | `true` | Mark prompts, commands and the folder in zsh, bash, fish and PowerShell |
| `terminal.stickyScroll.enabled` | `true` / `false` | `true` | Pin the command whose output you are reading while its prompt is above the view |
| `terminal.systemNotifications` | `off`, `whenInactive`, `always` | `whenInactive` | When a project that needs you or finished shows a system banner: never, only while Codeyard is in the background, or always for a project you are not looking at |
| `terminal.warnMultilinePaste` | `unbracketed`, `always`, `never` | `unbracketed` | Ask before pasting several lines into the terminal |

## `ui`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `ui.language` | `auto`, `en`, `tr` | `auto` | Language of the menus, command palette, Welcome screen, status bar, Source Control, Explorer, Settings page chrome, file operations and Git prompts (the user guide lists exactly what is translated; the rest stays English): auto (the system language) or a language code, en or tr. Your own settings only; a folder cannot change it |
| `ui.scale` | number 0.75–2 | `1` | Interface scale of every window, from 0.75 (75%) to 2 (200%); View: Zoom In and Zoom Out step through 75%, 80% and every 10% from 90% to 200%. Editor and terminal font sizes are scaled with it. Your own settings only; a folder cannot change it |

## `update`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `update.check` | `ask`, `daily`, `manual` | `ask` | Look for new Codeyard versions: ask (not decided yet; nothing is checked), daily (once a day, downloads two small files from github.com, the checksum list of the latest release and its signature; GitHub sees your IP address and that the request comes from curl, nothing about your files) or manual (only when you choose Check for Updates). Your own settings only; a folder cannot change it |

## `webPreview`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `webPreview.host` | `127.0.0.1`, `::1`, `0.0.0.0`, `::` | `127.0.0.1` | Listen address (local: 127.0.0.1 or ::1; network: 0.0.0.0 or ::) |
| `webPreview.liveReload` | `true` / `false` | `true` | Refresh the browser when saved preview files change |
| `webPreview.port` | number 0–65535 | `0` | Preview port (0: choose a free port automatically) |
| `webPreview.reloadInterval` | number 250–60000 | `1000` | Milliseconds between live preview checks |
| `webPreview.root` | text | empty | Served folder (empty: automatic; relative to the workspace, or an absolute path on the active host) |

## `window`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `window.restoreSession` | `true` / `false` | `true` | Bring a folder's tabs back when you open it (unsaved changes come back either way: files.hotExit) |
| `window.startup` | `welcome`, `continue`, `blank` | `welcome` | What opens at start: welcome (the start page), continue (where you left off, SSH hosts included) or blank (an empty window) |
| `window.stopRuntimeOnQuit` | `true` / `false` | `false` | Stop Codeyard Runtime and its containers when quitting on Linux |

## `workbench`

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `workbench.activityBar.visible` | `true` / `false` | `true` | Show the activity bar |
| `workbench.breadcrumbs.enabled` | `true` / `false` | `true` | Show the file path above the editor |
| `workbench.editor.centeredLayout` | `true` / `false` | `false` | Center the editor with side margins while a window shows one editor group (the starting value: once View: Toggle Centered Layout is used, its last choice is remembered for all windows instead) |
| `workbench.editor.centeredLayoutWidth` | number 400–3000 | `900` | Width of the centered editor column (px) |
| `workbench.editor.highlightModifiedTabs` | `true` / `false` | `false` | Draw a coloured line on the top edge of a tab that has unsaved changes |
| `workbench.editor.limit.enabled` | `true` / `false` | `false` | Close the least recently used tab when opening one would pass the limit (a tab with unsaved changes, a pinned tab and the tab in front stay open) |
| `workbench.editor.limit.value` | number 1–100 | `10` | Most tabs one editor group keeps while the limit is on |
| `workbench.editor.showTabs` | `true` / `false` | `true` | Show the editor tab bar |
| `workbench.fontFamily` | text | empty | UI font of the whole window (empty: system font) |
| `workbench.iconTheme` | `material`, `catppuccin`, `vscode`, `seti`, `prism`, `line`, `none` | `material` | File and folder icons |
| `workbench.panel.firstTerminalMaximized` | `true` / `false` | `true` | The first terminal opened in a window fills the whole editor area; restore it with the panel's maximize button |
| `workbench.panel.openFromMaximized` | `half`, `restore`, `tab` | `half` | When a file, diff or page opens while the panel is maximized: shrink the panel to half, give it back its size, or move the terminal into a tab |
| `workbench.reduceMotion` | `auto`, `on`, `off` | `auto` | Leave out animations: the blinking cursor, spinners and sliding panels (auto: follow the system setting) |
| `workbench.statusBar.visible` | `true` / `false` | `true` | Show the status bar |
| `workbench.tabs.closeButton` | `hover`, `always`, `off` | `hover` | When the close button of a tab shows |
| `workbench.tabs.showIcons` | `true` / `false` | `true` | Show file icons on tabs |
| `workbench.tree.guides` | `true` / `false` | `true` | Draw the folder hierarchy lines in the explorer |
| `workbench.tree.indent` | number 8–32 | `16` | Indent of each folder level in the explorer (px) |

## Settings for one language

A block named after a language id sets values for the files of that language only: `"[rust]": { "editor.tabSize": 4 }`, or
`"[javascript][typescript]": { … }` for several. A value in a block wins over every plain value, a project's too. A block can set:
`editor.tabSize`, `editor.insertSpaces`, `editor.formatOnSave`, `editor.formatOnSaveMode`, `editor.codeActionsOnSave`, `editor.formatOnPaste`, `editor.formatOnType`, `files.trimTrailingWhitespace`, `files.insertFinalNewline`, `files.trimFinalNewlines`, `editor.rulers`.

## File-only settings

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `theme` | theme id or `auto` | `auto` | Colour theme; `auto` follows the system light/dark setting. Picked with the theme picker (⌘K ⌘T). |
| `editor.rulers` | list of columns | `[]` | Draw vertical rulers at these columns, e.g. `[80, 120]`. |
| `workbench.statusBar.hidden` | list of entry ids | `[]` | Status bar entries left out of the bar; set by right-clicking the bar (or *View: Choose Status Bar Items…*) and cleared by *View: Show All Status Bar Items*. Built-in ids: `remote`, `git.branch`, `git.sync`, `problems`, `ports`, `profile`, `languageServer.progress`, `rust`, `rust.features`, `testing.continuous`, `webPreview`, `terminal`, `data.path`, `editor.position`, `editor.indentation`, `editor.encoding`, `editor.eol`, `editor.language`; an extension's entry is hidden by its id, `publisher.name.item`. |
| `files.exclude` | list of globs | `[]` | Hide matching paths from the explorer and from file lists, e.g. `["**/node_modules"]`. |
| `explorer.fileNesting.patterns` | object of pattern → file names | built-in rules (see the user guide) | Which files the explorer lists under another file when `explorer.fileNesting.enabled` is on, added to the built-in rules. The key is a file name or a pattern with one `*`; the value is a comma-separated list of names (or a list of texts) in the same folder, where `${capture}` stands for the text the `*` matched, e.g. `{ "*.c": "${capture}.h" }`. An entry replaces the built-in rule with the same key; `false` removes it. A file is nested under one parent only (the first matching rule wins). Names are case-sensitive. |
| `search.exclude` | list of globs | `[]` | Skip matching paths in Find in Files. |
| `testing.coverageFiles` | list of paths or globs | `["lcov.info", "coverage/lcov.info", "coverage.out"]` | Coverage reports *Test: Toggle Coverage* reads, relative to the folder: LCOV (`SF`/`DA`) or Go's `-coverprofile`. `*`, `?` and `**` match; entries outside the folder are ignored. Reports over 32 MB are not read. Nothing is run to make them, except by *Test: Run All Tests with Coverage*. |
| `localHistory.exclude` | list of globs | `[]` | Files Local History does not copy, added to the built-in list: `.env` and `.env.*` (not `.env.example` or `.env.sample`), `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*`, `*.kdbx`, `.netrc`, `.npmrc`, `.pypirc`, `credentials*.json` and `*.tfstate`. A pattern without `/` matches a file or folder name, one with `/` a run of folders and the file at its end (`config/*.secret.yaml`). Case is ignored. Copies that already exist of a file that matches are deleted the next time it is saved. Only your own settings file counts; a folder's setting is ignored. |
| `compare.folders.ignore` | list of globs | `[".git", "node_modules", "target"]` | Names and paths *Compare: Folders…* leaves out on both sides (gitignore syntax). |
| `workbench.startupEditor` | string | `welcome` | Alias of `window.startup`, kept for settings imported from another editor. |
| `editor.codeActionsOnSave` | object | `{}` | Code actions to run on save before formatting, e.g. `{ "source.organizeImports": "explicit" }`; each gives up after 2 s. |
| `files.associations` | object of glob → language | `{}` | Force a language mode for matching files, e.g. `{ "*.tpl": "html" }`. |
| `editor.formatters` | object of language → formatter | `{}` | Who formats a language: `"lsp"` or the id of an extension that formats it, e.g. `{ "toml": "you.taplo" }`. Without an entry the language server formats, or else the only extension that formats the language. |
| `terminal.profiles.macos` | object of name → profile | `{}` | Profiles for terminals on macOS: `{ "zsh": { "path": "/bin/zsh", "args": ["-l"], "env": { … }, "color": "info" } }`; `args` replace the login flag, `color` is accent, success, warning, danger, info or muted. Needs a trusted folder in a project file. |
| `terminal.commands` | list of commands | `[]` | Commands kept for a quick start, e.g. `["claude", "codex"]`: each is at the top of the New Terminal menu (and *Terminal: Run Saved Command…*) and opens a terminal that runs it in the shell, so aliases work, locally or on the SSH host. *Terminal: Save Command…* adds one. Needs a trusted folder in a project file. |
| `terminal.commandsToSkipShell` | list of command ids | `[]` | While a terminal has the focus, function keys, Ctrl+letter and Alt+letter go to the program in it. The commands listed here keep their shortcut there, e.g. `["workbench.quickOpen", "debug.start"]` (ids as in `keybindings.jsonc`). Only your own settings are read. |
| `terminal.profiles.linux` | object of name → profile | `{}` | Profiles for terminals on Linux (also SSH hosts), like `terminal.profiles.macos`. |
| `terminal.profiles.windows` | object of name → profile | `{}` | Profiles for terminals on Windows, like `terminal.profiles.macos`. |
| `ports.rules` | object of port or range → rule | `{}` | Label, protocol (`http`, `https`, `tcp`) and detection behaviour (`notify`, `silent`, `openBrowser`, `ignore`) per forwarded port, e.g. `{ "3000": { "label": "web", "onForward": "openBrowser" } }`; a single port beats a range. |
| `json.schemas` | list of `{ fileMatch, url }` | `[]` | Associate JSON files with a schema (URL or path relative to the workspace). Ignored in untrusted folders. |
| `yaml.schemas` | object of schema → globs | `{}` | Associate YAML files with a schema. Ignored in untrusted folders. |
| `lsp.servers` | object of language → `{ command, args, settings, initializationOptions }` or `null` | built-in servers | Replace, configure or turn off (`null`) the language server of a language. `settings` is what the server reads as its configuration (dotted keys are nested objects; a change reaches a running server without a restart), `initializationOptions` is sent when it starts; without `command` the default server is used. Keys: `rust`, `c`, `go`, `python`, `typescript`, `java`, `csharp`, `php`, `ruby`, `kotlin`, `swift`, `lua`, `bash`, `html`, `css`; `json`, `yaml` and `toml` have no default and are opt-in. Ignored in untrusted folders. |
| `extensions.registries` | list of `{ name, url, root-keys, threshold }` | `[]` | Extension registries besides the public one, e.g. a company's own `yard`: a short `name`, its `https://` address, the hex public keys that sign its `root.json` and how many of them must (default: all). User settings only. |
| `spelling.languages` | list of dictionary ids | `["en"]` | Dictionaries used together; install more with *Spelling: Install Dictionary…*. |
| `rust.features` | list of feature names | `[]` | Cargo features Run, Debug, the tasks and rust-analyzer build with, besides a target's required features; rust-analyzer gets those some package declares, unless your `rust-analyzer.cargo.features` says otherwise. *Rust: Select Features…* sets it. |
| `rust.semanticModifiers` | list of `unsafe`, `mutable`, `consumed` | `["unsafe"]` | Which semantic token modifiers from rust-analyzer are drawn over the colours: `unsafe` is underlined in the warning colour, `mutable` is underlined and `consumed` (a value moved out by that use) is in italics. Needs `editor.semanticHighlighting`. |
| `workbench.colorCustomizations` | object | `{}` | Override single colour roles; an entry in `[Theme Name]` applies to that theme only. |
