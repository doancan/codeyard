# User guide

Everything Codeyard does, by area. Key tables show macOS first; on Linux and Windows `⌘` is Ctrl and `⌥` is Alt unless a row says
otherwise (Windows is released, Linux is not yet; see [platforms.md](platforms.md)). The in-app *Help: Keyboard Shortcuts Reference*
is the complete list and always matches your key bindings; every setting is in [settings.md](settings.md).

<!-- toc -->
- [Keys](#keys)
- [Welcome, Settings page and customization](#welcome-settings-page-and-customization)
- [Source control, Timeline and more](#source-control-timeline-and-more)
- [Settings and keyboard shortcuts](#settings-and-keyboard-shortcuts)
- [Interface scale](#interface-scale)
- [Interface language](#interface-language)
- [Notifications](#notifications)
- [Updates](#updates)
- [Themes](#themes)
- [Extensions](#extensions)
- [Git](#git)
- [Projects, favorites, bookmarks, tasks](#projects-favorites-bookmarks-tasks)
- [Highlighting, diffs and crash reports](#highlighting-diffs-and-crash-reports)
- [Debugging](#debugging)
- [Testing](#testing)
- [Workspaces with several folders](#workspaces-with-several-folders)
- [Language servers](#language-servers)
- [Refactor Preview](#refactor-preview)
- [Working in Rust](#working-in-rust)
- [Cargo dependencies](#cargo-dependencies)
- [JSON and YAML schemas](#json-and-yaml-schemas)
- [Data tools](#data-tools)
- [Colours](#colours)
- [Spell check](#spell-check)
- [Merge editor](#merge-editor)
- [Compare folders](#compare-folders)
- [Pull requests](#pull-requests)
- [HTTP files](#http-files)
- [Terminal](#terminal)
- [Agents](#agents)
- [Port forwarding](#port-forwarding)
- [Database Manager](#database-manager)
- [Remote (SSH)](#remote-ssh)
<!-- /toc -->

## Keys

The commands below have no key until you give them one in Keyboard Shortcuts: **Move / Select / Delete Word Part Left /
Right** (`editor.cursorWordPartLeft` and the others) stop inside `camelCase`, `snake_case`, `kebab-case` and `HTTPServer`
names; **File: Compare Selection with Clipboard**; and the View toggles **Breadcrumbs**, **Line Numbers**, **Indent
Guides**, **Inlay Hints** and **File: Toggle Auto Save**, which change the running session and leave `settings.jsonc` alone.

| | macOS | Linux / Windows |
| --- | --- | --- |
| Go to file | ⌘P | Ctrl+P |
| Command palette | ⇧⌘P | Ctrl+Shift+P |
| Palette modes: `>` commands, `:` line, `#` symbol in the workspace, `@` symbol in the file, `?` lists them | ⌘P, then the character | Ctrl+P, then the character |
| Go to line | ⌃G | Ctrl+G |
| Color theme | ⌘K ⌘T | Ctrl+K Ctrl+T |
| Toggle sidebar | ⌘B | Ctrl+B |
| Find / replace in file | ⌘F / ⌥⌘F | Ctrl+F / Ctrl+H |
| Next / previous match | ↵ / ⇧↵, ⌘G / ⇧⌘G | Enter / Shift+Enter, F3 / Shift+F3 |
| Match case / whole word / regex / preserve case (replace) | ⌥C / ⌥W / ⌥R / ⌥P | Alt+C / Alt+W / Alt+R / Alt+P |
| Replace all | ⌥⌘↵ | Ctrl+Alt+Enter |
| Find in selection / select all matches (find bar) | ⌥⌘L / ⌥↵ | Ctrl+Alt+L / Alt+Enter |
| Find in files | ⇧⌘F | Ctrl+Shift+F |
| Structural search (replace: from the palette) | ⌥⇧⌘F | Ctrl+Alt+Shift+F |
| Split editor (same file in a new group) | ⌘\ | Ctrl+\ |
| Move tab to the other group | ⌃⌘→ / ⌃⌘← | Ctrl+Ctrl+→ (rebind) |
| Focus terminal tab 1–9 | ⌘1–9 | Ctrl+1–9 |
| Switch to project 1–9 | ⇧⌘1–9 or ⌥⌘1–9 | Ctrl+Shift+1–9 (see Projects) |
| Focus left / right group when the corresponding terminal is absent | ⌘1 / ⌘2 | Ctrl+1 / Ctrl+2 |
| Source control | ⌃⇧G | Ctrl+Shift+G |
| Problems | ⇧⌘M | Ctrl+Shift+M |
| Go to definition | F12 or ⌘-click | F12 or Ctrl+click |
| Suggestions / hover | ⌃Space / ⌘K ⌘I | Ctrl+Space / Ctrl+K Ctrl+I |
| Next / previous change (diff) | F7 / ⇧F7 | F7 / Shift+F7 |
| Pick the change / stage or unstage the picked lines (diff) | Space / ↵ | Space / Enter |
| Collapse unchanged lines / ignore whitespace (diff) | ⌘K ⌘O / ⌘K ⌘H | Ctrl+K Ctrl+O / Ctrl+K Ctrl+H |
| Word left / right (+Shift selects) | ⌥← / ⌥→ | Ctrl+← / Ctrl+→ |
| Delete word left / right | ⌥⌫ / ⌥⌦ | Ctrl+Backspace / Ctrl+Delete |
| Select word / line | double / triple click | double / triple click |
| Add cursor (click) | ⌥-click | Alt+click |
| Add cursor above / below | ⌥⌘↑ / ⌥⌘↓ | Ctrl+Alt+↑ / Ctrl+Alt+↓ |
| Select next occurrence | ⌘D | Ctrl+D |
| Back to one cursor | Esc | Esc |
| Terminal / new terminal | ⌃\` / ⌃⇧\` | Ctrl+\` / Ctrl+Shift+\` |
| Terminal copy / paste | ⌘C / ⌘V | Ctrl+Shift+C / Ctrl+Shift+V; Ctrl+C copies a selection or sends SIGINT |
| Terminal find / clear / select all | ⌘F / ⌘K / ⌘A | Ctrl+Shift+F / Ctrl+Shift+K / Ctrl+Shift+A |
| Toggle bottom panel (opens a terminal if none) | ⌘J | Ctrl+J |
| Rename / delete (file tree) | F2 / ⌘⌫ | F2 / Ctrl+Backspace |
| Filter the file tree / clear the filter (file tree focused) | ⌘F / Esc | Ctrl+F / Esc |
| Zoom in / out, fit, 100% (image tab) | + / - , 0 / 1 | + / - , 0 / 1 |
| Move the picture / pause an animation (image tab) | ← → ↑ ↓ / Space | ← → ↑ ↓ / Space |
| Toggle line comment | ⌘/ | Ctrl+/ |
| Indent / outdent lines | Tab / ⇧Tab (with a selection) | Tab / Shift+Tab |
| Move lines up / down | ⌥↑ / ⌥↓ | Alt+↑ / Alt+↓ |
| Copy lines up / down | ⇧⌥↑ / ⇧⌥↓ | Shift+Alt+↑ / Shift+Alt+↓ |
| Delete line / select line | ⇧⌘K / ⌘L | Ctrl+Shift+K / Ctrl+L |
| Rename symbol | F2 | F2 |
| Find references | ⇧F12 | Shift+F12 |
| Go to symbol in file | ⇧⌘O | Ctrl+Shift+O |
| Go to symbol in workspace (or `#` in ⌘P) | ⌘T | Ctrl+T |
| Quick fix | ⌘. | Ctrl+. |
| Format document | ⇧⌥F | Shift+Alt+F |
| Save all | ⌥⌘S | Ctrl+Alt+S |
| Save without formatting (no format on save, no code actions on save) | ⌘K S | Ctrl+K S |
| Interface zoom in / out / reset to 100% | ⌘= / ⌘- / ⌘0 | Ctrl+= / Ctrl+- / Ctrl+0 |
| Back / forward | ⌃- / ⌃⇧- | Ctrl+Alt+- / Ctrl+Shift+- |
| Reopen closed tab | ⇧⌘T | Ctrl+Shift+T |
| New file / save as / new window | ⌘N / ⇧⌘S / ⇧⌘N | Ctrl+N / Ctrl+Shift+S / Ctrl+Shift+N |
| Word wrap | ⌥Z | Alt+Z |
| Go to tab 1 / the last tab (⌃1 … ⌃8 for tabs 1 to 8) | ⌃1 / ⌃9 | Alt+1 / Alt+9 |
| Tab key moves focus (accessibility; shown in the status bar while on) | ⌃⇧M | Ctrl+Shift+M |
| Move the last selection to the next match | ⌘K ⇧⌘D | Ctrl+K Ctrl+Shift+D |
| Fold / unfold / fold all / unfold all | ⌥⌘[ / ⌥⌘] / ⌘K ⌘0 / ⌘K ⌘J | Ctrl+Alt+[ / ] / Ctrl+K Ctrl+0 / J |
| Select all occurrences | ⇧⌘L | Ctrl+Shift+L |
| Expand / shrink selection | ⌃⇧⌘→ / ⌃⇧⌘← | (rebind) |
| Join lines | ⌃J | Ctrl+J |
| Next / previous problem | F8 / ⇧F8 | F8 / Shift+F8 |
| Go to implementations | ⌘F12 | Ctrl+F12 |
| Switch project | ⌃R | Ctrl+R |
| Run build task | ⇧⌘B | Ctrl+Shift+B |
| Start / continue debugging, stop, restart | F5, ⇧F5, ⇧⌘F5 | F5, Shift+F5, Ctrl+Shift+F5 |
| Run without debugging | ⌃F5 | Ctrl+F5 |
| Toggle breakpoint (or click the gutter) | F9 | F9 |
| Step over / into / out | F10, F11, ⇧F11 | F10, Ctrl+F11, Shift+F11 |
| Pause the program | F6 | F6 |
| Terminal: previous / next command (shell integration) | ⌘↑ / ⌘↓ | Ctrl+Shift+↑ / ↓ |
| Split terminal (in the terminal) | ⌘\ | Ctrl+Shift+5 |
| Next / previous terminal (in the terminal) | ⇧⌘] / ⇧⌘[ | Ctrl+Shift+] / Ctrl+Shift+[ |
| Run and Debug view | ⌃⇧D | Alt+Shift+D |
| Toggle bookmark / next / previous | ⌥⌘K / ⌥⌘L / ⌥⌘J | Ctrl+Alt+K / L / J |
| Cut / copy / paste in the file tree | ⌘X / ⌘C / ⌘V | Ctrl+X / Ctrl+C / Ctrl+V |
| Switch editor (open files, last used first) | ⌘E | Ctrl+E |
| Zen mode / full screen | ⌘K Z / ⌃⌘F | Ctrl+K Z / F11 |
| Duplicate selection (or line) | ⇧⌘D | Ctrl+Shift+D |
| Transpose characters | ⌃T | (palette) |
| Type in the file tree to jump to a name | letters | letters |
| Settings (UI page) | ⌘, | Ctrl+, |
| Markdown preview | ⇧⌘V | Ctrl+Shift+V |
| Next / previous search result | F4 / ⇧F4 | F4 / Shift+F4 |
| Search Editor: run the search again | ⇧⌘R | Ctrl+Shift+R |
| Search Editor results: move / open or fold / select a change | ↑ ↓ / ↵ / Space | ↑ ↓ / Enter / Space |
| Toggle block comment | ⇧⌥A | Shift+Alt+A |
| Go to last edit location | ⌘K ⌘Q | Ctrl+K Ctrl+Q |
| Open / close everything inside a folder (file tree) | ⇧→ / ⇧← | Shift+→ / Shift+← |
| Expand snippet / next tab stop / previous | Tab / Tab / ⇧Tab | Tab / Tab / Shift+Tab |
| Context menu of the focused row, the Explorer selection or the editor | ⇧F10 | Shift+F10, Menu key |
| Run and Debug, Testing, Remote Explorer and Ports lists: move / first / last / open | ↑ ↓ / Home / End / ↵ | ↑ ↓ / Home / End / Enter |

The lists of the Run and Debug view (variables, watches, call stack, breakpoints), the Testing view, the Remote
Explorer and the Ports panel take the keyboard as a whole: Tab reaches them (a click on a row does too), a frame in the
focus colour marks the list and the row under the cursor, and Enter does what a click on the row does. Shift+F10 (or the
Menu key on Windows keyboards) opens the menu a right click opens, under the row; Escape closes it and the keyboard goes
back to the row. The same key opens the Explorer's menu for the selected row and the editor's menu at the caret. The
keys are commands like any other (`rows.previous`, `rows.next`, `rows.first`, `rows.last`, `rows.activate`,
`list.showContextMenu`), so `keybindings.jsonc` can change them.

Right-click in the file tree for new file/folder, cut/copy/paste, rename, delete, copy path,
favorites. Paste also takes an image from the clipboard (a screenshot, *Copy Image* in a browser) and saves it as *Pasted image.png* (then *Pasted image 2.png*…; nothing is overwritten; up to 32 MiB; PNG, JPEG, WebP or GIF). It also takes files copied in the system's file manager (Finder, Windows Explorer, a Linux file manager):
copied into the folder, or uploaded when it is on an SSH host. On Linux this needs `wl-paste` (Wayland) or `xclip` (X11).
Drag files and folders onto a folder to move them (an existing file is never
overwritten). Deleting a file or folder deletes it permanently after asking; with
`"files.enableTrash": true` local files go to the Trash instead. SSH hosts have no Trash: there the question says
"Permanently delete … on <host>?" and the button is *Delete Permanently*. Right-click a tab for close others /
to the right / saved, pin, copy path; drag tabs to reorder them or onto the other group.
Right-click in the editor for go to definition / references, rename, cut/copy/paste,
file history and blame. A single click in the tree opens a preview tab (italic) that the next
preview replaces; editing or double-clicking keeps it. Tabs of files with the same name show
the folder that tells them apart; the breadcrumbs above the editor reveal a folder in the tree. After the file name the
breadcrumbs show where the cursor is in the code, as a chain of symbols (`Shape › area`), each with the icon of its kind. A
click on a symbol opens a list of the symbols at the same level; choosing one goes there. *Go: Pick Symbol at the Cursor's
Level* does the same from the palette. On a narrow editor the folders give way, so the file and the symbols stay visible.

**Explorer.** Vertical guides under every folder arrow show the hierarchy; the guide of the
selected folder is highlighted. Folders that only hold one folder show as one row
(`src/main/java`, `"explorer.compactFolders"`). `"explorer.sortOrder"` is `default` (folders
first), `filesFirst`, `mixed` or `type` (by extension). Type letters with the tree focused to
jump to the next name that starts with them. OPEN EDITORS lists the open files above the tree
(click to switch, × to close, a dot when unsaved; `"explorer.openEditors": false` hides it).
Right-click also has Duplicate, Open to the Side, Select for Compare / Compare with Selected
(two files side by side) and Open in Integrated Terminal (in that folder).

**Filter the tree.** The funnel button in the Explorer header (or ⌘F with the tree focused, or *Files: Filter Files in
Explorer*) opens a box above the tree. Type part of a name and the tree shows only the files and folders whose name
contains it, with the folders that lead to them, and marks the matching text. Case does not matter, and the Turkish
dotted and dotless i are the same as `i` (`ISTANBUL`, `İzmir` and `ırmak` all match `i`). It looks through the whole
folder, including folders you have not opened, using the same file list as Go to File (so it skips what `.gitignore`
and `files.exclude` hide); a note under the box says when only the opened folders could be searched, or when a very large
folder was cut at 100,000 files. Selecting several results, copying, moving, deleting and the Git marks work as usual.
Enter moves the focus to the first file, Esc clears the text, and Esc again (or Esc in the tree) closes the box and shows
the whole tree with the selected entry revealed. While a filter is on, file nesting is off and folders stay open.

**Nested files.** Off by default, as in VS Code: every file is listed on its own. With `"explorer.fileNesting.enabled": true` a
file that belongs to another one is listed under it: `Cargo.lock` under `Cargo.toml`, `app.test.ts` and `app.d.ts` under `app.ts`, lock files under `package.json`.
The parent shows an arrow and the number of files it holds (`+3`); the arrow, or Right and Left on the parent, opens and
closes them, and what you opened is remembered for the folder. Clicking the name still opens the file itself. A change in a
hidden file shows as a dot on its parent. A nested file is an ordinary entry for selecting, dragging, renaming and deleting;
selecting or deleting the parent never takes its nested files along. The rules are the setting
`explorer.fileNesting.patterns`, an object of parent → nested names in the same folder. The key is a name or a pattern with
one `*`; the value is a comma-separated list (or a list of texts) in which `${capture}` is the text the `*` matched:

```jsonc
"explorer.fileNesting.patterns": {
  "*.c": "${capture}.h",        // add a rule
  "*.js": false,                // remove a built-in one
  "Cargo.toml": "Cargo.lock, deny.toml"  // replace a built-in one
}
```

The built-in rules are `*.ts` → `${capture}.test.ts, .spec.ts, .d.ts, .js, .js.map`; `*.tsx` → `.test.tsx, .spec.tsx,
.module.css`; `*.js` → `.js.map, .min.js, .d.ts`; `*.scss` → `.css, .css.map`; `Cargo.toml` → `Cargo.lock`; `package.json` →
`package-lock.json, npm-shrinkwrap.json, yarn.lock, pnpm-lock.yaml, bun.lock, bun.lockb`; `go.mod` → `go.sum`;
`pyproject.toml` → `uv.lock, poetry.lock, pdm.lock`; `Gemfile` → `Gemfile.lock`; `composer.json` → `composer.lock`. A file
nests under one parent only (the first rule that finds it, in the order above, then the order you wrote), a folder never
nests, and names are case-sensitive. There is no rule for `.rs` files: Rust sources have no standard companions.

**Selecting several entries.** Cmd-click (Ctrl-click on Windows/Linux) toggles an entry;
Shift-click selects a range. Shift+Up/Down, Shift+Home/End and Shift+PageUp/PageDown extend
the selection, Cmd+A (Ctrl+A) selects the visible entries and Cmd+Space (Ctrl+Space) toggles
the focused entry. Sorting and refresh keep the selected paths; collapsing a folder removes
its hidden children from the selection. A selection belongs to one workspace tree at a time.

Copy, cut, drag and delete apply to the selection, including from the context menu. Selecting
a folder and its children processes the folder once. Batches show one confirmation with the
count, destination and source paths; the complete list and failures are in Output. Existing
targets are never overwritten: copies choose a numbered name, moves report the conflict and
leave the failed cut entries on the clipboard for retry. Successful moves update open tabs;
deleting files keeps their unsaved buffers open. A failed Trash operation never escalates to
permanent batch deletion. The status bar shows progress; cancellation interrupts an active copy and stops before the next move or deletion;
the palette also has *File: Cancel File Operation*. Closing/changing the workspace invalidates
pending confirmations and stops the remaining entries. Copies stream on the file's host,
preserve symlinks and executable permissions, and publish each completed entry atomically.
One directory copy is limited to 100,000 entries and 128 nested levels; a limit or I/O failure
removes its staged contents. Copying never needs `cp` or a shell. A lost connection or unconfirmed cancellation stops the batch and reports that the outcome needs inspection before retrying.

**Editor.** `"editor.rulers": [80, 120]` draws vertical rulers; `"editor.renderWhitespace"`
(`none`, `boundary`, `all`) marks spaces and tabs; `"editor.lineNumbers"` is `on`, `off` or
`relative`; `"editor.cursorStyle"` is `line`, `block` or `underline`. Matching brackets are
colored by nesting depth (`"editor.bracketPairColorization"`), a bar under `#rrggbb` shows the
color (`"editor.colorDecorators"`), and while you scroll inside a function or class its header
lines stay pinned at the top (`"editor.stickyScroll.enabled"`; click one to jump there).
Palette commands: Transform to Title Case, Duplicate Selection, Trim Trailing Whitespace,
Transpose Characters, Reverse Lines, Delete Duplicate Lines, "Search: Find TODO Comments"
(TODO, FIXME, HACK, XXX, BUG), "View: Switch Editor…" and "View: Toggle Zen Mode".

The cursor blinks for a few seconds after you stop typing, then stays solid: an idle window
draws nothing, so the GPU gives its frame buffers back (about 110 MB on a Retina Mac).
`"editor.cursorBlinking": "solid"` turns blinking off.

In the terminal, ⌘-click (Ctrl+click) a URL or a location such as `src/main.rs:12:5`,
`app.ts(3,7)` or a Node stack line to open it (relative paths are taken from the project
folder); holding ⌘ underlines what can be opened. Drag to select, double-click for a word, triple-click for a line, Shift+click
to extend; ⌘C copies. On keyboard layouts without a reachable \` key (Turkish Q, German),
use ⌘J or bind `terminal.toggle` yourself (below).

Opening a file from Explorer or Quick Open restores a maximized terminal panel to its previous size and shows the editor.

**Arranging views.** "View: Move View to Secondary Side Bar" moves the open side view (Explorer, Search, Source
Control, Run and Debug, Testing, Remote, Extensions) to a second side bar on the right of the editor; its activity bar
icon and commands then open it there, next to whatever the left side bar shows. "View: Move View to Primary Side Bar"
moves it back and "View: Toggle Secondary Side Bar" hides or shows it; the arrangement comes back at the next start.
You can also drag a view's activity bar icon to the other side: while you drag, the left and right edges of the window
show a highlighted drop zone, and the view opens in the side bar you drop it on. The panel (terminal, Problems,
Output) docks below the editor or beside it: "View: Move Panel Left", "View: Move Panel Right" and "View: Move Panel
to Bottom" (or the button in the panel's header); a panel docked beside the editor is resized from its edge towards the
editor, and the dock is kept for the next start. Screen readers read which view each side bar shows and where the panel
is in the window's description. Drag an editor tab out of the window and release it outside: over another Codeyard
window, the file opens there and its tab here closes (a file with unsaved changes, or one on another machine than that
window's folder, stays where it is and the status bar says why); anywhere else, the tab becomes a window of its own at
that place, showing the same document (as "View: Move Editor into New Window" does).
"View: Move View into New Window" moves the open side view (Explorer, Search, Source Control, Run and Debug, Testing,
Remote Explorer, Extensions) into a window of its own, for example on another display. It is the same view: what you
select, expand or type there is what the side bar would have shown. Its activity bar icon and commands then bring that
window to the front instead of opening it in a side bar; the command palette, shortcuts, its right-click menus and
pickers work in that window. Closing the window, ⌘W in it, or "View: Move View Back to Side Bar" puts the view back in
the side bar it came from. The windows belong to the folder: they are saved with it, close when the folder or the
connection changes (their views going back to the side bars), and come back when the folder opens again, on an
attached display. Screen readers find the view in its own window, named after the view. A code extension's side bar
view moves the same way (and to the secondary side bar): it stays the same view, so what the extension draws reaches
the window and what you do there goes to the extension. Its window comes back only while the extension is installed;
it closes when you remove or turn off the extension, and the view returns to the side bar if the extension crashes.
"Terminal: Move Terminal into New Window" moves the active terminal, with its running program, into a window of its own
(the same terminal, not a copy). Closing that window puts the terminal back in the panel, still running;
"Terminal: Move Terminals Back to Panel" does it for all of them. A detached terminal belongs to its editor window and
ends with it, or when the connection changes. "Terminal: Move Terminal into Editor Area" moves the active terminal into
the focused editor group as a tab, next to your files; "Terminal: Move Terminal Back to Panel" returns it, and so does
closing its tab (closing a terminal's tab never ends what runs in it). Opening another folder also returns
it to the panel; a connection change ends it like a panel terminal. Drag a terminal's tab onto another group's tab bar
to move it there; screen readers list terminal tabs with the other tabs of the focused group, and selecting one brings it
to the front. At the next start, each terminal that was in an editor group or in a window of its own comes back in the
same place as a new shell, with its name, colour and folder; nothing from the previous session runs again. A window whose display is gone opens on an attached display, made
to fit; a saved arrangement that cannot be read is ignored.

"View: Move Editor into New Window" shows the active file in a window of its own, for example on a second display;
"View: Copy Editor into New Window" does the same and keeps its tab. Both windows show one document: what you type in
one appears in the other at once, undo takes back edits made in either, and one save writes it. Each window keeps its
own cursor, selection, scroll and find bar. Completion, hover, diagnostics and go to definition work there as in a tab
(a definition in another file opens in the main window). Closing the file's window puts it back as a tab of the focused
group with any unsaved changes; ⌘W in it closes the file instead, and asks whether to save when no other tab or window
shows it. "View: Move Editors Back to Main Window" returns all of them. The windows belong to their folder: they close
when the folder or the connection changes or the main window closes (unsaved changes are kept by hot exit or asked
about, as for tabs), and come back in place at the next start; a file you also open as a tab keeps its tab. In a file's
own window the command palette, Quick Open, Go to Line, the right-click menu and the other commands and shortcuts work
as in the main window and act on that window's editor; a command that shows something in the main window (another
file, a side view) brings it to the front. Screen readers see the editor in its own window, and the terminal in its
own window, the same way as in the main window.
**Terminals after a restart.** With `window.restoreSession` on (the default), a folder's terminals come back when the
folder opens again: the panel's in the same order, and those you moved into an editor group or a window of their own in
those places, with the same folder, title, color and program. Their shells keep running when you are expected to come
back: when you **quit** Codeyard (⌘Q, Quit in the menu, an update's restart), or when it crashes or is killed. A local
folder's terminals run in a small background process of Codeyard's (the terminal daemon); an SSH
folder's already run in Codeyard's agent on the server. Leaving on purpose ends them at once, as always: **closing the
window** (even the last one), *Close Folder*, opening another folder in the window or connecting elsewhere. Open the
folder again within `terminal.persistentSessionTimeout` minutes (5 by default, at most 1440; 0 keeps nothing; after an
update's restart at least 60 minutes, unless it is 0) and you get
**the same shells back**, still running, with what they printed meanwhile and a line *Reconnected to terminal session*
(also announced in the status bar). If another Codeyard instance already has a local folder's terminals open, they stay
with it: this window starts new shells and says so in the status bar. If more than the last 256 KB of a terminal's output
came while no window was open, the line says how much was lost. A terminal no window takes back in time is ended; the
local daemon stops 10 minutes after its last terminal. Any terminal that cannot be taken back (it ended, the daemon or
the server was restarted, `window.restoreSession` is off) is a **new shell**: nothing that
ran before is started or typed again, and the shell simply starts again without a notice. If a terminal's folder is gone,
it starts in the workspace folder and says so. `"terminal.persistentScrollback": 1000` also keeps the last lines of each
terminal's history (plain text, with colors and control sequences removed) and shows them above that line; it is 0 (off) by
default, because history can contain secrets. "Terminal: Clear Saved Terminal History" removes the saved history now.
After an update that changes the terminal protocol (the new version cannot talk to the old terminal daemon), the
terminals come back on a daemon of the new version: agents resume their conversation, and once every project has come back
the old daemon is ended, so programs that were running in plain terminals are ended (the terminals start as new shells).
An update that keeps the protocol takes the same shells and agents back, still running.
Environment variables from terminal profiles are not saved. Task and test output terminals are not restored. Over SSH, a
dropped connection reconnects to the shells that are still running on the server (they are not restarted).

Terminal line editing works as in Terminal.app: ⌘← / ⌘→ jump to the start / end of the line, ⌥← / ⌥→ move by word,
⌘⌫ deletes to the start of the line, ⌘⌦ to its end and ⌥⌦ the next word (these are the shell's own keys, Ctrl+A, Ctrl+E,
Esc b…, so they work in bash, zsh and fish; full-screen programs such as vim get the plain keys). ⌘F finds in the output and
the scrollback: every match is tinted, the count follows new output without moving the selected result, ↵ steps to the previous one, ⌘G / ⇧⌘G to the next / previous (F3 / Shift+F3 on Linux and
Windows) and Esc closes. ⇧PageUp / ⇧PageDown scroll a page, ⌘Home / ⌘End (Ctrl+Shift+Home / End) jump to the top or bottom.
Right-click for copy, paste, select all, find and clear; the Terminal menu has them too. Find with several cursors: copy gives one
line per cursor, and pasting the same number of lines puts one on each cursor.
On a Turkish Q layout ⌘/ is ⇧⌘7; if that is awkward, bind `editor.toggleComment` to
another key.

Brackets and quotes close themselves (typing over the closing one skips it; with a
selection they wrap it); turn off with `"editor.autoClosingBrackets": false`. Long lines
scroll sideways (trackpad or ⇧+wheel). The minimap on the right is on by default
(`"editor.minimap.enabled": false` hides it); click or drag it to jump.

**Folding** is by indentation (works in every language): hover the gutter for the arrows.
Folds belong to the view, so groups displaying the same document can fold differently. **Word wrap**
breaks at spaces at the window edge, or at a column with `"editor.wordWrap": "wordWrapColumn"` / `"bounded"` and `editor.wordWrapColumn`; ↑↓ move by screen row. Sort lines, upper/lower case,
change line endings and indentation (click them in the status bar) are in the palette.
With the same file open in several groups, each group has its own cursors, scroll and find bar.
Edits and undo belong to the shared document.

**Editor groups** form a nested grid. ⌘\ (Ctrl+\ on Windows/Linux) adds a group to the right;
use **View: Split Editor Left**, **Up**, or **Down** in the command palette for the other directions.
Drag a divider to resize its two regions. Drag a tab within a group to reorder it, or onto another
group to move it; closing a group's last document removes the empty group. **View: Close Empty
Editor Group** also closes an explicitly opened empty group and cancels its pending file opening.
The final group remains available for opening files.

When the corresponding terminal tab is absent, ⌘1/⌘2 (Ctrl+1/Ctrl+2) focus the neighboring left/right group. The palette also provides **View:
Focus Upper Editor Group** and **View: Focus Lower Editor Group**; all commands can be rebound
in Keyboard Shortcuts. A window supports up to 32 groups. Minimum pane dimensions keep tabs and
text usable; the grid scrolls when it cannot fit, and focusing a group brings it into view.
With session restoration enabled, the grid, ratios, focused group, tab order, primary cursors and
scroll positions return when the workspace reopens, including empty groups. Existing two-group
sessions migrate automatically. Welcome/settings/diff/preview tabs stay in their owning group
while switching focus; session restoration currently saves text-document tabs and empty groups.

**PDFs** open in a read-only preview tab, including files on an SSH host. Use the arrows beside the page count
or press Page Up and Page Down to turn pages. Press `+` or `-` to zoom, drag to pan and press `0` to fit the page.
The viewer reads the file once and draws one page at a time. It accepts files up to 20 MB and cannot prompt for a password.

**Images** (png, jpg, gif, webp, svg, bmp) open in a preview tab. The toolbar zooms out and in, the percentage button switches
between 100% and *fit* (the whole picture in the window, never enlarged past 100%), and the fit button fits it. The keys with the
picture focused are `+` and `-` to zoom, `0` (or Esc) to fit, `1` for 100%, the arrow keys to move a picture that is bigger than
the window, and Space to pause or play an animation. The mouse wheel moves the picture; with ⌘ (Ctrl on Windows and Linux) it zooms
around the pointer. Drag to move the picture, double-click to switch between 100% and fit. Transparent pixels show a checkerboard.
An SVG is drawn again at each zoom, so it stays sharp; pictures an SVG points to (other files, `data:` images) are never loaded. The bar under the picture gives its size in pixels, the file size and the
format, and says when it is animated. A GIF or WebP animation plays (it starts paused when reduced motion is on, see
`workbench.reduceMotion`); an animated PNG shows its first frame. Pictures over 20 MB, 50 million pixels or 16,384 pixels on a side (and animations whose
frames add up to that many) are not decoded: the tab says so, and a damaged, cut or empty file is reported as such instead of
showing a blank tab. The tab does not follow changes to the file on disk; close and open it again.

**Find in files** (⇧⌘F) has a replace field. "Replace All" (or ↵ in the field, or "replace in
this file" on a result) does not write anything: it opens a Search Editor with a replacement
preview, described below.

**Scopes.** Under the file filter, *Search in:* chooses what Find in files looks in: **Workspace** (the default),
**Open Editors** (the files that are open now), **Changed Files** (what Git reports as changed: staged, unstaged and
untracked) or **Current Folder** (the folder of the file in front, and below it). A line under the chips says what the
choice means ("Only the 3 open files."); the lists follow the editors and the changes as they move on. While a scope
limits the search, it replaces "Files to include": the include field is dimmed and the line under the chips says "Files to
include is not used." (choose Workspace to use it again). Only the files the scope names are listed, a file of the same name
in another folder is not (a root `README.md` does not bring in `docs/README.md`). Replace All, "replace in this file" and
*Open in a Search Editor tab* use the same files, so the review shows exactly what the scope covers; a file whose name has
a comma cannot be written in the Search Editor's include list, so it is left out of that review (the panel lists it). With
a scope that names no file they do nothing. The palette has *Search: Find in Workspace*, *… in Open Editors*, *… in Changed Files* and *… in
Current Folder*. The scope looks at what the app already knows (the open tabs and the last Git status), so it runs nothing
by itself and works the same over SSH.

**History.** ↑ and ↓ in the search field step through the searches you ran with ↵ (the last 30). Each one brings back
the text, the Match case / Whole word / Regular expression / Preserve case options, the include and exclude filters and the
scope it was run with, not just the text.

While a search runs, **Stop** or Escape stops the work and keeps the query, filters and results already received.
Press Enter to run it again. Escape when no search is running clears the query.

### Search Editors and replacement review

"Search: Open Search Editor" (or the page icon in the Search panel's results bar) keeps the current
query in an editor tab of its own. Each tab remembers its query, the match case / whole word /
regex options, the include and exclude globs, the replacement, how many context lines to show
(the − / + buttons, 0–5) and the host and folders it searched. Several Search Editors can be open
at once; the Search panel stays free for other queries.

- **Navigate.** Click a match, or focus the list and use ↑ / ↓ and ↵; F4 / ⇧F4 step through the
  matches. Context lines are read for the first 2000 matches. "Rerun" (⇧⌘R) searches again in
  the same tab. In a workspace with several folders every folder is searched, as in the Search
  panel; files of other folders show as `folder › path`. A tab whose folders are no longer all in
  the workspace is marked stale.
- **Bounded.** A tab keeps at most 20000 matches in 5000 files. When the search stops at the
  result limit (`"search.maxResults"`), is stopped or fails, the tab says the results are
  incomplete.
- **Restart.** Search Editors come back with the workspace, with their query and up to 200
  results each, marked "Restored from the last session". Nothing runs and nothing is replaced
  until you rerun. A tab whose host or folder is not the one the window shows says so and cannot
  open, preview or replace anything there.
- **Preview.** "Preview Replace" (or ↵ in the replacement field) lists every change as the line
  before and after, with a checkbox per change and per file (Space toggles the focused row).
  The plan is made from the current text of each file: an open editor's unsaved text wins over
  the disk. Nothing is written before "Apply 3 changes in 2 files" (the button counts the selected
  changes and files).
- **Apply.** Apply is refused while the results are incomplete or out of date ("Search results
  are incomplete; rerun before replacing."). Open files change in their editors, one undo step
  each, and are not saved. Closed files are written one at a time, each atomically and only if it
  is still exactly what the preview read; otherwise it is left alone and reported as "File
  changed since preview". Every file keeps its encoding (UTF-8 with or without a byte-order mark,
  UTF-16, Windows-1254, ISO 8859-9, ISO 8859-1), its line endings, mixed ones included, and a
  missing final newline; a file whose encoding cannot hold the replacement, or that would not be
  written back byte for byte, is listed and not changed. Binary files are never changed. This is
  not a multi-file transaction: the report lists what changed, what did not and why, and any file
  whose outcome is unknown (for example when the connection drops), with no automatic retry.
- **Replacement text.** In regex mode `$1`, `${name}`, `$&` and `\n` work as in the find bar;
  line breaks become the file's line ending. Matching is per line, as in the search, and empty
  matches (`^`, `\b`, `x*` where there is no `x`) are never replaced. "Preserve case" follows
  each match's letter case.
- **Undo.** "Undo Replace" in the tab, or "Search: Undo Last Replace", takes the whole batch back
  once: open editors lose that one step, files get their previous bytes. A file or editor
  changed since the replacement, or reopened with unsaved edits, is reported as an undo conflict
  and kept as it is.

Search Editors work the same on SSH hosts: the host searches, reads and writes the files.

### Structural search and replace

"Search: Structural Search…" (⌥⇧⌘F) and "Search: Structural Replace…" open the Search panel in structural mode; the `$X` button in
the search box switches it on and off. The pattern is code in a language you pick (the chip next to the field; a click goes to
the next one; it starts as the language of the active file, and a selection becomes the pattern). It is matched against the
syntax tree, so spacing, line breaks and comments inside the code do not matter, and a match can span several lines.

- `$X` matches one node: an identifier, a call, a whole block. A name used twice (`$X == $X`) must match the same text both times.
- `$$$X` matches zero or more neighbouring nodes, for example all the arguments or all the statements of a block.
- Names are upper case (`$X`, `$ARGS_2`). A name that starts with `_` (and `$_`, `$$$`) matches without remembering. `$x`, a lone
  `$` and `$$` are ordinary text, so shell and PHP variables can be written as they are.
- Everything else must be the same code. A `;` at the end may be left out. Comments are ignored unless the pattern has one.
- A pattern is one expression or statement (or item, or type), not a sequence of them. In Python and Go a block is easiest written
  on one line, or with ⇧↵ in the field. Rust macro arguments are plain tokens: use `$$$` for them.
- If the pattern does not parse, the parser's position is shown under the field and nothing runs.

Results list like any search (file, line, preview), with "replace in this file" and "dismiss" on each file. The replacement field
takes `$X` and `$$$X` of the pattern; any other `$name` stays as typed. "Replace All" asks first, like Replace in Files: open files
change in their editors (one undo step), closed files are written to disk and keep their line endings. Matches inside other matches
(`f(f(1))`) are changed outermost first; search again for the inner ones. If a replacement would leave a file that no longer parses, the
prompt names it and offers to skip it.

How it works and what it leaves out:

- The folder's text search first finds files that contain the longest word of the pattern; only those are read and parsed (`.gitignore`,
  `files.exclude` and `search.exclude` apply, and so do the include and exclude fields). Unsaved editor text is used instead of the
  file on disk. It works over SSH the same way: the server searches, this computer parses.
- Files over 2 MB, binary files, and files with syntax errors are skipped; the second line of the status says how many.
  `"search.structural.maxFiles"` (default 5000) caps how many files are parsed, and the status says when it did.
- Nothing from the folder is run, so it also works in untrusted workspaces, and nothing is written before you confirm.
- Languages: Rust, TypeScript, JavaScript, Python, Go, Java, C, C++, C#, Ruby, PHP, Kotlin, Swift, Lua and Shell. A TypeScript pattern
  also searches `.tsx`, a JavaScript one `.jsx`.

Six recipes (pattern → replacement):

1. Rust, avoid building the default when it is not needed: `$R.unwrap_or($X.clone())` → `$R.unwrap_or_else(|| $X.clone())`.
2. Python, compare with `None` the right way: `$X == None` → `$X is None`.
3. TypeScript, move console logging to a logger: `console.log($$$ARGS)` → `logger.debug($$$ARGS)`; `$$$ARGS` carries any number of arguments.
4. Go, switch the logging package: `fmt.Println($$$A)` → `log.Println($$$A)`.
5. Rust, change a type everywhere it is written: `Box<Vec<$T>>` → `Box<[$T]>`.
6. Rust, only look: `$X == $X` finds a value compared with itself, and `if $C { $$$B }` lists every `if`. Leave the replacement empty to search.

**Encodings:** UTF-8 (with or without BOM), UTF-16 with a BOM, and single-byte files.
A file that isn't valid UTF-8 is read as Windows-1254 (Turkish) by default; change it with
`"files.fallbackEncoding": "iso88599"` or `"iso88591"`. Files are saved in the encoding
they were opened with (shown in the status bar). If you type a character that encoding
can't hold, saving stops with a message instead of writing a broken file.
Click the encoding in the status bar (or run *File: Reopen with Encoding…*) when a file shows
the wrong letters: the same bytes are read again as the encoding you pick, and a file that is
not valid in it stays as it is. *File: Save with Encoding…* writes the text in another encoding
right away, and refuses if a character has no equivalent there. Reopening needs the file to be
unchanged, so nothing you typed is lost.

**Large files:** files over 32 MB open read-only, a few hundred lines at a time (the line
index lives in the agent), so a 500 MB log opens in about the memory of a small one.
⌃G works there too, and ⌘F searches the file on the machine where it is (it is never copied
over SSH); ↵ / ⇧↵ step through the matches. Cancelling a search also stops while a very long line is being read or skipped.

**Suggestions without a language server:** after two letters, words from the file are
suggested (nearby words first); `"editor.wordBasedSuggestions": false` turns this off.

## Welcome, Settings page and customization

**Title bar (macOS).** The middle of the title bar holds back / forward and a search box with the folder name
(and the SSH host): click it to go to a file (⌘P). The sidebar is shown and hidden from the activity bar (or ⌘B).

**What opens at start** is a setting, `"window.startup"` (Settings ▸ Window):

- `"welcome"` (default): the **Welcome** screen. Start actions (new file, open folder, clone a
  repository, connect over SSH), your recent projects, customize links, the most useful shortcuts
  and a tip of the day. Nothing else reconnects by itself, SSH hosts included; only when you quit with projects open and
  `window.restoreSession` is on do those projects come back (see *Projects* below).
- `"continue"`: like a browser, the last folder (or SSH host) and its tabs come back. If the folder is
  gone you land on the Welcome screen with a note.
- `"blank"`: an empty window with just the logo.

*Shell Command: Install codeyard Command in PATH* in the palette links the running Codeyard as `codeyard` in
`/usr/local/bin` (or `~/.local/bin` when that one is not writable), so a new terminal finds it; on Windows it names the folder
to add to PATH. A folder or file given on the command line always opens, whatever the setting. `codeyard -g src/main.rs:42:7` (or
`--goto`) opens the file with the cursor at line 42, column 7; the column is optional. While Codeyard runs (macOS and Linux),
`codeyard FILE` opens the file as a tab in the window in front instead of starting a second Codeyard, and a folder opens as
it does from Finder; `-n` (`--new-window`) starts a window of its own anyway, and so does any option that sets up a window
(`--connect`, `--panel`, `--no-extensions`…). `-w` (`--wait`) returns only when that tab is closed, so Codeyard can be git's
editor: `git config --global core.editor "codeyard --wait"`, and `git commit` opens the message as a tab and goes on once
you close it (it fails, as with any editor that is not closed, if Codeyard quits first). With nothing running, `--wait`
starts Codeyard first. An option Codeyard does not know is refused with a short message instead of being opened as a file;
a file whose name starts with `-` goes after `--`. An empty editor
shows the Welcome content unless the setting is `"blank"`; "Help: Welcome" opens it as a tab.
`"window.restoreSession"` is separate: it brings a folder's tabs and unsaved changes back whenever
you open that folder. Right-click the Dock icon (macOS) for your open windows (at most six, the front one first), New Window,
Open Folder in New Window…, Connect to SSH Host…, a *Recent Projects* submenu and Settings…; recent projects are also under
File ▸ Open Recent. The first window opens where the last one was closed; a new window (New Window, the Dock's Open Folder in New Window…)
opens at the size of the window in front, a little down and right of it, with a projects list of its own; a project opened from
a window takes that window's place (see *Projects*). A recent project or Open Folder… never replaces the folder of the front window: an empty
window takes it, a project that is already open comes forward, and any other opens in a window of its own.

The gear at the bottom of the activity bar is one menu: **About Codeyard** (version), Settings,
Color Theme, File Icon Theme, Keyboard Shortcuts and the Command Palette.

**Settings** (⌘, or "Preferences: Open Settings") is a page with categories, search, switches,
option buttons and number fields; every change is written to `settings.jsonc` (comments stay)
and applies at once. A dot marks values that differ from the default, "Reset" removes them, and the **Modified** view lists them all.
Text and number fields apply with Enter. Unsubmitted drafts survive unrelated settings changes; a hint marks them until applied or reset.
Search words can appear in any order across a setting's name and description: `terminal font` finds terminal font settings.
Use `@modified`, optionally followed by search words, to find changed settings across categories.
"Preferences: Open Settings (JSON)" opens the file itself. The Uppercase / Lowercase / Title Case commands follow `editor.caseLocale`
(`auto`: Turkish `i`/`İ`, `ı`/`I` rules when the text contains ı İ ş ğ).
"Help: Keyboard Shortcuts Reference" lists every command with its keys (searchable, click to run).

Make it yours:

- **Colors:** pick one of 21 themes (the defaults Codeyard Dark and Codeyard Light, Midnight, Daylight, Dracula, One Dark, Nord,
  Solarized Dark/Light, GitHub Dark/Light, Catppuccin Mocha/Latte, Tokyo Night, Gruvbox Dark, Rosé Pine, Rosé Pine Dawn,
  Everforest Dark, Kanagawa Wave, high contrast…),
  change single colors with `"workbench.colorCustomizations": { "accent": "#ff8800",
  "[Dracula]": { "syntax-string": "#a6e22e" } }` (roles are the names in the theme files; an
  entry in `[brackets]` applies to that theme only), or "Theme: Save Current Colors as User
  Theme…" to keep your tweaks as a theme file. Color themes from another editor dropped into
  `~/.config/codeyard/themes` are imported.
- **Icons:** "Theme: Pick File Icon Theme…" previews Material Icons (default: colored icons by language and tool, folders
  marked by purpose), Catppuccin Icons (pastel; Mocha on dark color themes, Latte on light ones), VS Code Icons, Seti (small
  single-color file icons, no folder icons), Codeyard Prism and Codeyard Line (Codeyard's own drawn sets: filled pages, or gray
  outlines, with one color and glyph per kind of file; they read on light and dark themes alike) and None (`"workbench.iconTheme"`). A file is matched by its whole name
  (`Cargo.toml`), then by its longest known extension (`a.test.ts` tries `test.ts`, then `ts`), and gets the set's plain
  file icon otherwise. The old values `glyphs`, `minimal`, `codeyard`, `badges`, `colorful` and `apple` still load and mean Material.
  The icon files and how they are chosen: [file-icons.md](file-icons.md).
- **Layout:** `workbench.fontFamily` (UI font), `workbench.activityBar.visible`,
  `workbench.statusBar.visible`, `workbench.editor.showTabs`, `workbench.tabs.closeButton`,
  `workbench.tabs.showIcons`, `workbench.breadcrumbs.enabled`, `workbench.tree.indent`.
  Sidebar sections (Open Editors, Outline, Timeline, Graph…) fold when you click their title and
  resize when you drag their edge; the layout is remembered.
- **Editor:** `editor.cursorWidth`, `editor.renderLineHighlight`, `editor.matchBrackets`,
  `editor.folding`, `editor.hover.enabled`, `editor.quickSuggestions`, and
  `files.associations` (`{ "*.tpl": "html" }`) next to the options listed below.
- **Snippets:** type a prefix and press Tab (`fn`, `for`, `def`, `html5`…); "Snippets: Insert
  Snippet…" lists them. "Preferences: Configure User Snippets" opens
  `~/.config/codeyard/snippets/<language>.json` in the common JSON snippet format (`global.json`
  applies to every file).

## Source control, Timeline and more

**Graph.** Source Control shows the history of all branches as colored lanes (at most seven
columns), one line per commit: message, author and the most important branch/tag chip
(`"git.graph.showHash"` adds the short hash; `+2` after the chip lists the other labels when you hover it).
A line has the color of its branch, and the branch's label wears the same color, so a label and the line it names read as one: the
checked-out branch is always the accent color, `main` (or `master`) and `develop` have a color of their own, any other name keeps the color
it hashes to (and moves to the next free one if a line beside it has it), and a line without a name (a merged, deleted branch) takes the next free
color. A commit that is only on this computer (not pushed yet) has an up arrow and says so in its hover card. Every row is only as wide as the branches running
next to it, so history reads from the left edge and side branches step to the right. Commits the upstream has and your branch does not (fetched but not pulled yet) are drawn faint, all at one level: their text, their hollow node and the lines that lead only to them, down to the line into the commit you are on. The lines of your own history stay full where they pass them, so a local branch is never broken up by them. Sync pulls them and they become solid. A screen reader's description of the row says "not pulled yet". Hover a commit
(the card is read while the pointer rests, so it opens complete and fades in) for a short card with its author, date, the start of its message, labels, hash (and a merge's parents) and how much it
changed: the number of files and the added and removed lines (a merge shows what it brought in against its first parent).
The card does not list files, so it stays the same size however big the commit is. When the repository's `origin` is on
GitHub, the card has links to the commit and, if its subject names one (`Merge pull request #12` or a trailing `(#12)`),
to the pull request; the card stays open while the pointer is on it, so the links can be clicked. The changes are read when
the card shows, once per commit, so scrolling through the graph runs no Git commands. The files are under the graph when you
click a commit, which is also the way to reach them from the keyboard. Click a commit for its message, files and `+/−` counts below
the graph (click a file for its diff; double-click for the file list). A signed commit shows what git says of its signature
there: *Verified* (with the signer in the tooltip), *Signed* when the key is not trusted or cannot be checked here (an SSH
signature needs `gpg.ssh.allowedSignersFile`), and *Expired*, *Revoked* or *Bad signature* in red. Right-click for copy hash,
create branch or tag here, checkout (detached), cherry-pick, revert and reset (a cherry-pick or revert that conflicts is
undone, never left half done; for a merge commit the first parent is the mainline). Before a reset Codeyard counts the
commits that leave the branch: a hard reset always asks and says how many leave, how many exist on no other branch, tag
or remote (afterwards only Git's reflog finds them) and how many are already on the upstream; a soft or mixed reset asks
only when some are already on the upstream, because the next Sync would bring them back. The result names the commit the
branch was at, so `git reset <hash>` returns there.
**Squash and reorder.** The commits that are not pushed yet can be cleaned up without a terminal. Shift-click a second row to
pick the run from the selected commit to it (rows of the branch's own line only), then right-click it: **Squash N Commits…**
opens a card with the messages of the commits, oldest first, as one text to edit (several paragraphs are fine): ↵ is a line
break, ⌘↵ (Ctrl+↵) squashes, Esc closes the card and changes nothing. What is in the card when you squash is the whole message
of the new commit, which has the oldest commit's author and date. **Move Commit Up** / **Move Commit
Down** swaps a commit with its newer or older neighbour. Commits above a squashed run are replayed on top of it, none is
dropped. The new history is built in a temporary worktree and installed with one ref update that names the old tip, so the
branch is either rewritten completely or untouched, and the checkout's files, index and uncommitted changes are never touched
(the files at the tip are checked to be identical before and after). It is refused, with the reason, for a commit that is
already on the upstream (or on any remote when there is no upstream), a merge among the commits that would be replayed, the
repository's first commit, a detached `HEAD`, a branch checked out in another worktree, more than 1000 commits, or when the
branch moved since the graph was read; a reorder that would conflict names the two commits. Your hooks (`commit-msg`,
`pre-commit`) and `commit.gpgsign` apply as for a normal commit, and one that refuses stops the rewrite. *Reword…* opens the same
card with one commit's message to edit. *Commit Staged as Fixup* commits what is staged as `fixup! <subject>` of the commit
right-clicked, and *Autosquash Fixup Commits* (also *Git: Autosquash Fixup Commits* in the palette) folds every unpushed
`fixup!` and `squash!` commit into the commit it names, as `git rebase -i --autosquash` does: a fixup keeps the target's
message, a squash adds its own body, and a `fixup!` that names no unpushed commit stays where it is. Stopping in the middle to
edit a commit's content, dropping commits and rewriting pushed history stay with the terminal. The old commits remain in the
reflog (`git reflog`). The header searches
commits (message, author, hash, branch), fetches, pulls and pushes (with the counts of commits to pull
and to push) and reloads; its **…** menu picks the view (Graph, List with times, Days), the scope (all
branches or the current one), *Only My Commits* and *Hide Merge Commits*, and offers sync, pull
(rebase), push tags, checkout, new branch and new tag. Active filters show as chips under the header;
click one to turn it off. Stashes are listed with apply, pop and drop. `"git.graph.limit"`,
`"git.graph.allBranches"` and `"git.timeline.limit"` tune it; the Changes groups fold too.

The graph list takes Tab: ↑ ↓ move the selected commit, Page Up and Page Down move by ten, Home and End go to the ends, and ↵ opens
the commit's files. **Go to Current Commit** in the **…** menu selects the commit the checked-out branch is at. The right-click
menu of a commit offers *Checkout <branch>* for the local branches that point at it. History is cut at `"git.graph.limit"`
(300 by default); when it is, a bar under the list says so and **Load more** brings in 300 more commits (up to 10,000 in a
session), and a search that finds nothing says it looked only in the commits that are loaded. Notes and other refs outside
branches, tags and remote branches are not drawn.

**Explorer sections.** OPEN EDITORS, the folder tree, **OUTLINE** (the symbols of the open file) and **TIMELINE** (the file's git
commits plus a saved copy for every save, "local history"; click an entry for a diff).

**Local History and secrets.** The copies live in Codeyard's data folder, outside the project, so a copy of a secret would
outlive the file, its `.gitignore` entry and a clean-up of the project. Local History therefore never copies secret files:
`.env` and `.env.*` (not `.env.example` or `.env.sample`), `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`,
`id_ecdsa*`, `*.kdbx`, `.netrc`, `.npmrc`, `.pypirc`, `credentials*.json` and `*.tfstate`. The names are what is checked, not
the content: a secret in an ordinary file is copied. `"localHistory.exclude"` adds patterns of your own (`"*.secret.yaml"`;
a pattern with a `/` such as `"config/*.secret.yaml"` matches a run of folders and the file at its end; case is ignored) and
`"localHistory.enabled": false` turns Local History off. When a file that Local History does not keep was copied before, its
old copies are deleted at its next save, and a forced save that overwrites it does not keep the overwritten version either.
TIMELINE says "Local History is off for this file" instead of an empty list. These settings are read from your own settings
file only; a folder's are ignored.

A file's copies are kept for 30 days, at most 40 of them, and a file over 2 MB is not copied.

Copies of a **server's** files are written on this computer, so the first save of a file on a server asks, once per server,
whether to *Keep* them or not (*Don't Keep*, also what Escape does); nothing is written before the answer. `"localHistory.remote"`
decides without asking: `"keep"` or `"off"` (`"ask"` is the default). **Local History: Delete…** in the palette removes the
copies of the open file or all of them, and says if any copy could not be deleted.

**Outline and breadcrumb symbols.** When a language server runs for the file and offers symbols, the Outline and the
breadcrumbs use its answer (classes, methods, fields, with their real ranges); until it answers, and for files with no server
(also over SSH), they use line patterns for the common languages and Markdown headings, which is why a method can show as a
function there. Each symbol has an icon: a tinted square with a mark for its kind (module, class, type, interface, enum,
function, property, field, variable, constant, heading). The box above the list filters as you type: every word must be in a
name, ignoring case (and Turkish i/ı), and the enclosing symbols of a match stay as context. **Sort** cycles *Position*
(document order, nested), *Name* and *Kind* (flat lists, with the parent's name beside each symbol). **Follow Cursor** (on by
default) scrolls the list to the symbol the cursor is in as it moves. The sort order and the switch are remembered for each
workspace. Files over 30,000 lines have no outline.
Clicking the empty space under the tree clears the selection so new files go to the root; open
folders are remembered per project; ⇧→ / ⇧← (or the context menu) open or close everything
inside a folder. Right-click ▸ Find in Folder… limits the search to it.

**Search.** F4 / ⇧F4 step through the results; ↑ / ↓ in the field recall earlier queries;
the toolbar folds or opens all results and re-runs; each file has "replace in this file" and
"dismiss"; `"search.smartCase"`, `"search.exclude"`, `"search.collapseResults"`.

**Also new:** inline blame (who changed the cursor line, at its end; `"git.inlineBlame"`), Markdown
preview (⇧⌘V, live), compare with clipboard / with the saved file, run the selected text (or
line) in the terminal, last edit location, scratch files that need no folder, JSON format and
minify without a language server, camelCase / PascalCase / snake_case / kebab-case /
CONSTANT_CASE transforms, Base64 / URL / HTML encode and decode, more line sorts, insert date or
UUID, block comment toggle, recently used commands first in the palette,
"Git: Clone Repository…".

Markdown files (`.md`, `.markdown`) also have a **Read** button above the editor. In the
reading view, **Code**, Escape, or the preview shortcut returns to the source without
losing edits. Code blocks support syntax colors, horizontal scrolling and **Copy code**.
Heading links scroll within the document, with unique anchors for repeated or colliding
titles; relative file links open in Codeyard. Relative images load from the document's
own filesystem, including SSH hosts (up to 20 MB per
image, with the same 50-million-pixel limit as image tabs). External image URLs remain clickable links rather than loading automatically.
MDX components are not executed.

## Settings and keyboard shortcuts

`⇧⌘P` → "Preferences: Settings" lists the settings with their current values: pick one to
toggle it, choose from its options or type a value; it is written to `settings.jsonc` (your
comments stay) and applies at once. "Preferences: Open Settings" / "Open Keyboard Shortcuts" open the files themselves:
`~/.config/codeyard/settings.jsonc` and `keybindings.jsonc` (comments and trailing commas are
fine). Changes apply on save; mistakes show in the status bar instead of being ignored.
### Keyboard Shortcuts page

"Preferences: Keyboard Shortcuts" (also **Keyboard Shortcuts** in the Manage menu and on the Settings page) lists every
command with its keys, one row per key. Each row shows the command, the key, the context it works in (`when`, for
example `Editor`) and where the key comes from: **Default**, **Extension** or **User** (an entry of `keybindings.jsonc`).
The search finds a command by its name or id, or a key: type `comment`, `workbench.quickOpen`, `⌘D` or `cmd+d`.

Select a row (click, or Up and Down) to see its buttons:

- **Change key** (also double-click, or Enter) records a new key in place of this one. Press the keys, for example
  `⌘K ⌘I` for a sequence of up to three chords, then Enter to save; Escape cancels. While the page listens, no shortcut
  acts: the key you press is recorded, even one the application uses. Keys are recorded as your keyboard produces them, so
  `ctrl-ö` on a Turkish keyboard is written as `ctrl-ö`. Enter by itself is recorded as the key Enter; Escape cannot be
  recorded here (write it in the file). A printable key on its own (`a`, `5`, Space, Shift+letter) is refused with a message, because a
  shortcut without a modifier would stop you typing that key; add Ctrl, Alt or Cmd, or use a function key, an arrow or Tab. After a
  first chord any key is fine.
- **Add another key** gives the command one more key.
- **Remove key** deletes every identical entry of yours (the page names the command and key; an entry that had `args` loses them,
  and the message says so), or turns a default or extension key off (an entry with `"command": null` that comes first
  in the file).
- **Reset to default** removes everything `keybindings.jsonc` says about the command, including the keys it turned off.
- **Run command** closes the page and runs the command.

The change is written to `keybindings.jsonc` as one entry, with your comments, other entries and line endings left as they
were, and applies at once. If the file does not parse, nothing is written and the page says so. When a key is also used by
another command in an overlapping context (or is the first key of a sequence another command uses), the row shows a
**Also used by …** badge naming it, and so does the row of the other command; the later of two bindings wins, and you can
search for `conflict` to list them. Some of the default keys already share a key with another command in a different
place (the terminal's `⌘K` and the `⌘K` sequences); they are real and shown. A command is bound by its id, so a command
without an id cannot be changed on this page. **Open keybindings.jsonc** opens the file itself.

### Profiles

A profile is a named bundle of your settings (the theme is one of them), keybindings and snippets. Use one for work and
one for a demo, or one with big fonts for a talk. There are no accounts and nothing is synced: a profile is a folder.

- *Profiles: Create…* makes a profile with the default settings, keybindings and no snippets, and switches to it.
- *Profiles: Duplicate Current…* makes a copy of the profile in use (the default profile included) and switches to the copy.
- *Profiles: Switch…* lists **Default** and your profiles. Settings, keybindings, snippets and the theme change at once, in
  every window, without a restart. The status bar shows **Profile: name** while a profile other than the default is active;
  click it to switch.
- *Profiles: Rename…* and *Profiles: Delete…* work on the profiles you made. Deleting the active profile asks first, switches to
  Default and then removes the folder.

Profiles live in `~/.config/codeyard/profiles/<name>/` (`settings.jsonc`, `keybindings.jsonc`, `snippets/`). **Default is the
config folder itself**, exactly as before: if you never create a profile, nothing is added to it and nothing changes. The
active profile is named in `~/.config/codeyard/active-profile`; deleting that file switches back to Default. Editing a profile's
files by hand works like editing the default ones.

Layers, lowest first: the defaults, the active profile's `settings.jsonc` (instead of the default `settings.jsonc`), the
workspace file, the project's `.codeyard/settings.jsonc`. A project's settings still win, and a project's restricted settings still
need a trusted folder.

A profile name is also a folder name, on every system, so it must be 1 to 40 letters, digits, spaces, `-`, `_` or `.`; it
cannot start or end with a dot, be a Windows device name (`CON`, `NUL`, `COM1`, … also with an extension), be `Default`, contain
combining marks (type `é` as one character), or differ from another profile only in letter case (`Work` and `work` are one folder on
macOS and Windows). Turkish letters such as `ç ğ ı İ ö ş ü` are fine. If the active profile's folder disappears or
`active-profile` holds something that is not a profile name, Codeyard uses the default profile and says so; if the folder is there but
cannot be read right now (permissions, a network drive), the file is kept, the message appears once, and the profile returns when
the folder can be read. Two spellings of one folder name (a letter followed by a combining mark, Hangul jamo, the Kelvin sign) are
refused; Codeyard has no full Unicode normalization, so rarer look-alike characters are not detected.

What is not part of a profile: extensions (installed extensions, their data and settings) and their update state, color theme
*files* in `themes/`, recent folders, open windows and files, hot exit and other session state, spelling words, and the
`security.workspaceTrust` decisions. These stay as they are when you switch. Extensions per profile are not supported.

A project can override settings in `.codeyard/settings.jsonc` (or `.vscode/settings.json`).
To start over, "Preferences: Reset Settings to Defaults…" (or **Reset All Settings…** on the Settings
page, next to **Open settings.jsonc**) replaces `settings.jsonc` with this version's default file after
you confirm; the old file is kept beside it as `settings.backup-<time>.jsonc`.

**Workspace Trust.** A folder you open can carry settings, tasks and debug configurations that run
programs. Until you trust a folder, its project settings cannot set `terminal.shell`, `lsp.servers` or schema
associations (the status bar says which keys were ignored), **language servers do not start** (a notice says so once;
they can run the project's build scripts), `$schema` addresses are only downloaded from SchemaStore, and running a task,
a test or the debugger first asks "Do you trust the authors of this folder?". A repository whose own Git settings name a
program (a filter, diff or merge driver, an ssh or credential command, a hooks folder) gets **no Git at all** until it is
trusted: `git status` alone would run its filters. A notice names the settings. Folders you had already opened before this
rule existed are trusted once. Trusting is remembered per folder (per host over SSH) and starts the language servers at once;
`Workspace: Trust This Folder` does it without a question. A folder trusted through its parent can only be removed
through the parent's record in the list. With a workspace file open, trust covers the workspace as a
whole: the question becomes "Do you trust the authors of this workspace?" and names the file, and the answer (or
`Workspace: Trust This Folder`) trusts the file's own folder and every folder it lists in one step. A folder the
workspace does not list is still asked about on its own, and over SSH the trust only holds on that host.
A folder you open untrusted asks once whether to trust it, on a card that says what Restricted Mode keeps off (**Trust Folder**,
**Trust Parent Folder and Subfolders**, or **Don't Trust**, which Return and Escape answer; `security.workspaceTrust.startupPrompt` can make it ask every time or never), and until you do
the status bar shows **Restricted Mode**. Click it, or run `Workspace: Manage Workspace Trust…`, to trust the folder or its
parent, to stop trusting the open folder, or to remove any trusted folder from the list.
`security.workspaceTrust.enabled: false`
in your own `settings.jsonc` turns the check off; a project file can never change that key.

```jsonc
{
  "theme": "studio-dark",              // or "auto"; see Themes for the ids
  "editor.fontSize": 14,
  "editor.tabSize": 4, "editor.insertSpaces": true,
  "files.autoSave": "afterDelay",      // "off", "afterDelay", "onFocusChange"
  "files.trimTrailingWhitespace": true,
  "files.exclude": ["**/node_modules"],
  "terminal.shell": "/bin/zsh",
  "window.startup": "welcome",         // or "continue", "blank"
  "window.restoreSession": true
}
```

```jsonc
[
  { "key": "ctrl-ö", "command": "terminal.toggle" },
  { "key": "cmd-d", "command": null }   // unbind
]
```

Unknown command ids get a "did you mean" hint. Coming from another editor? ⇧⌘P → "Preferences:
Import Settings and Shortcuts from Another Editor" copies the settings that have an equivalent here and
your shortcuts (into a marked block of `keybindings.jsonc`, so importing again replaces it, also a block an earlier
version wrote); it reports what had no equivalent. The other editor's files are only read. Open tabs, cursors and unsaved changes are
restored on the next start (hot exit).

## Interface scale

*View: Zoom In* (⌘= or ⌘+), *Zoom Out* (⌘-) and *Reset Zoom* (⌘0; Ctrl on Windows), also in the View menu, make the
whole interface larger or smaller: menus, the activity bar, side bars, tabs, the editor, the terminal, dialogs, tooltips
and the status bar together. The steps are 75%, 80%, then every 10% from 90% to 200%; Reset Zoom returns to 100%. The
status bar shows the new value ("Interface scale: 110%").

Each change is saved as `ui.scale` in your own `settings.jsonc` (0.75–2, default 1) and applies at once to every open
window and after a restart. You can also type a value there or in *Preferences: Settings*, such as `1.25` (it is rounded to whole
percent); Zoom In and Zoom Out then continue from the next step. If the settings file cannot be written (no settings
folder, a read-only folder), the zoom still applies for the session and a settings reload keeps it, until the file's
own `ui.scale` changes. A value that is not a number from 0.75 to 2 is ignored with the message
"Interface scale must be between 75% and 200%." and the interface stays at 100%. A project's `.codeyard/settings.jsonc`
cannot set it.

`editor.fontSize` and `terminal.fontSize` stay the sizes you chose: at 150% a 14 pt editor font is drawn 1.5 times as
large, once, together with the rest of the window. The display's own scale (Retina, Windows display scaling) is applied
separately, so moving a window to another monitor keeps the chosen interface scale. Window sizes and the minimum window
size are in screen points and do not change when you zoom; when a small window cannot show every activity bar button,
the buttons scroll, a small chevron at the top or bottom edge shows that more are hidden, and the Manage button stays at
the bottom.

## Interface language

The interface is English; **Turkish (`tr`)** is the first translation. The setting `"ui.language"` (your own `settings.jsonc` only,
a project file cannot change it; also on the Settings page) takes `"auto"` (default), `"en"` or `"tr"`:

- `auto` follows the system language: on macOS the first supported language of System Settings ▸ Language & Region, on Windows
  the user's locale, elsewhere `LC_ALL`, `LC_MESSAGES`, `LANG` and `LANGUAGE` in that order. A system language without a translation
  (or no information at all) gives English. Note: `editor.caseLocale` is a separate setting (it only affects the case commands).
- The language is applied when the settings load and **at once when you change the setting**, no restart: the macOS menu bar and Dock
  menu are rebuilt, the other surfaces read the language every time they are drawn. A palette or dialog that is already open keeps
  the language it was opened with.

**What is translated.** Everything the program itself writes: the application menus (macOS menu bar and Dock menu, the in-window menu bar
on Windows and Linux), every command in the palette, the Welcome screen, the status bar, the editor and its context menus, the find
bar and popups, Source Control and its menus, the Explorer, Search, Problems and the bottom panels, the pickers, the Settings and
Keyboard Shortcuts pages (including the description of every setting), prompts, notices and error messages, confirmation dialogs
(unsaved changes, delete, replace in files, folder trust, transfers, Git), SSH hosts and port forwarding, the debugger, `.http`
requests, GitHub pull requests and the About dialog. The palette finds a command by its translated **or** its English label
(`file: new file` finds "Dosya: Yeni Dosya…"; Turkish letters match their plain forms, `gorunum` finds "Görünüm").

**What stays English**, on purpose:

- command ids, key bindings, setting names and the values in `settings.jsonc`, and everything that is data: file, folder, branch and
  author names, commit messages, language names, shell commands in install hints (`npm i -g …`) and task labels (`test: name`), which
  double as identifiers;
- text written by other programs and shown inside a Codeyard message unchanged: `git`, `ssh`, `curl`, language servers, debug adapters,
  the operating system; HTTP reason phrases ("Not Found"); the lines in the Output panel; the crash report file;
- the Alt+letter menu shortcuts on Windows and Linux (Alt+F opens "Dosya") and the items the system adds to its own menus
  (macOS Services, Window and Edit extras), which follow the system language;
- the documentation.

Warnings about the settings file are produced while it loads, so right after a language change the first reload may still show them in
the previous language. A string that bypasses the translation system is a bug: a test fails when user-visible text is not wrapped, so new
text arrives translated (see [translating.md](translating.md)).

**Adding or improving a language.** Translations are plain text files compiled into the binary (`crates/app/locales/<code>.tsv`, no new
dependency). The format, plurals, quality bar, the template file and the commands that show coverage are in
[translating.md](translating.md). A missing entry is never an error at run time: that string simply stays English.

## Notifications

Messages from the app (a language server that did not start, a failed update, a Git error, a file that could not be
saved) used to replace each other and vanish. Now every one is kept.

- **Toasts.** An information message or a warning shows in the status bar for a few seconds; an error, or any message
  with buttons, shows as a card at the bottom right (an error until you close it; a question until you answer it).
- **The bell** at the right end of the status bar counts the warnings and errors you have not looked at yet, in red when
  one of them is an error. Information messages ("Copied", "Pushed") are kept in the list but never counted. Click the
  bell, or run *Notifications: Show*, to open the list.
- **The list** shows the newest first: an icon for the severity, where it came from (Git, Tasks, Language, Update…),
  how long ago, the message, and a button when there is something to do about it. A message that repeats is one row with
  a counter (`×3`) that moves to the top. Each row has **Copy** (the message and its details, such as a command's error
  output) and **Dismiss**; the header has **Do Not Disturb**, **Clear all** and **Close**. The list keeps the last 200
  messages and is empty again when you restart: nothing is saved to disk.
- **Buttons on a message.** When there is something you can do about a message, its row has a button (a question has
  one per answer, each reached with Tab and pressed with Enter), and its card shows the same buttons. Pressing one runs it
  and removes the message, except **Show in Folder**, **Open File** and **Retry**, which keep it until the problem is gone.
  **Show in Folder** opens the file or folder in Finder or Explorer (the nearest folder that
  still exists when the path is gone), **Open File** opens a file in a tab (a `settings.jsonc` that does not parse opens at the line of the mistake), **Retry** runs the failed step again (save the
  file, write the setting, check for updates), and a few messages offer a command, such as *Check for Updates…*. A retry
  that works removes the old failure from the list; saving the file by hand does the same. Retry is careful: it never
  replaces a version another program wrote (if the file changed on disk it opens the tab and tells you to resolve the
  conflict first), it only saves the file of the machine that failed, and it does not write a setting into another profile's
  settings file or over a value that was changed in the file since. The buttons hold only a path or the name of a step, so a message
  never keeps a window or a file open.
- **Messages about files** say what failed, on which path, the likely reason and what to try. For example: "Could not save
  /work/notes.md. The disk is full (or your quota is used up). Free some space and try again." The operating system's
  own words are kept in the details, so **Copy** gives you both. Reasons that are covered: no permission, not found, name
  already used, disk full, read-only disk, another disk, bad or too long name, folder not empty, in use by another
  program, timeout, interrupted and a closed connection. A long path is shortened in the sentence (the start and the file
  name stay); the whole path is in the details. Control characters and text-direction marks in a file name are written out
  (`\u{202e}`), so a name cannot make a message read differently from what it says.
- **Things saved in the background.** Codeyard remembers your tabs, layout, window position, the open folders of the
  Explorer, additional folders and terminals in its state database. When that cannot be written (a full or read-only
  disk), you get one warning for each of these per session, "Could not save your open tabs and layout; they will not be
  restored next time", with a **Show in Folder** button for the state folder. It does not repeat on every save.
- **Background update checks.** Being offline is expected, so a check that cannot reach the server is only written to the
  list as information ("Couldn't check for updates", with the reason in the details), without a toast and without
  counting on the bell. Repeats collapse into one row. A check that fails for a reason you can act on (a broken secure
  connection, a signature that does not match) is a warning or an error with the details and a **Retry** button; a later check
  that works removes it.
- **Git and Local History.** A file's history never shows an empty side because git failed: you get the error instead
  ("Could not read a.rs at 1a2b3c4: …"). A file that is simply new or deleted in a commit still shows as added or deleted, and
  the oldest commit of a shallow clone says its history is cut instead of showing the whole file as added. When
  Local History cannot write its copies (a full or read-only disk), one warning per session says so, with **Show in
  Folder**.
- **Keyboard.** In the open list, Up, Down, Home and End move between rows, Enter runs the row's button, Delete
  dismisses the row, ⌘C (Ctrl+C) copies it and Escape closes the list and puts the focus back where it was (or on the
  editor when that is gone). Tab and Shift+Tab walk the buttons (each row's action, Copy and Dismiss, then Do Not
  Disturb, Clear all and Close); Enter or Space presses the one that has the keyboard. The list closes when the
  focus moves elsewhere, for example when you click in the editor. It counts what it shows as seen only while it has the
  keyboard, so a failure that arrives after you left stays on the bell.
- **Do Not Disturb** hides information and warning toasts. **Errors still show their card** and are still announced to a
  screen reader, as in VS Code, so a failure is never missed. Everything is still recorded, and warnings and errors
  still count on the bell (shown with a crossed bell). It lasts until you turn it off or close the window. Messages that
  only report progress (an extension's "Indexing… 40%") are shown as they tick but are not kept in the list. The
  palette has *Notifications: Show*, *Notifications: Clear* and *Notifications: Toggle Do Not Disturb*.

## Updates

Codeyard can tell you when a new version is out and install it for you. It never looks on its own unless you said so.

![The update dialog, with made-up release notes for a version that does not exist](screenshots/update-available.png)

**What is checked.** A check downloads two small files from the project's GitHub releases: the checksum list `SHA256SUMS.txt` and its
signature. github.com answers each request with a redirect to GitHub's release download host (`release-assets.githubusercontent.com`).
When the list names a newer version a third file follows, the release notes, and the installer when you choose to install. GitHub
sees your IP address and that the request comes from `curl`. No cookies are kept, no account or identifier is in the address, and
nothing about you, your files or your machine is sent beyond what any web request carries.

**What it does not do.** Codeyard never installs anything without your confirmation, and an update that Codeyard installs does not go
through macOS's first-launch check (Gatekeeper), because the files come from `curl`; macOS releases are signed with Developer ID
and notarized, and what protects an in-app update is the signed checksum list (see *How it is verified*).

**When.** The setting `"update.check"` (your own `settings.jsonc` or the Settings page; a folder's `.codeyard/settings.jsonc` cannot
set it) takes:

| Value | What happens |
| --- | --- |
| `ask` (default) | Nothing is checked. A few seconds after the first window opens, once, Codeyard asks whether to check daily. *Check Daily* and *Only When I Ask* write `daily` or `manual` for you; closing the question with Esc writes nothing and asks again after 30 days. |
| `daily` | Looks when Codeyard starts and then once in 24 hours while it runs (one successful check a day). If a check fails, for instance offline, it is tried again every three hours while Codeyard runs, but after three failed attempts in a day it waits for the next day. A newer version shows a badge on the gear button (no notice, no status bar text) at the bottom of the activity bar; a failed check is only logged to stderr. |
| `manual` | Only **Help ▸ Check for Updates…** (palette: *Help: Check for Updates…*; on macOS also under the *codeyard* menu) looks. |

That command works whatever the setting says, and shows its errors. Debug builds and windows started with `--do` or `--panel` never
ask and never check by themselves.

**The dialog.** On macOS it is a window of its own, titled *Software Update*, with the app's icon, like the update windows of other Mac
apps (other systems draw it as a card over the editor). Closing it with the red button, ⌘W or Esc does what *Later* does. *Checking*, then either "Codeyard is up to date" or the new version with its release notes. *Install and Restart*
downloads the installer (progress in megabytes), checks it, replaces the app and restarts it by itself while the dialog is still open (*What comes back* below); if you hide the dialog meanwhile, nothing restarts unasked and the gear badge and *Restart to update…* wait for you. *Later* closes the dialog and keeps the badge
on the gear button; the gear's menu starts with the update ("Update 0.13.0…", "Updating… 40%…", "Restart to update…") and ends with *Check for Updates…* while there is none. *Skip This Version* hides that version from the notice and the item for good; a manual check still offers it and a
newer version is not skipped. *Release Page* opens the release on GitHub. Esc or *Hide* during a download closes the dialog and the
download goes on (the gear button shows a spinner and says "Updating… 40%" in its tooltip; open its menu to come back); *Cancel* stops it and removes the partial file. Quitting
during a download cancels it; during the few seconds the app is being replaced (in any window) you are asked before quitting, and that
window does not close. The notes are reached with Tab and scroll with the arrow keys, Page Up/Down, Home and End (a screen reader is
given their text, the first 8 KB of it; Codeyard draws at most the first 64 KB of very long notes and points to GitHub for the rest).
Closing the dialog of a failed update dismisses the failure and the red badge on the gear button.

**What's new.** The first start after an update opens a dialog with the notes of the version you now run, under Features,
Improvements, Fixes and Security, once; *Release Page* opens the full notes on GitHub. A new install, or a profile that ran a newer
version, shows nothing. The notes are those of `CHANGELOG.md`, compiled into the app, so they appear offline.

**What comes back after the restart.** Every window that has a folder open is reopened, on the same computer or SSH host, and the one that
was in front is in front again, and the other projects are reopened hidden behind it, as before the restart; it does not matter what
`window.startup` says, because a restart is not a launch. Windows that showed the
start page stay away. What a window shows again is the same as after any quit: its tabs, cursors and layout when `window.restoreSession`
is on, and the edits you had not saved when `files.hotExit` is on as well (with hot exit off you are asked before a restart that would
lose edits). The dialog lists only what will happen with your settings. A window on an SSH host reconnects like *continue* does, which
can ask for a password again; terminals and agents are taken back, still running (the terminal daemon keeps them for at least an hour
after an update's restart; see *Terminals after a restart*), and a folder that has been deleted is reported
instead of reopened. Codeyard leaves the list of windows in a small file in its state folder just before it quits; the new version reads it
once, only for ten minutes and only when it is the version that was just installed, and deletes it, so nothing is left to repeat the
reopening later (details: [architecture.md](architecture.md#updates)). On Windows the installer starts the new version with the
same flag; that has not been tried there yet.

**How it is verified.** The checksum list must carry a valid Ed25519 signature made with the key built into Codeyard before anything in
it is read; the release notes and the installer must match their signed SHA-256 (the installer is hashed again right before it is
mounted), and on macOS the new app must have the same identifier and a valid code signature before it replaces the old one (an atomic
exchange; where the file system cannot do that, two renames that are undone on failure). A release without a signature, like v0.1.0, is
refused with "this release isn't signed". The signature has no expiry: whoever controls a connection can show it an older signed
release, and Codeyard cannot tell that apart from the truth the first time. It does remember the highest version it has been offered
and ignores an older list afterwards (see [SECURITY.md](../SECURITY.md#updates-and-signatures)).
If a check fails, nothing was installed: the dialog says so and offers the release page (details: [architecture.md](architecture.md#updates)).
Leftovers of an update that was interrupted (`.Codeyard.update-*`, `.Codeyard.old-*` next to the app, old downloads) are cleaned up at the next start.

**Copies that cannot update themselves.** A debug build, a bare binary, Linux, the Windows portable ZIP and a macOS app in a folder you
cannot write to (an administrator's `/Applications`) show *Download Page* instead of *Install and Restart*, and say which of these it is.
A release that has no installer for your system (a Windows-only release on a Mac, say) is offered the same way.
Windows installations made by the setup program run the installer silently and restart.

## Themes

Readability is built in: every text, status and syntax color is checked against every surface it can sit on (WCAG AA,
103 pairs); a built-in or imported theme that falls short is repaired when it loads by moving only the failing
foreground colors the smallest step toward black or white. Theme files you wrote yourself and your own
`workbench.colorCustomizations` are applied as written.

`⌘K ⌘T` (Ctrl+K Ctrl+T on Linux/Windows) opens the theme picker; arrow keys preview live,
Enter keeps the theme, Esc goes back. "Auto" follows the system light/dark setting.

Built in: Codeyard Dark and Codeyard Light (the defaults, following the system appearance; Midnight and Daylight are the same palettes under
their older names), Dracula, One Dark, Nord, Solarized Dark, Solarized Light, GitHub Dark, GitHub Light,
Catppuccin Mocha (pastel mauve), Catppuccin Latte (its light flavor), Tokyo Night (indigo and blue), Gruvbox Dark (warm
charcoal and amber), Rosé Pine (muted violet and rose), Rosé Pine Dawn (a warm, paper-like light theme), Everforest Dark (soft
green-gray with little blue light, for long evenings), Kanagawa Wave (ink blue with autumn colors), High Contrast Dark and
High Contrast Light. Every built-in theme passes WCAG AA for all text and UI pairs
(`cargo test -p theme`).

Your own themes go in `~/.config/codeyard/themes/*.json`:

```json
{ "name": "My Theme", "appearance": "dark", "color": { "bg": "#101418", "accent": "#e0a050" } }
```

Missing roles fall back to the default dark or light theme. The full role list is in
`crates/theme/design/tokens.json`.

**Themes from another editor:** drop the theme's `.json` file (from its extension's `themes/` folder)
into the same directory. Workbench colors and syntax colors (TextMate scopes) are mapped
to the editor's roles; comments and trailing commas are fine.

## Extensions

Extensions add themes, snippets, keymap presets, key bindings, languages, JSON and YAML schemas, settings and language
servers. Extensions with code add commands, views, formatters, code actions, hover and completion, code lenses, inlay
hints, source control and pull request providers (see *What extensions with code add* below). On Windows, extensions
with code do not run yet in this version: the sandbox they need has not passed its check on real hardware, so they
cannot be installed there (the extension's page says "… contains code, which needs a sandbox this system does not
provide"); extensions without code work. *Extensions: Show Extensions* in the command
palette (or the blocks icon in the activity bar, or *View › Extensions*) lists what is installed, turned-off ones
included, with a search field. What comes with Codeyard is built in and always on.

**Install.** *Extensions: Install from File…* takes a `.cyx` package; *Extensions: Install from Folder…* packages an
extension folder (for example one you are writing) and installs that. Packages are installed on this computer, also
in an SSH window. Before anything is installed, a consent sheet shows the extension's name, version and source, what it
contributes and what it may reach, in plain words ("Run taplo with any arguments"), with the author's reason quoted.
A red line marks a **High risk** set: one that can run programs as you, or read private data and send it somewhere.
For those, the keyboard starts on *Cancel*, so Enter never installs by accident; Escape cancels any sheet. A package
that is not valid is not installed; the error says what is wrong, as the packaging tool would. A new extension
applies at once, in every open window, without a restart.

**Native programs.** Some extensions bring their own programs (a language server or a command-line tool), built for
each platform. Their sheet has a *Native programs* section, and *Install* does nothing until you type the extension's
id (for example `you.hello`) into the field there; a screen reader finds that field in the sheet, labelled with what
to type. The programs run on the computer that holds the workspace: this
one, or the SSH server. Codeyard installs the package for that computer's platform, copies the program there itself
(the server downloads nothing) and checks its SHA-256 before every run, so a copy changed on disk is replaced, never
run. A language server the extension brings starts the same way. A window on another platform fetches that platform's package the first time it needs it, checked against what
was recorded at install. Registries take native programs only from publishers they invited, after a person reviewed
the publisher's first one.

**Extensions with code.** Their commands appear in the command palette. The first one you run starts the extension in
its own process (`codeyard-exthost`, beside Codeyard): it reaches only the files, programs
and commands its sheet listed, and only through Codeyard, which checks every call, the same way for local and SSH
folders. In a folder you have not trusted it may read what it declared and show messages, but not change files or run
programs. When a call is refused, the message names the permission the extension would need. One nobody used for
five minutes is stopped and starts again on its next command. Installed extensions do nothing until you use them: none
starts a process when Codeyard opens.

Two things it declared still ask once, in a system dialog that names the extension, its publisher and what it wants:
its first clipboard read, and the first program it runs on a remote (SSH) host. **Allow for this session** lets it
until Codeyard quits; **Deny** refuses that call and the later ones of that kind until then, with `revoked-by-user`,
and the refusal is listed under *Recent denials*. Programs on your own computer and clipboard writes do not ask.

An extension's process may use up to 512 MB of memory. On macOS and Linux Codeyard checks every few seconds while one
runs and stops one that uses more, with a message that says so; on Windows the system will enforce the limit once
extensions with code run there. That counts as a crash.

On the page of an extension with code:

- **Permission switches.** Each entry it declared (a file pattern, a host, a program, the clipboard …) has its own
  *On*/*Off* switch. Turning one off applies at once, also to a running extension: its next call of that kind is
  refused with `revoked-by-user`. Switches are kept for that extension *and* its publisher, in
  `permissions.json` next to the installed packages; the same id from another publisher, or installed from a file,
  starts without them. Uninstalling forgets them.
- **Recent denials.** The calls refused in this session (kept in memory only), with what was refused and why.
  *Copy fix* copies the manifest line that allows it, such as `net = ["api.example.com"]`: for an author, the line to
  add to `[permissions]`; for a switch you turned off, the entry to turn back on.
- **The crash card.** An extension that crashes three times within a minute is turned off until Codeyard restarts,
  and its page says so. *Reinstall Previous Version* goes back to the version this one replaced (when it is still
  kept) and lets it run again. *Copy Report* copies its version, the error and where in its code it happened; file
  contents, logs and paths outside the extension are left out. *Report…* opens a new issue in the extension's
  repository, filled in with that report, after you confirm the address. Nothing is sent by itself.

**Extension Inspector.** *Developer: Extension Inspector* in the command palette (release builds too) opens a page
with every enabled extension with code in this window: whether it runs, when and why it last started, its recent
calls (for a command, the time spent in the extension; for a call to Codeyard, the time the work took and the
overhead around it), its denials with *Copy fix*, its log with levels, and its last error with the place in its code.
Every line is a tab stop, and a screen reader reads a heading per extension and section and the *Copy fix* buttons.
It shows only this computer's data and sends nothing. The extension's own UI, highlighted live, comes with extension
views.

**Extension views.** An extension with code can add views: a button in the activity bar for a sidebar view, a tab
in the bottom panel, or a page in the editor area (also *Open View: …* in the command palette). Codeyard draws them
with your theme, so they follow theme and zoom changes, and they work with the keyboard (Tab between controls, arrows
in lists and trees) and screen readers. Each view names its publisher at the top. A view stays in its place: it cannot
cover Codeyard's install, trust or sign-in sheets, or take the keyboard while one of them waits for you. Images in its
text are not loaded, and a link opens in your browser only after you confirm its address. An image element with a web
address is loaded by Codeyard, only from a site the extension asked for on its install sheet, never in a folder you have
not trusted, and only while the view is on screen; anything else shows the image's description. A view can also be
offered only in some situations, for example while a Rust file is open; it closes by itself when that stops.
**What extensions with code add.** Everything they put on screen names the extension.

- *Commands* in the palette, in the editor's and the file tree's right-click menus (after the built-in entries, greyed
  out when they do not apply), under the **…** button in the title bar of the extension's own views, and on keys an
  extension binds (never a built-in key). A file-tree entry gets the file.
- *Codeyard commands* run by an extension, from the short list in its docs (Zen mode, Save All, Format Document, open
  a file, run a task …): only the ones its sheet lists under "Run Codeyard commands", and only on files and programs
  it may use anyway. Saving all files needs write access to every unsaved file, and running a task needs its program
  in the extension's list.
- *Status bar items*, which run a command when clicked.
- *Formatters.* *Format Document* and `editor.formatOnSave` use the extension that formats the file's language when
  there is no language server for it; `editor.formatters` chooses per language, for example
  `{ "toml": "you.taplo" }`, or `"lsp"` to keep the language server. If you type while it works, its answer is dropped,
  and a formatter that takes more than a second is skipped: the file is saved as it is.
- *Code actions* in *Quick Fix…* (⌘.), next to the language server's.
- *Hover and completion.* What an extension says about the word under the mouse (or *Editor: Show Hover*) shows in
  the hover popup under the language server's, with the extension's id above it. Its completions join the list as
  you type, with its id at the right of each item. An extension that takes more than a second is left out.
- *Code lenses and inlay hints* at the end of their line, with the language server's (`editor.codeLens` and
  `editor.inlayHints.enabled` turn them off). Hover to see which extension gave them; click a line with a lens, or use
  *Editor: Run Code Lens on This Line*, to run it. Extensions are asked only about the lines you see, again once you stop
  typing or scrolling.
- *Problems* in the Problems view and the editor, with the extension's id as their source, and *decorations*: a dot in
  the gutter, a tinted line or a note after the line, in theme colours.
- *Tasks* in *Tasks: Run Task…*, which the extension runs itself when you pick one.
- *Source control* for a version control system other than Git (Mercurial, Jujutsu, Perforce …). The extension
  claims a workspace folder that has its marker, such as a `.hg` or `.jj` folder; there Source Control shows the
  extension's name, where the folder stands, its message box and its groups of changed files, and the gutter's change
  marks compare open files with the text the extension gives. Clicking a file opens its changes; the buttons on a file,
  on a group and under the message box run the extension's commands (stage, discard, commit …), and the message box
  shows the extension's note about your message, if any. The list is read again when files change, with **Refresh**,
  and after each button. Git keeps every other folder. In a folder you have not trusted the extension is not asked,
  and over SSH the programs it runs (`hg`, `jj` …) run on the remote host.

Typing never waits for an extension. When one is disabled, uninstalled or crashes, its status items, problems,
decorations, hover text, completion items, lenses and hints go with it. The same works in SSH windows: the extension runs on your computer and sees the remote files
through Codeyard.

**Accounts.** An extension that declares `auth` can act as your GitHub account, or as an account at a service it
names. The first time it asks, Codeyard shows a system dialog with the extension, its publisher and the account; nothing
happens until you choose **Allow** (GitHub) or **Sign In…** (the service's page opens in your browser and comes back
to Codeyard). GitHub uses the sign-in you already have with the GitHub CLI (`gh auth login`). The token is kept in
your system keychain (Keychain on macOS, Credential Manager on Windows, the Secret Service on Linux) and Codeyard adds
it to the extension's requests itself, only to that account's own hosts; the extension never sees it. The extension's
page lists its accounts with **Sign Out**, which removes the token from the keychain, and **Add Instance…** where the
extension lets you add a server of your own (see [Pull requests](#pull-requests)). A sideloaded copy of an extension
does not get the accounts or secrets of the registry one with the same id.

**Rules that keep them predictable.** An extension key binding never takes a key a built-in shortcut uses (the
binding is left out and the status bar says so); a keymap preset you choose with `keymap.preset` may. An extension
language only applies to files no built-in language claims. Extension language servers start in trusted folders only,
and your own `lsp.servers` entry for the same language wins.

**From a registry.** *Extensions: Install from Registry…* takes an id (`publisher.name`, or `publisher.name@1.2.0` for
one version) and finds it in your registries: the ones in `extensions.registries` (a company's own, for example) and
the public one. The public registry is not online yet in this version, so until it is, install from your own registry
or from a `.cyx` file. Before the sheet opens, Codeyard checks the registry's signed list, the package against it and the
publisher's signature; any failure installs nothing and says which check failed. The sheet names the publisher, and
the first install pins it: if a later version comes from someone else, the sheet says so in red and the keyboard
starts on *Cancel*. It does the same when the registry's list is more than 3 days old. Packages are installed on this
computer, also in an SSH window.

**Market.** The Extensions view has two tabs: *Installed* and *Market* (also *Extensions: Open Market*). The Market
lists every extension of your registries and searches their names, ids, descriptions and categories as you type,
on your computer: searching sends nothing. ↑ and ↓ move through the results and Enter opens one; a screen reader is
told how many match. An extension's page shows its README (images are not loaded; a link opens in your browser after
you confirm its address), its versions with their dates and status (withdrawn, revoked, deprecated), its
permissions in plain words, who publishes it and how often it was downloaded, updates included. There are no ratings.
*Install* opens the same consent sheet as above.

Open *Registry status* in Market to see each verified registry's extension count, signed index version,
index expiry and signing key expiry in UTC. The panel uses the current catalogue. Use the Extensions
toolbar's refresh button to request new indexes. Errors stay visible even when the panel is closed.

Codeyard asks a registry nothing until you install from it or open the Market. After that it fetches the registry's
whole list at most once a day, unless you explicitly refresh it. The same file is used for everyone, so the registry never learns what you have installed.
The Extensions toolbar's Refresh button refreshes the current tab. In the Market it retries failed registries and checks for new releases, keeping your search.
Opening an extension's page in the Market fetches that page once.

**Updates.** Extensions from a registry stay current by themselves (`extensions.autoUpdate`, in your own settings):

- `install` (the default): a newer version installs when it asks for the same or fewer permissions from the same
  publisher. Data-only versions install at once; a version that runs code waits 48 hours after it is published, which
  gives the registry time to stop a bad one (the registry can clear an urgent fix sooner). *Update Now* on the
  extension's page skips the wait.
- A version that asks for more keeps the one you have running and shows a card on the page with only what is new;
  *Update* installs it. Another publisher, a version that adds a native program, or a registry list more than 3 days
  old opens the full sheet (*Review…*); for a native program you type the extension's id there, as on a first install.
- `notify` shows *Update available* in the list and the version on the page; you install it. `off` downloads nothing
  until you ask.
- Whatever the setting, a version its publisher withdrew goes back to the newest earlier one at once (from the kept
  previous version when it is that one), and a version the registry revoked stops at once, with every extension that
  depends on it, and its page says why. It stays stopped offline and after a restart, until another version replaces
  it: a fixed newer one, or else the newest earlier one that was not withdrawn, as for a withdrawn version.
  A deprecated version keeps working; its page names the replacement.
- *Get Pre-releases* on an extension's page opts that extension into its publisher's pre-releases, with no wait;
  *Stop Pre-releases* goes back to releases (the pre-release you have stays until a release passes it). The choice is
  kept in `extensions.lock.jsonc`.

From a terminal or a script, `codeyard --install-extension FILE.cyx` or `--install-extension publisher.name[@1.2.0]`
(repeat the flag for several) installs without opening a window, with the same checks. A folder with a built
extension (its manifest and, for code, `extension.wasm`) installs the same way, packaged as it is, without building
it. Running the command is not consent to what an extension asks for: a package or registry version that asks for
permissions prints its sheet (what it asks for, the author's reason and the high-risk line) and is not installed
unless you add `--accept-permissions`, which grants what the printed sheets list. A changed publisher and an old
registry list are refused there, with the reason: use the Extensions view.
`codeyard --update-extensions` runs the update check now, without a window: it asks the registries your extensions
came from, applies what would apply by itself (updates, going back from a withdrawn or revoked version, stopping a
revoked one) and prints one line for each change and for each update that waits for you (an update that asks for more permissions waits for the Extensions view: `--accept-permissions` is for `--install-extension` only, and is refused here), and says so when a revoked
version has no other version to go to. If `extensions.lock.jsonc` cannot be read (a hand edit), it prints why and
exits with status 1; a version a registry revoked is still stopped, so it does not start again once the lock is
fixed.

**Manage.** Choose an extension in the list to open its page: contributions, permissions and these actions:

- *Disable* / *Enable*: none of its contributions apply while it is disabled; it stays installed.
- *Uninstall…*: asks first, then removes it with the data it stored.
- *Roll Back*: goes back to the version this one replaced (shown only when that version is still kept; no download).
- *Verify Files*: checks the installed files against the package's hashes and names any that are missing or changed.

**Safe mode.** `codeyard --no-extensions` starts with no extension loaded, which rules them out when something looks
wrong. The status bar says *Extensions off* for the whole session, and the Extensions view says so instead of listing.
To keep them off across sessions, set `"extensions.enabled": false` in your own settings (a project's settings cannot
change it, nor `keymap.preset`).

**Write your own.** *Extensions: New Extension…* creates one and loads it in the window with a DEV badge; it reloads
when you save. The [extension guide](extensions/developer-guide.md) takes it from there to a `.cyx` package.

## Git

Uses the `git` on the machine where the files are (locally or on the SSH host), so it
behaves exactly like your terminal. Changed files are colored in the tree (M, U, A, D,
! for conflicts), changed lines get a bar in the gutter, and the branch is in the status bar.
`⌃⇧G` opens Source Control: stage (+), unstage (−), discard (↺, asks first; it deletes
untracked files), type a message and press ↵ to commit. The button says what it commits:
"Commit (2)" for the staged files, or "Commit All (3)" (tracked files only) when nothing is
staged. The panel also shows the last commit and who the commits will be made as
(`user.name <user.email>` of that host's git); if the identity is missing it says so, and a
refused commit explains how to set it. Clicking a file opens a side-by-side diff; F7 jumps
between changes. Commits made in the terminal show up on their own.

**Staging lines.** A file's diff from Source Control stages part of a change, not only the whole file. Each changed
line has a box at its left edge: click it to pick the line, Shift-click to pick every changed line from the last one
clicked, or press Space to pick the change F7 is on. The header counts the picked lines; **Stage Lines** (or ↵) stages
them and Escape lets them go. Hovering a change shows a **Stage Change** button for the whole change, and ↵ with nothing
picked stages the change F7 is on. In the staged diff the same picks and buttons unstage instead. A changed line is
staged as you see it next to its old line: picking only the new line of a changed pair replaces the old one, an added
line is added, a removed line is removed. Unstaging every line of a new file takes it out of the index; a rename and a
deleted file are unstaged as a whole file from Source Control. The diff is read again after each step. If the file or
the index changed after the diff was shown, nothing is written: the diff reloads and says so, and you pick again.
Line endings, a byte order mark and the file's executable bit stay as the index has them. File names containing
wildcard characters are taken literally, including when reading the index for a line selection.

In the editor, **Git: Stage Selected Lines** and **Git: Revert Selected Lines** (palette, and the editor's right-click
menu on a changed line) do the same from the text: with a selection, only the selected lines (a removed line belongs to
the line below it, where the gutter marks it, or to the last line of its change); with no selection, the whole change
under the cursor. Revert puts the lines back as they are in `HEAD`, and undo brings them back.

The change list also works from the keyboard: Tab moves to it from the message box, ↑/↓/Home/End
move its cursor, ↵ opens the file's diff (or folds the group), Space stages or unstages the file,
← goes to the file's group (and folds it), → unfolds it and goes in, Delete (⌘⌫ on macOS)
discards the file's changes after asking, and Shift+F10 or the Menu key opens the file's right-click
menu under it (Escape closes it and leaves the cursor on the file).

**Graph:** the GRAPH section under the changes draws the history of every branch as lanes,
with branch (blue), remote (green), tag (yellow) and HEAD labels; merges are hollow dots.
Click a commit to list the files it changed and open one as a side-by-side diff.

The "…" menu in Source Control (also in the palette) has commit (amend), undo last commit
(the changes stay staged and the message comes back; a commit that is already on the upstream is undone only after a
question, since the next Sync would bring it back, and the result names the commit the branch was at), stash / stash with untracked files,
pop / apply / drop a stash, and discard all changes. "Git: View File History" lists the
commits of the open file (following renames); pick one to see what it changed. "Git: Blame
Line" tells who last changed the line under the cursor, also when the file has unsaved edits.

**Branches and tags.** The branch picker lists the most recently used branches first, with how far each is
ahead/behind its upstream and its last commit; it also offers "Create new branch from…" and "Check out
detached…". The palette adds Git: Delete Remote Branch, Set Upstream Branch, Create Branch From and
Checkout (Detached). "Git: Create Tag…" takes the tag name and, after a space, an optional message (with a
message the tag is annotated); Git: Delete Tag, Delete Remote Tag, Push Tag and Push Tags work on the default
remote (`origin`, else the first one). Rename Remote, Edit Remote URL, Remove Worktree and Prune Worktrees
complete Add Remote and Add Worktree.

**Worktrees in Source Control.** The **Worktrees** section lists the repository's checkouts with their branch and full folder
path. **Current** marks the open checkout; click another row (or focus it with Tab and press Enter) to open its folder in this
window, on the same local or SSH host. The normal unsaved-file protection applies. Detached checkouts are labelled, locked
ones show a lock, and stale or bare entries cannot be opened from the list. Hover for the full path, commit and lock reason.
A dot after a branch name marks a checkout with uncommitted changes in tracked files (the others are checked in the background, at most eight of them, and again when you press **Refresh**).
Right-click a row for **Open Worktree**, **Copy Path**, **Reveal in Finder** (local folders) and **Remove Worktree…**, which asks
first and is offered only for a linked checkout that is not the one open in this window.
The header offers **Add worktree** and **Refresh**. The list also refreshes with Git while Source Control and this section are
visible, including checkouts added or removed in a terminal. Collapsing the section is remembered and pauses its refreshes.

**Several repositories.** Source Control finds the repositories in the workspace folders and inside them (nested
repositories, linked worktrees and submodules each count once). The search runs in the background, follows no
symbolic links, skips hidden folders and dependency or build folders (`node_modules`, `target`, `dist`, `build`, …),
goes at most four folders deep and stops at 64 repositories. With more than one, the changes list groups them by
repository: each repository row shows its branch, ahead/behind counts, a missing upstream, a merge, rebase,
cherry-pick, revert or bisect in progress, conflicts and the number of changes (hover for its path). Stage, unstage
and discard on a file row or a group act on that row's repository, even when two repositories have files with the same
path; clicking a file opens its repository's diff and selects that repository. The message box, Commit, Sync, the
graph and the "…" menu act on the selected repository, named next to its branch; each repository keeps its own draft
message and last result, and confirmations name the repository. Click a repository row to select it, or focus the list
with Tab and use ↑/↓, Home and End to move between repositories and ←/→ (or Enter) to fold one. The workspace is
searched again when folders are added or removed, when a repository disappears, and on **Refresh** once the last
search is more than a minute old; while Source Control is visible the other repositories refresh a few at a time. A
graph or stash action, the branch and stash pickers and the named stash belong to the repository they were opened
on: picked after another repository was selected, they act on the one they were opened for or not at all, never on
the new selection. A repository that is removed or created again at the same path while an operation is pending gets
nothing from it: the result says "Repository is no longer available" or "Repository changed while the operation was
pending", and the operation never moves to another repository. A draft typed for a repository that disappears stays
with it. With a single repository the panel looks as before.

**Stash.** Besides stash and stash with untracked files there are "Stash Staged Changes" (only what is staged;
needs git 2.35 or newer), "Stash with Name…" and "Show Stash…", which lists the files a stash changed and opens one
as a diff (untracked files kept by a stash are not shown).

**The open file.** "Open Changes" (editor menu, tab menu, palette) opens the diff Source Control would show;
"Open File (HEAD)" opens the committed text in a scratch tab named "name (HEAD).ext"; "Compare with Branch…"
(branches and tags) and "Compare with Commit…" (the commits that changed the file) compare it, unsaved edits
included, with that revision. "Add to .gitignore" (a file or folder in the Explorer menu, or the palette for the
open file) appends an entry anchored at the repository root, creates the file if needed, and never adds one twice;
it does not untrack a file git already tracks.

**Merge conflicts:** conflicted files are listed under "Merge Changes". In the editor the two
sides are tinted and the `<<<<<<<` line has "Accept Current | Accept Incoming | Accept Both";
the palette has accept all and next/previous conflict, and the status bar counts them.
Staging a file (marking it resolved) is refused while it still has conflict markers. With `rerere.enabled`, git resolves a
conflict it has seen before by itself: the notice of the pull, merge or rebase names those files and says whether git also
staged them (`rerere.autoUpdate`), so they are checked rather than taken for untouched conflicts.

Click the branch in the status bar to switch or create branches. A switch that local changes would block offers
*Stash & Switch*: the changes (untracked files too) go into a stash first and stay there until *Git: Pop Latest Stash* brings
them back. In a folder that is not a repository the view offers *Initialize Repository* and *Clone Repository…*. While a merge,
rebase, cherry-pick or revert is half done, a line under the branch says so with the number of conflicts and an Abort button (and
Continue for a rebase); the commit button reads *Resolve Conflicts* until none is left, and a merge or cherry-pick can then be
committed with the message box empty, which keeps the message git prepared. A stash that conflicts when applied leaves the files
conflicted and keeps the stash. The Graph does not draw stashes, which have their own list.

**Clone Repository…** (also in the workspace switcher and on the Welcome screen) asks for the
address, then the folder (`~/<name>` by default; `~` and relative paths are taken from your home folder, on the SSH server
for an SSH project). The folder must not exist yet or be empty. `git clone` then runs in a new terminal of the current
project, as its own program rather than a typed command, so password, passphrase and host-key questions are asked right
there, progress shows as git prints it, ⌃C cancels, and there is no time limit; this works the same over SSH. When git
finishes successfully the folder opens as a new project in the rail (in the window itself when it holds no project yet);
when it fails, the terminal stays with git's message and a notice says *Clone failed — see the terminal*. The clone's
terminal is never saved with the session, so a restart does not run the clone again.

**Sync Changes:** when the branch has an upstream and differs from it, a full-width button under
Commit reads "Sync Changes ↓2 ↑1" (↓ commits to pull, ↑ commits to push); a branch with no upstream
shows "Publish Branch" instead (when the repository has a remote). The sync item in the status bar
does the same, shows a spinner while it runs, and its tooltip names the upstream and the counts.
A sync pulls first, then pushes; with nothing pending it only fetches. Only one runs at a time.
If the pull stops on conflicts they are resolved in Source Control (Abort Merge, or Continue /
Abort Rebase when pulling with rebase); a dirty tree that the pull would overwrite says to commit
or stash first. When the server wants a login, a window asks for it: the user name as typed and the password masked (an
HTTPS login), or an SSH key's passphrase or an unknown host's key. The answer goes to git and nowhere else, and git's credential
helper (the macOS keychain, `gh auth`) keeps it for next time; GitHub no longer takes an account password, so type a personal
access token. The background fetch never asks (its failure shows in the sync item's tooltip). This is for repositories on this
computer; on a connected host the host's own SSH keys and credential helper apply. A command that hangs is stopped after ten minutes.
A rejected push says that the remote has commits you do not have (pull first); *Git: Push (Force)…* then overwrites the remote
branch after a confirmation that counts the remote commits you would lose. The push is pinned to the commit the remote branch
was at when the question opened (`--force-with-lease=<branch>:<commit>`), so a push by someone else meanwhile is never overwritten.

The "…" menu and the palette also have *Pull (Rebase)*, *Pull from…* (pick a remote branch),
*Push to…* (pick a remote), *Fetch (All Remotes)* and *Publish Branch*, and the commit variants
*Commit Signed Off* (`-s`), *Commit (No Verify)* (skips hooks), *Commit & Push* and *Commit & Sync*.
*Add Co-author…* lists the people who wrote the repository's recent commits (`.mailmap` applied, you left out); the one you
pick is added to the message as a `Co-authored-by:` trailer, below a `Signed-off-by:` block if there is one, and only once.

Under the Commit button two quick buttons sit side by side. **Amend** adds the staged changes to the last commit and, when the
message box has text, gives the commit that message (the same as *Git: Commit (Amend)*); when that commit is already on the
upstream or a remote branch it asks first, because the branch then differs from the remote and needs a force push. **Stash**
puts the changes aside (*Git: Stash*): new files stay unless you hold Shift, or they are all there is; the Stashes section
lists the result. Neither runs while conflicts wait or another operation of the panel is running.

These settings change the behaviour: `"git.confirmSync"` (default false: Sync pulls and pushes at once; on, it asks
first), `"git.rebaseWhenSync"` (`"git"` by default: a pull does what `git pull`
does in a terminal, following `pull.rebase`, `branch.<name>.rebase` and `pull.ff`, and merges when none of them is set;
`"rebase"` or `"merge"` decide it here instead; the older `true` and `false` still mean rebase and merge), `"git.pruneOnFetch"` (default true), `"git.pullTags"`
(default true), `"git.fetchOnPull"` (fetch every remote before pulling), `"git.postCommitCommand"`
(`none`, `push` or `sync` after each commit), `"git.enableSmartCommit"` (default true: with nothing
staged the commit button commits all tracked changes; off, it asks you to stage first) and
`"git.autofetch"` with `"git.autofetchPeriod"` (on by default; fetches in the background within a second of a
folder opening or a repository coming on screen, whenever the window comes back to the front, and then every 180 s or more while it is in front, never in a folder you have not trusted, and a failure only
shows in the sync item's tooltip) and `"git.autoPull"` (`off` by default; `open` pulls once per repository and session, `always` after every fetch).
An automatic pull is only ever a fast-forward and needs no `git.autofetch`: it waits (and the sync item's tooltip says why) while tracked files have
changes, while the branch has commits the upstream does not, during a merge, rebase, cherry-pick or revert, and does nothing on a detached HEAD or a branch without an
upstream. The first time it waits for changes or commits of yours, a notice says so too (once, not after every fetch). It never merges and never rebases; a notice says how many commits came in.
While `git.autoPull` is `off` and the branch has commits to pull and none of its own, a notice asks once per session, as a card with three buttons, whether to pull
automatically when others push: **Pull Automatically** sets `git.autoPull` to `always` in your settings and pulls right away, **Not Now** asks again
after the next start (closing the card with × is the same), **Don't Ask Again** never asks. The card stays until you answer, and later fetches do not
ask again. **Pull Automatically** in the Source Control "…" menu (checked while it is on) and *Git: Toggle Auto Pull* turn it
on and off; otherwise you keep pulling yourself. `git.confirmSync`, `git.postCommitCommand` and `git.autoPull` are read from your
own settings only: a repository cannot turn the question on or off, make your commits push by themselves or move your branch.

Four palette commands work with the hosting service and with patches. **Git: Copy Permalink** copies a link to the open
file at the commit `HEAD` is on, with the selected lines marked, and **Git: Open File on Remote** opens the file on the
current branch in the browser; both work for GitHub, GitLab, Bitbucket and Codeberg remotes (an unknown host says so
instead of guessing a layout). **Git: Copy Changes as Patch** copies every change to tracked files since `HEAD`, staged or
not, as one patch (untracked files are not part of it), and **Git: Apply Patch from Clipboard** applies a patch to the working
tree: the whole patch is checked first and nothing changes if it does not apply.

## Projects, favorites, bookmarks, tasks

`⌃R` opens the **workspace switcher**, the one place for opening and connecting: saved projects first
("Projects: Add Folder to Projects…", stored in `~/.config/codeyard/projects.jsonc`), then recent folders
(local or SSH, with how long ago, marked *open* when a window has one open: picking it shows it there), your SSH hosts with their live state (● connected, ✖ failed and why),
and the actions Open Folder, Connect by Name (type a name or `user@host`), Clone Repository and
containers. After a lost connection it starts with **Reconnect**; while connected **Disconnect** is the last row (it asks first while a command or an agent runs). The status-bar
connection indicator, *View ▸ Switch Workspace or Connect to Host…* and the command palette ("Remote: Connect to Host or
Switch Workspace…") open this same switcher; the Remote Explorer view shows the same hosts as a tree. **Connect to SSH Host…** (the File menu,
the Dock, the projects list's *+*, *Connect over SSH* on the Welcome page, "Remote: Connect to SSH Host…") opens it with SSH
alone: your hosts with their state, Disconnect or Reconnect, and the actions to connect by name, add and manage hosts; no
folders of this computer and no recents.
A folder that is already open in another window brings that window to the front. Windows reopen at their last
size and place.

Picker inputs support Select All, Copy, Cut and Paste (⌘A/C/X/V on macOS, Ctrl+A/C/X/V on Windows).
Use Select All before typing or pasting a replacement path in the SSH folder picker. Password inputs accept paste;
copy and cut leave the password hidden.

Star files and folders ("Add to Favorites" in the tree's menu) to keep them in the Favorites
section of the explorer and at the top of ⌘P. Bookmarks (⌥⌘K) mark lines; "Bookmarks: List…"
shows them across the project.

"Tasks: Run Task" finds `.codeyard/tasks.jsonc`, `.vscode/tasks.json`, the workspace file's tasks,
package.json scripts (npm, pnpm, yarn or bun, by lock file), Makefile targets, Cargo and Go. ⇧⌘B runs
the first task with "build" in its name.

A task from a task file runs as the file describes it, on the folder's machine (locally or on the SSH
server):

- `"type": "process"` runs the program with each argument exactly as written; `"type": "shell"` (the
  default) runs the command line in your login shell, or in `options.shell`. Arguments are quoted for
  that shell (`quoting`: `strong`, `weak`, `escape`), and a value put into the command line by a variable
  (`${file}`, an input answer) is always one argument, whatever it contains.
- `options.cwd` and `options.env` (a `null` value removes the variable) apply to that task; `windows`,
  `osx` and `linux` sections override fields per system.
- `dependsOn` runs other tasks first: in parallel by default, one after the other with
  `"dependsOrder": "sequence"`. A task several others need runs once. If one fails, the tasks that need it
  do not start. A dependency cycle or a missing task is reported before anything runs.
- `${input:id}` asks a `promptString` or `pickString` question from the file's `inputs` before anything
  runs. Dismissing a question runs nothing. Answers are not shown in the output or kept.
- A background task (`"isBackground": true`) counts as ready when its problem matcher's `endsPattern`
  matches; tasks that depend on it start then. Ending before that is a failure.
- Each command shows its output in its own terminal tab, then how it ended. "Tasks: Terminate Task" stops
  every running task and everything it started; "Tasks: Restart Running Task" starts it again, and running
  a task that is still running restarts it. Closing a task's terminal stops it too.

`problemMatcher` turns output lines into entries in the Problems panel and underlines in the editor. It is read
like VS Code's, so a `tasks.json` you bring along keeps working:

- A built-in name: `$gcc` (also clang), `$go`, `$tsc`, `$tsc-watch`, `$eslint-stylish`, `$eslint-compact`,
  `$msCompile`, `$jshint`, `$lessCompile`, `$rustc` and `$rustc-watch`. A list can mix names and objects. `$jshint`
  reads the plain `file: line N, col N, message` format as a warning, without VS Code's severity and code suffix.
- Your own object: `owner`, `severity` (the default for a pattern with no severity group), `fileLocation`
  (`"absolute"`, or `["relative", "${workspaceFolder}/sub"]`) and a `pattern` with `regexp` and the groups `file`,
  `line`, `column`, `endLine`, `endColumn`, `location`, `severity`, `code` and `message`. A list of patterns matches
  consecutive lines (a file line, then the message under it); `"loop": true` on the last one keeps reading
  problems that share the first lines. `"base": "$tsc"` starts from a built-in and changes some fields.
- `background` with `beginsPattern` and `endsPattern` (and `activeOnStart`) for watchers: each new
  begin clears the problems of the previous cycle, and the end pattern is what makes the task "ready".

Patterns are regular expressions checked against one output line at a time. A line over 64 KiB, or a pattern that
needs too many steps on a line (nested repetition with a back-reference, for example), is skipped; the task's
problems may then be incomplete and a notification says so once per run. A pattern that does not compile, or a group
number it does not have, stops the task before it starts and says which task and why. A task keeps at most 1,000
problems; when more are found, a notification says once per run that only the first 1,000 are shown. Problem paths are resolved on the machine the task runs on, relative to the folder (or the
`fileLocation` base). The matchers only read output; they never run anything, and the task itself still waits for
Workspace Trust.

Tasks without a matcher still get their compiler messages (gcc / clang, Go, javac, rustc / cargo, tsc / MSBuild,
eslint stylish) found automatically. Running another task clears them. Click a problem to jump to it.

A debug configuration's `preLaunchTask` runs the same way, and the debugger starts only after it
succeeds (or, for a background task, becomes ready). If it fails, debugging does not start and the
status bar says why. `postDebugTask` runs when the session ends.

## Highlighting, diffs and crash reports

Syntax colors come from tree-sitter for Rust, JavaScript / TypeScript (and JSX / TSX), Python, Go, C, C++,
Java, C#, Ruby, PHP, Swift, Kotlin, SQL, Lua, Shell, Dockerfile, Makefile, CSS, HTML, JSON, TOML, YAML and
Markdown; "Editor: Change Language Mode" sets it by hand for one file.

**The diff view.** A changed file opens with the old text on the left and the new text on the right, line by line;
the words that changed inside a changed line are marked (changed words with only punctuation between them as one mark),
and both sides have syntax colors (not for an unknown language, nor for a side over 512 KB). A changed line has a tinted
line number and a `+` or `-` sign; where one side has no line, that side is hatched. Long lines scroll sideways with a
sideways swipe or Shift and the wheel: both sides move together and the line numbers stay. The header shows the file, what is compared ("HEAD ↔ Working Tree"), a counter
("3 of 12") with buttons for the previous and next change (⇧F7 / F7), the number of added and removed lines, and these
options:

- **Copy path** puts the file's path on the clipboard.
- **Collapse unchanged lines** (⌘K ⌘O) is on by default: three lines of context stay around each change and the rest
  folds into a row such as "83 unchanged lines · fn area(&self) {", which also names the function or block the next
change sits in. Click the row to open that part; the button shows the whole file.
- **Whitespace** (⌘K ⌘H) cycles between showing every difference, ignoring whitespace at the end of lines, and ignoring
  all whitespace. The diff is computed again. Staging lines is off while whitespace is ignored, because a staged line has
  to be the exact text you see.
- **Inline / Side by side** (⌘K ⌘I) puts both texts in one column.

The strip at the right edge is the overview ruler. It shows the whole list: a green mark for added lines, a red one for
removed lines and a half-red, half-green one for a changed line, in proportion to their place in the file. The lighter
box is the part on screen, and the outlined mark is the change F7 is on. Click the ruler or drag along it to scroll there.

**Images and other binary files.** A changed PNG, JPEG, GIF, WebP, BMP or SVG opened from Source Control shows its two
versions side by side, scaled to fit on a checkerboard (so transparency is visible), with the size in pixels and bytes under
each ("1280 × 800 · 214 KB"). An added image has "(none)" on the old side and a deleted one on the new side; a version that
is too big (20 MB, or too many pixels) or damaged says so while the other still shows, and when only the file's metadata
changed the diff says the pixels are the same. SVGs load nothing from outside the file. Lines of a picture cannot be picked:
the header's **Stage File** / **Unstage File** moves the whole file. Another binary file (a NUL byte in it, whatever its name)
gets one line, "Binary file changed (5 B → 9 B)". A file that is text stays a text diff even when its name says image (a Git
LFS pointer). It works the same over SSH.

A file over 4 MB shows a message instead of a diff. A file with bytes that are not valid UTF-8 still
shows, with a warning above it, and those bytes appear as replacement characters.

**When Git is in the middle of something.** A merge, rebase, cherry-pick or revert that stopped on a conflict shows a banner
above the changes ("Cherry-pick in progress · 2 conflicts") with **Continue** (once the files are resolved and staged) and
**Abort** (it asks first; everything resolved so far is discarded). Commands that would start another operation do not run
on top of it:

| Git is in… | Graph cherry-pick / revert | Squash / Move | Pull, commit |
| --- | --- | --- | --- |
| a merge, cherry-pick or revert waiting | refused: "Merge in progress: finish or abort it first, then try again." The waiting operation is never aborted for you. | refused, same sentence | git's refusal is turned into "waiting for its conflicts to be resolved: resolve and stage the files, or abort it" |
| a rebase | refused, same sentence | refused (HEAD is detached) | same as above |
| a detached `HEAD` | works (the commits are applied to the detached head) | refused: it needs a branch | pull and push say HEAD is detached and what to do |
| a repository without commits | the graph is empty, not an error | nothing to rewrite | commit works; pull and push say the branch has no upstream |

Failures that have a usual cause say it in a sentence, with git's own text kept as the fallback: a push the remote rejects
(pull first), a protected branch, a leftover `index.lock` (the file is named), a switch blocked by local changes (the files in
the way are named, up to five), diverged branches (how to choose once), a branch with no upstream (*Git: Publish Branch*), a
detached `HEAD`, two branch names that clash, and a server that cannot be reached. *Git: Continue Cherry-pick or Revert* and
*Git: Abort Cherry-pick or Revert* are in the palette too.

### Log, diagnostics and crash reports

Three things help to find out why something failed. All of them stay on your computer: nothing is sent anywhere, and you
decide what to share. The state folder is `~/.local/state/codeyard`, `~/Library/Application Support/codeyard` or
`%LOCALAPPDATA%\codeyard`, or `CODEYARD_STATE_DIR`.

- **The log file** is `logs/codeyard.log` in the state folder. A line is a time, a level, an area and a sentence, for example
  `2026-11-12T10:00:00.123Z WARN  update: could not remove the previous version`. It records failures the window could
  not show (an update that could not be installed, a terminal helper that stopped, a saved layout that could not be read)
  and the warnings and errors you were shown as notifications (information messages only at `debug`). It never holds file contents, only paths and error messages, and your home folder is written as
  `~`. Passwords, tokens, `Authorization` headers and the user part of `user@host` and of web addresses are removed before a
  line is written. The file is at most 1 MB; when it is full it moves to `codeyard.log.1` and then `.2`, and older ones are
  deleted, so the folder never holds more than about 3 MB. The terminal helper process writes its own
  `codeyard-daemon.log` the same way. Only you can read it (mode 0600 on macOS and Linux).
  `diagnostics.logLevel` in your settings file chooses what is recorded: `error`, `warn`, `info` (the default) or `debug`.
  **Help: Open Log File** opens it in an editor and **Help: Reveal Log Folder** shows the folder. To delete the log, delete
  the `logs` folder.
- **Copy Diagnostics** (**Help: Copy Diagnostics**) puts a report on the clipboard so you can paste it into a bug report. It
  holds the version, the build's commit when the build recorded one, your operating system and CPU, the interface
  language and system locale, the settings that are not at their default (only switches, choices and numbers; no text and
  no paths), the last 20 notifications (severity, source, message) and the last 100 log lines. The same redaction as in
  the log applies; host names are kept (`ssh ***@build.example.com`) because the host is often what a problem is about.
  Nothing is written to disk and nothing is sent.
- **Crash reports.** If Codeyard panics it writes a report to `crashes/` in the state folder (the newest 10 are kept): the
  version, the thread, where it happened, the message, the last 20 notifications and log lines, and the backtrace, with your
  home folder written as `~` and credentials removed, and a line `fatal: unknown`. A panic that Codeyard survives (a
  background reader that stopped, for example) also writes a report, which is marked `fatal: false` when Codeyard quits
  normally, and says nothing at the next start. Only a window run counts: `codeyard --version`, `--help` and the other command-line actions neither write nor remove the file. Codeyard keeps a small `running-<process id>` file in the folder while it
  runs and removes it when it quits. If the next start finds such a file whose process is gone (Codeyard crashed, was killed
  or lost power; ending it with a terminal's Ctrl+C or a plain `kill` on macOS and Linux counts as quitting), it says so once: a warning "Codeyard quit unexpectedly last time" in the notification list with the place
  and message from the report when there is one, and a button to the folder. Closing Codeyard normally, and reports from an
  older version, say nothing. To delete the reports, delete the `crashes` folder. Attach a report to a bug
  report yourself: the Help menu has **Release Notes** and **Report Issue…** (a new issue with the version and system
  filled in), and the palette has **Help: Open Crash Reports Folder**.

Over SSH, "File: Save a Copy to This Computer…" saves the open remote file to a path on your own machine.

## Debugging

Debugging saves open files in the active workspace root before building or starting. A failed save or disk conflict
stops the start; resolve the editor error and retry. Shift+F5 also cancels a start waiting for saves.
Stop also rejects a pending target-discovery/test-build reply. A Cargo command already running may finish in the
background, but its cancelled result cannot start a session or replace the cancellation with an error.

F5 debugs the project: a Cargo target (discovered with Cargo, built first, its executable taken from artifact messages), a Go module
(`dlv dap`) or the open Python file (`python3 -m debugpy.adapter`) with no setup; C, C++, Rust and
Swift use `lldb-dap` (from PATH or Xcode via `xcrun`). Add `.vscode/launch.json` (or
`.codeyard/launch.jsonc`) for anything else: `type` `lldb` / `go` / `python`, `program`, `args`,
`cwd`, `env`, `${workspaceFolder}` / `${file}`, `preLaunchTask` (a task from tasks.json, run first), or
`"debugAdapter": { "command": "…", "args": [] }` to use your own adapter. Click the gutter or press F9
for a breakpoint; the file opens on the paused line, the Run and Debug view lists the call stack, the
variables (click to expand) and the bottom panel's Debug Console evaluates expressions; `Debug: Add Watch Expression…` keeps expressions evaluated at
every stop, hovering an expression shows its value while paused, `Debug: Break When Value Changes…` (or "Break on
Value Change" in a variable's right-click menu, when the debugger supports it) stops the program whenever a variable
is written; such data breakpoints are listed first under Breakpoints, where you can turn them off or remove them, and
last only for that debug session (the debugger's id for a value means nothing in the next run), `Debug: Break on Exceptions…` toggles
the adapter's exception filters, and several threads get a list; local variables also appear at
the end of the lines that use them. `Debug: Edit Breakpoint…` makes a conditional breakpoint (`i == 3`),
a logpoint (`log: i is {i}`) or a hit-count one (`hit: >= 5`). Node needs Microsoft's js-debug:
`Debug: Install JavaScript Debugger` fetches it once (a copy another editor already installed is used when found).
Over SSH the adapter runs on the server; Go and Node adapters talk TCP and are reached through a
port forward on the shared SSH connection. `CODEYARD_DAP_TRACE=1` prints the protocol when a
configuration misbehaves. `"stopOnEntry": true` pauses the program before it runs and the Debug Console says
"Paused on entry", also with `lldb-dap`, which reports that stop as a SIGSTOP signal; a SIGSTOP after that is shown as
an exception. Rust values and the standard library's sources: see [Working in Rust](#working-in-rust).

To debug a program that is already running, start it with its debug server and attach:
`python -m debugpy --listen 5678 --wait-for-client app.py`, then a configuration
`{ "name": "Attach", "type": "python", "request": "attach", "connect": { "host": "127.0.0.1", "port": 5678 } }`
(for other servers: `"debugAdapter": { "host": "…", "port": … }`). Stopping the session only detaches.

### Run and Debug view

The bug icon in the activity bar (⌃⇧D, Alt+Shift+D) opens the Run and Debug view. Its selector lists the launch file's
configurations and compounds; ▶ starts the selected one. *Debug: Add Configuration…* inserts a ready-made one (native
program or process, Go, Python, Node.js, another adapter) into the existing launch file, or creates `.codeyard/launch.jsonc`. Below it, the sections **Variables**, **Watch**, **Call Stack** and
**Breakpoints** fold and can be resized by dragging their headers.

- **Variables:** right-click for *Set Value*, *Copy Value*, *Copy as Expression* and *Add to Watch*. Large arrays and maps load
  100 elements at a time.
- **Call Stack:** threads form a tree, with one row per session when several run. Frames load 20 at a time; right-click a
  frame for *Restart Frame* or *Copy Call Stack*.
- **Breakpoints:** each one has a checkbox. The header can disable all of them, or deactivate them without losing them, and
  *Add Function Breakpoint…* stops on entry to a named function. Breakpoints are saved per project. The gutter shows a
  disabled breakpoint as a muted ring, and one the debugger could not bind as a red ring.

While a session runs, a toolbar floats over the editors (continue / pause, step over / into / out, restart, stop). The
bottom panel's **Debug Console** keeps a history (↑ / ↓) and completes with Tab.

- **Run Without Debugging** (⌃F5) starts the program without stopping at breakpoints.
- **Run to Cursor** (*Debug: Run to Cursor*) continues to the cursor's line.
- A **compound** in the launch file (`"compounds": [{ "name": …, "configurations": [...], "stopAll": true }]`) starts
  several configurations at once.
- `${input:id}` asks for a value when the configuration starts (`promptString` or `pickString` in `inputs`).
- `postDebugTask` runs a task after the session ends.
- A program that asks for a terminal (`"console": "integratedTerminal"`) gets one in the bottom panel.

The **Run** menu has the same commands.

## Testing

The flask icon in the activity bar (*View: Testing*) lists the tests of the open folder, grouped by file:

- Rust `#[test]` functions
- Go `Test…` functions in `_test.go` files
- pytest tests in `test_*.py` / `*_test.py`
- `it` / `test` cases in `*.test.*`, `*.spec.*` and `__tests__` files (Vitest, Jest or the package's `test` script)

Tests are read from the files in the background. Build output and dependency folders are skipped, and ↻ looks again.

Hover a file or a test for ▶ (run it); the header has *Run All Tests*, *Run Failed Tests*, *Show Only Failed Tests*,
*Refresh Tests* and *Collapse All*, and ■ stops a run (the programs the runner started stop with it). Tests run with the
project's own runner (`cargo test`, `go test -v`, `python3 -m pytest -rA`, the JavaScript runner) on the machine the folder
is on, over SSH too. Their output streams into a **Test Results** terminal.

Each test shows passed, failed, skipped or not run, with its time where the runner reports one. A failed test shows the
first line of its failure underneath; click it to open the line where it failed, or click the test to open its
definition. Files start closed and open when a test in them fails. The filter field narrows the tree by test name or
path, and the activity icon counts failures. JavaScript runners do not report single tests in a form that can be read, so
their tests take the outcome of the whole run.

The 🐞 button on a test (or *Test: Debug Test at Cursor*) starts it under the debugger:

- **Rust:** the test binary is built first (`cargo test --no-run`); if a crate has several, you pick one. The nearest
  `Cargo.toml` selects the crate even when the folder and package names differ. A failed build opens no debug session;
  its compiler errors appear in Output and Problems. Parameterized async test attributes are discovered too.
- **Go:** Delve in test mode.
- **Python:** pytest under debugpy.

*Test: Run Test at Cursor* and *Test: Run Tests in File* still run in a task terminal, with failures in Problems.

Rust Run All continues through other targets after one fails. A failed build or runner does not leave old passing
results green. When different targets report the same test name, any failure is retained with a note to run that
test individually for precise attribution.

## Workspaces with several folders

`File: Add Folder to Workspace…` adds a folder to the Explorer as its own section (up to 32 extra);
`Remove Folder from Workspace…` takes it out; a `.code-workspace` file (opened from the CLI, the
palette or `File: Open Workspace from File…`) adds all its folders. The folder list is remembered per
project. Go to file lists `folder › path` for the extra folders, Find in Files searches all of them,
every folder gets its own language server, tasks / tests / debugging / new terminals use the folder
of the active file, and Source Control shows the repository of the active file (unless a repository inside that folder
was picked in Source Control; see **Several repositories** under Git). Each extra folder's own settings
(`.vscode/settings.json`, `.codeyard/settings.jsonc`) apply to its files: indentation (`editor.tabSize`,
`editor.insertSpaces`), saving (`editor.formatOnSave`, `editor.codeActionsOnSave`,
`files.trimTrailingWhitespace`, `files.insertFinalNewline`, `files.trimFinalNewlines`), `editor.formatOnPaste` / `formatOnType`
and `editor.rulers`; the first folder's settings already merge into the global ones. Editing the file
re-reads it.

### Workspace files

A workspace file (`*.code-workspace`, JSON with comments) names a set of folders and can share `settings`,
`tasks` and `launch` sections between them. Opening one puts its folders in this window in the file's order,
each under its `name` if it has one. Relative paths are resolved against the file's own folder.

- **Settings precedence:** your settings < the workspace file's `settings` < each folder's own settings. This holds
  for the first folder and for every extra folder; one folder's settings never reach another folder's files. On the
  Settings page, a value that comes from the workspace file or the folder says so under its key. Keys that can choose
  a program (`terminal.shell`, `lsp.servers`, …) apply from a workspace file only when the folder that holds the
  file is trusted, and user-only keys never do.
- **Tasks and debugging:** the file's tasks join *Tasks: Run Task* (source `workspace`) and its launch
  configurations join Run and Debug. They run in the active file's folder, on that folder's host. Before the first
  one runs you are asked once whether you trust the workspace; trusting it trusts the workspace file's own folder
  and all of its folders (see *Workspace Trust* above).
- **Saving:** *Add Folder to Workspace…* and *Remove Folder from Workspace…* write the folder list back to the
  file. Only the folder list changes: comments, unknown fields and sections Codeyard does not use stay as they
  were. If nothing changed, nothing is written. *File: Save Workspace* writes on demand. *File: Save Workspace As…*
  saves a copy elsewhere and rewrites relative paths so they still lead to the same folders; the window then
  follows the new file. A window without a workspace file can save one the same way. Writes are atomic, locally and
  over SSH.
- **Edits elsewhere:** if the file changed on disk since it was read, saving stops with *Workspace changed on disk.
  Reload before saving.* and the other edit is kept. *File: Reload Workspace* (also run automatically when the
  watched file changes) applies the file's folders, order, names and settings again.
- **Problems:** a file that cannot be read shows *Workspace file could not be read: …* and is never written over;
  fix it and reload. A listed folder that does not exist shows *Workspace folder is unavailable: …* in the
  notice and at the bottom of the Explorer, with **Retry** and **Remove from the workspace file**. Folder entries
  that are not local paths (other URI schemes) and network shares on a server other than the file's own are never
  opened or probed, but stay in the file.
- **Recents and restart:** the workspace file gets its own Recents entry, next to its first folder's. Reopening it
  (from Recents, or at startup with `window.startup` set to `"continue"`) reads the file again and restores its
  folders, order, names and settings. Opening one of its folders directly opens just that folder, with its own extra
  folders and settings, and never writes to the workspace file.
- **More than 32 extra folders:** the ones that do not fit are listed as unavailable (and stay in the file), and the
  notice names the limit.

Over SSH, workspace files on the server are read and written on the server: open one in the editor and run
*File: Open Active File as Workspace*. *Save Workspace As…* uses this
computer's save dialog, so it is only available for local windows. A workspace file chosen from this computer
while an SSH window is in front opens in a new local window.

## Language servers

For JavaScript/TypeScript, HTML and CSS, run **Languages: Manage Language Services** to review the
host, destination and pinned versions, then install from the editor. The page provides progress,
cancellation and retry. SSH workspaces install on their own host. See [managed language services](language-services.md)
for runtime requirements and recovery. Existing custom commands and disabled languages are preserved.
The command-line installations in the table below remain available as manual alternatives.

"Developer: Restart Language Servers" restarts them (after installing one, for example).
When a server asks something ("reload the project?"), its options appear in a picker; Esc
answers "none".
Errors, suggestions, hover and go to definition come from language servers that run next
to the files (on the SSH host for remote folders; only messages cross the network).
They start the first time you open a file of that language:

| Language | Default server | Install (example) |
| --- | --- | --- |
| Rust | `rust-analyzer` | `rustup component add rust-analyzer` |
| C / C++ | `clangd` | Xcode tools, `apt install clangd` |
| Go | `gopls` | `go install golang.org/x/tools/gopls@latest` |
| Python | `pyright-langserver` | `npm i -g pyright` |
| TypeScript / JavaScript | `typescript-language-server` | `npm i -g typescript-language-server typescript` |
| Java | `jdtls` | `brew install jdtls`, or unpack Eclipse JDT LS and put `jdtls` on PATH |
| C# | `csharp-ls` | `dotnet tool install -g csharp-ls` |
| PHP | `intelephense` | `npm i -g intelephense` |
| Ruby | `ruby-lsp` | `gem install ruby-lsp` |
| Kotlin | `kotlin-language-server` | `brew install kotlin-language-server` |
| Swift | `sourcekit-lsp` | comes with Xcode or a Swift toolchain |
| Lua | `lua-language-server` | `brew install lua-language-server` |
| Shell (`.sh`, `.bash`) | `bash-language-server` | `npm i -g bash-language-server` |
| HTML | `vscode-html-language-server` | `npm i -g vscode-langservers-extracted` |
| CSS / SCSS / Less | `vscode-css-language-server` | `npm i -g vscode-langservers-extracted` |

Commands are looked up on the `PATH` of the machine that holds the files (the SSH host for remote folders). If yours lives
elsewhere, set the full command, for example Swift through Xcode: `"swift": { "command": "xcrun", "args": ["sourcekit-lsp"] }`.
Folders you have not trusted start no server at all (a server can run the project's code); trusting the folder starts them.

JSON, YAML and TOML have **no** default server on purpose: [JSON and YAML schemas](#json-and-yaml-schemas) already check JSON and
YAML (a second server would show every problem twice), and the usual servers download schemas on their own, outside
`schema.download`. You can still switch one on with the keys `"json"`, `"yaml"` or `"toml"`, for example
`"toml": { "command": "taplo", "args": ["lsp", "stdio"] }`.

If a server isn't installed the status bar says so once; nothing else breaks. Change or
turn off servers in settings:

```jsonc
"lsp.servers": { "python": { "command": "pylsp" }, "go": null },
"lsp.enabled": true,
```

An entry can also configure its server. `settings` is the configuration the server reads (a dotted key such as
`"gopls.buildFlags"` is the same as the nested objects); `initializationOptions` is sent once, when the server starts. An
entry without `command` keeps the default server:

```jsonc
"lsp.servers": {
  "go": { "settings": { "gopls.buildFlags": ["-tags=integration"] } },
  "python": { "settings": { "python.analysis.typeCheckingMode": "strict" } }
}
```

A change to `settings` reaches the running servers at once, without a restart; a change to `command`, `args` or
`initializationOptions` restarts the server. A few options are read only when a server starts, and a server may keep a
value you delete until it restarts: set the value you want instead, or run "Developer: Restart Language Servers". Each
server reports unknown keys itself, in the Output panel.

A problem can point at other places that explain it: where a value was moved, where a borrow is used later. Hovering the
problem lists them under its message (`line 12: value moved here` in the same file, `src/lib.rs:12: …` in another one), and
in Problems they are rows under the problem; a click opens the place. The problem's code comes first (`E0382: …`).
*Problems: Copy Full Diagnostic* copies the problem under the cursor the way the compiler prints it in a terminal, with its
`-->` arrows, notes and help, ready to paste into a question or a search. When a server repeats those places as hints of
their own, Problems shows them once, under their problem. Scratch files get no language server.

**Filtering and ordering Problems.** The bar above the list has three switches (errors, warnings, information and
hints) that each show how many problems there are of their kind, a filter box, **Active File Only**, a sort button, a
button that folds or opens every file, and **Copy All Problems**. The filter box takes words: a problem is listed when
every word is found in its path, message, code or source, ignoring case (and Turkish i/ı). While something is hidden the
panel says "Showing 6 of 18 problems". Each row shows the message, then its code, source and line:column. A click on a
file's line folds or opens its problems; Tab puts the keyboard on the list, Up and Down move, Enter does what a click does.
**Sort** cycles *File* (files in path order, the worst problem of each first), *Severity* (files with errors first) and
*Line* (each file's problems in the order of the code). **Copy Problem** (the button on a hovered row) copies the problem
as `src/lib.rs:12:5: error [rustc E0382] message`; on a file's line it copies all of that file's problems. The palette has
*Problems: Copy All* and *Problems: Toggle Active File Only*. The switches, text, sort order and folded files are
remembered for each workspace.

Besides errors, suggestions, hover and definition: rename (F2), references (⇧F12), symbols
in the file (⇧⌘O), quick fixes (⌘.), format (⇧⌥F, or `"editor.formatOnSave": true`) and
parameter hints while typing a call. `"editor.codeActionsOnSave": { "source.organizeImports":
"explicit" }` runs those actions on save, before formatting (each step gives up after 2 s and the
file is saved anyway). Invisible characters (zero-width spaces, bidi controls) and Cyrillic / Greek
letters inside Latin words are boxed (`"editor.unicodeHighlight.enabled"`), which exposes
"Trojan Source" tricks and look-alike identifiers.

## Refactor Preview

A rename (F2) or a quick fix (⌘.) can change many files. When it would change more than one file, a file that is not
open in an editor, or when it creates, renames or deletes files, Codeyard shows it on a **Refactor Preview** tab before
anything is written. A change inside one open file is applied at once, as one undo step of that editor. The setting
`editor.refactorPreview` decides:

| Value | Meaning |
| --- | --- |
| `auto` (default) | Review an edit that reaches several files, a file that is not open, or any file operation |
| `always` | Review every edit of a language server |
| `never` | Apply at once; an edit with file operations, or with a file that is refused, is still shown |

The page lists each file with a check box and, under it, every change as the old line (the changed text struck out) and
the new line, with one unchanged line around it (the buttons beside **Context** show 0 to 3). A file operation is a row
of its own: **Create**, **Rename** or **Delete**. Choose what you want, then press **Apply Selected**; **Discard** closes
the page and writes nothing. Edits that belong to a file an operation creates or moves are chosen together with it.

| Key | Does |
| --- | --- |
| Up, Down | Move through the rows |
| Space | Choose or clear the file, change or operation |
| Enter | Open the change in its file (on a file: fold it) |
| Left, Right | Fold a file, or go from a change to its file; unfold |
| ⌘Enter (Ctrl+Enter) | Apply Selected |
| Esc | Discard (back, at the question before a delete) |

Everything a language server sends is checked, and what fails the check is shown with the reason and cannot be chosen:

- A file outside the open folders, after `..` and symbolic links are resolved, is refused with its real location. Codeyard
  never creates, renames, deletes or writes there.
- An open file typed into after the request, an edit for another version of the file than the editor has, or unsaved text
  that the server was never told about: refused. A file that changed on disk after the preview stops the whole apply.
- Positions are read as the protocol says (UTF-16 columns, so Turkish letters and emoji line up). A position inside a
  character, a line that does not exist, or edits that overlap refuse that file. Encoding, byte-order mark and line
  endings are kept as they are.
- Create and Rename never overwrite: a name that is taken refuses the operation.
- Deleting is **permanent**: the host protocol has no trash, so a deleted file or folder is gone for good, and a refactoring
  that has a delete cannot be undone. Apply Selected asks a second time and names what goes; for a folder it says how many
  files and how many bytes it holds and lists its first entries ("and 3 more"). A delete is refused when the server did not
  ask for `recursive` and the folder is not empty, when the folder is or holds a `.git`, when a file under it is open with
  unsaved changes, and for a folder you opened.
- A refactoring over 1,000 files or 20,000 changes is refused with its counts; nothing is written.

Applying is all or nothing. Open editors take their changes first (unsaved, like any edit); then the files on disk and the
file operations run in the order the server gave. If a step fails, or you press **Stop**, everything done is taken back: a
created file is removed, a rename is renamed back, a deleted file comes back, a written file gets its old bytes. A step that cannot be taken
back is named in the report. **Undo** on the finished page takes back the text changes: one step in each open editor
(⌘Z in the editor does the same for one file) and the old bytes of each file written, but only where nothing changed since.
A refactoring with file operations has no Undo; use your version control.

While the files are written Codeyard keeps a small record of the steps in its state folder on this computer (for an SSH folder
too) and removes it when the steps are done or taken back. If Codeyard is killed or crashes in the middle, the next start tells
you, once, that a refactoring was interrupted and names the files that may be half-changed. The record holds paths only, no
copies of the files: it cannot restore anything, so check the named files with your version control. Each write is checked
again when it happens (a file changed since the review, a link that now points outside the folder, or a file open with unsaved
changes stops the whole apply and takes back the steps already done).

Some servers also ask to apply an edit while a command runs (`workspace/applyEdit`). Every such edit goes the same way as a
rename: `editor.refactorPreview` decides whether it is shown (a change inside one open file is applied at once), the trust and
folder checks apply, and the server gets its answer when you apply (`applied: true`) or discard or when Codeyard refuses it
(`applied: false` with a reason). In a folder you have not trusted nothing is applied. A quick fix that has an edit and a command runs
the command only after its edit was applied.

## Working in Rust

A Cargo folder needs no setup. Install `rust-analyzer` (`rustup component add rust-analyzer`) for the editor and, so that
the debugger can show the standard library's code, `rust-src` (`rustup component add rust-src`). In an SSH folder both are
used from the server, with the toolchain the project's `rust-toolchain.toml` picks there.

**Rust setup in one step.** "Preferences: Apply Rust Setup…" shows the exact lines it adds to `settings.jsonc` and
writes them once you confirm: Clippy for checks, checks with the Cargo features Run and Debug build with
(`rust.features`, `rust.noDefaultFeatures`), a check folder of its own, and rustfmt on save. Comments and other settings
stay as they are; "Preferences: Reset Rust Setup…" removes exactly those lines again.

If `settings.jsonc` is broken or left over from an old version, "Reset All Settings…" on the Settings page (or "Preferences: Reset Settings to Defaults…") replaces it with
the default file of the running version after you confirm. The old file stays next to it as
`settings.backup-<time>.jsonc`.

**Check the way you build.** rust-analyzer runs `cargo check` when you save. Tell it to run Clippy instead, to analyse the
code behind your Cargo features, or to keep a target folder of its own, in `lsp.servers` (no `command`: the default server
keeps running, with these settings):

```jsonc
"lsp.servers": {
  "rust": { "settings": {
    "rust-analyzer.check.command": "clippy",      // Clippy lints in the editor and in Problems when you save
    "rust-analyzer.cargo.features": ["serde"],    // analyse the code behind #[cfg(feature = "serde")]
    "rust-analyzer.cargo.targetDir": true         // a target folder of its own, so it never waits for your builds
  } }
}
```

Saving the settings file is enough: the running server gets the new values, and the next save checks with them.

**Errors that explain themselves.** A borrow-checker error says where things happened, not only where it noticed. Hover
`E0382: borrow of moved value: s` and the line where `s` was moved is listed under it; click it to go there. Problems shows
the same places under the error, once each. *Problems: Copy Full Diagnostic* copies the error as `cargo build` prints it,
arrows, notes and the suggested fix included.

**Macros and modules.** *Rust: Expand Macro Recursively* shows what the macro at the cursor (`vec!`, a derive,
`#[tokio::main]`) expands to, in a scratch tab with Rust highlighting (`vec!.expansion.rs`). *Rust: Locate Parent Module*
jumps to the `mod` line that includes the current file, and *Rust: Open Cargo.toml* opens the manifest of the crate the
file belongs to, a member's own in a workspace. They have no default keys; bind `rust.expandMacro`, `rust.parentModule`
and `rust.openCargoToml` in `keybindings.jsonc` if you use them often. The commands below have no
default keys either; their ids are `rust.runRunnable`, `rust.showStatus`, `rust.reloadWorkspace`, `rust.rebuildProcMacros`,
`rust.runFlycheck`, `rust.cancelFlycheck`, `rust.clearFlycheck`, `rust.restartAnalyzer`, `rust.explainError`,
`rust.selectTarget`, `rust.openDocs`, `rust.viewHir`, `rust.viewMir` and `rust.viewSyntaxTree`.

Opening the manifest also works while the Rust server is off or starting: Codeyard looks from the file's folder up to
its workspace boundary and opens the nearest manifest. The other Rust commands explain whether language features are
disabled, the folder needs trust, or the server needs attention; replies from an old workspace are discarded.

**Debugging.** After the workspace trust gate, F5 asks Cargo for its real targets (`cargo metadata --no-deps --offline`).
A virtual workspace, multiple binaries, examples and binary names different from the package name are supported.
Choose a target when there is more than one; its required features are enabled. A library-only workspace offers its
library and integration-test harnesses. Cargo's JSON artifacts determine the executable, including a custom target
directory. Other feature/profile choices remain configurable through tasks and launch files.

F5 starts lldb-dap with the formatters that come with your toolchain, so the
Variables view shows a `String` as `"merhaba"` and a `Vec` or `HashMap` with its elements; with `rust-src`, stepping into
`s.len()` opens the standard library's source. The same goes for *Debug Test*, and for `lldb` entries of a launch file in a
Cargo folder: your own `initCommands` run after ours, and an entry that imports `lldb_lookup` itself is left alone. If the
formatters cannot be loaded (no `rustc`, or a toolchain without them), the Debug Console says why in one line and the
session runs as before. On Windows with the MSVC toolchain they are not loaded (see [platforms](platforms.md)).

## Cargo dependencies

Codeyard can look up the crates a `Cargo.toml` names on crates.io. No language server is needed. **This is off until you turn it
on**: nothing contacts crates.io by itself. Open a `Cargo.toml` that has dependencies and a question appears above the text
(it does not block typing): *Show the latest versions of your dependencies? This contacts index.crates.io with the names of
the crates in this file.* **Enable** turns on `rust.cargo.dependencyLookups`, **Not now** hides the question until the next
start, and **Don't ask again** is remembered. What you start yourself works without the setting, for the file you start it
in: *Cargo: Check Dependency Updates* looks the file up once and shows the hints, *Cargo: Add Dependency…* searches
crates.io as you type, and *Cargo: Update All Dependencies in This File* (and the update commands) look the file up and then
update it. Such a file stays looked up until its tab closes.

**Hints.** At the end of each dependency's line a short note says what your requirement means for the newest release:

| Note | Meaning |
| --- | --- |
| `up to date (latest 1.0.229)` | The requirement allows the latest stable release. |
| `update available: 2.0.0` | The latest stable release is outside the requirement. |
| `yanked: 1.0.95` | The locked version, or every version the requirement allows, was withdrawn. It is also a warning in Problems (never an error). |
| `no version matches` | No published version satisfies the requirement. |
| `not found on crates.io` | There is no crate with that name. |
| `offline` | crates.io could not be reached. Nothing is cached for this crate yet. |

Once looked up, hints cover `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, `[target.….dependencies]` and
`[workspace.dependencies]`, in the short form (`serde = "1"`), inline tables, `[dependencies.serde]` tables and
`package = "…"` renames. Entries with `path`, `git`, another `registry` or `workspace = true` get no hint and are never
reported as problems. The colour comes from the theme (green, amber, red, grey); the same sentence is in the hint's tooltip
and in the accessibility tree ("serde is up to date: “1” allows the latest release, 1.0.229"). When `Cargo.lock` is next
to the manifest (or above it in the workspace), a locked version that was yanked is flagged even if the requirement allows
newer ones.

**Completion.** Type a crate name at the start of a line in a dependency table to search crates.io; the entry is written
with the latest version (`serde = "1.0.229"`) and the crate's description is shown next to the item. Inside the quotes of a
version, the published versions come newest first, releases before pre-releases, yanked ones last. Inside `features = [ … ]`
the crate's own feature names are offered with what each enables; the ones already listed are left out.

**Hover.** Hover a dependency for its description, licence, the latest version, the version `Cargo.lock` resolved, and the
docs.rs and repository addresses. Hover a feature name for what it enables.

**Updating.** *Quick Fix* (⌘.) on a dependency offers *Update “serde” to the latest version* and, when it differs, *Update to
the newest compatible version*, and for the whole file *Update N dependencies … to their newest compatible versions* and *… to
the latest versions*. The palette has the same as *Cargo: Update Dependency at Cursor to Latest*, *Cargo: Update All
Dependencies in This File (Compatible)* and *Cargo: Update All Dependencies in This File to Latest*. Only the version text
changes: `"1.0.100"` becomes `"1.0.229"`, `"1"` stays `"1"` while the latest is 1.x, `"~1.2"` becomes `"~2.3"`, `">=1, <2"`
becomes the plain latest version. Everything is one undo step.

**Adding and removing.** *Cargo: Add Dependency…* opens a search; type part of a name and choose a crate (the name as typed is
always offered, which also works offline). It goes into the table the cursor is in (`[dev-dependencies]` and so on), or into
`[workspace.dependencies]` in a manifest that is only a workspace root. *Cargo: Remove Dependency at Cursor* removes the entry
under the cursor, with the table form `[dependencies.name]` as a whole. When the file has no unsaved changes, the folder is
trusted and `cargo` is installed, Codeyard runs `cargo add` or `cargo remove` (which also update `Cargo.lock`, and use the
network the way `cargo` does in a terminal). Otherwise it edits the text itself, keeping comments, spacing and order; the
change is then in the open file until you save it.

**Mirrors.** `CARGO_HOME` and `[source.crates-io] replace-with` are honoured: with a sparse mirror
(`registry = "sparse+https://…"`) the versions and features come from the mirror and the crates.io API (search,
descriptions, licences) is not used. A mirror that cannot be asked (a git index, a vendored directory), plain `http`, or an
address with a user name or password in it, turns the lookups off for that project. A project's own `.cargo/config.toml` is read only in a trusted folder. Over SSH the
default index is used.

### What is sent

Lookups use the system `curl`, over HTTPS only, with a 5 s connect and 12 s total timeout, no redirects, a 16 MiB size cap,
at most four requests at once and at most one crates.io API request per second. Every request carries
`User-Agent: codeyard/<version> (https://github.com/doancan/codeyard)` and nothing else of yours: no cookies, no account,
no file names or contents, no project name. The servers see your IP address as for any web request.

| Request | When | What it contains |
| --- | --- | --- |
| `GET https://index.crates.io/<path>/<crate>` | For each crate in a manifest you open or edit, unless its answer is cached and younger than 3 hours (a missing crate: 1 hour). | The crate name in the address, and `If-None-Match` with the ETag of the cached copy. |
| `GET https://crates.io/api/v1/crates?q=<text>&per_page=20` | A pause after you type a crate name in a dependency table, or in *Cargo: Add Dependency…*. | The text you typed. |
| `GET https://crates.io/api/v1/crates/<crate>?include=` and `…/<crate>/<version>` | The first time you hover a dependency (kept for 7 days). | The crate name and its latest version. |

Answers are cached in `~/Library/Caches/codeyard/cargo-deps` (`~/.cache/codeyard/cargo-deps` on Linux,
`%LOCALAPPDATA%\codeyard\cargo-deps` on Windows); entries not refreshed for 60 days are deleted. After a failed connection
nothing is tried again for 20 seconds, and an old cached answer is used (hints say so in their tooltip) instead of an error.
With `rust.cargo.dependencyLookups` off (the default) none of the first two requests is made on its own: no hint on open,
no lookup on hover, no refresh in the background, no completion from the registry. They happen only when you run *Cargo:
Add Dependency…* (the search), *Cargo: Check Dependency Updates* or an update command (the index files of that file's
crates), and the hover or completion of a file you asked about. Turn the setting on and they happen as described above for
every `Cargo.toml` you open; turn it off again to stop them. Memory is bounded: a registry keeps at most 256 crates and 64
searches, and closing the last `Cargo.toml` drops them. The setting is in the [settings reference](settings.md).
**Run and debug from the gutter.** In a Rust file a green triangle in the gutter marks every `fn main`, every `#[test]`
function and every `mod tests` that rust-analyzer can run. Click it to choose *Run* or *Debug* for that item: *Run*
types the Cargo command into the task terminal (so *Tasks: Rerun Last Task* repeats it and compiler errors land in Problems),
*Debug* builds the target with Cargo and starts the executable it reports under the debugger. *Rust: Run Runnable at Cursor*
does the same for the code under the cursor: the one test or program runs at once, and when the cursor is inside a
test and its module you get the list (innermost first). The list is rust-analyzer's own (`experimental/runnables`), so it follows
its idea of the project, including a Cargo workspace in a subfolder (the command then names its `--manifest-path`).
Without a running server the marks and commands come from reading the file: `fn main` of a binary or example and the
tests the Testing view finds. Documentation tests can be run but not debugged. On Windows the command goes to cmd or PowerShell: a name with spaces
is double-quoted, and one with characters the two read differently (`"`, `%`, `&`, `$`…) is not run from the gutter. A
debugged test runs in its package's folder, as `cargo test` runs it.

**Is rust-analyzer well?** The status bar shows the server's own opinion: a check mark when it is ready, a spinner while it
loads the workspace or runs `cargo check` / Clippy (the target being compiled is in the tooltip), a warning or an error
sign when it reports a problem (a proc macro that did not load, a workspace that failed). Click it for a page with the
state, the message, the commands below and the server's own report (`analyzerStatus`). The item stays hidden for servers that
do not report. *Rust: Show rust-analyzer Status* opens the same page.

**Control the server.** *Rust: Reload Workspace* (after changing `Cargo.toml` outside the editor), *Rust: Rebuild Proc Macros*,
*Rust: Run Flycheck*, *Rust: Cancel Flycheck*, *Rust: Clear Flycheck* (removes the check's diagnostics until the next
save) and *Rust: Restart rust-analyzer*, which restarts only the Rust server and leaves the other languages' servers alone.
They tell you when the server is off, untrusted or too old for a command.

**Explain an error.** A problem with a rustc error code (`E0382`) has a book button in Problems, and *Rust: Explain Error at
Cursor* does the same for the error under the cursor. When the server linked the code to a page the page opens in the
browser; otherwise `rustc --explain E0382` runs in the background and its text opens as a read-only page.

**Look at what the compiler sees.** *Rust: Open Documentation* opens docs.rs (or your local `cargo doc` copy when it exists on
this machine) for the item at the cursor. *Rust: View HIR*, *Rust: View MIR* and *Rust: View Syntax Tree* show rust-analyzer's
view of the function under the cursor, or of the whole file, as read-only pages.

**Cross-compiling.** `rust.target` adds `--target <triple>` to Run, Debug, tests and the runnables. *Rust: Select Target…*
lists the targets `rustup target list --installed` reports (or this machine's own when rustup is not installed) and writes
the choice; *Default* clears it. *Preferences: Apply Rust Setup…* also points rust-analyzer's `cargo.target` at it, so analysis
and checks match what you build. Project settings (`.codeyard/settings.jsonc`) can pin a target for one repository.

**cargo-nextest.** Tests run with `cargo test` unless you ask for more: with `rust.testRunner` set to `auto` or `nextest`, and
`cargo nextest` installed, the Testing view, *Test: Run Test at Cursor* and the runnables use it (`cargo nextest run
--no-fail-fast …`), and the results, times and failure messages appear in Test Results exactly as with `cargo test`. The
output says when nextest runs the tests. `nextest` tells you when it is missing and runs `cargo test`. Codeyard looks for
nextest only in a folder you have trusted, since Cargo reads the folder's configuration, gives the question five seconds, and
remembers a missing nextest for five minutes. nextest does not run documentation tests, and debugging a test always starts the
test executable itself.

**Hints and modifiers.** `rust.inlayHints.types`, `.parameters` and `.chaining` switch the three kinds of rust-analyzer's inlay
hints off one by one (they are handed to the server as its own settings, so nothing is requested and thrown away).
`rust.semanticModifiers` chooses which of the server's token modifiers are drawn over the colors: `unsafe` (underlined in
the warning color, on by default), `mutable` (underlined) and `consumed` (italics: a value moved out by that use).

## JSON and YAML schemas

JSON, JSONC and YAML files are checked against their JSON Schema without a language server (nothing to install, also over SSH):
problems appear in the Problems panel and as underlines, hovering a key shows its description, and suggestions offer the
property names and allowed values of the object you are in. The schema is found from, in order: `"$schema"` in a JSON document or a
`# yaml-language-server: $schema=<url or path>` line in YAML (relative paths work), your `json.schemas` / `yaml.schemas` settings,
then the [SchemaStore](https://www.schemastore.org) catalogue (`package.json`, `tsconfig.json`, GitHub workflows, docker-compose,
Kubernetes…).

```jsonc
"json.schemas": [{ "fileMatch": ["config/*.json"], "url": "./schemas/app.schema.json" }],
"yaml.schemas": { "https://json.schemastore.org/github-workflow.json": ".github/workflows/*.yml" },
"json.validate.enable": true,
"json.schemaDownload.enable": true   // false: only local files and what is already cached
```

Schemas from the internet are downloaded with `curl` and cached for a week (`~/Library/Caches/codeyard/schemas` on macOS);
**Schemas: Clear Download Cache** forgets them. The only request made without you naming a schema is the SchemaStore
catalogue; turn `json.schemaDownload.enable` off to stop all of them. A `$schema` that points to any host other than SchemaStore
asks first, once per host and session (`"http.confirmRequests"`, see [HTTP files](#http-files); declining is remembered until you
restart, and the file keeps a note that the schema was not loaded). Custom YAML tags (`!Ref`, `!reference`) are skipped.

## Data tools

Command palette entries (no default keys; bind `data.convert`, `data.query`, `data.copyPath` or `data.decodeSelection` in
`keybindings.jsonc` if you want them). Everything happens on your computer: nothing is sent anywhere, nothing in a document is
executed, and decoded tokens are not logged.

- **Data: Convert To…** converts the selection, or the whole file when nothing is selected, to JSON, YAML, TOML or `.env`, into a
  new scratch tab or in place (*Replace the text with…*). Key order is kept (TOML writes plain values before tables, as it must),
  integers beyond 2^53 stay exact, multi-document YAML becomes a list. The format of the source comes from the file name, or is
  guessed for a selection. What a format cannot hold is never guessed: TOML has no null and wants arrays of one kind, so
  converting `null` or `[1, "a"]` to TOML fails and names the path (`.servers[1].port`); `.env` holds flat text, so nested values
  fail unless you pick *.env, nested keys joined with __*. A repeated key stops the conversion at its line. Comments (and YAML
  anchors, expanded on the way) are lost and the status bar says so (*Comments are not kept.*); JSON with comments is read too.
- **Data: Query…** opens a bar above the editor. Type a [jq](https://jqlang.org/manual/) filter and the result appears in a
  `query.json` tab about 100 ms after you stop typing, computed off the interface thread. Esc closes the bar; Enter closes it and
  moves to the results. A syntax error shows its column in the bar. It works on JSON, YAML, TOML and `.env` files up to 20 MB;
  results longer than 5 MB are cut and the bar says so.
  Supported: paths (`.a.b[0]`, `.["a b"]`, `.[]`, `.[2:4]`, `..`, `?`), `|`, `,`, `//`, `==` `!=` `<` `<=` `>` `>=`, `and` `or` `not`,
  `+ - * / %`, `[...]`, `{a, b: .c}`, `if … then … elif … else … end`, and `length`, `keys`, `values`, `map`, `select`, `has`,
  `contains`, `add`, `any`, `all`, `first`, `last`, `limit`, `sort`, `sort_by`, `group_by`, `unique`, `unique_by`, `reverse`, `min`,
  `max`, `flatten`, `to_entries`, `from_entries`, `with_entries`, `map_values`, `tostring`, `tonumber`, `tojson`, `fromjson`,
  `ascii_downcase`, `ascii_upcase`, `startswith`, `endswith`, `ltrimstr`, `rtrimstr`, `join`, `split`, `floor`, `type`, `empty`. There are no
  variables, regular expressions, assignments or functions that read files, the environment or the clock.
- **Data: Copy Path at Cursor** copies the path of the value or key under the cursor in a JSON, YAML or TOML file, for example
  `.servers[2].host` (keys that are not plain words are written `."my key"`). The same path is shown in the status bar for
  files up to 512 KB; click it to copy.
- **Data: Decode Selection…** shows a selected JWT (header and payload; the signature is **not** verified, and the list says so) or
  Unix timestamps in seconds or milliseconds as UTC and local time. Local time needs macOS or Linux; on Windows only UTC is shown.

Settings: `data.indent` (spaces per level in JSON and YAML output, default 2) and `data.sortKeys` (default off), see
[Settings](settings.md).

## Colours

`#rgb`, `#rrggbb(aa)`, `rgb()`, `hsl()` (comma and space syntax, alpha) and, in CSS-like files, colour names get a swatch under
the literal. Click the swatch, or run **Editor: Pick Color…** at the cursor (with no colour there it inserts one), to open a picker:
saturation/value square, hue and alpha sliders, and HEX / RGB / HSL buttons that rewrite the literal in the other notation.
A change is written when you release the mouse and is one undo step.

## Spell check

Prose files (Markdown, text, reStructuredText, AsciiDoc, LaTeX) are checked everywhere except code, links and addresses; in code
files only comments are (`"spelling.checkComments": false` turns that off). Identifiers (`camelCase`, `snake_case`, acronyms,
anything with digits) and a built-in list of developer words are skipped. **Quick Fix (⌘.)** on an underlined word lists suggestions
(a capital letter is kept), *Add to the dictionary* (saved in `spelling.txt` next to `settings.jsonc`) and *Ignore in this session*.

English is built in. **Spelling: Install Dictionary…** downloads others (Turkish, German, French, Spanish, …; the picker shows each
dictionary's licence and size) from the Hunspell collection at github.com/wooorm/dictionaries, caches them and adds them to
`"spelling.languages": ["en", "tr"]`; a word is fine if any listed dictionary accepts it. **Spelling: Toggle Spell Check** and
`"spelling.enabled"` switch it off.

## Merge editor

**Merge Conflict: Open Merge Editor** (or the link on a conflict's `<<<<<<<` line) lists every conflict of the open file as a card:
Current and Incoming side by side (plus the common ancestor when the file has `diff3` markers) with two lines of context. Pick
*Accept Current*, *Accept Incoming*, *Accept Both* or *Both, Incoming First*; hovering an option previews the **Result**.
Each resolution is an undoable edit of the file itself (⌘Z works from the page); when none are left, *Save File* writes it.
Closing the file's tab closes the page; with very many conflicts the first 40 are shown and the header still counts all of them.

## Compare folders

**Compare: Folders…** (command palette) asks for the left folder, then the right one. A side is a folder on this computer or on the
host the window is connected to: the window's folder comes first, *Choose a folder on this computer…* opens the system dialog, and
over SSH *Enter a folder path on …* takes a typed path. Two different SSH hosts cannot be compared yet (a window has one connection).
In the Explorer, right-click a folder and choose *Select Folder for Compare*, then right-click another one and choose
*Compare Folder with Selected*.

The comparison opens as a tab. Each side's agent walks its folder, skipping the globs in `compare.folders.ignore` (`.git`,
`node_modules` and `target` by default) and, with *Respect .gitignore* on, what `.gitignore` ignores. The list shows what is
**only on the left**, **only on the right** and **changed** (size, content, a file against a folder or link, a different link
target); identical entries are hidden until you turn on *Show identical*. Folders that exist on one side only start folded.
Names appear while the folders are still being read, and the line above the list says when the second pass (reading the hashes of
files that have the same size on both sides) is running. **Stop** cancels. Only hashes cross the network, never file contents; the
modification time is shown but never decides whether two files match.

- A click on a changed text file opens the diff, labelled *Left ↔ Right*. Binary files and files over 2 MB are compared by size and
  hash only and get no diff.
- *Ignore whitespace* and *Ignore line endings* read the changed text files (up to 2000) and file the ones that then match under
  *Same apart from whitespace*. Without them a file whose only difference is CRLF against LF counts as changed.
- Symbolic links are compared by their target and never followed. A folder or file that cannot be read shows its error on its row and
  the scan goes on. Names that differ only in letter case (`Readme` and `readme`) are flagged and are never copied, because they
  would overwrite each other on a case-insensitive disk. If both sides are the same folder the tab says so.
- **→** and **←** on a row copy that file, or everything below that folder that is missing or different, to the other side after a
  confirmation. A file is written only if the destination still looks the way the scan saw it (same hash, or same size and time when
  it was never hashed; a name that did not exist must still not exist), otherwise it is left alone and named in the message. Links
  are not copied, new files do not get the source's executable bit, and files over 32 MB go through a temporary copy.
- **✕** deletes from one side, but only after you tick *Left is writable* or *Right is writable*. The confirmation names the host,
  the delete is permanent, the folder is listed again first and refused if anything in it changed, and entries the comparison hides
  (ignored ones) are counted because they are deleted too.
- Nothing is written to a folder that is not trusted (see *Workspace Trust* in [architecture.md](architecture.md)); open and trust it
  as a folder first.
- *Copy Report* puts the counts and every difference on the clipboard, *Export as Text…* saves them. Results are kept in memory
  only. If the connection drops during a scan the tab keeps what it has, says that the result is partial and offers *Scan Again*.

`compare.folders.maxFiles` (50000) is the number of entries read per side before the scan stops and says so. Times are shown in UTC.

## Pull requests

**Pull Requests: Show…** (the palette also finds it as "GitHub: Pull Requests" or "merge requests") lists the open pull requests of the `origin` (or first GitHub) remote with author, branches, age, check
results and review state. Pick one to *check it out* (`git fetch origin pull/N/head` into the local branch `pr-N`, again to update it),
open it on GitHub, or copy its link or branch name. It uses the `gh` CLI when it is installed and signed in (private repositories,
checks, reviews); otherwise the public GitHub API, with `GITHUB_TOKEN` / `GH_TOKEN` if set. Read-only: reviewing and commenting stay on GitHub.
Lists show the latest 50 open pull requests. Errors say what to do (sign in with `gh auth login`, commit or stash local changes, check the remote); calls time out after 30 seconds and never wait for a prompt.

Extensions add other forges (GitLab, Gitea, Forgejo, Bitbucket): an extension with a pull request provider claims the
remotes on its hosts, and their open requests appear in the same list, after GitHub's, each named with the provider
and the extension. Pick one to see its details and comments (a Markdown page, kept as a scratch file), its changed
files (each opens as a diff), to add a comment, to check it out (git fetches what the provider names into a local
branch, on the machine the repository is on, so over SSH too), or to open or copy its link or branch name. The
extension signs in to the forge
with the account you allow on first use; Codeyard keeps the token in the system keychain and signs its requests, so the
extension never sees it. A provider that does not answer within 20 seconds is left out, and its error is shown above
the list and in its log in the Extension Inspector. When none of the remotes is GitHub's or claimed, the message names
the providers there are.

For a forge on a server of your own (a company GitLab, a Gitea or Forgejo), register an OAuth application there and
choose **Add Instance…** next to the account on the extension's page in Extensions, if the extension offers it: type
the server's host and the application's client id. Codeyard shows what that allows (the host, the client id and the
address the sign-in comes back to) and asks before it adds it. The instance is an account of its own, used only for
that host, and **Remove** takes it away again.

## HTTP files

In `.http` / `.rest` files, **HTTP: Send Request** (⌥⌘R, or the *Send Request* link at the end of each request line) sends the request
under the cursor with `curl` and opens the response body in a tab (JSON pretty-printed, highlighted by content type); the status line,
time and size appear in the status bar and **HTTP: Show Last Response Headers** opens the headers.
Requests that read environment variables (`{{$processEnv}}`) or upload a file from outside the `.http` file's folder ask once per file
before sending. **Where it goes is asked too:** `"http.confirmRequests"` is `"remote"` by default, which asks before the first
request to each host that is not on this computer (`localhost`, `127.x.x.x`, `::1`) in a session; the host is read from the address
after variables are filled in, so `{{base}}` cannot hide it, and an address whose host cannot be read reliably (a backslash in front of
`@`) always asks. Choose `"never"` for the old behaviour (no question) or `"always"` to confirm every request; only your own settings file can
set it (a folder's `.codeyard/settings.jsonc` is ignored for this key). Redirects are
not followed: a 3xx answer is shown with its `Location` in the status bar, because the next address was never approved and would
receive the method, body and headers again; send a new request to it if you want to go there. Connection problems are explained with the machine the request ran on (`http.runOn`: `workspace` or `local`);
responses over 20 MB are refused, and binary bodies open as a hex dump.

```http
@host = http://localhost:3000

### log in
# @name login
POST {{host}}/login
Content-Type: application/json

{ "user": "ada", "password": "{{$processEnv ADA_PASSWORD}}" }

### who am I
GET {{host}}/me
Authorization: Bearer {{login.response.body.$.token}}
X-Request-Id: {{$guid}}
```

Variables: `@name = value`, `{{$guid}}`, `{{$timestamp}}`, `{{$randomInt min max}}`, `{{$datetime iso8601}}`, `{{$processEnv NAME}}`, and
`{{name.response.body.$.path}}` / `{{name.response.headers.Name}}` from a request marked `# @name name`. A body can come from a file
(`< ./payload.json`), and `Authorization: Basic user:password` is encoded for you. While connected over SSH the request is sent **from the
server** (so `localhost` services work); `"http.runOn": "local"` sends it from your computer instead.

## Terminal

**History.** Each terminal keeps `terminal.scrollback` lines (50,000 by default; up to 200,000, with a warning above 50,000
because every line costs memory and slows scrolling and search). A program that clears the screen to redraw it does not push
the old frames into the history, and it cannot erase the history with `CSI 3 J` unless `terminal.allowClearHistory` is on.
*Terminal: Clear* empties the history on purpose. The first terminal of a window opens maximized
(`workbench.panel.firstTerminalMaximized`); the panel's size button restores it.

**Images over SSH.** Copy an image and press Ctrl+V in a remote terminal (⌘V on macOS). Codeyard saves it as a
private temporary file on the remote host and pastes its path, so programs running there, such as command-line assistants, can attach it. Images are
limited to 32 MiB. The file remains available in the remote `/tmp` directory until the host cleans it up.

**Selecting and copying.** Drag to select, double-click for a word, triple-click for a line. The selection stays on its
text while a program such as Claude Code or Codex redraws or adds lines below it. While Claude Code or Codex runs, a
finished selection is copied right away, because those programs keep Ctrl+C for themselves
(`terminal.copyOnSelection`: `agents`, `always` or `off`). When a program reads the mouse, a drag goes to it: Claude Code's
fullscreen view, tmux and vim then select the text themselves and copy it when you let go, also over SSH, where the copy
arrives as OSC 52 (see `terminal.allowClipboardWrite`). Hold Shift or ⌥ to make the terminal's own selection instead; a
program that only reads clicks gets a reminder the first time. Such a program also gets the middle button (Shift or ⌥
pastes instead). A right click opens the terminal's menu there too; `terminal.rightClick: "program"` gives it to the
program, and Shift or ⌥ then opens the menu.

**Shell integration.** zsh, bash, fish and PowerShell mark each prompt and command, with no setup:

- A dot beside each command shows how it ended: green for success, red for failure.
- ⌥⌘↑ / ⌥⌘↓ (Ctrl+Shift+↑ / ↓) jump between commands. ⌘↑ / ⌘↓ scroll to the top and bottom of the history.
- *Terminal: Copy Last Command Output* copies what the last command printed.
- *Reset Terminal* (right-click menu) switches off a mouse mode or full-screen mode that a dropped SSH connection or a killed program left on.
- A split opens in the folder the shell is in.

Your own startup files are still read. `"terminal.shellIntegration": false` turns it off. bash before 4.4 (the macOS
system bash is 3.2) marks prompts and the folder only, so it has no command dots or jumps. On Windows, PowerShell
(Windows PowerShell 5.1 and PowerShell 7) is marked where Windows' console host passes the marks on to the terminal, as
current Windows 11 does; with an older console host PowerShell runs as before, unmarked. cmd has no way to mark its
commands.

**Profiles.** *Terminal: New Terminal with Profile…* lists your profiles and the shells installed on the machine, and
*Terminal: Select Default Profile…* picks the one new terminals use. Profiles are defined in `terminal.profiles.macos`,
`.linux` or `.windows`, for example:

```jsonc
"terminal.profiles.macos": { "zsh (clean)": { "path": "/bin/zsh", "args": ["-f"], "env": { "LANG": "C" }, "color": "info" } }
```

A terminal's tab menu can rename it, give it a colour or kill it. *Terminal: Kill All Terminals* closes every terminal,
*Terminal: Kill Other Terminals* every one but the active terminal.

**Panel toolbar.** While the Terminal tab is shown, the panel header has New Terminal, a menu beside it, Split and Kill.
The menu starts a terminal with any profile or installed shell (the default profile is ticked) and also offers Split
Terminal, Run Task…, Configure Tasks…, Select Default Profile… and *Configure Terminal Settings*, which opens Settings
filtered to the terminal. The corner-arrows button on the right maximizes the panel (or restores its size) and stays highlighted while the panel is maximized; moving a maximized panel to
the bottom or the right restores its size.

**Terminal tabs.** With two or more terminals a strip of tabs runs across the top of the terminal area, one strip over
both halves of a split:

- The tab in front is joined to the terminal below it, like a folder tab; the others sit flat on the strip. The close
  button shows on the tab in front and on the tab under the pointer.
- A dot beside a tab's glyph shows while a command runs in it (accent). A red dot means its last command failed (one you
  stopped with Ctrl+C is not a failure). When several apply, the dot shows the most urgent: waiting for you, then
  failed, then finished, then running.
- A command that ran for three seconds or more and finished while its terminal was out of sight leaves a green (success)
  or red (failure) dot until you open that terminal. One that ran for ten seconds or more also shows a notice with the
  command and its result, and flashes the taskbar button when the window is in the background.
- A program that rings the bell or asks for you (OSC 9 or OSC 777, as Claude Code and Codex do when they wait for an
  answer) leaves a yellow dot, and the Terminal tab counts such terminals while they are out of sight. A message it sent
  shows as a notice. When the Codeyard window is in the background its taskbar button flashes (Windows). Turn the notice
  and the flashing off with `terminal.notifications`; the yellow dot and the project's bell still show.
- Double-click a terminal tab to rename it, middle-click to close it or right-click to open the
  terminal menu (Split, Move into Editor Area, Rename, Change Color, Kill and the rest).
- Press ⌘1 through ⌘9 (Ctrl+1 through Ctrl+9 on Windows and Linux) to focus a terminal by its position
  from the left, even when the panel is closed. Reordering the tabs changes their numbers.
- Drag a tab to reorder the strip (a line shows where it lands), or use **Terminal: Move Terminal Left / Right**.
- Tabs never shrink below a readable width. When they do not fit, the strip scrolls sideways (wheel or trackpad), the tab
  you switch to scrolls into view, and a **+N** button at the end lists every terminal. Its dot is the most urgent one
  among the tabs out of sight: waiting for you, then failed, then finished, then running.
- Split terminals stay together: picking either one shows both, and picking another terminal and coming back brings the
  pair back. ⇧⌘] / ⇧⌘[ (Ctrl+Shift+] / [) go to the next / previous terminal.

**Safety.**

- Closing a terminal never asks by default. Set `terminal.confirmOnClose` to `running` to be asked when a program runs in it, or to `always`.
- Pasted text cannot end bracketed paste early. Control characters are removed when the shell does not use bracketed
  paste (`terminal.sanitizePaste`).
- A paste of several lines asks before it runs (`terminal.warnMultilinePaste`).
- Programs may write to the clipboard (OSC 52) only right after you copy in them: let go of a drag or a double-click, or
  press Ctrl+C (`terminal.allowClipboardWrite`: `copy`, `always` or `off`). Output on its own, such as a file printed with
  `cat`, cannot replace the clipboard. This setting and the two paste settings above are read only from your own
  settings, never from a project's.
- Links that programs mark (OSC 8) show and open their real target.
- The history is capped at 50,000 lines (`terminal.scrollback`).
- A maximized panel hides the editor area. When a file, a diff or a page opens meanwhile,
  `workbench.panel.openFromMaximized` decides: `half` (default) shrinks the panel to half of the space, `restore` gives it
  the size it had before it was maximized, and `tab` moves the terminal into a tab of the editor area, with the new tab
  beside it.
- With several terminals the tab strip reorders by dragging a tab or with **Terminal: Move Terminal Left / Right**; see
  *Terminal tabs* above. The running indicator is a still dot.

## Agents

Claude Code, Codex and Antigravity CLI run in the terminal panel, in a terminal of their own among the others. The New Terminal
button's menu (`+ ⌄`) starts them: *New Claude Code Session* (and one row per CLI that is installed) opens a session of the
window's folder on the account shown next to it; *Resume Agent Session…* (also *Agents: Resume Session…*) lists that project's
sessions, pinned ones first, and continues the one you choose. An agent's terminal is named after the CLI and its account
(`Claude Code · Work`); one agent session runs per project at a time (choosing another brings the running one forward).

- **Accounts.** Each CLI has accounts of its own (*Personal*, *Work*, …); *Agent Account: …* in the same menu switches them, signs
  in and adds one, with each account's usage where the CLI reports it. *Agents: Choose Session History…*: private history keeps a
  conversation with its account; *Shared sessions* (Claude Code) keeps one history for all accounts.
- **Session actions.** *Agents: Session Actions…* picks a session, then: pin or unpin it, *Copy recent messages*, *Continue with
  <account>…* (copies the saved conversation to that account and resumes it there; private history only) and *Copy context and
  open <CLI>…* (another installed CLI; start a new session there and paste).
- **After a restart.** With `window.restoreSession` on, an agent's terminal runs in the terminal daemon like a shell (see
  *Terminals after a restart*): quit Codeyard, or let an update restart it, open the folder again within
  `terminal.persistentSessionTimeout` minutes, and the same agent is back in its terminal, still running, with what it printed
  meanwhile. It is the project's agent again, on the same account and conversation. Codeyard saves only which CLI, account,
  history and conversation the terminal runs, never its arguments or environment. Closing the window ends the agent, as it ends
  shells. An update's restart keeps agents (and shells) for at least an hour. If the agent's process is gone (the terminal daemon
  ended, or you came back later than that), Codeyard starts the CLI again on **the same conversation**, account and history, in
  the same place in the panel: Claude Code resumes its saved transcript, Codex and Antigravity a session they still list (if they cannot list their
  sessions, the saved one is resumed anyway; the other terminals do not wait for that).
  Nothing is typed into it and the panel stays as it was. It is started again only when its old process is proven gone: if the
  terminal daemon that ran it could not be asked (it answered and then failed, or another Codeyard window holds the session),
  the agent may still be running there, so it is not started a second time on the same conversation. When the conversation is
  not known (it never got an id, or its history was deleted), in that case, or when the CLI is missing, you get a new shell in
  its folder with the line *the conversation could not be resumed; started a new shell*; Codeyard never guesses a "last" conversation. Sign-in terminals are not kept.
  Codeyard 0.14.0 saved an agent's terminal as the CLI and its arguments: after the update from it, such a terminal (the CLI
  with the arguments the Agents panel gave it; a terminal profile of your own that runs the CLI is left as it is) comes back
  as the agent its arguments name (Claude Code's account and history from its settings; Codex's and Antigravity's account is
  the one the panel had chosen for the project), and when they name no conversation (a Codex agent that started a new one, a
  sign-in) it is a new shell with that line. The CLI is never started again bare, without its account.
- Local windows only; inherited API keys and tokens are cleared so the chosen account is the one that is used.

### Saved commands

Commands you start again and again (`claude`, `claude-t`, `codex --yolo`, an alias of your shell) are kept at the top of the New
Terminal menu: each opens a terminal named after it that types it into your shell, so aliases and functions work, and on an SSH
project it runs on the host. *Save a Command…* in that menu (or *Terminal: Save Command…*) adds one; *Terminal: Run Saved
Command…* lists them in the palette and *Terminal: Remove Saved Command…* takes one away. They live in `terminal.commands` in your
settings (up to 20).

### Projects

Every open project is listed at the right of the window: the title bar's right toggle (*Toggle Secondary Side Bar*, when no view
was moved there), *Cmd+Alt+B* or *Window ▸ Toggle Projects* opens and closes the list, in every window at once, and it stays as you
left it at the next start. Projects on this computer come first, then one group per SSH host; a group's header shows how many
projects it has (or a bell and how many wait for you) and folds the group with a click. Choose a project and the window shows it:
its files, Git, editors and its own terminals, as you left them, in the same place, with the same side bar view and sizes; whether
its panel is open or full size stays with each project. Nothing stops when you switch; the terminals of every project keep
running. The previous project's window steps back when the selected window takes the keyboard. During the switch, Codeyard
holds typed text for the selected terminal and sends it only if that same terminal gets focus. Changing your selection
discards the held text. Wait for the new terminal to take focus before pressing Enter or pasting.
A project opened from a window (its list's *+*, *Open Folder…*, the `codeyard` command, a recent project)
joins that window's list and takes the same place too.

Each window has a list of its own. *Shift+Cmd+N* (*New Window*), the Dock's *Open Folder in New Window…* and Remote Explorer's *Connect in New
Window* open a window that starts an empty list of its own, a little down and right of the window in front, which stays on
screen; the projects you open from it are its own. So two windows side by side never show each other's projects, Next and
Previous Project walk only their own list, and a change in one list never shows up in the other. A folder that is already open
in any window is shown where it is, never opened twice; a notice or banner about a project of another window brings that window
forward. The title bar's bell counts the projects of its own list that wait (a click goes there); the Dock's count is every
window's. Your groups, order, mutes and the list's width are the same everywhere, but a group whose open projects are all in
another window's list is not shown. A new project whose SSH connection fails, or whose folder picker you close before choosing
a folder, closes again and the project you came from is back.

- **Switch by number.** Press ⇧⌘1 through ⇧⌘9 to open the corresponding project in this window's list.
  Use ⌥⌘1 through ⌥⌘9 if macOS captures a combination for screenshots. On Windows and Linux, use
  Ctrl+Shift+1 through Ctrl+Shift+9. Ctrl+Shift+5 still splits a focused terminal on those platforms.
  Count projects from the top, including projects inside folded groups. Skip the group headers.
  The shortcuts also work with the list closed.
- **Choose a view.** Open *…* in the Projects header. *Detailed View* shows Git information under the name when
  available. *Compact View* keeps each project on one line. In *Icons Only*, click a project icon to switch
  or right-click for actions. The arrow in the header switches between icons
  and your previous view at the width you chose. Codeyard remembers the view across windows and restarts.
- **Identify projects.** A coloured line on the left connects an SSH host with its projects. Right-click the host and
  choose *Customize* to change its colour. The current project uses the theme's selection background.
  Projects uses the files in the root folder to pick an icon, for example Rust for `Cargo.toml` and TypeScript for
  `tsconfig.json`. A custom project icon takes precedence. In *Icons Only*, a project without an icon shows its initial.
- A row that needs a look has a short status pill inside its left edge and an icon in the same colour, so the colour is never
  the only sign. Idle rows can show a pin or a custom icon. The project you are in has its row highlighted and its name a little heavier. The
  signs: a bell (yellow) when a program waits for an answer (Claude Code and Codex ring when they wait), a gauge (yellow) when the
  agent's account hit its limit, a cross (red) when something failed out of sight, a plug (red) when the SSH connection was lost,
  a tick (green) when a long command or the agent session finished, a thin turning ring (blue) while something really happens (still with reduced motion): a command that printed in
  the last 5 seconds, or the Agents panel's agent when its screen changed in the last 5 seconds (for Claude Code on this
  computer, also when its conversation or one of its subagents' was written; other agents and SSH projects count only by
  their screen); a command that is only alive, such as `sleep` or a prompt waiting for input, is idle, a dashed circle (grey)
  while its SSH connection is being made. An idle project shows its project icon. The colours come from the theme. A waiting project is in bold.
  Rows keep their place: the projects are listed in the order their windows opened, and nothing in a row moves when the pointer
  comes over it or a row is dragged over it. On a narrow list the name keeps its room and what follows it is cut first.
- At the right of a row: the `×` that closes the project under the pointer; a crossed-out bell for a project whose calls are
  muted; for two projects of a group with the same name, their branch when the branches differ, else their parent folder.
- Screen readers can read project details from *More Actions…*, including the path, host, Git status and
  notification settings.
- When a project waits for you, a bell with the count appears in the title bar, list open or not; a click goes there. Out of
  sight, a change (it waits, hit a limit, failed or finished) gets a notice with *Open Project*, and on macOS a banner in
  Notification Center (a click opens the project). `terminal.systemNotifications` says when banners show: `whenInactive` (the
  default) only while Codeyard is in the background, `always` also while it is in front, for any project but the one you look at,
  `off` never. A banner says which project and what the program said when it sent a message (OSC 9 or OSC 777), never the
  terminal's text, since banners can show on the lock screen. Going to a project removes its banners from Notification Center.
  The Dock icon counts the projects that wait and bounces once when one more starts while Codeyard is in the background.
  `terminal.notificationSound` (off by default) gives banners a sound, or plays one when no banner shows.
- Going to a project that waits brings the terminal that asked to the front, in its panel, editor group or separate window.
- Groups of your own come above the host groups: *Projects: New Group…* makes one, *Projects: Move to Group…* puts the
  project in front in a group (or a new one, or back in its host's group with *Remove from Group*), *Projects: Rename
  Group…*, *Delete Group…* and *Move Group Up… / Down…* do the rest; *Projects: Move Project Up / Down* move the project in
  front among the ones next to it. A click on a group's header folds it, a double click renames it in place (Return keeps the
  name, Escape the old one) and leaves it folded or not as it was. A group may hold projects of several hosts; two of the same name there show their host. Deleting a
  group loses nothing: its projects go back to their host's group, and the notice's *Undo* (or *Projects: Undo Delete Group*)
  brings the group back. Saved groups that cannot be read (a hand edit gone wrong) are kept aside under
  `projects_folders_unreadable` in the state database before the first change writes new ones. A group remembers its projects when they are closed (they
  show again when they open, also an SSH project whose connection is lost or still being made); one with none open shows a
  dashed row. A folded group still shows the project you are in, and a pill in the colour of the project that needs
  you most. *Next Project* and *Previous Project* follow the list as it is shown, folded groups included. Groups, order and
  folded groups are kept for the next start.
- Drag a project to the top half of another row to place it before that project or to the bottom half to place
  it after. A line marks where it will land. The number shortcuts follow the new order immediately.
  Dropped on a group's header or its dashed row, it goes into that group
  (highlighted while you hover); dropped on its host's header, it leaves its group. A project never goes into another host's
  group: no line shows there and nothing moves. Drag a group of your own by its header onto another group to reorder the groups
  (a host group's header is not dragged; its menu's *Move Up / Down* moves it). A row is chosen when you release the click, so
  dragging one never switches projects. Two quick switches in a row end on the second project.
- Drag the list's left edge to make it wider or narrower (160 to 360 pixels); a double click on it sets the default width back.
  The width is the same in every project window and kept for the next start.
- *Projects: Notify When Waiting…* sets, for the project in front, whether its calls for you post a banner, the sound and the
  Dock bounce: *Default* (as `terminal.systemNotifications` says), *On* (whenever the project is out of sight) or *Off* (never;
  its colour in the list still shows, and the row shows a crossed-out bell).
- *Cmd+Alt+P* (*Go to Project…*) finds a project by name, the last one you were in first, so *Cmd+Alt+P Enter* goes back.
  *Cmd+`* / *Shift+Cmd+`* (or *Ctrl+Cmd+Down* / *Ctrl+Cmd+Up*, on Windows and Linux *Ctrl+Alt+Page Down* / *Ctrl+Alt+Page Up*, for keyboards where the backtick is a dead key, such as Turkish Q) go to the next and
  previous project, *Cmd+Alt+A* to the next one that waits for you (with none waiting it does nothing and says nothing); all of
  them work in the terminal too. In a project, *Shift+Cmd+]* and *Shift+Cmd+[* move between its terminals. The *Window* menu has
  the same commands.
- *Go to Project N* (`workbench.goToProjectAt`) shows the Nth project of the list, counted from 1 as the list shows them (groups
  first, folded ones included); past the last project it does nothing. It has no key by default (the number keys already go to editor
  tabs); bind the ones you want in `keybindings.jsonc` with the number in `args`:

  ```jsonc
  [
    { "key": "ctrl-alt-1", "command": "workbench.goToProjectAt", "args": { "index": 1 } },
    { "key": "ctrl-alt-2", "command": "workbench.goToProjectAt", "args": { "index": 2 } }
  ]
  ```

  Without `args` it goes to the first project; an `index` that is not a whole number is reported as a problem in the file and
  that entry is left out. The Keyboard Shortcuts page lists it, and removing such an entry there warns that
  its `args` go with it.
- **Find and organise projects.** Click the magnifier or press *Cmd+F* with the list focused. Search by name, path,
  host, group or branch and press Enter to switch. Right-click a project and choose *Pin to the top* to keep it above
  other projects in its group. Pins are shared with Recent Projects. Choose *Customize* to set the project icon, colour
  or *Project display name*. The name appears in the list and project search. It is saved separately for each host and
  folder path. Leave it blank and press Enter to restore the original name. The folder itself keeps its name.
- **Project terminal.** Right-click a local or connected SSH project and choose *New Terminal*. Codeyard switches
  to that project and opens a terminal in its folder, using its SSH connection for a remote project.
- **Open and reopen.** Drop one or more local folders from Finder onto Projects. Each folder opens as a project.
  With the list focused, *Shift+Cmd+T* reopens the most recently closed project in this list during this session.
  The same command is in the list's *…* menu.
- **Git.** Rest the pointer on a project to see its branch, how many files have changed, and how many commits it is behind (↓)
  and ahead (↑) of the upstream branch.
- The list's header has *New Group…* (list icon), *+* (*Open Folder on <host>…* while the project in front is on a connected
  SSH host, then *Open Folder…*, *Recent Projects ▸*, *Connect to SSH Host…*, *Clone Git Repository…*) and
  *…* (*Notifications ▸ Off / While Codeyard Is in the Background / Whenever a Project Is out of Sight*, which sets
  `terminal.systemNotifications`, *Reopen Last Projects*, *Fold All*, *Unfold All*). The `×` of a row (or *File ▸ Close Project*, *Shift+Cmd+W*)
  closes that project where it is (unsaved changes are backed up, or it comes forward to ask). While a command or an agent still
  runs in it, the project comes forward and asks first, since closing it ends them. Closing the project in front shows the next
  one in its place.
- **Another folder on the same server.** Click *+* beside the server name in Projects, or right-click the server name and
  choose *Open Folder on mess-d…* for a server named `mess-d`. Both options appear while a project in that group is connected,
  even when another server's project is in front. From a project on `mess-d`, you can also use the list's *+ ▸ Open Folder on
  mess-d…*, the project's context menu or *Remote: Open Folder on This SSH Host…*. The picker uses the existing connection
  and starts in the parent of the open folder. Later it remembers where you last browsed on that host. Type a few letters
  and press Enter to open the first match, or Tab to step into it. The folder opens as a separate project on the same host
  with its own terminal. The picker shows up to five recent folders under *Recent on mess-d* until you start typing.
  Press Enter to open the first one. Choosing a folder marked *open* takes you to its existing project.
- **Browse the server.** Click a directory in the path to go back to it. The up arrow opens the parent directory,
  the eye shows hidden folders, and the star pins the current directory above the results for that server. Click
  *New Folder…*, type a name and press Enter to create and enter a folder. When adding projects to an existing
  SSH project, choose *Select multiple folders*, check folders in the same directory and press Enter to open them.
- **Manage a server.** Green means connected, amber means connecting or partially connected, and red means the
  connection was lost. Hover over the host for details, including the latest round-trip time when available.
  Right-click the host to open a terminal, change the display name or colour, or close its projects. A wide list
  also has a terminal button beside *+*. Changing the display name keeps the SSH alias intact. Closing all projects
  asks for confirmation and includes that host's projects in custom groups in this list.
- **A folder you opened before.** *+ ▸ Recent Projects ▸* lists up to twelve recent folders that are not open in any window:
  this computer's first, then one group per SSH host (in the order of its newest folder, *box (not connected)* when no
  project is connected to it), pinned folders first in each group. Each row shows the folder's name and, dimmed, where it is.
  Picking one opens it as a project of its own in this list, connecting to its host first if needed; a folder that no longer
  exists asks whether to remove it from Recent. *All Recent Projects…* (*Ctrl+R*) opens the project switcher with every
  recent folder. When every recent folder is open, *Recent Projects* is dimmed. From the palette, *Projects: Switch
  Project… (Open Recent)* does the same.
- Right-click a row or a group header for its menu. A project's: *Switch to Project*, *New Terminal*, *Open Folder on <host>…* (an
  SSH project while connected), *Reveal in Finder*, *Copy
  Path*, *Move to Group ▸*, *Move Up / Down*, *Notify When Waiting ▸*, *Close Project*; it acts on that row's project, not
  the one in front. A group of your own: *Rename…*, *Move Up / Down*, *Fold*, *Delete Group*. A host group's: *Reconnect All on <host>* (while any of the
  projects in it lost its connection; a project in a group of your own reconnects from its own row), *Fold*, *Move Up / Down*.
  An entry that would do nothing is off: *Switch to Project* on the project you are in, *Move Up* at the top, *Move Down* at the
  bottom. A project whose connection was lost also has *Reconnect*, back to its own
  folder.
  Every entry is also a palette command (*Projects: Reveal Project in Finder*, *Copy Project Path*, *Close Project*, *Fold or
  Unfold Group…*, *Fold All Groups*, *Unfold All Groups*, *Move Host Group Up… / Down…*, *Notifications…* and the group
  commands above), and screen readers find each row's menu under its "More Actions…" button.
- From the keyboard: *Projects: Focus Project List* gives the list the keyboard, with a ring just outside the row or header
  under its cursor. The ring shows only once a key moved or used the cursor: a click, right click or drag in the list never
  shows it (a click moves the keyboard there, onto the header or row clicked, without a ring), and the next click hides it again. The row under the cursor shows its `×` as under the
  pointer. Type the first letters of a name to move the cursor there (letters typed within a second add up; the same letter
  again goes to the next name with it). *Up* / *Down* (*Home* / *End*) move the cursor over the headers and rows shown, *Enter*
  shows the project (on a header: folds it), *Left* / *Right* fold and unfold a group (*Left* on a row goes to its header),
  *F2* renames a group of your own in place, *Alt+Up* / *Alt+Down* move the row or group, and *Shift+F10* (or the Menu key) opens
  its menu. Each of these keys can be changed (`projectList.fold`, `projectList.unfold`, `projectList.rename`,
  `projectList.moveUp`, `projectList.moveDown`, and the `rows.*` commands of every list).
- When you quit, the projects that were open (one or several) come back by themselves at the next start while
  `window.restoreSession` is on (the default), whatever `window.startup` says, each with its terminals and on its own SSH host
  (the same folder on two hosts is two projects), each window's list as it was: the project you were in in front, the others
  hidden behind their list's window, as projects always are. An update restart does the same. With `window.restoreSession` off,
  *Reopen N Projects from Last Time* on the welcome screen (or *Projects: Reopen Last Projects*) brings them back.
- *Agents: Mark Account as Limited / Available* correct a wrong limit guess.
- On macOS a project in native full screen is only brought forward (a full-screen window has a Space of its own). On Windows and
  Linux the chosen project's window is brought to the front where it is.

## Port forwarding

While connected over SSH, the **Ports** tab in the bottom panel (*View: Ports*) lists what is listening on the server, in
the columns Port, Label, Forwarded Address, Running Process and Origin.

- **Automatic forwards.** Ports that start listening after you connect (a dev server on :5173, say) are forwarded on their
  own and announced in the status bar. Ports that were already open (databases, ssh) are only listed, with a Forward
  button. When the server stops listening, its automatic forward goes too; if it starts again (a dev server restarting),
  it is forwarded again without another announcement. Forwards you made yourself stay until you stop them.
  `"ports.autoForward": false` turns the automatic part off. A new port is forwarded once a second scan still finds it, so
  servers that live for a moment (test runners, language servers) cost nothing; at most 32 automatic forwards are held. If an
  automatic forward fails because of the connection (it refuses, it is gone), automatic forwarding rests for a minute and
  the failures of that moment are one notification, not one per port; the list says why.
- **Palette.** *Ports: Forward a Port…*, *Ports: Stop All Forwards*, *Ports: Retry Failed Forwards* (also ends the rest) and
  *Ports: Toggle Automatic Forwarding*.
- **Your own forwards.** Type a port number to forward it, or `3000:8080` to forward server port 3000 to local port 8080.
  If the port is busy on your computer, a free one is used.
- **Row actions.** Each row can open the address in the browser, copy it or stop the forward. Its menu sets a label,
  changes the local port, picks HTTP, HTTPS or TCP, or retries a forward that failed.
- **Addresses.** Forwards connect to the address the server port listens on (`127.0.0.1`, `::1` or another), so a service
  bound to only one of them is still reached.

Forwarded ports are saved per project: opening the project over SSH again forwards them again, with their labels and local
ports. After a dropped connection, forwards come back on the same local port. Forwarding rides on the existing ssh
connection (no extra processes) and is removed when you quit.

- `"ports.localBind": "all"` lets other machines on your network reach the forwarded ports. This setting is only read
  from your own settings; the default, `loopback`, keeps them on this computer.
- `ports.rules` gives ports or ranges a label, a protocol and what happens when they are found:

```jsonc
"ports.rules": { "3000": { "label": "web", "onForward": "openBrowser" }, "9000-9100": { "onForward": "ignore" } }
```

## Database Manager

Database Manager is an unfinished alpha preview. Workflows and engine support may change.

Open **Database Manager** from the left activity bar or the command palette, then
choose **Open local SQLite…**. Search the catalog to open a table or view in a
data tab. **Open database object…** (Cmd+Shift+O on macOS, Ctrl+Shift+O on
Windows and Linux) searches the active connection by object name, schema, or
kind. When the tree contains more than 1,000 tables and views, the picker
initially filters the first 1,000. Type part of a name and choose **Search entire
catalog** for up to 100 visible matches. A longer search narrows the results.
Enter an exact `schema.object` to open it directly, for example `main.orders`
in SQLite. Double-quote each identifier containing a dot or a space.
Choosing an already open object returns to its tab. Use the **Tables and views**
button to show or hide the catalog. Hover over a truncated table name to see its full name.
The workspace header shows the active connection and its current environment.
The left pane lists saved connections above the schema tree. Expand a schema
to browse its tables and views. In SQLite, click **main** to collapse or
expand the list. Searching the catalog expands it automatically.
Tables and SQL editors share the top tab strip. Middle-click a closable tab
to close it. The footer shows the preview row count, visible column count
and, for queries, elapsed time.
Use **Search rows…** to find literal text across the table’s searchable columns.
Search runs before pagination, combines with column filters, and applies to
table exports. Clear the search field and apply it to restore the full view.
Use **Columns…** to choose the columns shown in the current data tab.
Use **Inspect row** below a table or query result to see the selected record
as a form or as JSON. In a SQL result, click a row number or focus the grid and
press Shift+Space to inspect the current row. Select another row to update the
inspector while keeping the form or JSON view. In a table, row numbers and
Shift+Space still select rows for bulk actions. The inspector opens
on the right in a wide workspace and below the grid in a narrow one.
Choose **Copy JSON** to copy the record. JSON identifies values that are
only available as previews. In a table, choose **Follow foreign key…** to
open a related record in a read-only SQL tab when the required key values are
available in the loaded row.
Right-click a table's data grid or choose **Data actions…** to see the available operations.
On SQLite, PostgreSQL, MySQL and MariaDB, **Open as SQL…** builds a read-only
query from the chosen columns and the table’s current search, filters and sort order.
The SQL and preview open in a new tab. **Design table…** drafts `CREATE TABLE`
SQL for the connected database. Enter the table and column names, then choose
column types and key constraints to update the DDL preview.
**Schema ER diagram** lists tables in the active schema on SQLite, PostgreSQL,
MySQL and MariaDB. Search for a table and select a relationship to inspect the
other table’s columns and foreign keys. **Open table data** opens that table’s rows.
On PostgreSQL, MySQL and MariaDB, **Compare table schema…** compares the selected
table with its namesake in a schema on another saved connection for the same engine.
Choose the target connection and schema, then **Preview migration SQL** to inspect
supported changes for that table.
**Analyze results…** groups loaded rows by a column and charts each group’s
count. It starts with the column that has the fewest distinct values among
columns with repeated values, 2 to 24 groups and no clipped cells. If none
qualify, it starts with the first column. Choose another column under **Group by**
to change the chart. You can also compare loaded table, view and SQL results
with the same columns in the same order. **Compare results…** lists the other
results in the current SQL editor first, followed by the active previews in
other documents. Comparing two runs leaves the draft and selected result intact.
The comparison shows up to 24 distinct rows whose counts differ, with one
count column per result. The summary includes all loaded rows with complete
values and reports how many rows were skipped because of clipped values.
Columns outside the loaded previews are excluded.
**SQL notebook** keeps Markdown notes and read-only SQL cells together. Run
one statement per SQL cell against the active connection. **Save notebook as…**
saves the cell text in a Codeyard `.sqlbook` file. Reopening a notebook restores
its cells, and each query can be run again when connected.
In data tabs, a pencil marks a staged update and a minus marks a pending row
deletion. **Review changes** shows the batch before you apply it. In a SQLite
data tab, you can visit **Structure** and another SQL tab, then return to review
the same pending edits.
Tab and Shift+Tab move between controls. Enter or Space activates the focused
toolbar button. Use **New SQL tab** to keep independent drafts and results. Use
**Run statement** or Cmd+Enter on macOS and Ctrl+Enter on Windows and Linux to
run the read-only statement at the cursor. With an explicit selection, the
button changes to **Run selection** and the same shortcut runs that selection.
Select a single statement if Codeyard cannot determine its boundaries.
On SQLite and PostgreSQL, **Check SQL** prepares the selected statement or the
statement at the cursor without running it. The editor keeps your draft, result
grid and query history. Use Tab to reach **Check SQL** and Enter or Space to
activate it. If the engine identifies an error position, **Go to issue** moves
the caret to its line and column. **Dismiss** returns focus to the editor.
SQLite checks a single read-only statement that returns columns. PostgreSQL
checks a single read-only SELECT or WITH statement. For named parameters such
as `{{customer}}`, the check does not request values. If PostgreSQL cannot
infer a parameter's type, add a cast such as `{{customer}}::integer`.
**Explain query** opens an expandable operator outline when the database
returns a supported plan. Use Up and Down to select a step, and Left and Right
to collapse or expand its branch. The selected step shows the estimates the
database supplied. Choose **Raw plan** to see the original response, then
**Visual plan** to return to the outline.
Each SQL editor keeps up to eight successful query previews in memory.
After a second run, choose a **Result** tab below the editor to revisit a
preview without running the query or replacing your draft. Hover over a tab
to see the start of its SQL. With the tabs focused, use Left and Right to
move between results or Home and End to reach the first or last one.
Use the close button or Delete to remove the current result while several
are open. Middle-click any result tab to close it without selecting it first.
The remaining tabs keep their original numbers. A ninth result drops the oldest preview.

Choose **Run script** to execute up to eight read-only statements from the
entire draft on SQLite, PostgreSQL, MySQL or MariaDB. Codeyard validates every
statement before execution. A successful script replaces the result tabs
with one tab per statement. Running a single statement starts a new group
after a script. Export uses the statement for the displayed result.
An invalid statement, execution error or cancellation preserves the previous
successful result and leaves the draft in place.
A successful query with zero rows keeps the column headers and export action
and shows **The query returned no rows.** Server permissions and SQL syntax
errors have their own messages. A script can identify which statement the
server rejected.
Use **Cancel query** beside the run button while a read is running. You can return to an already loaded
tab during the read. Codeyard keeps the draft and previous result after
cancellation. For eligible MySQL and MariaDB reads, the driver also applies a
server-side time limit and preserves any tighter session limit. MySQL optimizer
hints can override the session time limit.
Drag the divider to resize the SQL editor and results, or focus it and use the
arrow keys. Each server SQL tab keeps its preferred editor height.
In a table or SQL result, drag a column header's right edge to resize the column.
With the edge focused, use Left or Right, hold Shift for larger steps, or press
Home to restore the default width. Double-clicking the edge also restores the
default width. Widths belong to the open tab and its displayed columns.
Use **Pin first column** above the grid to keep identifying values visible while
scrolling sideways. The pin follows the open table or SQL result. If the first
column leaves too little room for other columns, Codeyard keeps the preference
and applies it when the grid has room again.
Numbers are right-aligned so their digits line up, and NULL is shown as a dim
italic *NULL* so it cannot be mistaken for the text "NULL". After a query, the
row count below the grid also shows how long the query took, for example
**3 rows · 12 ms**.

### Database Manager keyboard shortcuts

These shortcuts work while the Database Manager has the keyboard. A shortcut
that has nothing to act on (no data tab, nothing running) is passed on, so
Cmd+Shift+F still opens *Find in Files* outside a data tab, and Escape still
clears a row selection when no query runs.

| | macOS | Linux / Windows |
| --- | --- | --- |
| Run the statement at the cursor, or the selection | ⌘Enter | Ctrl+Enter |
| Cancel the running query or server task | Esc or ⌘. | Esc or Ctrl+. |
| Refresh the data tab (keeps search, filters and sort) | ⌘R | Ctrl+R |
| Refresh the schema | ⌘⇧R | Ctrl+Shift+R |
| Search rows in the data tab | ⌘F | Ctrl+F |
| Add a filter to the data tab | ⌘⇧F | Ctrl+Shift+F |
| Copy the selected rows as TSV (the cell without a row selection) | ⌘C | Ctrl+C |
| Open a database object | ⌘⇧O | Ctrl+Shift+O |

Escape cancels a running query even from the SQL editor, unless a picker or the
suggestion list is open; Escape then closes that first. On Linux and Windows,
Ctrl+R in a data tab refreshes it instead of opening *Switch Project*. The
palette also has **Database: Clear Filters** and **Database: Copy Selected Rows
As…**, which copies the selected rows (or the row of the selected cell) as TSV,
TSV with headers, CSV, JSON, a Markdown table or SQL `INSERT` statements. JSON
and SQL need complete values: if a selected value is only partly loaded, nothing
is copied and the status says to use CSV or TSV, where a clipped value ends with
"…". In TSV and CSV, text that starts with `=`, `+`, `-` or `@` gets a leading
`'` so a spreadsheet does not run it as a formula. Each search and filter chip above the grid has a **×** that removes it, and
**Clear all filters** appears when more than one filter is set.

The SQL editor suggests tables and columns from the active file or connection. Suggestions
appear as you type. Press Ctrl+Space to show them on demand, use Up or Down to change the
selection, and press Tab or Enter to insert it. Assistive technology can read the **SQL suggestions**
list and activate a specific option. For a predicate such as `WHERE price = NULL`,
place the caret on the operator or `NULL` and press Ctrl+Space to choose **Use IS
NULL to test for a missing value**. Undo restores the original predicate.
Escape or leaving the editor dismisses the list. Choose
**Refresh schema** after modifying the database from another client to update the
catalog and SQL suggestions while keeping the current SQL drafts. Use
**Settings → Modules → Database Manager** to enable or disable the module.

Choose **Database connections…** and select PostgreSQL, MySQL / MariaDB, or
SQL Server.
Server connections use the companion database driver and require macOS 13 or
later on Apple Silicon. Local SQLite opens directly in Codeyard. Enter
`user@host:port database`, choose the TLS trust source, then enter the password
in the masked field. Pasting a URL such as `postgres://user:secret@host:5432/db`
(also `mysql://`, `mariadb://`, `sqlserver://`) into **Host** fills the engine,
host, port, database and user, and moves the password to the masked password;
query parameters such as `sslmode` are ignored, so set TLS in **Security**.
Use brackets around IPv6 addresses. The default port is
5432 for PostgreSQL, 3306 for MySQL and MariaDB, and 1433 for SQL Server. Codeyard verifies the server
certificate and hostname against the system trust store or a public PEM CA
bundle of up to 32 KiB. The default query action uses a read-only connection.
The connected workspace shows the direct or SSH route and whether TLS used
the system trust store or a custom CA. Hover over the connection name to
read the full route if the window is narrow.
In PostgreSQL, MySQL or MariaDB, open **Database connections… → Session activity…**
to see other sessions for your login in the current database. PostgreSQL also shows
**Blocking sessions** beside a lock wait. These IDs belong to visible clients
with the same login and database. A wait can have an empty blocker field when its
holder falls outside that scope. **Refresh** requests a new snapshot. **Plan a
query from my history…** opens the selected local query’s estimated plan in a new SQL tab.

Connection feedback distinguishes rejected credentials, denied database access,
TLS verification problems and an unreachable server when the driver can
identify the cause. If a saved connection's credentials are rejected, Codeyard
opens the password prompt again. A password entered there stays in memory for
that session. For a saved PostgreSQL, MySQL, or MariaDB connection that uses
password authentication alone, reconnect after changing the password on the
server. Open **Database connections… → Update saved password…** to verify and
save it in the system credential store. Choose **Keep for this
session** to leave the stored password unchanged. Saving the replacement
keeps the same profile and uses the updated credential for the next scheduled
backup.

For a saved direct connection that uses a password, disconnect and choose
**Database connections… → Update saved TLS trust…**. Select the profile and
choose a PEM CA certificate. SQL Server and PostgreSQL on macOS and Linux can
also switch to the system trust store. Codeyard verifies the new trust source
with the password in the system credential store before saving. The profile
keeps its saved SQL, environment, and scheduled recovery jobs. Future scheduled
backups use the verified trust source on the same endpoint.
If a scheduled backup becomes due during a saved password or TLS update, it
stays due and retries with the current saved credentials.
If the profile changes while its password prompt is open, choose the saved
connection again to use the current connection settings.

The SQL Server preview supports direct TLS with a SQL login. Choose the system
trust store or the server's PEM CA certificate. If a new connection fails TLS
verification, the security picker reopens with the same connection details. If
SQL Server rejects the login, the password field reopens blank and keeps the
selected trust source. You can save the connection,
search tables and views, and read data with filters, sorts, and paging.
Open **Structure** to see column types,
nullability, primary keys, defaults, and computed columns. SQL Server
permissions determine which indexes, foreign keys, and view definitions are visible.

On a SQL Server table, open **Structure → ER diagram** to see direct foreign
keys that point to or from the table, including each column pair of a composite
key. The diagram follows catalog visibility and both tables' column permissions.
Codeyard marks the diagram when it cannot verify full relationship visibility.

Open **Structure → Compare columns…** to compare two tables in the same SQL
Server connection. The comparison checks column order, types, nullability,
primary key positions, identity and generated flags, and expressions. Codeyard
refreshes the column metadata for both tables and requires a complete column
list from each.

On SQL Server 2022 and later, a saved Development or Staging profile can edit
signed integer, bounded `nvarchar(n)`, `decimal(p,s)`, and `numeric(p,s)` cells
if a protected device policy classifies the endpoint and allows writes.
On an eligible table, choose **Edit data**, **Edit cell…**, and **Stage value**.
You can stage up to eight cells in the same row, then choose **Review changes**.
Check every before and after value, then choose **Apply changes** to write the reviewed edits.
The database applies all approved cells in one update.
The table needs one signed integer primary key and a `rowversion` column.
Text edits preserve Unicode and trailing spaces. An empty text value saves an
empty string. Each text value must
fit both the column's UTF-16 code unit limit and a 4,096-byte UTF-8 limit.
Decimals support up to 38 digits of precision. Enter ASCII digits, an optional
minus sign, and exactly the column's number of fractional digits. For example,
a scale of 2 requires `10.00`. Codeyard rejects values that would need rounding.
Choose NULL for a nullable text or decimal column.
The driver checks the original values and row version again before writing.
If the review is stale, discard the staged edit and reload
the table. When the outcome is unknown, reload and compare the row before clearing
the review. SQL tabs continue to run read-only queries.

In a SQL Server **SQL** tab, run one SELECT from a schema-qualified base table.
Completion inserts bracketed table and column names. Use a column list or
`*`, optional `WHERE` filters, and optional `ORDER BY`. Combine filters with
`AND` or `OR`. `AND` takes precedence over `OR`. Use parentheses to evaluate a
group together, for example `WHERE ([status] = N'open' OR [status] IS NULL) AND [id] > 10`.
Use up to five conditions and eight levels of nested parentheses.
Choose **Cancel query** while a query is running. The last completed result
stays visible and you can run another query when cancellation finishes.
Use **Explain query** or **Explain selection** to see SQL Server's estimated
plan for a supported SELECT. Codeyard asks for any named parameters before
requesting the plan. Child operators are indented beneath their parent. Each row
can be selected to see its estimated row count and subtree cost. The database account needs SELECT permission and
the database-level SHOWPLAN permission. The estimate does not execute the
SELECT or produce data rows. [SQL Server estimated plans](https://learn.microsoft.com/en-us/sql/t-sql/statements/set-showplan-xml-transact-sql)

Use `AS` to give the table an alias. The alias can qualify columns in the
column list, filters, and sort order. It also works with `alias.*`.
Filters support equality, `<>` or `!=`, and `IS NULL` or `IS NOT NULL`.
Ordered comparisons (`<`, `<=`, `>`, `>=`) support integer values on
`SMALLINT`, `INT`, and `BIGINT` columns, exact values on `DECIMAL` and `NUMERIC`
columns, and temporal values on `DATE` and `DATETIME2` columns.
For temporal equality, inequality, and ordered comparisons,
use `YYYY-MM-DD` for `DATE` and `YYYY-MM-DDTHH:MM:SS` for `DATETIME2`. You can append
a decimal point and one to seven fractional digits to a `DATETIME2` value.
Supply these values as single-quoted literals or **Text** parameters without
time-zone offsets. Preview, CSV, and JSON Lines use the same comparison rules.

Use `BETWEEN` for an inclusive range and `NOT BETWEEN` for values outside
the range on these integer, decimal, and temporal columns. Each bound may be a literal,
a matching named parameter, or SQL `NULL`. SQL Server evaluates NULL bounds
with three-valued logic. Preview and both export formats keep those semantics.
For example, `WHERE [ordered_on] BETWEEN {{start_date}} AND {{end_date}}`
accepts two **Text** parameters for a `DATE` column. [SQL Server range semantics](https://learn.microsoft.com/en-us/sql/t-sql/language-elements/between-transact-sql)

For `DECIMAL` and `NUMERIC`, write a fixed-point literal such as `12.34`
or enter the same digits as a **Text** parameter. These values work in equality,
ordered comparisons, ranges, and membership lists. Use a period for the fractional
separator. Codeyard rejects values with more whole or fractional digits than the
column allows. A value with fewer fractional digits keeps its exact value.
[SQL Server precision and scale](https://learn.microsoft.com/en-us/sql/t-sql/data-types/decimal-and-numeric-transact-sql)

For a `UNIQUEIDENTIFIER` column, use equality, inequality, `IN`, or `NOT IN`
with a quoted literal or a **Text** parameter. Enter the complete hyphenated
GUID, for example `6F9619FF-8B86-D011-B42D-00C04FC964FF`. Codeyard accepts either
letter case and rejects extra characters before SQL Server can truncate the
value. [SQL Server UNIQUEIDENTIFIER](https://learn.microsoft.com/en-us/sql/t-sql/data-types/uniqueidentifier-transact-sql)

Use `IN` or `NOT IN` with a parenthesized list of 1 to 16 values. List entries
can be quoted text, signed integer or fixed-point literals, named parameters, or `NULL`.
Use values that support equality on the selected column. For example,
`WHERE [status] IN (N'open', {{state}})` and `WHERE [id] NOT IN (3, 4)`.
List entries are scalar values, so subqueries and expressions are outside
the supported scope.

With a NULL column, both predicates evaluate to unknown. With a NULL in the
list, a matching value makes `IN` true and `NOT IN` false. With no match, both
evaluate to unknown. A bound SQL NULL behaves like a literal `NULL`.
The `WHERE` clause keeps a row only when its whole condition is true, so
`WHERE [id] NOT IN (3, NULL)` returns no rows. Preview, CSV, and JSON Lines use
the same rules.

Use `LIKE` or `NOT LIKE` on
`CHAR`, `VARCHAR`, `NCHAR`, and `NVARCHAR` columns. Patterns support
`%`, `_`, and SQL Server bracket syntax. For example,
`WHERE [label] LIKE N'100[%][_]%'` treats the first percent sign and the
underscore as literal characters. SQL Server uses the column's collation
when matching patterns. Codeyard accepts a pattern of up to 4,096 UTF-8 bytes
and 4,000 UTF-16 code units. [SQL Server LIKE syntax](https://learn.microsoft.com/en-us/sql/t-sql/language-elements/like-transact-sql)

Add `TOP (n)` or `TOP n` after
`SELECT` to return up to `n` rows. Use a whole number from 0 to 100,000.
The result grid shows up to 200 rows. Query exports honor `TOP` up to the
export limits below. Use `ORDER BY` on a unique column when the same rows
must be selected each time.
For example, `SELECT TOP (10) e.[id], e.[label] FROM [dbo].[events] AS e WHERE e.[label] IS NOT NULL ORDER BY e.[id];`.

Add `OFFSET` after `ORDER BY` to skip rows in a table query or groups in a
grouped count. An optional `FETCH NEXT` limits the page size. Preview, CSV,
and JSON Lines apply the same offset and requested size within their row limits.
Use a whole number from 0 to 100,000 for `OFFSET` and from 1 to 100,000 for
`FETCH`. Both accept Codeyard **Integer**
parameters. For repeatable pages across runs and exports, keep the data
unchanged and sort by a unique key. Use `TOP` and `OFFSET` in separate
queries. [SQL Server ordering and pagination](https://learn.microsoft.com/en-us/sql/t-sql/queries/select-order-by-clause-transact-sql)

Start typing a pagination keyword after a complete sort, or press **Ctrl+Space**
to see the next keyword. **Tab** accepts the highlighted suggestion.

```sql
SELECT [id], [label] FROM [dbo].[events]
ORDER BY [id] OFFSET {{skip}} ROWS FETCH NEXT {{page_size}} ROWS ONLY;
```

To count rows across the whole filtered table, select up to 16 `COUNT` or
`COUNT_BIG` expressions. Keep the select list aggregate-only. `COUNT(*)`
counts every row selected by `WHERE`, and `COUNT(column)` counts rows where
that column has a value. `COUNT_BIG` follows the same rules and returns a
SQL Server `bigint`, while `COUNT` returns an `int`.
For example, `SELECT COUNT(*) AS total, COUNT_BIG(e.[label]) AS labeled FROM [dbo].[events] AS e WHERE e.[id] > 10;`.
`COUNT(DISTINCT column)` and `COUNT_BIG(DISTINCT column)` count different
non-NULL values using SQL Server's comparison rules, including collation for
text. Use one readable, comparable column per expression. XML, `sql_variant`,
and the legacy `text`, `ntext`, and `image` types are excluded.
Use `AS` to name output columns. The default names are `count` and
`count_big`, and every output name must be distinct.

The global count result has one row, with zero counts when no rows match.
`TOP 0` returns no rows. Global counts omit `GROUP BY` and `ORDER BY`.
Statement-level `SELECT DISTINCT` is unsupported. Preview, CSV, and JSON Lines
use the same counts and output column names.

To count by group, put one to three distinct key columns before the count
expressions and list the same keys in `GROUP BY`. Use the original column
names for the keys. Distinct count expressions also work within each group.
For example,
`SELECT TOP (5) e.[status], COUNT_BIG(*) AS total FROM [dbo].[events] AS e WHERE e.[id] > 10 GROUP BY e.[status] ORDER BY total DESC;`.
Sort by an unqualified output key name or count alias. Codeyard sorts by any
remaining keys in ascending select-list order to break ties. Without
`ORDER BY`, it sorts by all keys in that order. `TOP` limits the number of
groups returned. Rows that share the same key values, including NULLs,
form one group. If no rows match, there are no groups.

Preview, CSV, and JSON Lines use the same grouping, counts, and ordering.
The preview may shorten long key values. Exports retain full values within
the export limits. Codeyard’s grouped count syntax excludes `HAVING`,
`ROLLUP`, `CUBE`, and `GROUPING SETS`.

Use `{{name}}` for a value on the right side of a WHERE comparison or
pattern match, or for an entry in an `IN` or `NOT IN` list.
For example, `WHERE [id] >= {{minimum}} AND [label] LIKE {{pattern}}`.
**Run statement** opens the parameter form. Select a type that matches the
column and comparison. Use **Integer** for integer ranges, **Boolean** for
`BIT` equality, **Real number** for `REAL` or `FLOAT` equality, and **Text**
for patterns and temporal values. A bound SQL NULL matches no rows in equality, inequality,
`LIKE`, or `NOT LIKE` conditions. Use `IS NULL` to find missing values.
Use up to 24 distinct parameter names per statement. Repeated names use the
same value, and query exports ask for fresh values before opening the
destination picker.

Export an ordinary local SQL Server table from **Data actions…**, or export
the last successful supported SELECT from its result grid. CSV and JSON Lines
use the current table filter and sort settings, or rerun the successful statement
behind the query result. Exports include all matching rows up to 100,000 rows
and 128 MiB. A value over 512 KiB or a raw row over 2 MiB stops the export
before a file is published. CSV encodes binary values as `\B` followed by
hexadecimal bytes. JSON Lines uses a `$binary` base64 value.
Choose **Cancel export** to stop a running export. Codeyard publishes a new
file only after the stream completes and protects filenames that already exist.

For a direct connection that requires a TLS client certificate, choose **Use a
TLS client certificate…**. Select the server trust source, then the client
certificate and its unencrypted PEM private key. Enter the database password
when the server also requires one. The connection opens in read-only mode.
**Save connection** stores the password, certificate and private key in the
system credential store. The saved profile uses the same identity when reopened.
On macOS and Windows, opening Database Manager or **Database connections…**
retries credential cleanup after an interrupted save or removal. Saved profiles
keep their credentials. If the credential store is temporarily unavailable, open
**Database connections…** again after restoring access.

Administrators can validate a direct TLS connection with a client certificate
before enrolling a profile. Run `codeyard --check-database-client-connection --validate-stdin`
and supply one UTF-8 JSON document on standard input. Use `version` set to 1,
`engine` set to `postgres` or `mysql` (including MariaDB), and `address` in
`user@host:port database` form. Supply `password`, which may be empty, plus
`client_certificate_pem` and `client_private_key_pem`. Supply
`ca_certificate_pem` for a custom server CA, or omit it for system trust.
Pipe the document from your credential provider so the key and password stay
out of command-line arguments. The command checks the server identity, client
certificate presentation, and a read-only database transaction without
creating a saved connection. It returns a versioned JSON status and exits
with 0 on `verified`, 1 on failure, or 2 for invalid command arguments.

For a database behind a bastion, choose **SSH bastion…** in **Database
connection security**. Pick a host from your OpenSSH configuration or
enter its alias. Then choose the database TLS trust source and enter the
database password. Use the database hostname reachable from the bastion.
Codeyard verifies the database certificate against that hostname.

The bastion uses the system OpenSSH client with a known host key and
public-key authentication through the configured identity or SSH agent.
A missing or changed host key stops the connection. This route uses one
SSH bastion. Saved connections keep the alias with the database profile
and use the system credential store for the database password.

Expand schemas in the catalog to browse their tables and views. Search by table,
view or schema name across both open and collapsed groups. Exact object names
appear above partial matches, and Enter opens the first match. Each table and view opens a
data tab. Returning to that tab restores its page, filters, sort order and
structure. Choose **New SQL tab** for an independent draft and result. You can
keep up to 16 data tabs and 8 SQL tabs per connection. At 8 SQL tabs the **New SQL tab**
button is dimmed and its tooltip says to close one first.

Drag the sidebar's right edge to change its width. Drag the divider below
the connections list to make more room for connections or tables. Double-click
either divider to reset it. You can also focus a divider with Tab and use the
arrow keys, Home or End. In a narrow workspace the catalog takes the place
of the document until you choose a table or close the catalog. Use the arrow
keys in the list to reach more objects.

When you switch SQLite files or leave a saved server connection, Codeyard keeps
nonblank SQL drafts in memory for that file or saved profile and endpoint.
Reopening it restores the draft tabs and the selected SQL tab. Codeyard opens fresh
editors on return and runs SQL only when you choose to run it. The workspace keeps
up to eight parked SQLite files and eight parked server profiles, with an 8 MiB
text budget for each group. New drafts can displace older parked drafts at those
limits. Use **Saved queries…** to keep SQL across Codeyard sessions.

Data pages show up to 100 rows in SQLite and 50 rows on server connections,
with up to 32 columns. In both, **Filter…** supports up to five literal case-insensitive contains
conditions. Rows must match all of them. **Sort…** supports up to five columns
in priority order. Open either menu again to add, edit, or remove a condition.
SQLite uses its built-in case folding, which ignores case for ASCII letters.
Select a column header to make it the primary sort. With the column already
primary, select its header to reverse an ascending sort or remove a descending
sort. Filtering and sorting return to the first page. **Refresh data** reloads
the current settings.
The catalog shows up to 1,000 relations.
Open **Structure** for column types, defaults, constraints and index expressions.
Use **Copy definition** to copy the complete SQL body of a view when available.
**Compare structure…** shows inspected metadata differences from the selected
relation to another relation of the same kind on the connection, with source
and target shown side by side. Refresh a structure after external changes.
The comparison requires complete metadata from both relations within the
inspection limits. MySQL and MariaDB view definitions require `SHOW VIEW`.
From **Structure**, open **ER diagram** to see the selected table's incoming
and outgoing foreign keys. Arrows point to the referenced table. Composite
keys show their column pairs in order. The diagram uses the relationships
visible to the current connection and flags partial metadata when detected.
Choose **Back to structure** to return to the table definition.

Choose **Compare schemas…** in the catalog to compare the active connection
with a saved connection for the same database engine. When a comparable table
is active, **Compare…** offers both schema and table data comparisons. Select the source and
target schemas explicitly. The report shows the profile and environment on
each side, matches objects by exact name, and compares visible columns, keys,
indexes and available definitions. A restricted account can make an object or
detail unverified. Codeyard labels those gaps separately from confirmed
differences. The report reads both selected schemas without switching the
active connection. Choose **Close schema comparison** to return to the current tab.
Each snapshot is limited to 1,000 visible objects. MySQL and MariaDB can
reflect concurrent DDL during collection. Explicit database qualifiers in
view definitions can appear as definition differences across mapped schemas.

In the report, choose **Preview migration SQL** to prepare statements that
bring the target toward the source. Under **Tables to include**, choose which
tables to include in the SQL preview and review. Codeyard verifies that supported columns
can be appended to an existing standalone table while its existing columns
and other relevant definitions match. PostgreSQL `NUMERIC` and
`TIMESTAMP` with or without a time zone retain their declared precision. MySQL
and MariaDB retain the precision of supported `DECIMAL`, `DATETIME` and
`TIMESTAMP` columns. Numeric types also retain their scale.

A new `NOT NULL` column with a supported signed integer type can have a
verified, in-range constant integer default. Existing rows receive that value
in the new column. Future inserts may omit the column to use the same default.
Expressions, unsigned types, and unverified definitions remain under **Manual
review**. PostgreSQL 18 requires the standard implicit `NOT NULL` constraint
name for this preview. [PostgreSQL adding a column](https://www.postgresql.org/docs/17/ddl-alter.html#DDL-ALTER-ADDING-A-COLUMN) · [MySQL defaults](https://dev.mysql.com/doc/refman/8.4/en/data-type-defaults.html) · [MariaDB column defaults](https://mariadb.com/docs/server/reference/sql-statements/data-definition/create/create-table)

PostgreSQL, MySQL
and MariaDB can create missing, supported nonunique B-tree indexes on an
otherwise matching table. Codeyard verifies their column order and checks
for names already in use in the target PostgreSQL schema or MySQL/MariaDB table.
Automatic index planning for MySQL and MariaDB covers ASCII index names.
The preview shows remaining changes under **Manual review**. **Copy migration SQL**
copies the reviewed script for the selected target.

For a PostgreSQL comparison between saved profiles, choose **Review changes…**
to verify a plan of up to 50 supported column additions. The review shows the
target profile, endpoint, environment and schema along with the exact SQL.
Choose **Apply schema changes** to execute that plan on an eligible Development
or Staging target. The driver locks the named target tables, rechecks the
reviewed metadata, and applies the changes in one transaction. The review keeps
separate manual items visible. A change to a reviewed table, a revoked write
policy, or enabled DDL event triggers on the target can block the action.
After applying, use **Compare again** to inspect the target. Use the same
read-only comparison to reconcile an unconfirmed commit. [PostgreSQL table locks](https://www.postgresql.org/docs/17/explicit-locking.html)

On direct connections to supported MySQL 8.4 and MariaDB 11.8 servers,
**Review changes…** can prepare up to 50 nullable signed `INT` column additions
across up to eight existing InnoDB tables. Columns are appended in source order
within each table. Use saved source and target profiles on the same server family
and an authorized Development or Staging target. The review shows the qualified
target and one exact `ALTER TABLE` with `ALGORITHM=INSTANT` per table. The driver
verifies each table under a write lock before sending its statement. The target
account needs table inspection, locking and alteration privileges, including
the `PROCESS` privilege for the InnoDB table identity. The compared profiles
need schema-wide `SELECT` and `TRIGGER` visibility on the inspected tables.

Each statement commits independently. The plan stops at the first rejected,
cancelled, or unconfirmed step. The result shows which tables were applied,
where processing stopped, and which tables were never attempted. The most
recent run for this destination is recorded locally as each step starts and
finishes. After reopening Codeyard, comparing the same destination shows that
run. An interrupted step can appear as an unconfirmed commit. Use **Compare
again** to inspect the current target before reviewing a new plan. Any further
write requires a new approval. [MySQL ALTER TABLE](https://dev.mysql.com/doc/refman/8.4/en/alter-table.html) · [MariaDB INSTANT operations](https://mariadb.com/docs/server/server-usage/storage-engines/innodb/innodb-online-ddl/innodb-online-ddl-operations-with-the-instant-alter-algorithm)

PostgreSQL scripts wrap the changes in one transaction. Index creation blocks
writes on the affected tables until the transaction ends. MySQL and MariaDB
group index additions for each InnoDB table into one `ALTER TABLE`. Separate
statements can commit independently. [PostgreSQL CREATE INDEX](https://www.postgresql.org/docs/17/sql-createindex.html) · [MySQL atomic DDL](https://dev.mysql.com/doc/refman/8.4/en/atomic-ddl.html) · [MariaDB ALTER TABLE](https://mariadb.com/docs/server/reference/sql-statements/data-definition/alter/alter-table)

Choose **Data actions… → Compare data…** in the Data tab to compare its table with a table
on another saved connection for the same engine. Each table needs the same
declared primary key in the same key order, and matching column names and
types. Other columns can appear in a different order. The comparison reads
the visible rows independently on each connection, across all table pages
and regardless of Data tab filters.

Filter the report by rows present only in the source, only in the target,
or changed on both sides. Select a row to review its key and cell differences.
For a selected row transfer, the review shows the parameterized SQL the driver
will use. Codeyard reads the selected rows again when preparing that review.
For a snapshot comparison, counts cover all visible rows. The detail preview can shorten
values and omit rows or cells. Codeyard compares the full supported values,
including SQL NULL, empty text, decimals, and binary data. **Back to table**
returns to the same table and filters.

This read-only comparison supports ordinary PostgreSQL tables without active
row security and MySQL or MariaDB tables using InnoDB. Each snapshot allows
up to 10,000 rows, 128 columns, and 1 MiB per value, with additional total
size and time limits. When a snapshot exceeds its budget, Codeyard tries a
paged comparison if every primary-key part uses a supported type.
PostgreSQL supports `SMALLINT`, `INTEGER`, `BIGINT`, and `UUID` key parts
using its built-in ascending B-tree primary-key ordering. MySQL and
MariaDB also support unsigned `TINYINT`, `SMALLINT`, `MEDIUMINT`, `INT`, and
`BIGINT` key parts. Codeyard preserves the full `BIGINT UNSIGNED` range through
`18446744073709551615` and displays these values as exact decimal text. Paged
comparisons require primary-key columns without `ZEROFILL`. The comparison reports
counts and a sample of primary keys. Each side stops
at its initial highest key. A page uses a separate read transaction and
holds up to 1,024 rows. If a wide page reaches the byte limit or takes
too long, the scan switches to smaller pages for that table. Concurrent changes within the
captured range can affect the result. A changed column
layout stops the scan. Cancel uses the same operation control as snapshot
comparison.

When both connections are saved and the target is **Development** or
**Staging**, highlight a source-only or changed row and choose **Select row
for transfer**. Press Space in the row list to toggle the same selection.
Select up to 50 rows per batch. **Review selected rows** shows the two table
scopes, the selected primary keys, and the planned operations. In a narrow
comparison it appears in the title bar beside **Back to table**. In a paged
comparison, verified table layouts enable inserts and updates. Codeyard looks
up the selected keys directly and verifies their current values before applying
the reviewed group. In a snapshot comparison, Codeyard checks the target's
eligibility for deletion before offering **Select target row to delete**.
When that check fails, the report explains that target-only rows will be
kept. Eligible rows can be selected for deletion. The review lists the full
key and the final action shows how many target rows it will delete.

**Apply selected rows** rechecks the saved profiles, table layouts, and full
selected row values. It writes to the target in a single transaction. A
changed row or a new target row with the selected key stops the batch.
If the target cannot confirm the commit, use **Compare again** to inspect
the current data. Codeyard only reads the two tables when comparing again.

For transfers from a paged comparison, Codeyard saves a private recovery record
before writing. It contains digests of the scope, keys, expected revisions, and
the target's saved TLS trust.
After restarting, compare the same target table again. Codeyard reads the
recorded keys together and clears the record when the original target trust and
every expected target revision match.
The comparison reports that the expected rows are present. If verification
remains pending, use **Compare again** for another read or **Review recovery
record** to clear the record after inspecting the target. A subsequent
transfer requires a fresh comparison and approval.

For a paged comparison with 51 to 50,000 eligible inserts and updates, choose
**Review transfer job** to transfer the whole set, including rows beyond the
visible preview. The review shows the exact saved connections and tables, the
counts, and the number of groups. Each group commits independently in primary
key order. **Pause after current group** lets the active transaction finish
before leaving the job at its last saved checkpoint.

After reopening Codeyard, choose **Database connections → Transfer jobs** and
select the job. The list shows the two tables, the checkpoint count, and any
pending verification. **Open saved transfer** reconnects to the exact saved
source and target and asks for passwords if needed. It opens a read-only
comparison before offering continuation. A transfer that is already in use can
be inspected from the list. Refresh the list when the active operation finishes.
The local job stores profile identifiers, table names, scope and group digests,
and the confirmed group count.
Codeyard verifies the remaining groups against the saved review. An interrupted
group advances the checkpoint when all expected target revisions are present.
If the target still matches every previous revision, the checkpoint stays in
place and **Continue transfer** becomes available after checking the remaining
plan. A mixed result or layout change leaves the job waiting for verification.
Use **Review job removal** after checking the target if you need to discard the
saved plan. Confirmed changes stay in the database. An older record with no
table names can be linked to its saved connections by comparing the original
tables once. A job covers its reviewed rows, so run a fresh comparison when
you need to review subsequent changes.

For a selected deletion, Codeyard checks the full target row and verifies
the source key is absent again just before the target commit. Each database
has its own transaction, and the source can change after that final check.
On PostgreSQL, incoming foreign keys with `ON DELETE CASCADE`, `SET NULL` or
`SET DEFAULT` prevent selection. A new dependency after review blocks the
batch under the target write lock.

Oracle MySQL 8.4 supports selected deletions on InnoDB targets with no
incoming foreign keys. The target account uses `PROCESS` to inspect the
server-wide InnoDB inventory. The target database and table names can contain
ASCII letters, digits, and underscores. Codeyard checks the inventory during
comparison and again under the target transaction's locks. A change after
review stops the whole batch. A batch with only
inserts and updates uses its regular table grants. MariaDB supports selected
inserts and updates. Rows exclusive to its target appear in the comparison
with deletion unavailable. [MySQL foreign-key inventory](https://dev.mysql.com/doc/refman/8.4/en/information-schema-innodb-foreign-table.html)

The target must support transactional writes and expose enough metadata to
verify the operation. MySQL and MariaDB require a direct `TRIGGER` grant for
that inspection. Targets with triggers or generated columns, and updates
that can cascade, are rejected. MySQL and MariaDB updates also exclude
indexed columns and tables with automatic `ON UPDATE` values. Explicit
`AUTO_INCREMENT` keys may advance the engine's counter even when the row
transaction rolls back.

Switch to **SQL** to run the read-only statement at the cursor or a single
selected statement. PostgreSQL suggestions use schemas, aliases and the connection's
search path. MySQL and MariaDB suggestions use the selected database and
backtick quoting. In a correlated subquery, type an outer alias followed by a dot
to suggest its columns. Use Ctrl+Space to open suggestions and Tab to accept one.
**Explain query** shows an estimated plan. **Cancel query** stops work and
keeps the last successful preview, as does a failed statement. SQL previews
show up to 200 rows and 32 columns. Switching between **Data** and **SQL**
keeps the SQL draft and preview for that connection.
**Query history…** lists the last 50 unique successful queries in the current
session. Copy a query or explicitly load it into the editor. The history saves
the exact text that ran, including when you ran a selection. Loading a query
keeps the previous result visible until you run another query.

On a saved PostgreSQL, MySQL, or MariaDB **Development** or **Staging**
connection, choose **Review write…** for a supported data change. The
review shows the exact statement or selection, its target database and
table, the connection environment, and the number of directly affected
rows. Confirm the reviewed statement to run it as one transaction. If the
SQL, saved connection, or matched rows change before confirmation, review
the new state before applying.

Use one schema-qualified `INSERT`, `UPDATE`, or `DELETE`. An insert
specifies a single literal row and all primary key fields. Updates use
literal assignments. Updates and deletes require a `WHERE` clause using
literal equality, `IS NULL`, or `IS NOT NULL` predicates joined with `AND`. A review can
cover up to 50 rows. The table must pass the engine's transactional write
checks. Foreign keys can apply a MySQL or MariaDB delete to related rows.
On an endpoint classified by a V2 managed write policy, Codeyard blocks
MariaDB deletes because concurrent incoming foreign-key definitions can
change their scope. If commit is unconfirmed, check affected rows before
reviewing and running the statement again.

Choose **Data actions… → Export…** in a server Data tab or **Export…** above a
query result to save a new CSV or JSON Lines file. In a Data tab, the export includes all rows matching the current filters
in the selected sort order, across pages. In an SQL tab, it re-runs the
single read-only statement or selection behind the displayed result. Supported
statements include `SELECT`, `WITH`, `VALUES` and `SHOW`. Query plans have no
export action. **Cancel export** discards the unfinished file. Existing files
are preserved.

The server export limit is 100,000 rows, 512 columns, 128 MiB and 90 seconds.
Use JSON Lines for binary fields, which use base64 in a `$binary` field.
Decimals retain their precision in the file. Give duplicate result columns
distinct aliases for JSON Lines. Server CSV uses `\N` for SQL NULL and `\E`
for empty text. It prefixes text that could be interpreted as a spreadsheet
formula with an apostrophe.

If the PostgreSQL target table still needs to be created, open the source SQLite
table and choose **Structure → PostgreSQL table draft**. Set the target schema
and table name, review the generated `CREATE TABLE`, then use **Copy SQL**.
Review defaults, constraints, indexes and triggers before creating the target.
The draft shows which columns need a manual definition.

To copy a SQLite table to PostgreSQL, open the destination table in a saved
**Development** or **Staging** connection and choose **Data actions… → Transfer
from SQLite…**. Select the SQLite file and source table. Review the columns,
destination types, row count and sample before confirming. The transfer supports
up to 10,000 rows and 16 MiB of encoded source data. A matching destination
shows zero changes. If a populated destination contains different values or a
different number of duplicate rows, Codeyard stops the transfer.

On an eligible table in a saved **Development** or **Staging** connection,
choose **Data actions… → Import…** and select a UTF-8 `.csv` or `.jsonl` file. Match each source
field to a destination column or skip it. Fields with exact names are matched
initially. Unmapped destination columns use their database defaults. **Review
rows** validates the full file and shows a sample before the final confirmation.
The app captures the file when selected. Choose it again to include later edits
to the file.

Confirm **Import reviewed rows** to insert the reviewed rows in one transaction.
A rejected row rolls back the batch. Codeyard verifies the saved profile and
the destination schema before writing. If the commit cannot be confirmed, check
the affected rows before retrying. Imports accept up to 16 MiB and 10,000 rows.
CSV uses `\N` for SQL NULL and `\E` or a blank field for empty text. Use JSON
Lines for binary fields. MySQL and MariaDB require an InnoDB table with no
triggers and a direct `TRIGGER` grant for metadata visibility. For PostgreSQL,
the account also needs permission to lock the table against concurrent schema
changes.

Codeyard exports MySQL and MariaDB `TIMESTAMP` values in UTC when the source
session uses an explicit fixed time zone such as `+00:00`. A destination with
an explicit fixed time zone can import these values and preserve the instant.
Set **Session time zone…** under **Database connection security** when creating
a MySQL or MariaDB connection. To edit a saved profile, disconnect and choose
**Database connections… → Change saved session time zone…**. Enter a fixed
offset or leave the field blank to use the server default. The setting applies
to Codeyard's sessions for that profile. For older files whose timestamps omit
a UTC offset, use the same time zone on both connections. `DATETIME` keeps its
calendar date and clock time.
[MySQL temporal types](https://dev.mysql.com/doc/refman/8.4/en/datetime.html) · [MariaDB timestamps](https://mariadb.com/docs/server/reference/data-types/date-and-time-data-types/timestamp)

Use **Save connection…** while connected to keep the connection profile for
next time. Codeyard stores the password in the system credential store and
keeps up to 32 saved profiles. Choose its environment when saving. Choose
**Database connections…** to reconnect or remove a saved profile. Saved profiles
also appear on the Database Manager landing screen.

Use **Export connection template…** from **Database connections…** to save a
shareable `.codeyard-connection.json` file. It contains the connection name,
server address, database, user, and suggested environment. It includes the
SSH alias and MySQL or MariaDB session offset when configured. Passwords, TLS
certificates, private keys, and local profile IDs stay with each installation.

Choose **Import connection template…** to review the address and SSH route.
Select the local SSH alias and TLS trust, name the profile, and choose its
environment. **Unclassified** is the default. Development and Staging allow
reviewed writes. Import saves a new local profile, and connecting starts a
separate credential prompt. Direct profiles use the original V1 template
format. SSH routes use V2.

If an administrator deploys a database write policy, the connection header
shows when the policy blocks writes for the selected environment. Review
and confirmation controls use the current policy. The app rechecks
permission when it starts a write and the companion checks again before
executing and committing. A centrally assigned environment appears as
managed in the connection header. Under endpoint rules, the saved profile
must agree with the managed environment for writes. See [Managed database write policy](database-policy.md#managed-database-write-policy)
for deployment details.

Choose **Write audit history…** from **Database connections…** to review
approved native server write attempts. The local history covers staged row
edits, imports, reviewed SQL writes, schema applications, selected-row transfers,
and server restores. Each entry
records the operation ID, timestamps, engine, requested environment,
endpoint fingerprint, and outcome. Select an entry to see its details or
copy its JSON.

When an administrator configures [managed database audit delivery](database-audit-delivery.md),
Codeyard requires a receipt from the collector before starting a reviewed
server write. The history shows the latest delivery status. Open it again to
retry pending events after a connection interruption.

Use **Filter audit events…** to combine operation, outcome, and environment
filters. Typing in the history picker searches the event labels within those
filters. **Export matching events as JSON Lines…** saves the resulting list,
including matches below the visible area, in picker order. Each line contains
one audit record. Choose a new filename on a filesystem that supports private
files. The filter stays selected after the save dialog closes.

Codeyard saves an attempt before starting the write. The history distinguishes
applied writes, policy denials, rejected writes, attempts that did not start,
and unconfirmed commits. An entry can remain
unfinished after an interrupted run. Audit storage must be available before a
write can start. The local history keeps up to 256 entries and rotates
completed entries. Passwords, SQL statements, row values, raw database
errors, and connection names stay outside the journal.

Codeyard migrates existing local history into a snapshot authenticated with a
private local key. It verifies the snapshot before showing history or starting
a reviewed write. Changed records, a missing snapshot, or a missing key in an
initialized journal stop those actions. JSON Lines is a plain export of the
verified view. Restoring a complete earlier copy of the local state, including
its key and audit metadata, is outside the local integrity check.

**Saved queries…** saves the full current SQL draft under a name, including
SQL Server drafts. Reopen it in a new SQL tab, rename it, update it from a draft,
or remove it. Opening a saved query leaves its new tab ready for editing and
execution. The saved draft keeps its placeholders. The parameter form asks for
values when you run the query. Queries are stored
locally by saved profile, connection settings and client certificate identity
for ad hoc connections, or the canonical SQLite file path. If the SQLite file
changes identity while the menu is open, reopen the database before using the
saved queries. Older ad hoc certificate entries remain in their original
library scope. The per-database limit is 64 queries of up to 128 KiB each.

For a local database, choose **SQLite backup and restore…** from **Database
connections…**. **Back up the open SQLite database…** takes an online copy,
including committed writes in the WAL. **Restore a SQLite backup…** verifies
the selected backup and saves it as a new SQLite file. The existing database
stays open while you choose the backup and destination. Both operations check
database integrity and foreign keys before publishing the result and require
an unused filename. Use **Open local SQLite…** to inspect the restored file.

On a direct PostgreSQL TLS connection, choose **Back up PostgreSQL
database…** from **Database connections…**. Codeyard uses the installed
`pg_dump` and `pg_restore` tools to create and decode a custom `.dump` archive
before publishing it to a new file. PostgreSQL recovery discovers installed
tools on macOS, Linux, and Windows. On macOS and Linux, using the system trust
store requires PostgreSQL 16 or later client tools. Add the issuer’s CA
certificate to the connection profile when using older client tools or
running on Windows. Archives are limited to
512 MiB and each backup or restore step has a five-minute tool budget.

To restore, connect using a saved **Development** or **Staging** maintenance
profile and a dedicated PostgreSQL login with `CREATEDB` and without elevated
role privileges. Choose **Restore PostgreSQL backup…**, select an archive
from a trusted source, and enter a fresh database name. A managed endpoint
policy must allow both the maintenance database and the new destination for
the same environment. Review the destination and archive, then confirm.
Codeyard creates the database first, then restores its contents in one transaction. PostgreSQL
executes statements supplied by the archive. Use archives from sources you
trust. [PostgreSQL restore documentation](https://www.postgresql.org/docs/17/app-pgrestore.html)

The new database starts with `PUBLIC` access revoked and a one-connection
limit. Ownership and grants from the archive are excluded. The maintenance
login owns the restored database. If creation succeeds and the restore fails,
the new database may remain and the audit history records that partial outcome
when Codeyard can verify it. Check the database state before retrying an
unconfirmed restore. Codeyard verifies the destination identity and readable
catalog after a successful restore.

For **MySQL 8.4** and **MariaDB 11.8**, choose **Back up MySQL / MariaDB
database…** from **Database connections…**. Use a direct connection to one
server with a configured CA certificate and matching vendor client tools on
macOS, Linux, or Windows. Codeyard takes an InnoDB snapshot while holding the vendor's
DDL fence. The backup account needs direct schema grants for `SELECT`,
`TRIGGER`, `EVENT` and `EXECUTE` so Codeyard can check the catalog. It also
needs `BACKUP_ADMIN` on MySQL or `RELOAD` on MariaDB for the backup lock.
[MySQL backup lock](https://dev.mysql.com/doc/refman/8.4/en/lock-instance-for-backup.html) · [MariaDB backup stages](https://mariadb.com/docs/server/reference/sql-statements/administrative-sql-statements/backup-commands/backup-stage)

On macOS, install the Homebrew formula that matches the server. `mysql@8.4`
provides `mysql` and `mysqldump`, and `mariadb@11.8` provides `mariadb`
and `mariadb-dump`. Keep both executables from the same installation.
[Homebrew mysql@8.4](https://formulae.brew.sh/formula/mysql@8.4) · [Homebrew mariadb@11.8](https://formulae.brew.sh/formula/mariadb@11.8)

On Windows, install the vendor clients in the protected system Program Files
directory. Codeyard looks for the executables in the following `bin` directories.

| Engine | Directory under Program Files | Client pair |
| --- | --- | --- |
| PostgreSQL | `PostgreSQL\<major>\bin` | `pg_dump.exe` and `pg_restore.exe` |
| MySQL 8.4 | `MySQL\MySQL Server 8.4\bin` | `mysqldump.exe` and `mysql.exe` |
| MariaDB 11.8 | `MariaDB 11.8\bin` | `mariadb-dump.exe` and `mariadb.exe` |

Each pair must come from the same installation. The bundled database driver’s
`--check-database-recovery-tools` command reports availability for each engine
without requesting a database login. [PostgreSQL Windows installers](https://www.postgresql.org/download/windows/) · [MySQL Windows installation layout](https://dev.mysql.com/doc/refman/8.4/en/windows-installation.html) · [MariaDB Windows installers](https://mariadb.com/docs/server/server-management/install-and-upgrade-mariadb/installing-mariadb/binary-packages/installing-mariadb-msi-packages-on-windows)

On Windows, recovery holds an exclusive lease for its private working
directory. Codeyard negotiates a Windows cancellation signal before sending a
backup or restore request. Cancellation gives the companion time to stop its
work and remove private files. If the companion does not exit during that wait,
Codeyard stops it. The next recovery operation or client-tools check can clear
verified abandoned runs. Cleanup requires the run's lease and checks each
file before removing it.

Codeyard saves a `.cydb` archive for the matching engine family. The initial
scope covers verified InnoDB tables and in-database foreign keys. Codeyard
rejects unsupported table definitions, views, routines, triggers, events,
and external references when preparing the backup.

To restore, select **Restore MySQL / MariaDB backup…** on a saved Development
or Staging maintenance connection. Give the dedicated login direct `SELECT`
on the maintenance database and `CREATE`, `INSERT`, `SELECT`, `ALTER`, and
`REFERENCES` on the exact new destination. Use a destination name that starts
with a lowercase letter and contains only lowercase letters and digits.
The management policy must allow both databases for the same environment.

Review the destination and archive before confirming. The bundled database
driver restores the archive directly over the database connection. It creates
the tables, loads the rows in an InnoDB transaction, and installs the foreign
keys with validation enabled. The engines commit schema changes separately.
If a later step fails, inspect the new database and the audit outcome before
retrying with a new destination.

Open **Database jobs…** from **Database connections…** to browse scheduled
backups and saved transfers together. Each job shows its state and last recorded
attempt and success. A saved transfer also shows its confirmed group count and
can reopen from its saved checkpoint. Earlier records may have no recorded time.
Open **Recovery jobs…** from **Database connections…** to set up a recurring
backup. Choose a local SQLite file or a saved direct server connection, an
existing backup folder, and a daily or weekly interval. Codeyard uses fixed
24-hour or 7-day intervals and displays the next run in UTC. The Database
Manager module must be enabled when a run starts.

Select a job to run it now, pause or resume it, change its frequency or
folder, or remove its schedule. **Run backup now** makes an enabled job due
immediately. The worker starts it when the recovery lock becomes available.
On startup an overdue job runs once, then resumes its normal interval. A single execution
lock covers manual recovery and scheduled backups across Codeyard instances.

New SQLite backup jobs are bound to the file selected when you create the job.
If a different file replaces it at the same path, the run fails without writing
an archive. Open the job and choose **Reselect SQLite source…** to approve the
replacement or select a different file. Reselecting keeps the job's history,
backup folder, frequency, and paused or enabled state. Older SQLite jobs marked
**Follows file path** still back up whichever file is at that path until you
reselect their source.

On macOS and Windows, open **Background scheduling…** under **Recovery jobs**
and choose **Enable background scheduling** to let the operating system
start due backups while Codeyard is closed and you are signed in. Use the same
menu to check the registration, repair it after moving Codeyard, or disable it.
Codeyard uses a per-user LaunchAgent on macOS and an interactive user task on
Windows. [Apple LaunchAgents](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingLaunchdJobs.html) · [Windows task logon types](https://learn.microsoft.com/en-us/windows/win32/taskschd/taskfolder-registertaskdefinition)

For Windows background registration, use installation and override paths
without `%` characters. Task Scheduler treats this syntax as an environment
variable reference in executable paths and arguments. [Windows Exec action](https://learn.microsoft.com/en-us/windows/win32/taskschd/taskschedulerschema-exec-actiongroup-element)

The background process uses the active settings profile and its database
module setting. For a one-time check, run `codeyard --run-database-backups`.
Optional `--state-dir` and `--config-dir` take absolute directories. Exit
code 0 covers successful runs and an empty or disabled queue. Exit code 1
indicates a run or storage failure. Invalid flags return exit code 2.

To check the installed server database companion, run
`codeyard --check-database-driver`. It exits with code 0 when compatible,
or code 1 with a diagnostic for a missing or incompatible companion. The
check uses the driver alongside the Codeyard executable and opens no database
connection. Update or reinstall the complete Codeyard package if the check fails.

Scheduled server backups use the saved connection's system credential and
its approved endpoint and TLS settings. A background run records a failure
if the credentials are unavailable without a prompt. Set up a new job when that scope
changes. Scheduled archives use unique filenames in the selected folder.
Codeyard posts a notification for a completed or failed scheduled backup
while the app is open. Background results are recorded in the same history.
**Recovery run history…** shows recent manual and scheduled runs, timestamps,
outcomes, and the filename of a completed scheduled backup. Open a failed
scheduled run to see the stage and recorded reason. Earlier runs may show
that the reason was not recorded. A run abandoned
by an interrupted process is marked **Interrupted** when Codeyard can
reacquire the lock. The local catalog holds up to 64 definitions and 256
runs. For each saved job it keeps the latest attempt and the latest
successful backup when older records rotate out. Open a job to see both
outcomes and its recorded backup filename. **Job run history…** shows runs for
that job. The filename identifies the recorded run, including when the job's
backup folder has since changed. The catalog stores no credentials, SQL, or
database row values.

In a saved PostgreSQL, MySQL or MariaDB **Development** or **Staging**
connection, open a table and choose **Edit data**. PostgreSQL enables staged
editing for the session. MySQL and MariaDB verify and enable each table
individually. Use an InnoDB table without triggers and an account with the
required read and write privileges and a direct `TRIGGER` grant on the table
or database. PostgreSQL, MySQL and MariaDB use a primary key to identify rows
for updates and deletes. Choose **Edit cell…** and enter the replacement value,
or deliberately choose **Stage SQL NULL**.
Use **Insert row…** to set selected column values. Omitted columns use their
database defaults. An explicit SQL NULL and an empty text value are separate
choices. **Delete row…** requires a primary key and a complete row preview.
Review up to 50 staged changes together, including before and after values,
parameterized SQL and row guards, then choose **Apply changes** to apply
the batch in one transaction. The driver checks the current table, row keys and
original values before writing. In MySQL and MariaDB, foreign key cascades may
affect related rows in the same transaction.
You can switch tabs while edits are staged. Apply or discard them before
closing their data tab, changing its filters or page, or disconnecting.
Production and unclassified connections stay read-only. The SQL editor stays
read-only in every environment. If the commit outcome is uncertain, reload the
table and compare the affected rows with the preserved review before clearing
the batch and editing again.

**Disconnect** clears the active credentials and returns to the
local database workspace. To install the companion driver beside a local
development build, run `bash scripts/build-database-driver.sh target/debug` with
the Go version pinned in the release workflow and a C compiler available.

Data tabs show up to 100 rows per page. **Filter…** searches for literal text in
the selected column, with SQLite's ASCII case-insensitive matching. Select a
column header to cycle its sort direction. Filters and sorting apply before
paging. Changes to the file can shift rows between pages, and views may have
ties in their ordering. **Copy shown rows as CSV** copies the currently loaded rows
and visible columns, with an empty field for NULL and the full text of a long
value when it is loaded; the status says when more rows exist that were not
copied and how many values were clipped. **Cancel query** stops a running SQL statement and keeps
the previous successful results.

For a writable SQLite file, choose **Edit data** in a table's data tab to
enable staged changes. Double-click a cell or press F2 on the selected cell to
edit its current value. Press Enter to stage a single-line value or Escape to
cancel editing. For a multiline value, use **Stage value** in the table toolbar.
Use **Edit cell…** to choose a different value type. **Insert row…** and
**Delete row…** also prepare changes for **Review changes**. Use **Hex BLOB**
for binary values up to 64 KiB. For an insert, omit a column to use
its default or choose **SQL NULL** when it accepts NULL. Rows need a declared,
non-NULL primary key for updates and
deletes. A delete requires a complete row. Tables without a primary key can
accept staged inserts.

For long SQLite text or BLOB updates, **Review changes** shows the first
different character or byte, counted from 1. **Inspect full values** opens both
values on the page containing that difference. Use Left and Right to page
through them, Home and End to reach either end, and **Go to first difference**
to return. Escape brings you back to the review.

**Apply changes** uses a single transaction. SQLite rechecks the file,
table schema, and exact stored values before writing. Codeyard refuses
tables with triggers or incoming foreign-key actions that could change
additional rows. If another client changes an affected value, the transaction rolls back. The
conflict panel shows the original value, the current database value, and your draft.
Choose **Use database value** to remove just that change, or **Keep my change
for review** to stage it against the value shown. Review and apply again.
If the row disappeared, you can remove that change and continue with the others. Other data and SQL tabs remain available while a
draft is staged. Apply or discard edits before closing their tab or opening
another database file. The SQL editor continues to run read-only statements.

Choose **Data actions… → Import…** in a writable SQLite table to map a UTF-8 `.csv` or `.jsonl`
file to its columns. Match source fields to destination columns, review a
sample of the validated rows, and confirm the insert. Matching names are
mapped initially. Default values and generated columns use SQLite's table
definition. `\N` means SQL NULL in CSV. `\E` and blank CSV fields mean empty
text. Use JSON Lines for BLOB values. Numeric values that would lose precision
in the destination are rejected during review.

SQLite verifies the same database file and table structure throughout the
review. Codeyard accepts up to 16 MiB and 10,000 data rows, applies a reviewed
batch in one transaction, and rolls back the batch if any row is rejected.
Insert conflicts abort the import, including on tables with a default replace
policy. The destination must support durable writes and have no triggers.

Use **Structure** in a data tab to inspect columns, indexes, foreign keys,
triggers and the stored SQL definition. **Copy definition** copies the
relation's complete definition. **Show data** returns to the previous table
page with its browse options. Sections in the structure view display up to 128
entries and show the total when there are more.
Open **ER diagram** in Structure to see the selected table's foreign-key
relationships, including links from other tables in the file.

Click a result cell to select it and use **Inspect cell** or Enter to open the
inspector. Arrow keys move between cells, and Escape closes the inspector.
Inspection uses the original result. A clipped text or binary value can be
copied in full when it fits the 64 KiB per-cell and 1 MiB per-result retention
limits. Binary values copy as hex. The inspector labels incomplete values as
previews. Plain-text copies show embedded NUL characters as `␀`.
⌘C (Ctrl+C) copies the selected cell. The status says when the copy is only a
preview, and a NULL cell copies an empty value, so a spreadsheet pastes a blank cell.

**Export…** writes all rows matching the current data tab filter and preserves
the sort order. For a query result, it re-runs the statement that produced
the result. Choose a new CSV or JSON Lines file. Existing files are preserved.
Cancel an active export to discard the incomplete file.
Each export is limited to 100,000 rows, 512 columns, 128 MiB and 90 seconds.
Use JSON Lines for binary SQLite values, which are encoded as base64 in a
`$binary` field. Give duplicate query columns distinct aliases for JSON Lines.

Use **Explain query** to see SQLite's estimated plan without executing the
statement. The plan and query results stay available in the same tab.
Open **SQL actions…** in the SQLite editor for **Format SQL** and **SQL history**.
Formatting changes the draft in one undoable edit. The history holds
the last 50 unique successful queries for the open database in memory. Each entry
shows the whole statement on one line, with its start and end when it is long, and
how many lines it has. Pick an entry to open a new SQL tab with that text, then run it when ready.
To copy the full statement, including its original line breaks, choose
**SQL actions… → Copy from SQL history…** and select a query. This works even
when all eight SQL tabs are open and leaves your current draft and results intact.

## Remote (SSH)

**Optional container environments.** Enable `modules.containers.enabled` in your own
Settings to show Docker connections and Dev Container commands. The module is off by
default and a project cannot enable it. Docker contexts, stopped-container startup,
status/logs, Dev Container creation, rebuild and cancellation are described in
[Container environments](containers.md), along with current platform limits.

Uses your system `ssh` and `~/.ssh/config`. Pick a host in the workspace switcher (⌃R) or type a name.
The last remote folder only opens again at start if `"window.startup"` is `"continue"`. After connecting, a folder prompt opens:
type a path (`~` is your home folder), pick sub-folders from the list to step into them (Tab steps into the one under the cursor),
and press Enter on the first row to open the typed path. After a partial name (`/mess-apps/er`) the first matching folder is under
the cursor, so Enter opens it. The prompt starts where you last opened a folder on that host, else at the parent of the folder
open. Esc keeps the window without a folder. `⌘O` opens the same prompt on a remote host; with a folder already open, the one you pick opens as a project of its own beside it.

On first connect a static agent (about 1.5 MB) is
copied to `~/.cache/codeyard/` on the server (SHA-256 checked). Passwords, key passphrases,
one-time codes and unknown host keys are asked in the window (the app acts as `SSH_ASKPASS`
over a private socket; nothing is written to disk or the environment).

If the connection drops, the agent keeps running on the server for 5 minutes: the app
reconnects on its own (status bar shows "Reconnecting") and terminals and language servers continue where they were.
If it cannot reconnect, a message gives the reason and a **Reconnect** button; your open files and unsaved changes
stay in their tabs (saving waits for the connection; *File: Save a Copy to This Computer…* keeps a local copy).
**Remote: Reconnect** (also *Developer: Reload Window*) connects to the window's server again and puts everything back
where it was: the folder and its tabs (files with unsaved changes come back from their hot-exit backups, so reconnecting
does not ask you to save first), the terminals that kept running on the server, and the port forwards on the same local
ports. It also works while the connection is up but stuck. Connection errors say what to do about them (changed host key,
refused key, unknown host, timeout, a broken jump host, …), and a stale shared connection is restarted on its own.
A file that is deleted or changed on the server while you edit it shows a banner instead of being overwritten.

Search and terminals run on the server through the agent: only results and terminal
output cross the network.

How the connection, the agent and reconnecting work is described in [remote.md](remote.md).

### Remote Explorer

The monitor icon in the activity bar (*View: Remote Explorer*) lists:

- **SSH hosts** from `~/.ssh/config`, `Include` files too, each with its connection status and recent folders.
- **Running containers**, and on Windows **WSL distributions**.
- The current connection's **forwarded ports**.

Hover a host to connect in this window or a new one. Its ⋯ menu edits, tests, sets up key login for or removes the host.
A recent folder opens with a click, opens in a new window, or can be removed from the list. The workspace switcher (⌃R)
reaches the same targets from the keyboard.

### Manage SSH hosts and move files

- **Remote: Add SSH Host…** takes `user@host`, `user@host:2222` or `user@host as name` and appends a `Host` block to
  `~/.ssh/config` (nothing else in the file is touched; the previous file is kept as `config.codeyard-bak`). It then offers to connect.
  **Remote: Remove SSH Host…**, **Remote: Test SSH Connection…** (reachable? which architecture? is a matching agent bundled?) and
  **Remote: Edit SSH Config** complete the set. The workspace switcher has an "Add SSH Host…" row too.
- **Download / upload** over the open ssh connection: right-click a file or folder in the explorer and choose *Download…*;
  choose *Upload Files Here…* on a folder, run **Remote: Upload Files to This Folder…**, or just drag files from Finder onto the explorer
  (in a local workspace the same drop copies them in). Transfers stream (no size limit), folders travel as `tar`, progress shows in the
  status bar. Click it to cancel: temporary transfer data is removed, while changes already applied at the destination may remain.
  Existing names ask before being replaced.
- **Follow (Tail)**: *File: Follow (Tail) Active File*, or *Follow (Tail)* in the explorer and tab menus, opens the file in a read-only
  view that sticks to the end while the file grows (`tail -f`). It works for any size, survives log rotation, colours `ERROR`/`WARN`/`DEBUG`
  lines, and starts on its own for `.log` files (and `/var/log`) that are too large to edit. Scrolling up pauses it and a
  "↓ N new lines" badge counts what arrived; click it, press End or ⌘↓ to catch up. **File: Filter Log Lines…** runs `grep` on the host (on Windows the app filters a local file itself)
  (the last 256 MB, at most 5000 lines, case-insensitive regular expression) and shows the matches in a tab.
- **Edit and secure hosts**: **Remote: Edit SSH Host…** changes `HostName`, `User`, `Port`, `IdentityFile` or `ProxyJump` of one host block
  (values are validated; other lines, comments and blocks stay as they are). **Remote: Set Up Key Login…** finds or creates
  `~/.ssh/id_ed25519`, copies the public key to the server's `authorized_keys` (once, over the connection, asking for the password in the
  window if needed) so later connections need no password. **Remote: Manage SSH Hosts…** (also a row in the workspace switcher) lists all of these.
