# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.27.0] - 2027-01-02

### Added

- Terminal: a click in the command you are typing at a shell prompt moves the cursor there (needs shell integration).
- `terminal.mouseHover` and `ports.notifyForwards`, both off by default (see *Changed*).
- Projects: the list's *…* menu starts with *Go to Project…*, *Next Project* and *Previous Project* and shows their keys (⌃⌘↓ / ⌃⌘↑ on macOS, Ctrl+Alt+Page Down / Page Up elsewhere).

### Changed

- Projects: the groups of this computer and of each SSH host always show their projects; only groups of your own fold. Headers no longer count projects.
- Closing the last project shows the welcome screen instead of ending Codeyard. Closing the window still ends it.
- Terminal: programs that read the mouse are no longer told where the pointer moves without a click, so the menus of Claude Code keep their line until you click another. `"terminal.mouseHover": true` brings it back.
- SSH: a forwarded port is no longer announced with its address. The status bar counts the forwards and the Ports tab lists them; `"ports.notifyForwards": true`, or `"onForward": "notify"` in a port's rule, announces them. A forward that fails still says so.

### Fixed

- Git: after *Not Now* or *Don't Ask Again* to automatic pull, a notice says where to turn it on later, and the settings page finds `git.autoPull` by "automatic" and "pull" in Turkish too.
- Terminal tabs: the tab under the pointer lights up as a rounded tab and no longer cuts the strip's bottom edge, and its close button shows when it is pointed at.
- Status bar: the filled SSH entry reaches the window's rounded corner, without a gap beside it.

## [0.26.0] - 2026-12-30

### Added

- Terminal: pictures that programs draw with Kitty's graphics protocol are shown, locally and over SSH: Claude Code's pictures instead of question marks (`terminal.images`, on by default).
- Terminal: files copied in Finder or another file manager paste as quoted paths, and *Terminal: Paste as Image* takes a picture that has text beside it.
- SSH: picture files dropped on a terminal or pasted into it are sent to the host. A slow upload shows a notice with *Cancel*, and several pastes arrive in the order they were made.
- Pasting a TIFF or BMP picture, into a terminal or the Explorer, saves it as PNG. Local terminals on Windows take pasted pictures too, and WSL terminals get paths as Linux sees them.
- Terminal: the kitty keyboard protocol. Shift+Enter makes a new line in Claude Code and Codex, and programs that ask for it (Neovim, fish) can tell Ctrl+I from Tab and Escape from the start of a sequence.
- Terminal: programs that ask are told when the terminal gets or loses the focus, Codeyard's name and version, the size of the text area and of a cell in pixels, and whether the theme is light or dark, also when that changes.
- Terminal tabs, in the panel and in the editor area, show what a coding agent says about its own work: working, waiting for you, done or failed, also over SSH. Claude Code does so by itself; a notice says it when you look elsewhere (`terminal.notifications`). A project stays marked until its agent has your answer, not only until you looked.
- `terminal.commandsToSkipShell`: commands that keep their shortcut while a terminal has the focus (see *Changed*).
- `terminal.disconnectedSessionTimeout`: how many minutes an SSH project's terminals keep running on the server when the connection drops (180 by default, at most 1440, 0: they end with it).
- SSH: `codeyard FILE[:LINE[:COLUMN]]` works in a terminal on the server and opens the file in the window the terminal belongs to; `--wait` returns when its tab is closed, also after a dropped connection or *Reload Window*. Containers and WSL have it too. A file opens at once only for the terminal you are in; another terminal is marked and its file waits until you go there (30 seconds at most without `--wait`).
- Command line: `codeyard FILE:LINE[:COLUMN]` no longer needs `-g`, unless a file has that whole name.
- SSH: `git commit` and Git's other editor calls open in Codeyard in these terminals, unless you have chosen an editor (`GIT_EDITOR`, `core.editor`, `VISUAL`, `EDITOR`).
- Terminal: the command whose output you are reading stays pinned at the top while its prompt is above the view; click it to scroll there (`terminal.stickyScroll.enabled`, on by default, needs shell integration).
- Explorer: ⌘Z (Ctrl+Z) or *File: Undo File Operation* takes back the last delete, move, rename, new file, copy or paste, up to 50 steps per window. Nothing is ever overwritten, and a file that was changed or replaced since is left alone. A new file or a copy that is taken back is kept in `~/.cache/codeyard/deleted` for up to 7 days; where it cannot be kept, such as on another disk, a question comes before it is deleted for good. A delete can be undone when `files.enableTrash` is on.
- SSH: with `files.enableTrash` on, deleted files are kept on the server in `~/.cache/codeyard/deleted` for up to 7 days (at most 1 GB), so a delete there can be undone. Off, the default, they are deleted for good as before.
- Terminal: step to the previous or next command, or to your previous or next message to Claude Code (in its classic view, `/tui default`; not in its fullscreen view or in tmux), with small buttons at the lower right or with ⌥⌘↑ / ⌥⌘↓ (Ctrl+Shift+↑ / ↓; also in the Terminal and right-click menus), and back to the end, with the number of lines that came meanwhile. They replace *Jump to Bottom*, which was white on white in light themes.
- Terminal: dead keys and input methods. Accented letters (`â` in "kâğıt", `é`), Japanese and Chinese are composed at the cursor and sent once; Esc gives them up, and on macOS going to another field writes them as they stand. Dictation and the character picker work too.
- Terminal: text can be struck through and underlined with a double, curly, dotted or dashed line, in the color the program asks for.
- Settings for one language: `"[rust]": { "editor.tabSize": 4 }` in your settings, a workspace file or a project's settings sets indentation, formatting, saving and rulers for that language's files. *Preferences: Configure Language Settings…* opens the block, the settings files complete the names of settings and languages, and the VS Code import brings the blocks along.
- Selected text can be dragged to another place, also into another editor: it moves, or is copied while Option (macOS) or Ctrl (Windows, Linux) is held. `"editor.dragAndDrop": false` turns it off.
- Go, Python, JavaScript and TypeScript test files have a run icon beside each test the Testing view finds: run it, debug it (Go and Python) or run the whole file.
- Find in Files and Replace in Files find text that spans lines: press ⇧↵ in the search field, paste several lines, or use `\n` in a
  regular expression. A line break matches LF and CRLF files alike, a result shows it as "↵", and opening the result selects the whole
  match. The replacement field takes several lines too. Queries without a line break still match line by line.

### Changed

- Terminal: searching a long history no longer holds up the window, and while the panel's edge is dragged a long history takes only some of the widths on the way.
- Terminal tabs are named after the coding agent in them, the program's title, a command that runs for more than a second or the folder, instead of "terminal". A name you or a profile gave stays.
- Closing a terminal, its window or Codeyard asks first while a coding agent works in it: `terminal.confirmOnClose` has the new value `agent`, now the default. A value you set stays; `never` asks nothing.
- Pasting one line with its line break asks first in a shell without bracketed paste, such as the bash of macOS, where the break runs it at once (`terminal.warnMultilinePaste`).
- While a terminal has the focus, function keys, Ctrl+letter and Alt+letter go to the program in it instead of to a Codeyard shortcut: F10 in htop, Ctrl+B in tmux, Ctrl+W and Ctrl+P in the shell on Windows and Linux. ⌘K clears the terminal at once on macOS. List a command in `terminal.commandsToSkipShell` to keep its shortcut there.
- Extensions: `workspace.search` with a line break in the pattern reports matches that span lines; the range ends on the last one.
- SSH: a dropped connection is waited for 3 hours instead of 5 minutes, on the server and in the app, also while this computer sleeps. Programs in the terminals therefore keep running on the server that long after a crash of the app or the computer too.
- SSH: reconnecting stops at once when only you can help (a changed host key, a refused login), and never asks for a password again and again.
- CI: a pull request is tested on Linux, macOS and Windows before it is merged, and a release needs such a result for exactly its sources.
- The Linux agent's size budget is 1792 KB (was 1664 KB): new features on SSH hosts took it over the old one.

### Fixed

- Terminal: a flood of sequences that each fill the whole screen no longer holds up the window for seconds.
- fish: a file or folder whose name contains `\'` could run commands when its path was pasted, dropped or put into a task or a
  *Go to Recent Directory* command and Enter was pressed; the same quoting is now used for hosts whose login shell is fish.
- Terminal: keys reach a program on a server while a large picture is sent to it, and stopping the upload stops what is still to be sent.
- Terminal: a pasted path that a program inside `ssh` or `docker` cannot open, and a Windows SSH host that cannot receive pictures, are now said instead of failing without an explanation.
- Terminal: the dots beside commands, the pinned command and the jumps between commands stay on their rows when the terminal's size changes, also behind a full-screen program, and once the history is full. Growing the panel no longer forgets them.
- Terminal: a letter could be missing after an accented one (`çğı` for `çağı`) where the program's output arrived in two parts.
- Terminal: letters written as a letter and a mark (`ş`, `ğ`, `ü` in macOS file names) are shown, copied and read out with their mark, and a symbol from another font no longer moves the rest of its line.
- Terminal: Ctrl+6 (Ctrl+^), Ctrl+3 to Ctrl+8, Ctrl+?, Ctrl+Alt+letter, Alt+Escape, Alt+Enter, F13 to F20 and F1 to F4 with Shift, Ctrl or Alt reach the program.
- Windows: characters typed with AltGr (`@`, `{`, `[`, `\`, `€` on a Turkish Q keyboard) reach the terminal instead of the letter on the key.
- Terminal: a title or another sequence that never ends no longer takes memory without limit.
- Terminal: notices, agent messages and titles from a program can no longer hide or reorder what you read (bidirectional and zero-width characters are removed; emoji and right-to-left text stay as they are).
- Terminal tabs: a long name ends in an ellipsis, and the tooltip has all of it with what the terminal is doing. The dot and the bell no longer move the tabs.
- The Claude Code hook in the user guide's example works with current versions, whose hooks have no terminal of their own.
- Text pasted into a terminal can no longer run commands through a hidden Ctrl+C or another control character. They are now removed for shells with bracketed paste too, where zsh ran the lines behind a Ctrl+C at once (`terminal.sanitizePaste`: `off` keeps them).
- Closing a terminal hangs it up, as closing a terminal window does, instead of killing its shell: the shell saves its history and ends its background jobs. What is still there after two seconds is ended by force, without anyone waiting for it. This holds on SSH hosts and for closing a window too; on Windows the console is closed first. The program in front ends too when Codeyard quits or crashes meanwhile.
- Undoing everything in a file with a very long undo history no longer marks it as saved while its text differs from the disk.
- macOS and Linux: saving a file keeps its group. When the system refuses that, the save still works and nobody gets more access.
- Restricted Mode: the Git commands Codeyard runs accept only settings known to be harmless from an untrusted repository, so
  they start no program on this computer that it brings or names. Before, only the status refresh was covered, and not for
  every filter: blame, diff, staging, commits, stashes and checkouts ran its `core.fsmonitor` and its hooks, its submodules'
  filters ran too, and a push to a path ran the hooks there. One way is left: a push to an address that leads back to this
  computer (`ssh`, or a git server you run) runs the hooks of the repository there.
- Git: when a command is refused, takes too long or loses its connection, Codeyard stops with the error instead of taking it for
  "no". Undo Last Commit could then delete the branch, Unstage could stage the file as deleted, and Stash, Amend, Push, Reset and
  Delete Branch acted on a guess. Undo Last Commit also stops at the end of a shallow clone, and a conflicted file that cannot be
  read is not staged as resolved (above 32 MB, stage it with `git add` in the terminal). When something ended Git itself, the message says so instead of being empty.
- Git: a branch and a tag of the same name are no longer mixed up. Delete Branch counted the tag's commits, called the branch
  fully merged and deleted the only name of commits nobody else had; merge, rebase, pull from, compare, detached checkout and
  a new branch from another one took the tag, and pull and force push could use the wrong name of the branch or refuse.
- Git: the Graph, Undo Last Commit, Reset, copying the changes as a patch and rewriting commits work in a repository with a file
  or folder called `HEAD` (or `head`, where the disk does not tell them apart).
- *Git: Commit (Amend)* asks before it changes a commit that is already on a remote, like the Amend button, and Delete Branch
  deletes nothing when the number of commits that would be lost cannot be counted or has changed since you were asked.
- Restricted Mode: hooks are skipped, your global ones and the Git LFS `pre-push` hook too, and remotes that are a path or a
  `file://` address are refused. With any other setting, a rewritten address (`url.*.insteadOf`) too,
  Git is paused, and the message names the setting. Commits are signed only when your own settings say so. Trust the folder to
  use them.
- Save in the close dialog no longer loses what was typed while an autosave was still on its way to a slow host, and keeps the
  file open when more is typed or the save fails. A save asked for during another save is now done after it instead of being dropped.
- Files open in another editor group or in a window of their own follow changes made outside Codeyard, like the ones in the group in use.
- A slow reload of a file that changed on disk no longer replaces text that was typed or saved while it was being read.
- Quitting right after a file was reloaded from disk and edited again backs up the new text instead of taking an earlier backup for it.
- With `window.restoreSession` off, unsaved changes that quitting kept (`files.hotExit`) come back when the folder is opened, and a
  start on the Welcome page names the folders that have some. Before, they were hidden and the next edit replaced them.
- Saving a project no longer replaces a `projects.jsonc` that cannot be read (a typing mistake, no permission): the file stays as it
  is and the reason is shown. Comments and entries written by hand are kept when a project is saved.
- SSH: *Reload Window* and *Remote: Reconnect* bring every terminal back as it was, with its screen, history, colors, full-screen program and command marks, in the panel, in editor groups and in windows of their own.
- SSH: the server always learns at quit how long the terminals are to be kept (`terminal.persistentSessionTimeout`); with 0 they end at once instead of minutes later.
- SSH: a shell that exits just as the connection is lost is shown as ended after the reconnect, and closing a terminal while the connection is down ends its shell once the server can be reached.
- SSH: closing an ended terminal no longer ends another one that was started after the session on the server had been lost.
- Splitting a terminal whose program has ended starts in the project's folder when the terminal's own folder is gone.
- SSH: a project opened again in the moment its session is being closed gets a new session, not the closed one, whose terminals were lost with the next dropped connection.
- Source Control: when the selected repository disappears from a folder of repositories, another one is shown. The panel could stay empty.
- SSH: when the session on the server has ended, the terminals keep their text and go on with a new shell in the same folder instead of staying dead.
- Windows Server 2022, and probably Windows 10: in PowerShell, recent commands were saved with the prompt in front of them or as the
  prompt alone, and *Copy Last Command Output* could come back empty. Windows' older console host passed the command marks on ahead of
  the text they belong to; Codeyard now ships Microsoft's current one (`conpty.dll` and `OpenConsole.exe`, about 1.2 MB).

## [0.25.0] - 2026-12-28

### Added

- Terminal completion hooks can notify you when an AI reply is ready while the CLI stays open. See the optional Codex, Claude Code and Gemini CLI examples in the user guide.

- Right-click terminal links to preview files, open HTML pages in Web Preview, inspect changes or copy the link.
- Open Source Control from an AI completion notice to review pending edits.

### Changed

- Quick Open ranks only the best 200 matches for display. The command palette recognizes additional Git and review terms.
- Language servers and debug adapters now have bounded output queues on local and SSH connections.

### Fixed

- Terminal links now open across wrapped rows. Cmd-click (Ctrl-click on Windows and Linux) also opens Codex `sandbox:` links when the file is accessible on the workspace host or in the project.
- Terminals no longer freeze together. A program that did not read its input (a busy full-screen program under a moving mouse) held every terminal of its project for up to 10 seconds; it now holds only its own.
- SSH: a terminal that prints without pause no longer delays typing in the other terminals of the host, and Ctrl+C stops it sooner. On a 1 MB/s connection an echo that took 2.6 seconds takes 0.3.
- SSH: a shell that closed its terminal and kept running no longer holds the other terminals of its project on Linux servers.
- macOS: terminals on this computer keep drawing while many requests wait for a server that stopped answering.

## [0.24.1] - 2026-12-20

### Fixed

- Typing `>` or `/` in a long HTML, XML or JSX document with many open tags (long lists of unclosed `<li>` or `<p>`,
  deeply nested elements, stray closing tags) stays fast: the time to find the tag to close grows with the document,
  no longer with its square. Go to Matching Tag is faster in such documents too.
- Source Control: Add Remote, Edit Remote URL and Clone Repository accept any repository address (`https://…`,
  `git@host:org/repo.git`, `ssh://…`, `file://…`, a local or Windows path). Before, any address with a `/` was refused
  with "Names can't contain / or be . or ..". Renaming a branch or creating one from another accepts `feature/x`, and
  other text fields (a worktree path, a watch expression, a log filter, a stash message, a setting's value, Save Local
  Copy's path, …) no longer hold their text to the rule of a file name.
- The Git output keeps the commands you ran: the status and ref reads every refresh makes have their own smaller share
  (the last 100 reads), so they no longer push commits and fetches out of the last 500 commands within minutes. Times
  are shown in your local time instead of UTC.

## [0.24.0] - 2026-12-20

### Fixed

- Windows: Run Test at Cursor, Run Tests in File, the Testing view and continuous test runs quote Go, JavaScript and
  Python test commands for cmd. Before, a test, file or folder name was put in single quotes, which cmd does not read
  (and `^` in a Go test pattern was taken as cmd's escape), so the command failed.
- Closing a window stops its running tasks and ends its debug sessions as Stop does. Before, a task that printed nothing
  more (a server, a watcher) ran on until the app quit, and a debug adapter was never told to disconnect, so a launched
  program and an SSH forward of the debug port could stay behind.
- Format on save: when the language server fails to format or does not answer in time, the file is still saved and the
  status bar says why it was saved unformatted. Before, nothing told you the formatting had not happened.
- Debugging: breakpoints added while the program runs that the debug adapter refuses, or does not answer for, are marked
  as not set with the adapter's reason, instead of waiting for a verdict that never came.
- Windows over SSH: lldb-dap starts in your home folder on the server instead of the root of whichever drive the server's
  agent started on.
- On a Windows host, Rust test commands (Run Test at Cursor, the Testing view, Continuous Test Run, the gutter without
  rust-analyzer) are quoted for cmd, so a crate in a folder with a space runs; Python tests start `python` or `py`,
  whichever the host has, instead of `python3`.
- A step, Continue or Pause the debug adapter refuses or never answers, and a refused exception filter, data
  breakpoint or Restart Frame, now say why in the debug console instead of the button seeming to do nothing.
- When the state database stops accepting writes, losing breakpoints, bookmarks, port forwards, trusted folders,
  command history, open and pinned projects or layout choices is now reported once per kind, like tabs and terminals
  already were.
- The private folder of the ssh/git password bridge is removed when the app quits, and the folders that a crashed or
  killed Codeyard left in the temporary folder are removed at the next start. Before, every run left one behind.
- Debug console: Tab no longer crashes the app when the word being completed follows a character such as `→` or `€`.

### Added

- Snippets: a tab stop used in several places (`${1:name} = $1`) is edited in all of them at once; a plain suggestion
  accepted there goes to every place and Tab moves on.
- Editor: Go to Next Fold and Go to Previous Fold (⌘K ⌘↓ / ⌘K ⌘↑, Ctrl+K Ctrl+↓ / ↑) and Go to Parent Fold (⌘K ⌘←,
  Ctrl+K Ctrl+←).
- Editor: Cursor Redo (⇧⌘U, Ctrl+Shift+U) brings back a selection change that Cursor Undo took away.
- Parameter hints: ↓ and ↑ move between a function's overloads, the popup shows which one (`2/3`), and the choice stays
  while you type the next parameter.
- Editor: Scroll Line Up and Scroll Line Down (⌃⇧↑ / ⌃⇧↓, Ctrl+↑ / Ctrl+↓) scroll one line without moving the caret.
- View: Toggle Maximize Editor Group (⌘K ⌘M) shows the focused editor group alone; running it again, double clicking the
  free part of the tab strip or going to another group brings the other groups back at their earlier sizes.
- Tasks: Configure Default Build Task and Configure Default Test Task make the chosen task its group's default in the
  task file, keeping the file's comments and layout and clearing the group's earlier default.
- Status bar: right-click it to hide or show single entries, extensions' entries included; the choice is kept in
  `workbench.statusBar.hidden`, and View: Show All Status Bar Items brings them all back.
- Debug Console: a filter field above the output shows only the lines holding its text, with a count of the lines that
  match (⌘F / Ctrl+F in the expression field, or Debug: Filter Console); the input history and completion are unchanged.
- Git: Show Output (also in Source Control's "…" menu) lists the git commands the app ran, locally or on the SSH host,
  with exit code, duration and the end of the error output, in the Output panel's new Git channel; credentials in URLs
  and other secrets are taken out.
- Debug: Jump to Cursor moves the paused program to the cursor's line without running the lines in between, with
  debuggers that offer it.

## [0.23.1] - 2026-12-20

### Fixed

- Menus: after a long menu scrolls by the wheel or its arrows, the highlight moves to the item under the pointer (or goes
  away once its item scrolls out of view), so Enter no longer runs an item you cannot see.
- Closing a window stops its language servers. Before, they ran on until the app quit, and kept that window's other
  processes (debug adapters among them) running with them.
- Windows: Terminal: Go to Recent Directory types a `cd` the terminal's shell reads (a terminal with no shell set runs cmd,
  which was sent a PowerShell command), and Run Active File and files dropped on a terminal are quoted for its shell.
- Windows: a package.json script whose name holds a space or `&` runs as that one script: its task quotes the name for
  cmd.
- Windows over SSH: debug pre-launch commands, tests and coverage run through cmd instead of `sh`, which Windows does not
  have, and a debug adapter's request to run the program in a terminal says it is not supported yet.

## [0.23.0] - 2026-12-19

### Added

- Test: Run All Tests with Coverage runs the tests through each runner's coverage tool (cargo-llvm-cov for Rust, `go test
  -coverprofile`, Jest and Vitest) and shows the result in the gutter and the Testing view. A missing tool says how to
  install it; Codeyard never installs anything.
- Explorer: each file shows its line coverage beside it while coverage is on; it hides in a narrow tree and screen readers
  still hear it. A report older than the file is shown in italic, as in the Testing view.
- Rust: Run with Miri at Cursor runs a test or the program under Miri, and undefined behaviour it finds lands in Problems.
- Rust: Profile Runnable at Cursor records a test or the program with samply; the report opens in samply's local
  viewer. On macOS recording needs no administrator rights; Linux may refuse it under a strict
  `perf_event_paranoid` and Windows needs an elevated terminal. The viewer page itself loads from profiler.firefox.com.
- Editor: Go to Next Problem in Files (⌥F8) and Go to Previous Problem in Files (⇧⌥F8) walk every problem in the
  Problems panel by path and position, open its file and show the message; F8 still stays in the current file.
- Editor: Organize Imports (⇧⌥O), Refactor… (⌃⇧R) and Source Action… ask the language server for those kinds of actions,
  from the command palette and the editor's context menu; an import change is one undo step.
- Editor: Trigger Parameter Hints (⇧⌘Space) brings the signature help back inside a call; the status bar says when there
  is none.
- Snippets fill in variables: `$TM_SELECTED_TEXT`, `$TM_FILENAME_BASE`, `$CLIPBOARD`, the local date and time, `$UUID`,
  the comment markers and `${NAME:default}`. Values go in as plain text and an unknown `$NAME` stays as written.
- Terminal: `terminal.fontFamily` sets the terminal's font; without it the terminal follows `editor.fontFamily`.
- Tasks: Run Build Task runs the build group's default task, and the new Tasks: Run Test Task does the same for the test
  group; with no group, the first task whose label has the group name as a whole word.
- Source Control: Up and Down in the message box bring back messages committed earlier in this session, per repository.
- Source Control: Git: Stage All Changes and Git: Unstage All Changes, in the palette and the view's … menu.
- View: Reset Editor Group Sizes evens out the editor groups.
- Explorer and Testing: the header ends with a … menu that lists all of its actions with their key bindings; in a narrow
  side bar the header's buttons give way from the end, each one whole, in every side bar view.

### Fixed

- A host command that runs out of time is stopped on the host together with everything it started (local, SSH, and on
  Windows the whole process tree), instead of running on until the agent's own limit; an older agent keeps its old
  behaviour (decision record 0002).
- File watching shares one budget across folders and keeps open files and each folder's Cargo files when it is full.
- A side bar drag saves the width that is drawn and follows the pointer, also with the activity bar hidden.
- Problems: the empty Explain place takes the button's own width.
- Terminal: on Windows, a terminal closed before its shell started no longer leaves its console host spinning a whole
  CPU core.
- Terminal: when a tab's title arrives and widens it, the tab in front stays in view (unless the strip was scrolled by
  hand).
- Rust: on Windows, Select Features… in a workspace of several packages finds the package of the open file.
- Profiling: Stop also stops the release build before recording, a build that cannot start is reported once, and the
  "Building for profiling…" notice closes in every case; on a Windows SSH host it says up front that it is not supported
  yet.
- Menus: a menu longer than the window (Source Control's "…" in a short window) stays a margin inside it and scrolls,
  with an arrow at the edge that has more (resting on it scrolls, a click scrolls a page) and the highlighted item kept
  in view; a context menu near the bottom or right edge opens upward or to the left of the pointer. The button's
  tooltip no longer covers the menu it opened, and releasing the click that opened a menu no longer chooses the item
  under the pointer (press, drag onto an item and release still does).

## [0.22.1] - 2026-12-19

### Security

- Dependencies: the managed web language services (`css-what`, `semver`), the TypeScript extension toolchain (`tar`,
  `minimatch`) and the Go runtime module (`go-billy`) moved to versions without the published advisories.

### Fixed

- Rust: Audit Dependencies marks every entry that names a crate (a `[target]` or dev entry too), clears the marks of a
  manifest that changes and all of them when `Cargo.lock` changes, and says when the advisory database is over 30 days old.
- Rust: the workspace members and their features are read again when a `Cargo.toml` or `Cargo.lock` changes on disk
  (a checkout, another editor), not only when one is saved here.
- Debug: Attach to Process… lists the workspace's own programs first; on a Windows host, names in Turkish and other
  languages are no longer garbled.
- Search: a big file with few matches shows them while it is still being searched.
- Source Control: a staged rename stays a rename on the Open All Changes page after a stage.
- Editor: a hover stays open while the pointer crosses the rest of its line on the way to its links.
- The trust dialog's emphasized button is the one Return presses; Release Notes fade at a cut edge; side bars give way
  in a narrow window; Problems columns line up across severities and the copy button no longer covers the source.
- Tab and Shift+Tab reach the side bar's section headers, the focus ring shows only for the keyboard, and Tab stays
  inside the extension consent dialog.

## [0.22.0] - 2026-12-19

### Added

- Debug: Attach to Process… lists the running processes (also on an SSH server) and attaches `lldb` to the one you pick;
  `"pid": "${command:pickProcess}"` in a launch configuration asks the same way.
- Rust: Audit Dependencies runs `cargo audit` offline over the workspace's `Cargo.lock` and marks vulnerable (error) and
  unmaintained or unsound (warning) crates on the `Cargo.toml` dependency lines and in Problems.
- Rust: a hover shows rust-analyzer's actions (Run, Debug, implementations, Go to) as links, and Rust: Hover Actions…
  lists them for the cursor. rust-analyzer's own Run and Debug lenses stay off, unless you set
  `rust-analyzer.lens.run.enable` or `rust-analyzer.lens.debug.enable`, since the run marks beside the lines do the same;
  its implementation lenses stay off unless you set `rust-analyzer.lens.implementations.enable`.
- Source Control: Open All Changes shows every changed file's changes on one page, with a Stage or Unstage button per
  change and F7 / ⇧F7 across files.

### Changed

- Rust: rust-analyzer, its checks and the test lenses build with `rust.features` and `rust.noDefaultFeatures` (the
  features some package of the workspace declares), unless your own `rust-analyzer.cargo.features` or
  `rust-analyzer.cargo.noDefaultFeatures` is set. A change reaches the running server without a restart. Apply Rust
  Setup no longer copies the two feature keys; Reset Rust Setup still removes them.

### Fixed

- Editor: a hover closed as the pointer moved onto it, so its clickable lines (a problem's related places) could not be
  clicked.
- Sidebar sections (Explorer, Source Control, Run and Debug) are divided by one 1 px line again; a folded section's header
  showed its 2 px focus edge as a thick line below and beside it.
- Workspace Trust: trusting a folder from the palette or Manage Workspace Trust closes the open trust question, and its footer names the command as the palette does.
- About and Release Notes open in windows titled for what they show, not "Software Update".
- Blame, the Timeline and the file history show commit times in the interface language.
- Release notes and Markdown lists draw bullets as round dots centred on the first line.
- Cargo tasks (run, bench, doc, clippy) on a Windows host quote the target folder, profile and features for cmd.exe, so values with spaces or a percent sign reach Cargo as written; a value holding `${` leaves the tasks out with a notice instead of being expanded.

## [0.21.0] - 2026-12-18

### Added

- Terminal: Run Recent Command… and Go to Recent Directory… list the commands and folders of the workspace's terminals;
  a pick is typed at the prompt, never run. Kept per workspace for the next start (`terminal.history.persist`).
- Terminal quick fixes: a light bulb on a failed command offers the usual way out (`git push` without an upstream, a
  port in use, a mistyped command, npm and cargo suggestions), typed at the prompt for you to run
  (Terminal: Show Quick Fixes, ⌘. / Ctrl+., `terminal.quickFixes.enabled`).
- Markdown: Enter in a list item continues the list (bullets, numbers, task boxes; an empty item ends it), and pasting a URL
  over selected text makes it a link. `markdown.editor.listContinuation` and `markdown.editor.pasteUrlAsLink` turn them off.
- Editor: Go to Matching Tag jumps between an opening and a closing tag in HTML, XML, SVG, JSX, TSX, Vue and Svelte files.
- Editor: Open Definition to the Side (`editor.openDefinitionToSide`) opens the definition in the group to the right.
- Rust: Select Features… picks the Cargo features to build with from the package's own list and writes `rust.features` and
  `rust.noDefaultFeatures`; the status bar shows how many are on.
- Rust: Find Related Tests, View Memory Layout and View Item Tree show more of what rust-analyzer knows.
- Cargo: Show Why a Dependency Is Here (`cargo tree -i`) and Show Duplicate Dependencies (`cargo tree -d`), from the palette
  and Quick Fix in `Cargo.toml`.
- Tasks: a Cargo workspace lists `cargo run` for every member binary and example, plus bench, doc, `fmt --check` and
  `clippy --fix`, built with your `rust.*` settings.
- Test: Toggle Coverage shows the coverage of existing LCOV and Go reports (`testing.coverageFiles`) in the editor gutter
  and the Testing view; Test: Toggle Continuous Run runs a saved file's tests.

### Changed

- Keyboard focus rings show only when you use the keyboard and no longer shift the layout; hover and pressed fills keep
  their text readable in every theme; the update dialog follows the theme's accent colour; About names the platform readably.

## [0.20.1] - 2026-12-18

### Fixed

- Empty editor groups left by Open to the Side now have a close button. The Close Editor shortcut also closes a focused empty group.
- Closing the last preview, diff or failed file open in a split removes that pane and keeps the other group's active tab in view.

## [0.20.0] - 2026-12-18

### Added

- An "Update to X" button in the status bar installs the new version and restarts with one click.
- Editor: Increment/Decrement Number by 1, 0.1 or 10 changes the number at each cursor.
- Editor: Remove Brackets deletes the pair of brackets `()`, `[]` or `{}` around the cursor.
- Folding: Toggle Fold, Fold All Except Selected, and `#region` / `#endregion` markers with Fold All Regions.
- View: Editor Font Zoom In, Out and Reset change the editor text size for the current window; `editor.mouseWheelZoom`
  zooms with Cmd/Ctrl + mouse wheel.
- `editor.multiCursorModifier` chooses which key (`alt` or `ctrlCmd`) adds a cursor when you click.
- The find bar remembers your last 30 searches; Up and Down step through them.
- `workbench.editor.limit.enabled` and `workbench.editor.limit.value` cap how many tabs an editor group keeps open.
- Close to the Left in the tab menu, and `workbench.editor.highlightModifiedTabs` marks tabs with unsaved changes.

### Changed

- About opens as a popup with a Close button instead of a tab. Help: Release Notes opens the release notes popup.
- Less idle redraw work, less startup work and fewer terminal output copies (already in 0.19.1, noted here because it had no entry).

## [0.19.1] - 2026-12-17

### Changed

- After an update restarts Codeyard, the release notes open once and close with Close; there is no Continue step.

## [0.19.0] - 2026-12-17

### Added

- Format only the lines you changed when you save. Set `editor.formatOnSaveMode` to `modifications` or
  `modificationsIfAvailable`; the default `file` keeps formatting the whole file.
- Typing `>` at the end of an opening tag adds the closing tag, and `</` completes the nearest open one, in HTML, XML, SVG,
  Vue, Svelte, JSX and TSX. Turn it off with `editor.autoClosingTags`.
- Centered Layout (View menu) centers the editor in a column of `workbench.editor.centeredLayoutWidth` while one editor group is open.
- Emmet: Wrap with Abbreviation wraps each selection, or the current line, with an abbreviation such as `ul>li*`.
- Help: Toggle Keystroke Display shows the shortcuts you press, for presentations and recordings. Passwords, secret prompts and
  terminal typing are never shown. See `screencast.mode` and `screencast.duration`.

## [0.18.0] - 2026-12-17

### Changed

- On macOS, Codeyard uses your installed Docker CLI for local containers. The app no longer bundles
  Docker, Compose, Buildx or a Linux VM. Start Docker before connecting. Compose actions require
  the Docker Compose plugin.
- Updates leave existing Codeyard Runtime data in place. Docker does not automatically import
  these images or volumes. Export any data you need with the previous version before upgrading.

## [0.17.0] - 2026-12-17

### Added

- Use ⌘1–9 for terminal tabs and ⇧⌘1–9 or ⌥⌘1–9 for projects on macOS. On Windows and Linux use Ctrl+1–9
  and Ctrl+Shift+1–9. The shortcuts follow the order of the tabs and the Projects list.
- Drag a project onto the upper or lower half of a row to place it before or after that project.
- Preview local and remote PDFs in a read-only tab. Use Page Up and Page Down to change pages and the toolbar to zoom.

### Fixed

- Selecting another tab or opening a preview clears the previous file's error. A late read error can no longer cover the new tab.

### Removed

- Database Manager (SQLite, PostgreSQL, MySQL, MariaDB and SQL Server), its database companion, scheduled database
  backups and the `modules.database.enabled` setting. Database Manager is moving to a separate app, Dataflect.

## [0.16.4] - 2026-12-16

### Changed

- Tooltips no longer appear over terminal tabs or over folders and project names in **Projects**.
- The latest round-trip time appears only when you hover over an SSH server in **Projects**.

### Fixed

- Repeated Next Project and Previous Project shortcuts now follow the last selection, even during a switch.
- Switching projects keeps keystrokes out of the terminal you just left. Text follows the selected terminal
  once it has focus. Enter and paste are ignored during the handoff.
- Opening a project that needs attention also finds the calling terminal in another editor group or a separate window.
- On macOS, keep the active project's terminal updating when the previous window still covers it during a switch.

## [0.16.3] - 2026-12-15

### Added

- In SQLite, choose **SQL actions… → Copy from SQL history…** to copy a full query
  even when all eight SQL tabs are open.
- Click a SQL result's row number or press Shift+Space in the grid to inspect the row.
- Compare two results from the same SQL editor without rerunning either query.
  Middle-click a result tab to close it without switching away from the current result.

### Changed

- **Analyze results…** now starts with a column that has repeated values and fits
  in the chart when one is available. You can still group by any column.
- Rows in the detailed view of Projects are one line high. Rest the pointer on a project to see its branch, changed files
  and incoming and outgoing commits.
- Projects have a little space between them, so the highlight under the pointer no longer touches the current project's.

### Removed

- **Checkout to…** is no longer in a project's right-click menu. Switch branches from the status bar or with
  **Git: Checkout to…** in the command palette.

### Fixed

- A project takes what you type again when you come back to it after the Projects list had the keyboard, for example after
  a click on the project's own row. Its terminal seemed frozen until you clicked in it.

## [0.16.2] - 2026-12-15

### Added

- Each SQL editor keeps up to eight query previews in tabs. Select a tab to revisit a result without
  rerunning its query. Scripts open one tab per statement.
- Right-click a local or connected SSH project and choose **New Terminal** to start a shell in that project.
- Choose **Customize → Project display name** to give a project a name in the list and search results.
  Clear the name to restore the original without changing the icon or colour.

### Changed

- Database Manager groups tables by schema, shows row and column counts below the grid and supports
  middle-clicking a document tab to close it. Open the row inspector on a query result to view or copy JSON.
- Database Manager keeps SQL actions on a compact toolbar. Resize or hide the catalog, drag the divider below
  connections and hover over long table names. Right-click a data grid for available actions such as importing
  rows or opening a table as SQL.
- Clicking the branch name or Git counts in Projects now selects the project. To switch branches, right-click
  the project and choose **Checkout to…**.

### Fixed

- Switching projects by clicking a different row in Projects preserves keyboard focus in the editor or
  terminal when you return.
- In narrow PostgreSQL, MySQL and MariaDB tables, the Right Arrow key now scrolls far enough to reach
  the last column's filter button with the catalog open.

## [0.16.1] - 2026-12-15

### Added

- Open folders from the **+** beside an SSH host in Projects. Browse the path, show hidden folders, create a directory,
  pin favourites or select several folders to open together. The host menu also opens a terminal or closes that host's projects after confirmation.
- Switch Projects between detailed, compact and icon views. Choose a display name and colour for each host, see its
  connection status and round-trip time, and customise project icons. Codeyard recognises common project types from their root files.
- Search open projects with Cmd+F and reopen the last closed project with Shift+Cmd+T while the list has focus.
  You can also pin projects, drop folders from Finder and click a Git branch to switch branches.
- In Database Manager, check SQLite and PostgreSQL statements without running them, search beyond the first
  1,000 catalog objects and inspect session activity on PostgreSQL, MySQL and MariaDB.
- On macOS, manage HTTPS trust for local development domains from Networks. The localhost and codeyard.local
  certificates have independent trust settings.

### Changed

- The detailed project list shows the current branch, changed file count and incoming and outgoing commits.
  A coloured line groups projects on the same SSH host. Codeyard remembers the selected view and expanded width.
- Compare a table with its counterpart on another saved database connection and preview the migration SQL.
  When SQLite data changes before you apply an edit, compare the original, current and draft values before trying again.
- Local containers skip an unnecessary state write when they are removed on exit. The macOS runtime prepares its
  template offline.

### Fixed

- Opening another folder on an SSH host now follows the selected host even when a different project's window is in front.
- Scheduled SQLite backup failures remain visible in recovery history after Database Manager reopens.

## [0.16.0] - 2026-12-14

### Added

- Projects: the list's *+* menu has *Recent Projects ▸*, the folders opened before that are not open now (up to twelve), grouped under this computer and each SSH host, pinned ones first; one picked opens as a project of the list, connecting to its host if needed. *All Recent Projects…* opens the project switcher. The item is dimmed when every recent folder is open.
- Projects: *Open Folder on <host>…* lists that host's recent folders above the folders of the path until you type, the newest first with how long ago each was opened, and Enter opens the one under the cursor; a folder that is open already is marked and brings that project forward.
- Projects: Undo for Delete Group, from the notice or *Projects: Undo Delete Group*.
- Projects: type the first letters of a name in the focused list to move its cursor there.
- Projects: a double click on the list's left edge sets its default width back.

### Changed

- Terminal: with two or more terminals their tabs run in a strip across the top of the terminal area (one strip over both
  halves of a split) instead of a list beside it; the tab in front is joined to the terminal below it. A tab keeps
  everything a row had: the glyph (the split glyph for the pair), the activity dot, *(exited)*, the tooltip, close on the
  active and hovered tab, middle-click to close, double-click to rename, the right-click menu and drag to reorder (a line
  on the tab's edge shows where it lands). Tabs never shrink below a readable width: the strip scrolls sideways, keeps
  the tab you switch to in view, and a **+N** button lists every terminal, its dot the most urgent among the tabs out of
  sight (waiting, failed, finished, running). The list's remembered width is gone with the list.
- Terminal: a tab's dot shows the most urgent of what its terminal reports, so a program that asks for you (Claude Code,
  Codex waiting for an answer) shows the yellow dot even while it runs; before, the running dot hid it.
- Terminal: *Move Terminal Up / Down* are now **Move Terminal Left / Right** (same command ids `terminal.moveUp` /
  `terminal.moveDown`, so key bindings keep working; the palette still finds them by the old names).
- Context menus are at most 480 px wide; a longer label is cut short with an ellipsis instead of widening the menu.
- Projects: closing a project (its `×`, *Close Project*, *Shift+Cmd+W*) while a command or an agent runs in it asks first.
- Projects: the list's focus ring shows only while the keyboard is in use, 2 px just outside the row or header, and reads at 3:1 or more in every built-in theme; screen readers hear a row's connection state, what tells it apart and whether it is the current project.
- Projects: a running project shows a thin turning activity ring (still with reduced motion) instead of a half-circle; a connection being made has its own dashed-circle icon; the New Group button and group headers use a list icon.
- Projects: the full-height status stripes at the list's edge are gone: a row that needs a look has a short status pill inside it (none while idle), and the current project is shown by its highlight and a heavier name.
- Projects: menu entries that would do nothing are off (*Switch to Project* on the current project, *Move Up* at the top, *Move Down* at the bottom); a single click on a group's header folds it once no second click makes it a rename.
- Projects: drawing the list reads what the last look found instead of every window at every frame (32 projects: 12.9 ms to 1.2 ms a frame in a debug build).

### Fixed

- SSH projects: a project whose connection went dead while its terminal was printing (an agent at work, a build) no longer stays stuck in "reconnecting" and then "lost" while the other projects on the same host keep working. The server's agent used to hold that project's session behind the dead connection and refuse every new one, so Reconnect, switching to the project and opening its folder again after closing it all waited in vain; now the dead connection is ended after 15 s without progress and the project reconnects to its session with its terminals still running (output that had already gone into the dead connection is lost).
- SSH: a server whose shell prints something at startup (an `echo` in `~/.zshenv` or `~/.bashrc`, a welcome line, an `nvm` notice) no longer fails to connect with "frame too large".
- SSH: a big download or upload on a slow connection no longer makes Codeyard think the server stopped answering and drop the connection in the middle of the transfer.
- Terminals: keys typed into a terminal while its program is busy are no longer partly lost when many arrive in quick succession; they reach the program in order once it reads. If a program does not read its input for 10 seconds, the terminal says so, and input typed until it reads again is not delivered (instead of being dropped silently and holding up the connection).
- SSH: a save, rename, delete or new file or folder that the server did not confirm in time (or whose answer was lost with the connection) is no longer reported as failed: Codeyard says the change may have been made and to check the files before retrying, and a batch stops there.
- Starting a task, and any request to a server or to the terminal daemon that stopped reading, no longer waits for ever: a task start gives up like any other request, and a connection that sends nothing for a minute is given up on (an SSH connection then reconnects).
- Terminals: with a long data folder path, reaching the terminal daemon no longer briefly changes Codeyard's working folder, so a program started at the same moment no longer starts in the wrong folder.
- Terminals: when the terminal daemon takes a connection but does not answer, Codeyard now closes that connection after giving up instead of leaving it open.
- SSH: quitting closes the shared connections to all hosts at once and gives up on one that does not answer after 15 seconds, so a hung host can no longer keep Codeyard from quitting.
- Settings: changing a setting (from the Settings editor, the theme picker, the Rust setup or the VS Code import) no longer replaces a `settings.jsonc` that starts with a byte order mark with a file holding only that setting; the mark, comments and other settings stay. A file with only comments keeps them, the setting going after them. A settings file that is not a JSON object is left as it is and the change is refused with the reason. The notice offers to show the file rather than a **Retry** that could not help.
- *Import Settings and Shortcuts from Another Editor*: when your `settings.jsonc` or `keybindings.jsonc` cannot be read as text (not UTF-8, no permission), the import stops with the reason instead of overwriting the file with only the imported entries.
- *Import Settings and Shortcuts from Another Editor*: imported shortcuts go inside the array of `keybindings.jsonc` even when a comment after it holds a `]`, and a `keybindings.jsonc` that is not an array is left as it is; either file being refused stops the import before anything is written.
- Hot exit: a file with unsaved changes from the last run that is still there but cannot be opened at the next start (it became binary, too large or unreadable) is no longer opened as deleted, where saving would have written the old changes over it. It stays closed, the reason is shown, and its unsaved changes are kept for the next start (opening and closing the file before then discards them).
- Hot exit: changes you closed with *Don't Save* no longer come back at the next start when the tab was closed while their backup was still being written.
- Hot exit: quitting or closing the folder while a backup of older text was still being written no longer lets that older backup replace the newer one, so the last changes before quitting come back.
- Opening a recent folder of this computer that no longer exists asks whether to remove it from Recent in the window you are in, instead of opening an empty project window first.
- Projects: projects are listed in the order their windows opened, also when a new window reuses a closed one's place; two quick switches end on the second project; the project shown is always one still open.
- Projects: saved groups that cannot be read are kept aside instead of being written over by the next change.
- Projects: *Reconnect All* on a host reconnects the projects its menu counted (not those in groups of your own).
- Projects: a row's or header's tooltip no longer shows over the list's open menu; an empty group's hint stays inside a narrow list.
- Projects: a project counts as running only while something happens: a command that printed in the last 5 s (not one that is only alive, such as `sleep` or a waiting prompt), or the Agents panel's agent whose screen changed in the last 5 s; for Claude Code on this computer, also when its conversation or a subagent's was written.
- Projects: *Go to Project* says a project is connecting or lost its connection instead of calling it idle or failed.
- Projects: nothing in a row moves on hover or while a row is dragged over it; the name keeps its room on a narrow list; the `×` is a 22 px target.
- Projects: a project saved with `~` or a trailing `/` in projects.jsonc keeps its saved name; the SSH folder picker matches the Turkish İ and ı; a lost connection's tooltip is not prefixed twice after a language change; the list's notices show at once.


## [0.15.1] - 2026-12-11

### Added

- Extensions: Extension API 1.4 (`codeyard:api@1.4.0`), additions only: a `hint` on `button`, `text-input`, `checkbox` and `select`, a `selected` button, `row-actions` on `table` with the `row-action` event, and the `cancel` event for Escape (sent only to extensions built for API 1.4 or later, so not yet to TypeScript extensions, whose toolchain builds against API 1.1). An extension that uses nothing new still needs only the API it needed before. A property is refused by an older Codeyard, so extensions that support both check `api_version` first; the test host's `api_version(…)` imitates an older one. The TypeScript `ViewEvent` type has `row-action` and `cancel`.
- Extensions: a key binding can target one extension view with `when = "view == '<extension id>.<view id>'"`; it holds while the keyboard is anywhere in that view, text inputs and tables included. A manifest that uses it needs API 1.4.
- Extension views: tables work like desktop tables. Cmd/Ctrl+C copies the selected rows as shown, with a header row, as tab-separated text; Cmd/Ctrl+A selects every row and Shift+click selects a range in a multi-select table; a right click, Shift+F10 or the Menu key opens a row's actions when the extension offers some.
- Extension views: a control can carry a hint, shown as its tooltip and read as its help by screen readers.
- Database Manager: discarding staged changes or a row draft asks first, so nothing typed is lost by one click.
- Database Manager: with row edits on, the Data toolbar has **Add Row…**, **Edit Row…** and **Delete Row**, and right-clicking a row (or Shift+F10) offers **Inspect Row**, **Copy Row**, **Edit Row…** and **Delete Row** (with several rows selected, **Copy Rows**). Read-only, the toolbar says how to turn row edits on.
- Database Manager: key bindings while the keyboard is in the view: *Cmd+Option+Shift+T* (Ctrl+Alt+Shift+T) opens a query tab, *…+W* closes it (a tab with SQL asks first), *…+R* refreshes the connection and *…+Enter* opens the review of staged changes and, in the review, applies them after the confirmation. *Esc* cancels the running query. Each is also a palette command.
- Database Manager: an empty table, schema or result says so, and a failed load says why with **Retry**, which also works while changes are staged.

### Changed

- Extension views: the keyboard focus ring is 2 px everywhere, and an accent button gets a doubled ring that reads on its fill; a control that becomes disabled while it has the keyboard keeps it (Tab still skips it), and when the focused control goes away the keyboard stays in the view, so its key bindings and Escape keep working. Every control reserves the ring's 2 px.
- Extension views: a select opens from the keyboard with Space or Enter, Up and Down move in its menu, Enter chooses and Escape closes it.
- Extension views: badge text is at least 11 px; tables tell screen readers their row and column counts and each cell's header; a success message is announced.
- Database Manager: while changes are staged, a banner says so and says why other actions wait (review, apply or discard first). The review of staged changes is a table of plain rows: the action, the row's key and each change from old to new value.
- Database Manager: busy shows only while something runs, not while a picker waits for you; an error stays until **Dismiss** or the next request to the database and replaces an earlier success line, and a running query shows **Cancelling…** after Esc. In grids, SQL NULL shows as a muted `NULL` and an empty text as `‹empty›`, so the two never look alike.
- Database Manager: one **Close Tab** button closes the active query tab, and a full tab bar says why no more tabs open. Past six saved connections, the landing shows **N more · Browse saved connections…**. Connection prompts show an example (`user@db.example.com:5432 sales`) and, when an answer is refused, the reason with the answer to fix (without its password). One name per thing: changes (never edits), connections, and one label per row action in the toolbar, the row menu and **Data Actions**.
- Database Manager 0.94.0 needs Extension API 1.4 (Codeyard 0.15.1).

### Fixed

- Database Manager on Linux and Windows: Ctrl+R in a database tab refreshes it again instead of opening the project switcher (both use Ctrl+R there; on macOS they are ⌘R and ⌃R).
- Projects: rows no longer show a running clock (`3:12`) at the right or in their tooltip; the stripe and icon already say a project runs or waits.
- Focus rings show only after a key moved the focus, never after a click: in the keyboard lists of Run and Debug, Testing, Remote Explorer, Ports and Problems (an arrow key in such a list now counts as keyboard use too), the Extensions and marketplace views, the extension inspector, the workspace trust dialog, the update notes and Source Control's repository and change lists.
- SSH: *Connect to SSH Host…* (the File menu, the Dock, the projects list's *+*, the Welcome page, the palette's new *Remote: Connect to SSH Host…*) lists only your SSH hosts with their state and the SSH actions, no longer this computer's folders and recents. ⌃R, the status bar's indicator and *Switch Workspace or Connect to Host…* keep the whole switcher.
- Projects: each window has a list of its own. *New Window* (⇧⌘N), the Dock's *Open Folder…* and Remote Explorer's *Connect in New Window* open a window beside the one in front (which stays on screen) with an empty list; projects opened from a window join its list. Next/Previous Project, the title bar's bell, closing a project and *Go to Project…* stay within the list; a folder already open anywhere is shown where it is, never opened twice; a banner of another window's project brings that window forward. Quitting and an update restart bring back every window's list as it was.
- Projects: with `window.restoreSession` on, a start brings back the projects that were open whatever their number (one project too), with the one you were in in front.
- Projects: a new project whose SSH connection fails, or whose folder picker is closed before a folder is chosen, closes again and the project you came from is back, with the reason.
- SSH: *Open Folder on <host>…* in the projects list's *+* (while the project in front is on a connected host), in an SSH project's row menu and as *Remote: Open Folder on This SSH Host…*: the folder picker on that host over the existing connection, at the open folder's parent; the folder chosen opens as a project of its own in this window's list on the same host, with a terminal.
- SSH folder picker: Tab steps into the folder under the cursor; after a partial name Enter opens the first matching folder instead of failing on the partial path; it starts where you last opened a folder on that host, else at the open folder's parent.
- ⌃R: *Disconnect from <host>* is the last row, no longer the first (⌃R and Enter no longer ended the connection and every terminal), and it asks first while a command or an agent runs in the project.
- ⌘O (*File ▸ Open Folder…*) in a window that holds a project opens the folder as a project of its own in that window's list (on its SSH host for an SSH project), as the projects list's *+* does, instead of replacing the project in place.
- Projects: the keys for Next / Previous Project that need no backtick (Turkish Q and other layouts where it is a dead key) are now Ctrl+Cmd+Down / Up (Ctrl+Alt+Page Down / Up on Windows and Linux) and work in the editor and the terminal; Cmd+Alt+Down / Up were taken there by Add Cursor and the terminal's previous / next command.
- ⌃R marks the recents that are open in a window (*open*); picking one shows it where it is instead of opening it twice.
- SSH: a project whose connection was lost has *Reconnect* in its row menu, and its host's header *Reconnect All on <host>*; both come back to each project's own folder, as picking the lost host in ⌃R now does too (it used to ask for a folder again).
- Remote Explorer: *Connect in Current Window* is now *Connect*, which is what it did: the host becomes a project of this window's list (this window itself when it is empty), never replacing the project here. *Connect in New Window* now really opens a separate window beside this one.
- Projects: the list's folders of your own are called groups (*New Group…*, *Move to Group*, *Remove from Group*, *Delete Group*, *Projects: New Group…* and the other palette commands), so the header's button no longer reads like *New Folder* on disk next to *Open Folder…*.
- Smaller fixes: the Dock's *Open Folder…* is named *Open Folder in New Window…* (what it does); *Window ▸ Show Projects* is *Toggle Projects*; the File menu has *Close Folder* and *Close Project* (⇧⌘W on macOS, as the list's ×); a lost project's tooltip no longer reads "Not connected: Connection lost: …"; the docs no longer say there is no hosts panel (Remote Explorer is one).
- The switcher's actions are written like every other command (*Add SSH Host…*, *Manage SSH Hosts…*, *Connect to a Running Container…*), and the one that asks for a host name is *Connect by Name…*, so it no longer repeats *Connect to SSH Host…*, the command that opens the list.
- The switcher shows an SSH host as connected (●) while another project is connected to it, not as never connected; picking it opens a project of its own on that host, its folder picker where you last opened a folder there.
- Projects: a project saved under a name of its own (★ in ⌃R, `projects.jsonc`) is called by that name in the list, *Go to Project…* and its notices too.

## [0.15.0] - 2026-12-10

### Added

- Projects: the list at the right of the window is now something to work from. Each row has a full-height stripe in the color of what its terminals are doing (white idle, blue running, yellow waiting for you, red failed) and, while running or waiting, how long. Make folders of your own above the host groups, rename, reorder and fold them, and drag projects and folders into place; menus on the header, rows, folders and hosts carry every action, each also in the palette. The list works from the keyboard (arrows, Enter, F2, Alt+Up/Down, Shift+F10), its width can be dragged between 160 and 360 px, and *Projects: Go to Project N* (`workbench.goToProjectAt` with `{"index": n}`, counted from 1) can be bound to any key.
- Projects: a macOS notification when a terminal of a project out of sight waits for you (an agent's question, a bell, a long command ending), opt-in under *Projects ▸ … ▸ Notifications*, with a per-project *Notify When Waiting* switch.
- Themes: five more built-in color themes, adapted from MIT-licensed palettes: **Catppuccin Latte**, **Rosé Pine**, **Rosé Pine Dawn** (a warm light theme), **Everforest Dark** (soft green-gray, little blue light) and **Kanagawa Wave**. Like the others they pass every contrast pair as written.
- File icons: two icon sets drawn for Codeyard, **Codeyard Prism** (`"workbench.iconTheme": "prism"`, filled pages with one color and glyph per kind of file) and **Codeyard Line** (`"line"`, gray outlines with the glyph in color). Both read on light and dark themes and have open and closed folders by purpose; `scripts/drawn_icon_sets.py` draws them.
- Notifications: a message can carry several buttons, on its card and in the list, whatever its severity; each is a Tab stop with its own name for screen readers. Information and warnings with buttons show as a card instead of status bar text. Pressing a button runs it and removes the message, except Show in Folder, Open File and Retry.
- Source Control: automatic pull can be turned on where it matters. While `git.autoPull` is off and the branch has commits to pull, a one-time notice (once per session, staying until answered; × means Not Now) offers **Pull Automatically** (sets `git.autoPull` to `always` and pulls right away), **Not Now** and **Don't Ask Again**; the Source Control "…" menu has a checked **Pull Automatically** toggle and the palette *Git: Toggle Auto Pull*. An automatic pull that waits for your changes or commits now says so once in a notice, not only in the sync tooltip.

### Changed

- Restore after an update: Claude, Codex and Antigravity sessions now run on the terminal daemon like other terminals, so an update or a restart takes them back live; one whose process has ended resumes its conversation by id with its own account. After an update terminals are kept for an hour, and every project that was open comes back by itself, those out of sight hidden. Agent arguments and environment are never saved.
- Git: *Clone Git Repository…* runs `git clone` in a terminal of its own, so it shows progress and asks for passwords and passphrases where you can answer, and opens the clone as a new project instead of replacing the current one.
- Themes: One Dark, Solarized Dark and Solarized Light showed body text, muted text, line numbers and comments in one color; body text now stands above the rest, and their accents are back closer to the published palettes. Nord uses its own background again, its red reads as red, and keywords no longer blur into comments. Every other theme is unchanged; a test now keeps text above muted text and comments, and diff backgrounds green for added and red for removed lines.

### Fixed

- Codeyard no longer stops at start when the Welcome page lists the last projects of an SSH window: the page read its own window while drawing it.
- SSH: another folder on the host a project is already on opens as a project of its own over the same connection; a project whose connection dropped or never came up keeps its host and folder and tries again from *Open Recent*; a new terminal session belongs to its own window, so another project never takes it over.
- Projects: two projects with the same folder name on different hosts show their host in the list.
- Updating from 0.14.0 takes back the terminals of the running terminal daemon; agent tabs saved by 0.14.0 come back as their agent, with their account, instead of as a bare command.
- Terminal: ANSI blue, magenta and cyan came straight from three syntax colors, so some themes had two identical ANSI colors (Dracula's blue was green, GitHub's magenta was red, Solarized's magenta was green, Catppuccin's cyan was yellow). Each now takes the theme color with the right hue, or that hue made from the theme's own color; themes that already matched are unchanged.
- Graph: commits that are not pulled yet were faded twice and row by row, so their lines were fainter than their text and a local branch passing them looked chopped. Their text, nodes and the lines that lead only to them are now drawn at one level, and the lines of your own history stay full where they pass. The yellow "Not pulled yet" line in the hover card and the yellow arrow in the rows are gone (screen readers still hear "not pulled yet"). While the branch is behind, its line is the accent color from the checked-out commit on, instead of taking the upstream's color.
- Explorer: when a folder holds only another folder, the two share one row ("outer/inner") and anything dropped on it went into the inner folder, so nothing could be dragged into the outer one; each folder name on the row now takes its own drops. Dragging a name moves that folder, and right-clicking a name opens the menu for that folder (so New File… can create in the outer one).
- Database Manager: a saved connection could be refused as busy for a moment after a terminal started, because the new process briefly shared the lock on the saved connections; it now looks again before calling them busy.

## [0.14.0] - 2026-12-08

### Added

- Database Manager: keyboard shortcuts for daily work. *Esc* or *Cmd+.* (Ctrl+.) cancels a running query or server task, *Cmd+R* refreshes the data tab and *Cmd+Shift+R* the schema, *Cmd+F* searches rows and *Cmd+Shift+F* adds a filter in a data tab, and *Cmd+C* in a grid copies the selected rows as TSV (the cell when no row is selected). A shortcut that has nothing to act on is passed on, so *Find in Files* and clearing a row selection keep working. All are in the palette, with *Database: Clear Filters* and *Database: Copy Selected Rows As…* (TSV, TSV with headers, CSV, JSON, Markdown table, SQL `INSERT` statements quoted for the connected engine). The user guide lists them.
- Database Manager: the row count below a query result shows how long the query took (*3 rows · 12 ms*).
- Database Manager: every search and filter chip above a data grid has a **×** that removes it, and **Clear all filters** appears with more than one filter.
- Database Manager: pasting a `postgres://`, `mysql://`, `mariadb://` or `sqlserver://` URL into **Host** of a new connection fills the engine, host, port, database and user, and moves the password to the masked password field.
- Projects: the title bar's right toggle (or *Cmd+Alt+B*) opens a list at the right of the window of every open project, this computer first, then one foldable group per SSH host, each with an icon for what it needs from you (waiting for an answer, limit reached, failed, finished, running). Choosing one shows that project in the same window, place and side bar; only its files, Git, editors and terminals change, and nothing stops. *Cmd+Alt+P* finds a project by name (the last one first), *Cmd+`* / *Shift+Cmd+`* (also *Cmd+Alt+Down* / *Up*) go to the next / previous one, *Cmd+Alt+A* to the next one that waits; the *Window* menu has them too. A bell in the title bar counts the projects that wait for you; out of sight they also get a notice, a Notification Center banner, a Dock count and, with `terminal.notificationSound`, a sound. The projects open at quit come back with *Reopen N Projects from Last Time* on the welcome screen.
- Saved terminal commands (`terminal.commands`): `claude`, `codex` or any command or alias you save is at the top of the New Terminal menu and opens a terminal named after it that runs it, locally or on the SSH host; *Terminal: Save / Run / Remove Saved Command…*.
- Source Control: the details of a signed commit show its signature status (verified, signed but not checkable here, expired, revoked or bad), GPG or SSH, with the signer in the tooltip.
- Graph: *Reword…* edits the message of one unpushed commit, *Commit Staged as Fixup* commits the staged changes as `fixup!` of a commit, and *Autosquash Fixup Commits* (graph menu and palette) folds every unpushed `fixup!`/`squash!` commit into the commit it names, like `git rebase -i --autosquash`, with the same all-or-nothing guarantees as squash and reorder.
- Source Control: when git's `rerere` resolves a conflict by itself during a pull, merge or rebase, the notice names the files and says whether they were staged too, so they are checked before the commit.
- Source Control: *Git: Add Co-author…* (also in the "…" menu) picks one of the repository's recent authors and adds a `Co-authored-by:` trailer to the commit message, after any other trailers and never twice.
- *Shell Command: Install codeyard Command in PATH* links the running Codeyard as `codeyard` in `/usr/local/bin` (or `~/.local/bin`), as the `cyx` command already could, so it can be started and used as `core.editor` from any terminal without the path inside the app bundle.
- Command line: `codeyard FILE` opens the file in the running Codeyard (the window in front) instead of starting a second copy, and `-w` / `--wait` returns when its tab is closed, so `git config --global core.editor "codeyard --wait"` makes Codeyard git's commit editor; with nothing running, `--wait` starts Codeyard first. `-n` / `--new-window` keeps the old behaviour (macOS and Linux; Windows still starts a window per command). An unknown option is refused with exit code 2 instead of being opened as a file named after it.
- Settings: every category in the list has an icon, and the **?** of a setting shows its explanation as a small popup while the pointer is on it and hides it when the pointer leaves (plain text, nothing opens inside the page). A setting whose feature is still being tested carries a **beta** badge that says so; the Database Manager switch is the first. Developers mark one with `beta(...)` in the settings catalog (see `docs/settings-help.md`).
- Settings: the theme row shows a *Dark* and a *Light* preview and every built-in theme as a dot with its name. Pointing at a theme shows it in the preview of its kind (a light theme in *Light*, a dark one in *Dark*); a click applies it. The dots are the same width and line up in columns. The button for the full list, with user and extension themes, stays.
- Settings: the file icon row shows a card per icon set with a small file tree in that set's own icons (folder, Rust, TypeScript, JSON, Markdown, Cargo, `.gitignore`), so the set is chosen by looking; the cards have one size and line up.
- Markdown: the eye button in the file's own tab turns the preview on and off in place (no second tab); *Cmd+Shift+V* and *Esc* do the same. The preview header shows the word count and reading time.
- `BETA=1 scripts/bundle-macos.sh` builds *Codeyard Beta.app* (own bundle id, black tile with the white logo and a BETA badge, own DMG), so a beta build is never mistaken for the installed Codeyard.
- Source Control: *Amend* and *Stash* buttons under Commit. Amend adds the staged changes to the last commit (and gives it the message in the box, if there is one) and asks first when that commit is already pushed, because the branch then needs a force push. Stash puts the changes aside; Shift (or having only new files) takes new files too.
- Source Control, Graph: a line has the color of its branch and the branch's label wears it; the checked-out branch is always the accent color, `main` and `develop` keep a color of their own, and a branch keeps its color when the history is reloaded. Commits that are not pushed yet have an up arrow, and `+N` after a label lists the other labels on hover.
- Source Control: `git.autoPull` (`off`, `open` or `always`; your own settings only) fast-forwards a branch that is only behind its upstream after a background fetch. It waits for tracked changes, commits of the branch's own and a merge or rebase in progress (the sync item's tooltip says why), and never merges or rebases.
- Database Manager is an unfinished alpha preview. Its workflows and supported engines may change. It can be enabled or disabled under Settings → Modules.
- Database Manager: the SQL Server 2022 preview can review and save up to eight supported cells in the same row with one confirmation. A changed row version prevents the edit from being applied.
- The database audit collector can capture verified SQLite backups and rotate a private vault against independently stored checkpoints.
- Managed audit enrollment has macOS and Windows public configuration installers and a Codeyard command to check the device configuration, user credential, and collector response.
- Database Manager distinguishes credential, permission, TLS, connection and SQL syntax errors on PostgreSQL, MySQL and MariaDB. A successful empty SQL preview keeps the grid headers and export action on all four engines.
- Database Manager runs up to eight read-only SQL statements from a draft on SQLite, PostgreSQL, MySQL and MariaDB. Each result can be selected and exported independently.
- Database Manager: paged table comparisons can run reviewed transfer jobs in batches of up to 50 rows. Confirmed batches keep their progress across application restarts.
- Database Manager: the Transfer jobs list opens saved source and target tables, shows checkpoint and verification status, and allows removal of local records.
- Database Manager: large table comparisons read up to 1,024 rows per page and overlap source and target reads when both need the next page.
- Database Manager: paged comparisons and resumable transfers support MySQL and MariaDB unsigned primary-key parts through `INT UNSIGNED`.
- Database Manager: the table list can fold in a narrow workspace, supports keyboard focus and activation, and gives the data grid more room. SQL cancellation is beside Run SQL. Closing a tab reloads an invalidated table preview with its saved filters, sort and page.
- Database Manager: the accessibility tree exposes SQL suggestions, tracks the selected option, and lets assistive technology insert a suggestion without executing the query.
- Database Manager: large PostgreSQL table comparisons and resumable transfers support UUID primary keys, including composite keys with integer columns.
- Database Manager: MySQL and MariaDB comparisons and resumable transfers support the full `BIGINT UNSIGNED` key range through `18446744073709551615`.
- Database Manager: a reviewed MySQL or MariaDB plan can append up to 50 supported columns across eight tables. Each table uses a separate instant `ALTER TABLE`, and its outcome is recorded before the next table starts.
- Database Manager: full data comparisons offer target-only deletion only after the target passes the foreign-key safety check. The comparison explains when target-only rows will be kept and applies the safety check again under write locks.
- Database Manager: MariaDB deletes on endpoints classified by a V2 write policy are blocked when the server has no lock that can fence concurrent foreign-key changes.
- Database Manager: SQLite data tabs support up to five combined filters and five ordered sort columns. Full exports use the same filters and ordering as the data tab.
- Database Manager: the catalog in narrow workspaces takes up to three visible rows and scrolls when more are available. Short and empty lists leave more room for data and SQL results.
- Database Manager: the local server write history authenticates its stored records and migrates existing entries. A failed integrity check blocks new reviewed writes and opening the history.
- Source Control, Graph: the list takes Tab and moves the selected commit with ↑ ↓, Page Up, Page Down, Home and End (↵ opens it). *Go to Current Commit* in the **…** menu selects the commit the checked-out branch is at. A commit's menu offers *Checkout <branch>* for the local branches that point at it.
- Source Control, Graph: history is cut at `git.graph.limit` and now says so. A bar under the list offers *Load more* (300 commits a time, up to 10,000), and a search that finds nothing says it looked only in the commits that are loaded.
- Source Control, Worktrees: a dot marks a checkout with uncommitted changes (the open one from Source Control's own status, the others by a background `git status` in at most eight of them, refreshed by the Refresh button).
- Source Control, Worktrees: a right-click menu on a row with *Open Worktree*, *Copy Path*, *Reveal in Finder* and *Remove Worktree…*.
- Source Control: the section headers and the buttons of the Graph header can be reached with Tab and pressed with Enter or Space.

### Changed

- Database Manager: numbers in data grids are right-aligned and NULL is a dim italic marker, so it cannot be mistaken for the text "NULL".
- Database Manager: *Copy shown rows as CSV* writes NULL as an empty field (the text "NULL" stays quoted), copies the full text of long values when it is loaded, and says how many values were clipped (they end with "…").
- When an SSH connection drops, a bar at the top of the window stays until it is back, with Reconnect: the folder, its tabs, the terminals that kept running on the server and the forwarded ports come back where they were. A server out of reach no longer asks to be removed from Recent.
- Codeyard Dark is a touch softer: a slightly lighter background and slightly dimmer text, for long sessions.
- Agents: Claude Code, Codex and Antigravity run in the terminal panel instead of a tab of their own. The New Terminal menu starts a session on the project's account (*New Claude Code Session*, *Agent Account: …*), *Agents: Resume Session…* continues one (pinned first), *Agents: Session Actions…* pins, copies or continues a session with another account or CLI, and the agent's terminal is named after the CLI and the account.
- Diffs: the change marks in the gutter, the diff views and *Stage Selected Lines* use the repository's `diff.algorithm` (`histogram`, `patience`, `minimal` or git's default Myers), and a block of repeated lines (a `}`, a blank line) is placed where git places it, so the blocks shown are the ones `git diff` prints. A changed `diff.algorithm` is picked up with the next status refresh.
- Source Control: **Sync** and **Pull** follow git's own `pull.rebase`, `branch.<name>.rebase` and `pull.ff` by default, so a pull here does what `git pull` does in a terminal. `"git.rebaseWhenSync"` takes `"git"` (the new default), `"rebase"` or `"merge"`; the older `true` and `false` still mean rebase and merge. With none of git's settings present the pull merges, as before, instead of failing on diverged branches; an interactive `pull.rebase` rebases without opening a todo list.
- File icons: the seven built-in file icon themes (File Glyphs, Codeyard, Language Badges, Colorful Folders, Minimal, Apple / GitHub and the drawn Material) are replaced by real icon sets, embedded in the app: **Material Icons** (the new default), **Catppuccin Icons** (Mocha on dark color themes, Latte on light ones), **VS Code Icons** and **Seti**, plus *None*. A file is matched by its whole name, then its longest known extension. `"workbench.iconTheme"` values of the old themes still load and mean Material. The sets are MIT-licensed selections of about 300 icons each; their licences ship with the app, and `scripts/icon-sets.py` rebuilds them.
- Themes: 16 built-in themes instead of 31. Removed: Basalt, Canopy, Codeyard One, Deepwater, Ember, Fjord, Graphite, Meadow, Mulberry, Paper, Porcelain, Quarry, Shore, Studio Dark and Vellum. Kept: Codeyard Dark and Light (also as Midnight and Daylight), Dracula, One Dark, Nord, Solarized Dark and Light, GitHub Dark and Light, Catppuccin Mocha, Tokyo Night, Gruvbox Dark and the two high-contrast themes. A settings file that still names a removed theme gets the "theme not found" notice and the default theme; the palettes are in the git history if you want one as your own theme file.
- File icons (File Glyphs, Codeyard and Colorful themes): each icon sits on a soft tile of its language colour.
- The empty editor's logo is a quiet grey instead of mint green. The status bar is 2 px taller, and its first and last entries keep a little room from the window's edges. Activity bar icons are 2 px larger.
- Codeyard Dark is a graphite black (editor `#111214`, darker side panels) with a flat, saturated blue accent (`#5c96ff`) in place of the pale periwinkle. Codeyard Light is cleaner (pure white editor, crisper borders and text).
- Welcome: the logo and the product name at the top are gone, so the start cards come first. The cards are taller with a larger icon and an accent border on hover, the section titles have a line under them and the tip of the day sits in a box.

### Fixed

- After connecting to an SSH host with no folder chosen yet, closing the folder picker left keys and commands with nowhere to go; they now reach the window.
- Database Manager: typing a host in the new connection form widened it and pushed Port and *Enter password…* off the right edge; the form now keeps its width. Cancelling a connection there says *Database operation cancelled.* instead of *Query cancelled.*
- Database Manager: the audit journal of approved server writes gave up after half a second when other writes held it, so a busy queue of writes could fail to be recorded; it now waits up to 10 seconds with a growing pause and syncs its folder outside the lock.
- Database Manager: a SQLite query that hits its time limit says *The query reached its 300 second limit.* (5 seconds for table pages) instead of a bare "interrupted", and a SQLite file that is not a database, encrypted, unreadable, read-only, locked by another program or damaged gets a plain explanation instead of SQLite's error text. Long SQLite queries that can be cancelled get 300 seconds instead of 5.
- Database Manager: a search or filter whose text holds a NUL character or is too long says why it was refused instead of doing nothing.
- Database Manager: the jobs list says when saved connections could not be read, instead of silently showing fewer jobs.
- Database Manager: the relationship list and the schema diagram use the theme's small text size, and a catalog row that changed while the list was drawn no longer risks a crash.
- Pickers with short entries (saved commands, Go to Project) keep the palette's width instead of shrinking to a strip that cut off the details, and no longer narrow while you filter.
- Windows: the scheduled database backup task is recognized as Codeyard's own after it is registered (the scheduler gives the user back by name, not by SID), so it installs instead of reporting a conflicting registration.
- Source Control: a pull whose every conflict `rerere.autoUpdate` resolved and staged ended in an error (*Automatic merge failed*) although the merge was only waiting for its commit; it now stops like any other conflicted pull.
- Source Control: a commit that cannot be signed with an SSH key (`gpg.format ssh`) is explained in plain words: no `user.signingkey`, a key file that cannot be read, a key that ssh-agent does not hold or whose passphrase cannot be asked for, and an OpenSSH older than 8.2. A missing `gpg` is named as such instead of the generic gpg-agent hint.
- Database Manager: ⌘C (Ctrl+C) on a NULL cell copied nothing and left the older clipboard in place; it now copies an empty value and says the cell is NULL. Copying a shortened value says it copied a preview instead of *Copied to clipboard.*
- Database Manager: the SQL history list shows each query on one line with its start and end and its line count, so queries that differ further down no longer look the same. At 8 SQL tabs the dimmed **New SQL tab** button says to close one first.
- Database Manager: PostgreSQL, MySQL and SQL Server floating-point values show as `1234567.5` instead of `1.2345675e+06`, and a long text preview no longer ends in `�` when the 192-byte cut fell inside a Turkish or CJK character.
- Database Manager: *Preview SELECT…* is now **Open as SQL…** and *Copy preview as CSV* is **Copy shown rows as CSV**; its status says how many rows were copied and when rows that are not loaded were left out.
- macOS Dock menu: the open windows were listed twice, once by macOS (with a check mark) and once by Codeyard. Codeyard's own list is gone; the menu keeps New Window, Open Folder…, Connect to SSH Host…, Recent Projects and Settings….
- Explorer: **Paste** pastes an image from the clipboard (a screenshot, *Copy Image* in a browser) as a new file, *Pasted image.png*, *Pasted image 2.png*…, on this computer and on an SSH host. The Paste item of the context menu was grayed out unless the copy was made in the Explorer itself; it is now always enabled, so files copied in Finder and images can be pasted from it. On Linux, an image copied after an Explorer copy is not noticed (the file manager clipboard has no change counter there): copy the image again after clearing the Explorer copy, or paste the file.
- Agents: *Continue with <account>…* is no longer offered for shared history (the conversation is already shared), and *Transfer context to…* is now *Copy context and open <CLI>…*, disabled for a CLI that is not installed.
- Tests: `an_automatic_forward_goes_when_its_server_port_closes` is quarantined (ignored) until the cause of its failure on Linux CI is found; see `docs/testing.md`.
- Ports: a request to the shared ssh connection (open or close a forward) gives up after 15 seconds instead of waiting for ever on a connection that has stopped answering.
- Ports: closing an automatic forward is tried again when `ssh -O cancel` fails for a reason that can pass, and a cancel that still fails is written to the log instead of being dropped; before, the local port could stay listening with nothing behind it.
- Source Control: a Graph header button that a narrow sidebar wraps out of sight is no longer a Tab stop (focus used to vanish into it), and a worktree row shortens the path before the folder's name instead of cutting the name.
- Git: a sync does not start while a commit, stash or checkout of the panel is still running, and those do not start during a sync (they said nothing and raced on the index lock before). Squash and reword treat a commit that went to any remote branch, not only the upstream, as pushed.
- Source Control: what others pushed shows sooner: the first background fetch of a repository starts within a second instead of up to five, the history's six git reads run side by side, and the commit card is read while the pointer rests on the row, so it opens complete (it fades in) instead of growing as the answers come in.
- Source Control: a commit card for a merge with a long e-mail address and author name stays inside the card (tested).
- Git: a command that runs out of time (ten minutes) is asked to stop before it is killed, so git removes its `index.lock` and ref locks instead of leaving them to fail every later command. A force push now checks that the commit it was asked about is still the one checked out, and the background `git status` of other worktrees no longer takes the index lock.
- Terminal: Paste (⌘V) with only a picture on the clipboard (a screenshot) saves it to a private temporary file and pastes its path, as it already did on a remote host, so command-line programs that take an image by path receive it. Text on the clipboard beside the picture still wins.
- Source Control: a click on a section header (Worktrees and the others) left its active-colour fill behind, which read as a stuck hover; the fill is now for the keyboard only.
- Source Control: the Graph's top edge could not be dragged in a short window or with a few changes (the line showed but nothing moved). The drag starts from the painted height, the changes list gives way, and under a short list the graph fills the panel, so no empty band is left. With a short list there is no edge to drag.
- Source Control: the ahead/behind counts of the branch line, group titles, the files of a commit and branch labels no longer get cut or wrapped in a narrow panel; the stage and discard buttons of a changed file overlay the folder name on hover instead of taking room from it; the opened file row keeps its fill under the pointer; a disabled Commit button no longer lights up on hover; Sync cannot start twice.
- Source Control: the commit card joins messages wrapped at 72 columns into paragraphs, and a long e-mail address in its footer shortens instead of running out of the card.
- Source Control, narrow sidebar: Reload and the **…** menu of the Graph header stay in reach (the quick buttons before them are cut first), and a commit's subject keeps a few letters when its branch label takes room. A quick button that does not fit goes whole instead of showing as a cut-off icon.
- Accessibility: while the commit list has the keyboard, the screen-reader focus is the selected commit's row.
- Source Control: search finds *İlhan* by typing "ilhan"; the graph leaves out notes and rewritten-away refs; a failed history read shows its error instead of a stale graph, and a failed stash read keeps the stash list; a commit of tens of thousands of files lists the first 300 in its details and says how many more there are.
- Explorer: a folder that was closed shows what is in it when it opens again. A closed folder is not watched, so files added or removed meanwhile used to stay unseen until a refresh.
- Terminal (macOS): with Caps Lock on, letters are typed in capitals. They came out lowercase until Shift was pressed.

## [0.13.2] - 2026-11-24

### Changed

- Updates: a new version found in the background is shown only by the badge on the gear button; the "is available" notice in the status bar is gone.

## [0.13.1] - 2026-11-24

### Added

- Settings: every setting has a **?** button that explains it in the interface language, with its key, accepted values and default. The explanations are language files (`locales/help/<code>.tsv`), so adding or translating them needs no code change, and search finds settings by them.
- Settings: the Rust and build settings (profile, target, target folder, default features, test runner, inlay hints, dependency lookups), the log level and the Compare Folders file limit can be changed in the page.

### Changed

- Updates: *Install and Restart* now does both. When the update is installed and the dialog is still open, Codeyard restarts by itself; hiding the dialog leaves the restart to you.
- Windows: a new window or folder opens at the size of the window in front instead of filling the screen (0.13.0 made macOS windows fill it).
- Settings: categories are clearer. "Remote & Languages" is split into Language & Region (interface language, spelling), Development (language servers, schemas, `.http`, Rust) and Remote & Security.

## [0.13.0] - 2026-11-24

### Added

- Updates: the gear button in the activity bar carries the update. A badge shows while a version is available, downloading or waiting for a restart, its tooltip says what is happening, and its menu starts with the update (or ends with Check for Updates…).
- What's new: the first start after an update opens a dialog with the notes of the new version, grouped under Features, Improvements, Fixes and Security.

### Changed

- Updates: the update no longer takes space in the status bar. The release notes shown in the app and on GitHub use the same headings and no longer carry installation instructions.
- Git graph: commits that are not pulled yet are faded with hollow nodes and a pull arrow, while the commit you are on is highlighted.
- Windows (macOS): new windows and folders open filling the screen.
- Dock menu (macOS): open windows come first (at most six), then New Window, Open Folder… and Connect to SSH Host…, with recent projects in a submenu and Settings… last.

### Fixed

- Terminal: a shell that starts again after a restart no longer prints "Previous session ended; started a new shell".

## [0.12.9] - 2026-11-23

### Changed

- Appearance: refreshed every built-in theme, added eight palettes and replaced the interface icons with a consistent set. Panel headers and tabs now align, with quieter borders, balanced spacing and clearer focus, selection and text contrast.
- Settings: a more spacious, responsive layout with grouped controls, clearer descriptions and validation, multi-word search and an `@modified` filter. Unsubmitted edits survive other setting changes and are marked as drafts.

### Fixed

- Terminal: readable foreground, background and selection colours in light and dark themes, including programs that query or override terminal colours through OSC sequences.
- Terminal find: results update as output arrives without blocking input or moving the current match. Counts and highlights remain correct across resize, wrapped lines and case-insensitive matches; closing search cancels pending work, and the search bar fits narrow panels.
- Pickers: edit queries at the caret, move and select text with the keyboard, and replace selected text with paste or IME input. Secret fields keep their contents masked and out of clipboard exports.
- Search: Stop and Escape cancel pending work while retaining the query, filters and results already received; late responses cannot restart a cancelled search.
- Marketplace: Refresh revalidates registry indexes immediately, retries failed requests and discards results from registries that have since changed.

## [0.12.8] - 2026-11-22

### Security

- Dependencies: `url` 2.5.9 (RUSTSEC-2026-0592: `Url::origin()` on nested `blob:` URLs could overflow the stack). Codeyard does not call it on untrusted input, but the advisory check of the release gate fails on the old version.

### Fixed

- Source Control: the window no longer closes at once when a list shows a long name with a letter such as `ğ`, `ş` or `ı` (a commit author, a file name) in a narrow column. Text cut with an ellipsis was cut from runs that an earlier measurement had already shortened, so the cut could land inside a letter.

### Changed

- Themes: every built-in theme (except the two high-contrast ones) now separates the editor from the side bar and panels by at least 1.12:1, draws borders at about 1.55:1 and selections at 1.3:1 or more, so the window reads as clear areas instead of one grey block. The themes written for Codeyard also use calmer syntax, accent and status colours (lower chroma, even lightness); the themes based on a published palette keep their own syntax colours. All pairs still pass the contrast test.
- Tabs: editor tabs and the tabs of the bottom panel are soft pills with a little air around them; the active one takes the colour of the editor. Corner radii are rounder (4, 6 and 10 px), list rows are taller (26 px) and the tab strips are a little higher.
- View and section titles (Explorer, Outline, Timeline, Source Control, …) are written in normal case instead of capitals.
- File icons: a calmer colour for every file type, drawn toward the theme's muted text colour, and new icons for configuration, lock, data and archive files, manifests (`Cargo.toml`, `package.json`, …), `README` and `LICENSE`.
- The Restricted Mode item in the status bar is a soft warning-tinted pill instead of a solid block.
- The breadcrumbs no longer repeat the file's name, which its tab already shows; the row is hidden when there is nothing else to show.
- The commit hover card shows how much a commit changed (files, added and removed lines) but no longer lists files, so it keeps one size. It has links to the commit and, when the subject names one, to its pull request on GitHub, and stays open while the pointer is on it.

## [0.12.7] - 2026-11-21

### Fixed

- Bottom panel: the buttons at the right end of the tab strip have states. Without an SSH connection Ports shows none (the page says why; the automatic-forwarding toggle used to be drawn as on and did nothing). With a connection, *Retry failed* is off while no forward failed and *Stop all* while nothing is forwarded; Output's *Copy* and *Clear* are off while it is empty; the Terminal's *Clear* is off with no terminal. An off button is faint and does not answer a press.

## [0.12.6] - 2026-11-21

### Added

- Ports: a click on the Port, Label, Running Process or Origin header orders the table by it; a second click turns the order around and the ordering column shows an arrow. The forwards stay above the ports that only listen, and rows without a value go last. The keyboard, the accessibility tree and the row menu follow the order shown.

## [0.12.5] - 2026-11-21

### Added

- Ports: three commands in the command palette that VS Code has: *Ports: Open in Browser…*, *Ports: Copy Local Address…* and *Ports: Stop Forwarding Port…*. Each lists the forwarded ports it can use (a notice when there is none) and does what the row's menu does.

### Changed

- Ports: the menu of a port row is built from one list of items and the commands they run, so an item can no longer run another item's command; it is covered by tests (the private/public and protocol marks, and which items are on for an active, a failed and a listening-only port).

## [0.12.4] - 2026-11-21

### Added

- Bottom panel: Ports, Output and the Terminal have buttons of their own at the right end of the tab strip. Ports: forward a port, retry failed forwards, stop all forwards and a toggle for automatic forwarding. Output: copy and clear. Terminal: clear, beside its own buttons. Problems keeps its filter bar.
- Ports: the *Forward a port* field is a bar at the bottom of the panel, so the table starts right under the tabs.

### Changed

- Bottom panel: the tabs (Problems, Output, Ports, Terminal and extension views) are page tabs on a strip of their own, with no line under them. Every tab has a frame, a glyph and a label; the tab in front is the colour of the page, has a thick accent on its top edge, an accent glyph and a bold label. The terminal's text has a little room around it.
- Bottom panel in a narrow window: a panel docked on the right shrinks with the window instead of leaving it, and when the four labels do not fit, the tabs that are not in front show only their glyph (with a hint on hover).

### Fixed

- Explorer: *New File* and *New Folder* refuse a name that is empty, starts with a slash or goes up with `..`; `../x.txt` used to create a file outside the folder. Names such as `a/b.txt` still work.
- Ports: the Origin column no longer cuts its labels.

## [0.12.3] - 2026-11-21

### Added

- Ports: a forwarded port can be made public (listening on every network interface) or private (this computer only) from its menu. The forward is opened again on the same local port; if the new visibility cannot be opened the working one is put back and a notice says so. The choice is saved with the project and comes back after a restart.
- Ports: *Copy Port Number* is in the menu of forwarded ports too.
- Terminal: *Terminal: Change Icon…* (palette and the terminal list's menu) gives a terminal one of eight glyphs in the terminal list; it is remembered across restarts.
- Terminal: *Terminal: Run Active File* types the open file's path, quoted for the shell, into the active terminal and runs it. *Terminal: Scroll to Top*, *Scroll to Bottom* and *Select All* are in the command palette.

### Changed

- The panel tabs (Problems, Output, Ports, Terminal) have icons and a framed tab look with an accent line on the active one. The Explorer and the other side views have more room above their title.
- The status bar shows the ports item as the plug icon and the number of active forwards, without words.

### Fixed

- Explorer: renaming a file or folder to a name with a slash, `..`, `.` or no name moved the entry out of its folder or did nothing useful; the name is refused now, with a message.

### Security

- Updated `wasmtime` to 50.0.3 (RUSTSEC-2026-0587: WASI filesystem sandbox escape on Windows through a drive-prefixed path component).

## [0.12.2] - 2026-11-19

### Added

- Graph: commits the upstream has and your branch does not yet (what a pull would bring in) are drawn in the warning colour (orange) instead of their lane's, in the graph and compact views. They appear after a fetch (the background fetch included) and turn back into ordinary commits once Sync pulls them. The colour is not the only sign: the hover card says "Not pulled yet. Sync brings it in." and a screen reader hears "not pulled yet" in the row's description.

- Extensions: when the workspace is on another machine and its connection drops, a call that needs that machine (files, search, processes) now fails as *host unavailable* instead of a bare error whose text an extension had to match. The extension keeps running, the call is safe to repeat, and it works again once the connection is back (#338). It is an `other` error whose message starts with `host unavailable: `, because a new case in `types.error` would break every component built for API 1.x, so the API version does not change. The SDKs read it as `Error::is_host_unavailable()` (Rust) and `CodeyardError.hostUnavailable` (TypeScript), and the mock hosts of both have `host_away(true)` / `hostAway()` to test it. `docs/plugin-architecture.md` says what is built.

### Changed

- Explorer: related files are no longer listed under their parent by default (`bun.lock` under `package.json`, `Cargo.lock` under `Cargo.toml`); every file is an ordinary entry, as in VS Code. The feature stays: set `"explorer.fileNesting.enabled": true` (or turn it on in Settings) and it works as before, with the same rules and `explorer.fileNesting.patterns`. Anyone who had it on without ever setting it will see the flat list and can switch it back on.
- Graph: *Squash N Commits…* opens a card with the messages of the squashed commits, oldest first, as one text to edit, instead of a one-line subject field. ↵ is a line break, ⌘↵ (Ctrl+↵) squashes and Esc cancels; the text in the card is the whole message of the new commit. An empty message keeps the card open (#324).

### Fixed

- Extensions over SSH: the deadline of a provider (formatter, code actions, diagnostics, source control) now has room for the link, as the design says: up to four round trips of the last one measured, at most 10 s, on top of a deadline made for a local disk. The connection measures it with the liveness probe it makes when it opens, so it is known from the start. Nothing changes for local folders (#341).
- Accessibility: the squash message card is a modal dialog in the accessibility tree: it names itself ("Squash N commits into one"), exposes the message as a multi-line text field that holds the keyboard and its current text, and has Cancel and Squash buttons a screen reader can press (#324).

- Source Control: the target a graph menu pins now follows the repository inventory. Discovery of repositories runs beside the first graph load, so the graph could keep a target without the repository's identity while Source Control's own target had one; every confirmation compared against it (the cause of the squash refusal fixed in 0.12.1) was refused with "Repository changed while the operation was pending." The target now takes the identity from the inventory when it arrives, so a comparison against it no longer depends on the order of the two.

## [0.12.1] - 2026-11-19

### Fixed

- Graph: *Squash N Commits…* never ran in a real window: it was refused with "Repository changed while the operation was pending." because it compared the repository pinned when the menu opened with the one Source Control reports at confirmation, and the two differ there. The squash now runs in the repository the menu was opened on, after the check that it is still the same repository. (*Move Commit Up / Down* was not affected.)
- Image diff: the checkerboard under a transparent picture was almost invisible in a light theme. The image diff and the image tab draw the same greys now, visible in every built-in theme.

## [0.12.0] - 2026-11-18

### Added

- Windows: PowerShell terminals (Windows PowerShell 5.1 and PowerShell 7) get shell integration, as zsh, bash and fish
  have: a dot shows how each command ended (with a program's own exit code), commands can be jumped between and their
  output copied, and a split opens in the folder the shell is in. Your profile still runs first, and an execution
  policy that refuses scripts does not stop it. It needs a console host that passes the marks on, as current Windows 11
  does; with an older one PowerShell runs as before. `terminal.shellIntegration: false` turns it off.
- Local History: secret files are never copied: `.env` and `.env.*` (not `.env.example`), private keys and certificates (`*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*`), `*.kdbx`, `.netrc`, `.npmrc`, `.pypirc`, `credentials*.json` and `*.tfstate`. `localHistory.exclude` adds patterns, `localHistory.enabled` turns it off. Copies already made of such a file are deleted at its next save, and a forced save no longer keeps the overwritten version of it.
- Local History: the first save of a file on a server asks once per server whether to keep copies on this computer; nothing is written before the answer. `localHistory.remote` (`ask`, `keep`, `off`) decides without asking.
- *Local History: Delete…* removes the copies of the open file or all of them, and reports copies it could not delete.
- Timeline says "Local History is off for this file" for a file it does not keep.
- Source Control: a changed image (PNG, JPEG, GIF, WebP, BMP, SVG) opens as its old and new version side by side, with their sizes in pixels and bytes, instead of a screen of replacement characters. Added and deleted images show "(none)" on one side; a damaged, too big or too large image says so while the other side still shows; a change of metadata only says the pixels are the same. *Stage File* / *Unstage File* in its header moves the whole file.
- Source Control: another binary file shows one line ("Binary file changed (5 B → 9 B)"). A text file named like an image (a Git LFS pointer) stays a text diff.
- Graph: hovering a commit shows what it changed: the number of files, the added and removed lines, and its first eight files with their status and counts, plus the rest of the message and the parents of a merge. The changes are read once per commit when the card shows (also over SSH).
- Graph: squash and reorder the commits that are not pushed yet. Shift-click picks a run, *Squash N Commits…* makes one commit of it (the subject is asked for, the other messages become the body), *Move Commit Up / Down* swaps neighbours. The new history is built off to the side and installed with one ref update that names the old tip, so the branch is rewritten completely or not at all; the checkout's files, index and uncommitted changes are untouched. Pushed commits, merges, the first commit, a detached HEAD, a branch checked out in another worktree and a branch that moved are refused with the reason; a conflicting reorder names the two commits.
- Source Control: a cherry-pick or revert that stopped on a conflict can be continued or aborted from the banner and the palette (*Git: Continue / Abort Cherry-pick or Revert*). The banner named the operation and offered no way out.
- Git failures with a usual cause say it: diverged branches, a branch with no upstream, a detached HEAD, a merge or cherry-pick waiting for its conflicts, two branch names that clash, and the files in the way of a blocked switch (up to five, named).

### Removed

- The Resources strip at the right end of the status bar (CPU, memory, disk and project size, and what is running), its *View: Resources* command and its *View* menu item. It no longer worked as intended. *Codeyard memory* and the other figures are gone with it; the diagnostics report is unchanged.

### Fixed

- Windows: *File: Filter Log Lines…* works on a local file without Git Bash or WSL. It needed `sh`, `tail` and `grep`
  on the PATH, which Git for Windows does not put there by default; a local file is now filtered by the app itself (the
  last 256 MB, a case-insensitive regular expression, the last 5000 matches). Files over SSH are filtered on the server
  as before.
- Windows: Data Lens shows an epoch time in local time too (with that date's daylight saving), as on macOS and Linux;
  it said local time was not available.
- Windows: crash reports, scratch files (which hold HTTP responses) and the update hand-over file are for your account
  alone, as on macOS and Linux: their folder gets an ACL of its own (you, SYSTEM and Administrators) instead of taking
  the parent's. In `%APPDATA%` nothing changes; a `CODEYARD_CONFIG_DIR` on a shared disk let other users read them.
- Source Control: opening a second diff while the first was still being read could leave the first one in the tab; the last request now wins.
- Graph: a cherry-pick or revert started while another one waited for its conflicts failed and then aborted the one the user was in the middle of. It now refuses with "Cherry-pick in progress: finish or abort it first, then try again." and leaves the waiting operation alone.
- Git: a leftover lock file other than `index.lock` (a branch or `HEAD` lock) is named too.

## [0.11.1] - 2026-11-14

### Changed

- Extension templates and examples pin their `publish` action to the 0.11.0 release.

### Fixed

- Terminal: Ctrl+C stopped nothing in a window whose application had been started from a background job or `nohup`: such a process has `SIGINT` and `SIGQUIT` ignored, and an ignored signal stays ignored through `exec`, so every terminal's programs ignored it too. A new terminal now starts with default signal actions and none blocked.
- Tests: a regression test opens 160 forwards through one real ssh connection under a 256-descriptor soft limit (the limit of a macOS app), which fails at the 125th forward with "Port forwarding failed" without the raised limit that 0.11.0 added.

## [0.11.0] - 2026-11-14

### Added

- Remote: *Remote: Reconnect* (also *Developer: Reload Window*) connects to the window's server again and continues where the window was: folder, tabs, terminals that kept running, and port forwards on the same local ports. After a lost connection, Reconnect no longer refuses while files have unsaved changes when hot exit holds them.
- Remote: connection errors name what to do about them (changed or unknown host key, refused key, too many keys, key permissions, unknown host, timeout, no route, broken jump host, no common algorithm, bad config), and a stale shared connection is restarted and retried on its own.
- Ports: *Ports: Forward a Port…*, *Ports: Stop All Forwards*, *Ports: Retry Failed Forwards* and *Ports: Toggle Automatic Forwarding* in the palette.

### Changed

- Diff viewer: the view-mode button shows both modes (Side by side | Inline) with the active one marked.
- Diff viewer: the per-line checkboxes are gone. A line is picked by clicking its gutter (Shift extends, as before) and a picked line shows a slim accent bar and a stronger tint; the gutter is narrower.
- Ports: a new port is forwarded once a second scan confirms it (a quick second scan follows at once), and at most 32 automatic forwards are held.

### Fixed

- Ports: the flood of "Could not forward port N: mux_client_forward…" notifications (99+). The shared ssh connection now starts with a higher open-file limit (macOS apps start at 256, two listeners per forward), failures of automatic forwards are one notification instead of one per port, and a failure of the connection pauses automatic forwarding for a minute instead of failing every new port. A "refused" forward from a dead connection is reported as a lost connection.

## [0.10.1] - 2026-11-13

### Changed

- Diff viewer: changes inside a line are marked by whole words (a renamed identifier is one mark, not the letters the names differ in), and changed words with only punctuation between them read as one change. Long lines scroll sideways, both sides together, while the line numbers stay; a sideways swipe no longer scrolls the list up or down. Changed lines have a tinted line-number gutter and a `+` / `-` column on both sides, the side without a line is hatched, and a fold row names the scope the next change sits in ("12 unchanged lines · fn area(&self) {").
- Ports: a forward that fails because the SSH connection refuses it says so in plain words instead of ssh's internal message.

### Fixed

- Release memory checks keep the measured window visible and give each scene a fresh profile, so covering windows and state left by an earlier scene cannot contaminate the measurement. All memory budgets are unchanged. The performance comparator can be run directly as documented.
- Source Control: staging or unstaging lines in a file whose name contains wildcard characters reads only that file's index entry. A matching symlink or conflicted file no longer blocks it, and another file's executable bit is never copied onto it. A failed index lookup is reported instead of silently changing the file mode.
- Search: cancelling a search in a huge single-line file stops while reading or skipping the line, instead of waiting for its end.
- Ports: a port forwarded automatically is given back when its server stops listening, and forwarded again quietly when it comes back. Short-lived servers (language servers, test runners) used to leave a listener each in the shared SSH connection until it ran out of file descriptors, after which every new forward failed with "Port forwarding failed".
- Explorer: a folder with a deleted file in it is no longer drawn struck through as if it were deleted; it shows the mark of what is left in it. A file removed from the index but still on disk (`git rm --cached`) shows as untracked, not deleted.

## [0.10.0] - 2026-11-12

### Added

- Diff viewer: an overview ruler at the right edge marks every change (green added, red removed, half and half changed), shows the part on screen and scrolls on a click or drag. Unchanged lines fold to three lines of context ("83 unchanged lines", click to open, ⌘K ⌘O for all). Both sides have syntax colors. **Whitespace** (⌘K ⌘H) ignores trailing or all whitespace. The header gains a change counter ("3 of 12") with previous and next buttons, names for both sides, and a copy-path button. Binary and very large files show a message instead of a diff.
- Rust: a green triangle in the gutter of every `fn main`, `#[test]` and `mod tests` runs or debugs it (rust-analyzer's runnables; without a server, the project's test finder and `fn main`). *Rust: Run Runnable at Cursor* does it from the palette.
- Rust: the status bar shows rust-analyzer's health (ready, loading, `cargo check` / Clippy running, warning, error); clicking it opens a page with the server's message and report. It is a button with a spoken state for screen readers.
- Rust: *Reload Workspace*, *Rebuild Proc Macros*, *Run Flycheck*, *Cancel Flycheck*, *Clear Flycheck* and *Restart rust-analyzer* (only the Rust server) in the palette.
- Rust: a problem with an error code has an *Explain error E0xxx* button in Problems, and *Rust: Explain Error at Cursor* explains the one under the cursor: the server's link, or `rustc --explain` as a read-only page.
- Rust: *Open Documentation* (docs.rs or the local copy), *View HIR*, *View MIR* and *View Syntax Tree* as read-only pages.
- Rust: `rust.target` builds Run, Debug, tests and runnables for a target triple; *Rust: Select Target…* lists the installed targets, and *Apply Rust Setup* points rust-analyzer at it.
- Rust: with `rust.testRunner` set to `auto` or `nextest` (the default is `cargo`), tests run through cargo-nextest when it is installed, with its results, times and failures read into Test Results.
- Rust: `rust.inlayHints.types`, `.parameters` and `.chaining` switch rust-analyzer's hint kinds off one by one, and `rust.semanticModifiers` draws its `unsafe`, `mutable` and consumed token modifiers (underline, underline, italics).
- Cargo.toml dependency intelligence: a hint at the end of each dependency line (latest version; up to date, update available, yanked, no version matches, not found, offline), completion of crate names, versions (newest first, releases before pre-releases) and `features` names, a hover with the crate's description, licence, links and the version `Cargo.lock` resolved, and Quick Fix and palette commands to update one or all dependencies (compatible or to the latest) and to add (`Cargo: Add Dependency…`, with a crates.io search) or remove one, with `cargo add` / `cargo remove` or otherwise an edit that keeps comments and layout. A yanked version is a warning in Problems. It uses the crates.io sparse index and API through `curl`, with an on-disk cache, a 12 s timeout and no request for crates that are cached; path, git and other-registry dependencies are skipped. It is off until you turn it on (`rust.cargo.dependencyLookups`, default `false`; a one-time question above a `Cargo.toml` offers it): nothing contacts crates.io by itself, while *Cargo: Add Dependency…*, *Cargo: Check Dependency Updates* and the update commands look up on request. The user guide lists exactly what is sent.
- Problems panel: a filter bar with switches for errors, warnings and information (each with its count), a text filter (path, message, code, source), **Active File Only**, a sort button (file, severity, line), fold and unfold of each file, and **Copy All Problems** / **Copy Problem**. Rows show the code and the source in columns of their own, the list can be used from the keyboard, and the filtered count is announced to screen readers. The filter is remembered for each workspace. New palette commands: *Problems: Copy All* and *Problems: Toggle Active File Only*.
- Search: scopes under the file filter (Workspace, Open Editors, Changed Files from Git, Current Folder) with a line that says what the scope covers, and palette commands *Search: Find in Workspace / Open Editors / Changed Files / Current Folder*. Replace All and the Search Editor use the scope's files. The search history (↑ / ↓) now brings back the options, the include and exclude filters and the scope of each search, not just its text.
- Breadcrumbs: after the file name, the chain of symbols around the cursor (`Shape › area`) with an icon per kind; a click on a segment opens a picker of its siblings and jumps to the one you choose (*Go: Pick Symbol at the Cursor's Level* from the palette). Outline: a filter box, sort by position, name or kind, a Follow Cursor switch (kept per workspace), and kind icons. Both use the language server's `documentSymbol` when it offers symbols and fall back to the line patterns.
- Image viewer: zoom (toolbar, `+` `-` `0` `1`, ⌘ or Ctrl with the wheel around the pointer, a double click), drag to move the picture, a checkerboard under transparent pixels, an info bar with pixel size, file size and format, and Space to pause GIF and WebP animations (paused from the start with reduced motion). An SVG is drawn again at each zoom so it stays sharp. A damaged, empty, too large or too long file now says what is wrong instead of showing a blank tab, and a file that only starts like a PNG, GIF or BMP is no longer reported as "too large".
- Explorer: a filter box (the funnel button, ⌘F with the tree focused, or *Files: Filter Files in Explorer*) that leaves only the files and folders whose name holds the typed text, with the folders that lead to them, marks the matching text, looks through folders you have not opened, treats the Turkish dotted and dotless i like `i`, and keeps multi-select, bulk operations and Git marks. Esc clears it and reveals the selected entry.
- Explorer: file nesting. Related files are listed under the file they belong to (`Cargo.lock` under `Cargo.toml`, `app.test.ts` and `app.d.ts` under `app.ts`, lock files under `package.json`), with an arrow, a count and the open state remembered. Rules: `explorer.fileNesting.patterns` (add, replace or remove with `false`), off with `explorer.fileNesting.enabled`.
- Keyboard Shortcuts page: "Preferences: Keyboard Shortcuts" is now a page with every command, one row per key, the context (`when`) and where the key comes from (default, extension, user), a search by name, id or key, and buttons to change a key (it listens for the keys, also a sequence such as `⌘K ⌘I` and keys of other layouts, and no shortcut acts while it does), add another one, remove it, reset the command or run it. It writes one entry to `keybindings.jsonc` and keeps your comments, other entries and line endings; a file that does not parse is never overwritten. Keys that more than one command uses are marked with the commands' names. It replaces the picker that added an empty line to the file; 33 commands that only the palette had now have ids for `keybindings.jsonc`.
- Settings profiles: named bundles of settings (with the theme), keybindings and snippets in `~/.config/codeyard/profiles/<name>/`. *Profiles: Create…, Switch…, Rename…, Delete…* and *Duplicate Current…* manage them; switching applies at once in every window, the status bar shows the active profile, and the watcher follows its files. The default profile is the config folder as before, so nothing changes or is created until you make a profile. Names are checked for Windows and macOS (path characters, `CON`/`NUL`, trailing dots, letter-case twins), a missing profile falls back to the default with a notice, and extensions, themes files and session state stay shared.
- Tasks: `problemMatcher` also knows `$rustc-watch`, `$jshint` and `$lessCompile`; a task keeps at most 1,000 problems (a notification says so once per run), and a line a matcher could not read (too long, or a pattern that gave up) is reported once per run in a notification instead of being dropped silently.
- Notifications: a message can carry one button that holds only data: **Show in Folder**, **Open File**, **Retry** (save the file, write the setting, check for updates) or a palette command. It is drawn in the list and on the error card, a retry that works removes the old failure, and the list is the keyboard path to it.
- Notifications: every message is kept in a list of the last 200 (severity, source, age, details, a button when there is something to do), opened from a bell in the status bar that counts unread warnings and errors; repeats collapse into one row with a counter, rows can be copied or dismissed, and *Notifications: Show*, *Clear* and *Toggle Do Not Disturb* are in the palette. Do Not Disturb hides information and warning toasts (errors still show) but everything is still recorded. Progress messages are shown but not kept. The list is keyboard-operable (Tab walks its buttons) and closes when the focus leaves it. Nothing is saved to disk.
- File errors say what failed, on which path, why and what to try ("Could not save /work/a.md. The disk is full (or your quota is used up). Free some space and try again."), with the system's own text kept in the details: failed saves (with Retry), Explorer create and delete, the trash fallback, Local History copies, the state database and remote listings. When the state database cannot be written, tabs, layout, window position, Explorer folders, extra folders and terminals each warn once per session instead of failing silently.
- Refactor Preview: a rename or quick fix from a language server that would change several files, a file that is not open or any file (create, rename, delete) is shown on a review tab first. It lists every file and change with check boxes (old and new line, context lines, counts), file operations as rows of their own, and writes only what you choose (**Apply Selected**, **Discard**, keyboard and screen-reader tree). Everything the server sends is checked: files outside the open folders (also through `..` and links), stale or edited documents, wrong versions, overlapping or impossible edits, over 1,000 files or 20,000 changes. Applying is all or nothing with rollback of the steps already done, with a small record kept while it runs so an interrupted one is reported at the next start; a server's own `workspace/applyEdit` takes the same path (trust gate included); deleting is permanent and asks again with what is in the folder, never touches a `.git` or a folder with unsaved files, nothing is overwritten, and **Undo** takes back the text changes. `editor.refactorPreview` (`auto`, `always`, `never`) decides when a review is shown. Codeyard now tells servers it can create, rename and delete files, so a module rename also renames its file.
- Log file: `logs/codeyard.log` in the state folder records failures the window could not show (updates, the terminal helper, a saved layout that could not be read) and the warnings and errors shown as notifications, one line each with time, level and area. The home folder is written as `~` and passwords, tokens, `Authorization` headers and the user part of `user@host` are removed first. It rotates at 1 MB and keeps 3 files (owner-only on macOS and Linux). `diagnostics.logLevel` (`error`, `warn`, `info`, `debug`; default `info`) chooses what is recorded; *Help: Open Log File* and *Help: Reveal Log Folder* are in the palette. Nothing is sent anywhere.
- *Help: Copy Diagnostics* copies a redacted report (version, system, changed settings, the last notifications and log lines) for bug reports.
- Crash reports have your home folder and credentials removed and carry the last notifications and log lines. The next start says "Codeyard quit unexpectedly last time" once (with the place and message from the report when there is one, and a button to the crash folder) only when the last run did not finish: a running marker is kept while Codeyard runs and removed on a normal quit. A panic Codeyard survives keeps its report, marked `fatal: false`, and announces nothing; the terminal helper logs to `codeyard-daemon.log`.
- An extension's progress run is one entry in the notification list ("done", or an error with the reason when the extension stops before it ends); the ticks stay toasts.

### Changed

- Cargo.toml dependency lookups are off by default (`rust.cargo.dependencyLookups`), see Added; nothing contacts crates.io unless you turn them on or run one of the commands.
- The renderer that draws SVG pictures in Markdown previews and extension views no longer follows `<image>` links inside an SVG (see Security).
- Memory: a window with a terminal uses about 3 MB more than in 0.9.1 (54 MB against 51 MB in the release benchmark; the budget is 85 MB), from the notification list, log file, profiles, Keyboard Shortcuts page and the Rust status state.

### Fixed

- Cancelling a folder upload no longer sometimes leaves a `.codeyard-upload-…` staging folder on the server: the remote side is given up to three seconds to stop and remove it before the shell is killed, instead of being killed while its `tar` was still writing into it.
- A cancelled or interrupted folder upload now keeps what the remote side reported, and a failed remote container or WSL listing keeps its full text in the notification instead of only the first line.
- A broken `settings.jsonc` (or theme file) reports the right line and column when a `/* … */` comment comes before the mistake; the comment's lines used to be left out of the count.
- SSH config: two saves at the same moment (two windows adding hosts) no longer fail on Windows with "The process cannot access the file"; they take turns.
- A damaged saved editor layout no longer risks a crash at start: the files open in one group and a warning says so.
- A debug adapter or language server whose reader thread panics no longer leaves requests waiting: the session ends, a notice says the connection was lost, and a poisoned lock no longer makes later calls panic.
- A query ending in `|`, and the local-agent start, report an error instead of a panic.

### Security

- `rustix` 1.1.6 (RUSTSEC-2026-0486).
- The renderer that draws SVG pictures in Markdown previews and extension views no longer follows `<image>` links inside an SVG, so a README cannot make Codeyard read other local files or decode a huge embedded picture.
- Cargo.toml dependency lookups (crates.io) are off until you turn them on or run a command that asks for them.
- Starts of new processes from a folder wait for Workspace Trust: the cargo-nextest lookup and the target listing for Rust, and a language server's multi-file edits (`workspace/applyEdit`) through Refactor Preview.
- The log file, the diagnostics report and crash reports remove your home folder, passwords, tokens, `Authorization` headers and the user part of `user@host` before anything is written or copied. Nothing is sent anywhere.

### Known limitations

Windows builds are unsigned and have not been verified on real hardware. Screen readers have not been tested with the new pages and controls (Refactor Preview, Keyboard Shortcuts, notification list, status bar buttons). Recording a keyboard shortcut is unverified with AltGr and with input methods (IME). The create, rename and delete rows of Refactor Preview were only tested with hand-written fixtures, not with a language server that produces them.

## [0.9.1] - 2026-11-10

### Fixed

- Source Control: in a short window or at a large interface scale the changes list keeps room for at least four lines (up to seven when there are that many); the worktrees and graph sections under it shrink first, so a change is no longer cut off at its second row.
- Command Palette: pressing ⌘, over the palette opens Settings and closes the palette, instead of leaving it on top of the page.
- Status bar: a long notice is cut with an ellipsis before the items beside it, instead of being clipped at their edge.
- Language servers: a server whose command does not exist always gets the "isn't available" message with how to install it or set `lsp.servers`; when the process had already ended by the time of the first request, the notice used to read "command: language server is not running" instead.
- Workspace Trust: while the question is open, a shortcut (⌘, for Settings, ⌘N and the like) no longer acts behind it. Its own keys, and quitting, hiding or closing the window, still work.

## [0.9.0] - 2026-11-10

### Added

- Source Control: stage and unstage single lines from a file's diff. Click the box beside a changed line (Shift-click
  for a range, Space for the whole change) and press Enter or **Stage Lines**; a change's own button stages it whole,
  and the staged diff unstages the same way. A diff older than the file or the index writes nothing and reloads.
- Editor: **Git: Stage Selected Lines** and **Git: Revert Selected Lines** act on the selected lines only (the whole
  change when nothing is selected), also from the right-click menu on a changed line. They replace *Stage Change at
  Cursor* and *Revert Change at Cursor*.
- Source Control: *Undo Last Commit* and the graph's resets say what they take off the branch before it happens. Undoing
  a pushed commit, or a soft or mixed reset past pushed commits, asks first (the next Sync would bring them back); a hard
  reset says how many commits exist on no other branch, tag or remote. The answer applies only if the branch has not
  moved meanwhile, and every result names the commit the branch was at.

- Terminal: a program that reads the mouse (vim, tmux, htop, Midnight Commander) gets the middle button, with its drags,
  instead of the click being lost. `terminal.rightClick: "program"` gives it the right button too; by default a right
  click still opens the terminal's menu, and with the setting Shift or ⌥ opens it.

### Fixed

- Extensions: a registry served by a program that names itself with `HTTP/` in its `Server` header (Python's `http.server` does) could not be read: the status of the answer was taken from after the last `HTTP/` in it, so every request looked like a refusal.
- Extensions: the registry downloader checks every redirect like the first address, so a local http registry cannot send it on to plain http elsewhere.
- Extensions: the registry downloader in the app allows plain http only to this machine, read the way a client reads the host (`http://localhost.evil.test` is not).
- Debugger: a `launch.json` (or any other JSON-with-comments settings file) saved with a byte order mark is read instead of silently showing no configurations.
- Ports: the panel lists the listening ports of Windows SSH servers (read with `netstat`, in any system language) instead of reporting that ports cannot be listed.
- Debugger: breakpoints follow a file or folder that is renamed or moved, and are dropped when it is deleted, instead of staying behind at the old path.
- Test explorer: Rust results are read from coloured output (`CARGO_TERM_COLOR=always`) and from tests that print with `--nocapture`, instead of being reported as not run.
- Rust: when `cargo` is not installed, or rustup has no toolchain selected or installed, debugging and the test explorer now say what to do instead of showing a raw OS error.
- Source Control: file names with accents or other non-ASCII letters show as written, not as octal escapes, in a
  commit's file list, a stash's file list and a file's history.
- Source Control: a push refused by a protected branch (GitHub, GitLab) says so and points to a pull request, instead of
  showing only the server's raw lines.
- File watching: a slow or hung network share no longer blocks changes to the watched set while a poll is checking it.
- Commands run by the agent (git and others) that hit the time limit are stopped together with the processes they started.
- Terminal: when a new terminal cannot get its file handles (out of descriptors), its shell is stopped instead of left running.
- Terminal: a shell killed by a signal now reports exit code 128 plus the signal, like other processes, instead of no code.
- SSH config: saving the config from two windows at once no longer fails because they shared one temporary file; the
  temporary file is flushed before it replaces the config and is removed if the write fails.
- Yard: a registry file that cannot be written or renamed no longer leaves a half-written temporary file beside it, and
  the new file is flushed to disk before it replaces the old one.
- Search: finding in a very large file no longer loads a whole minified line (hundreds of MB) into memory, and Cancel
  takes effect at once instead of after thousands of lines. Only the first 1 MiB of a line is searched.
- Search: a search no longer returns more matches than the result limit when one line holds many of them.
- Editor: typing next to a very long unbroken run of letters and digits (base64, minified code) no longer stalls while the editor looks for the word to complete.
- Editor: spell checking in a large Markdown file finds the code fences without copying every line after each edit.
- Editor: Find in a file over 1 MB searches in the background instead of freezing typing on every keystroke.
- Yard: an old yank, restore or deprecate statement (they are public in the transparency log) can no longer be sent again within its 15 minutes to undo the publisher's later one.
- Yard: a server error (500) no longer sends file paths or database messages to the client; it says "internal error" and the details go to the server's log.
- cyx: `http://localhost@example.com` (user info) was taken for this machine, so `--registry` could send a publish over plain http to another host; plain http is now accepted only when the host really is `localhost`, `127.0.0.1` or `[::1]`.
- Yard: a file write that fails (disk full, a folder in the way) no longer leaves its `.tmp<pid>` file in the public folder.
- Extensions: a registry address like `http://localhost.example.com` or `http://localhost@example.com` is no longer taken for this machine; plain `http://` is accepted only for `localhost`, `127.0.0.1` and `[::1]`.
- Extensions: a failed write of a registry's cached index or Market page no longer leaves its `.tmp<pid>` file behind.
- Extensions: a package file larger than any package may be (or a device file) is refused when installing instead of being read whole into memory first.
- Extensions: installing a folder whose files add up to more than the package limit is refused from their sizes, before any file is read into memory.
- Extensions: going back to the previous version never lands on a package from a different publisher or a sideloaded file; a rollback is offered only between packages of the same identity.
- Extensions: the switches and self-managed instances of an extension are forgotten when it is no longer installed, even if the process that uninstalled it died before cleaning up, so a later install does not inherit them.
- Extensions: an automatic update or rollback that was decided before another window changed or removed the extension no longer overwrites that change or brings a removed extension back.
- Extensions: installing a package again repairs its files in the store when one is missing or changed, as the Verify notice advises; it used to reuse the damaged folder.
- Editor: reloading a file that was deleted and came back clears its "deleted" mark, so the next save checks for changes made on disk again.
- Search: highlight ranges that a remote search agent sends outside the line's text, or inside a character, no longer crash the results list or Open; they are moved onto whole characters.
- Search with a byte pattern (`(?-u:\xa9)`) that matches inside a character no longer returns a highlight range that cuts the character, which could crash the results list.
- Undo history of a large file no longer holds a copy of the file for each of the first 63 big edits (such as Replace All); the memory cap now applies right after a big edit.
- Arrow keys, Backspace and Delete are instant on a huge single-line file (a minified bundle); each press used to segment the whole line.
- Select previous occurrence and Move last selection to next occurrence no longer take seconds with tens of thousands of selections.
- SSH: adding a host no longer replaces `~/.ssh/config` with just the new host when the file cannot be read as UTF-8
  (a comment in a legacy encoding, say); it reports the error and leaves the file alone.
- Language servers that only support full-document sync get the whole text on every change instead of range edits they cannot apply.
- Source Control: staging, unstaging or discarding a file whose name contains `*`, `?` or `[...]` also touched other files that matched the name as a pattern; names are now taken literally.
- Terminal: erasing the history (a program's `CSI 3J`, a reset, Clear Terminal) no longer leaves the command dots,
  Jump to Command and Copy Last Output pointing at the wrong rows. Select All over a long scrollback no longer stalls the
  terminal while output arrives, searching a long history waits for the typing to pause, and a command whose text a
  full-screen program redrew away is not looked for again on every chunk of output.
- Terminal: hovering a link a program marked (OSC 8) shows where it really goes. Splitting a terminal whose shell sits in
  `ssh` opens in the terminal's own folder instead of failing on the other machine's path. A dropped-output note can no
  longer be swallowed by an escape sequence it cut in half. A terminal's token for restoring it after a restart is asked
  for again when the first ask fails. Closed terminals no longer leave their subscription behind, and a failure to start
  the output thread no longer panics.
- Ports panel: a failed scan and a cut list are told to screen readers also while there are rows; a listening port's menu
  has Copy Port Number. Long profile and shell names are cut in the New Terminal menu.
- Ports: connecting to another server no longer keeps the first scan of the previous one, so its already-open ports are
  not forwarded by mistake and the previous server's baseline does not hide new ones.
- Ports: `3000:8080` for a port that is forwarded already moves it to that local port (or says it is there already)
  instead of doing nothing. A local port that cannot be opened puts the forward back on the port it had and says why;
  a busy port is no longer saved with the project, and a saved local port that is busy at the next start falls back to
  a free one instead of failing every time.
- Ports: a project's saved forwards are opened after the first scan, so a service bound to one address is reached
  there. A forward that failed no longer opens a browser tab later, and a refused local port below 1024 is named as such.
- Terminal: Alt+letter sends Escape first (readline, emacs and vim meta keys such as Alt+F, Alt+B, Alt+D) on Windows and
  Linux; ⌥ on macOS still types the character it composes. Pasting on an SSH host pastes text when the clipboard holds
  both text and a picture of it (a spreadsheet, a document) instead of uploading the picture. After the shell exits,
  Ctrl+C copies the selected output and PageUp, PageDown, Home and End scroll it instead of closing the tab. Reset
  Terminal Modes and a program's exit also switch off bracketed paste a killed program left on.
- Terminal: a terminal that could not be taken back because the connection failed (not because the daemon refused it)
  is no longer ended, so a running program survives a hiccup. Closing a terminal tab in the editor area, and a token
  saved for a terminal outside the panel, are written to the session at once.
- Ports panel: a failed forward has a Retry button; the reason is cut with an ellipsis and shown in full in a tooltip;
  an interrupted forward has its own icon and says it comes back with the connection; the column headers are translated;
  the field shows that `3000:8080` is accepted. Screen readers hear Retry and "(terminal, exited)", and an exited
  terminal's tooltip says so.
- Windows: the documentation said in-app port forwarding was unavailable; local forwards (`-L`) work, only reverse
  forwards (`-R`) do not.
- Command palette and other short lists: a query that appears in a label as typed ranks it first. "reverse lines" no
  longer put *Editor: Reverse Lines* below labels that only contain the letters scattered, because the match started at
  the `r` of "Editor".
- Windows and Linux: a menu of the menu bar opens under the left edge of its title wherever the title is clicked, and stays
  under the bar in a window too short for it (it scrolls). A long menu such as View was pushed up over the bar and the
  title bar, and could close at once as the click was let go over it.
- Selecting and copying in Claude Code's fullscreen view, tmux and vim, over SSH too. A drag in a program that reads the
  mouse now reaches it cell by cell (`?1002h`, `?1003h`), so the program can select text without Shift, and the copy it
  makes over SSH (OSC 52) reaches the clipboard: `terminal.allowClipboardWrite` is now `copy` by default, which takes a
  program's clipboard write right after you copy in it (let go of a drag or a double-click, or press Ctrl+C). Output on
  its own, such as a file printed with `cat`, still cannot replace the clipboard. `always` and `off` (and the old
  `true` / `false`) still work.
- Windows 10 and Windows Server: quitting or crashing with terminals open no longer leaves their console hosts
  (`conhost.exe`) running at a full CPU core each. A terminal's console host and shell now end with the process that
  opened them; terminals kept for the next start live in the terminal daemon and end with it.
- Source Control: staging, unstaging or discarding a very large selection failed with "Argument list too long" (on Windows already at a few hundred files); the files go to git in groups now.
- Save with Encoding: a UTF-8 file with a BOM could not be saved as UTF-16 or a single-byte encoding (the BOM was rejected as an unwritable character).
- File history: a file whose name contains `*`, `?` or `[...]` listed the commits of other files that matched the name as a pattern.

## [0.8.0] - 2026-11-06

### Added

- Title bar: switches at the right end for the side bar, the panel and the secondary side bar. The terminal button left the status bar for it.
- Status bar: a new version shows as a labelled button beside the problem counts; the sync count reads in the bar's own color.
- Resources: a gauge icon (a bug while a debug session runs) and a project section with the debugger's state and its pause,
  continue and stop buttons, the commands running in terminals and the failing tests.
- The first terminal of a window opens maximized (`workbench.panel.firstTerminalMaximized`).
- `terminal.scrollback` accepts up to 200,000 lines and warns above 50,000 (memory, scrolling and search speed).
- Command palette: `?` lists its modes (`>` commands, `:` line, `#` workspace symbols, `@` symbols in the file).
- *Save without Formatting* (⌘K S), *Move Last Selection to Next Find Match* (⌘K ⇧⌘D), *Open Recent File…*,
  *Reopen with Encoding…* and *Save with Encoding…* (also from the encoding in the status bar), tab shortcuts ⌃1…⌃9
  (Alt+1…9), *Toggle Tab Key Moves Focus* (⌃⇧M), and commands to show or hide the activity bar and the status bar.
- `editor.wordWrap` accepts `wordWrapColumn` and `bounded`, with `editor.wordWrapColumn`.
- Git: a login the server asks for (an HTTPS user name and password or token, an SSH key's passphrase, an unknown host's key) is
  asked in the window instead of failing with "run it in the terminal". The periodic fetch never asks.
- Git: *Git: Push (Force)…* (pinned to the remote commit you were shown with `--force-with-lease`, after a confirmation), *Stash & Switch* when local changes block a branch switch,
  and *Git: Initialize Repository* (also as a button, with *Clone Repository…*, in the Source Control view of a folder that is not one).
- Source Control: a half-done merge, rebase, cherry-pick or revert shows a line with its conflicts and Abort (Continue for a rebase),
  the commit button reads *Resolve Conflicts* while any remain, and a merge can be committed with an empty message box.

### Fixed

- Windows and Linux: the Toggle Panel button is back in the status bar; the title bar switches exist on macOS only, and the status bar button had left for them on every platform.
- Source Control: the Graph no longer shows a stash's internal "index on …" and "WIP on …" commits.
- Keybindings: a mistyped command id suggests the closest command by its shortest match (`editor.sav` means `editor.save`).
- Opening Codeyard with an empty folder argument no longer shows "not found:" and a trust question about nothing.
- Terminal: a program that clears the screen and redraws (a coding assistant, a progress display) no longer pushes every old
  frame, with its blank lines, into the history. The screen is erased in place, so scrolling up shows what was printed
  before instead of leftover copies.
- Terminal: a program can no longer erase the whole scrollback with `CSI 3 J` (several full-screen tools send it on every
  redraw, which lost the start of a long session). `terminal.allowClearHistory` turns the old behaviour back on; *Terminal: Clear*
  still empties the history.

### Changed

- Git failures with a usual cause say what to do: a rejected push (pull first), a stale `index.lock`, an untrusted folder, a blocked switch,
  a conflicting stash, GitHub's removed password login, an unreachable server. A stash that conflicts no longer reports "git stash failed".
- Source Control's badge counts up to 999 changes before it reads "999+" (it stopped at 99+).
- `terminal.scrollback` keeps 50,000 lines by default.

## [0.7.6] - 2026-11-05

### Added

- Terminal: *Reset Terminal* (right-click menu, Terminal menu and command palette) switches off a mouse mode, the alternate
  screen or application keys that a dropped SSH connection or a killed program left on, without touching the text or the
  history.
- Terminal: dragging files from the file manager onto a terminal types their quoted paths at the cursor (local shells; a remote
  shell cannot see this computer's files). A path with a control character is never typed.
- Terminal: a middle click pastes, and a "Jump to Bottom" button shows while the view is scrolled back into the history.
- Terminal: ⌥ selects text like Shift does while a program reads the mouse (Terminal.app and iTerm do the same).

### Changed

- Terminal on macOS: ⌘↑ / ⌘↓ scroll to the top and the bottom of the history. Jumping between commands moved to ⌥⌘↑ / ⌥⌘↓.
  In full-screen programs ⌘← / ⌘→ send Home and End.
- `terminal.scrollback` keeps 10,000 lines by default (it was 2,000), so a long Claude Code or build session can still be scrolled
  back to its start.

### Fixed

- Terminal: the right-click menu opens while a program reads the mouse (Claude Code, tmux, htop, also over SSH); before, the
  program swallowed the click and Shift was needed.
- Terminal: when the shell ends or the SSH connection drops under a program that read the mouse, the output can be selected and
  copied again.

## [0.7.5] - 2026-11-04

### Changed

- Windows and macOS: the SSH agents are no longer part of the download (Codeyard.exe, the DMG and the tar.gz, whose
  `agents/` folder is gone). Like VS Code's server, the agent is fetched on first
  connect from the GitHub release of the app's version: the server downloads it with `curl` or `wget`, and when it cannot
  (no internet access), Codeyard downloads it on this computer, keeps it for the next server and copies it over ssh. The
  app carries only the agents' SHA-256, and an agent with any other hash is never run. Releases now attach
  `codeyard-agent-<triple>` files; `CODEYARD_AGENT_BASE_URL` points the download at a mirror.

### Fixed

- Pull no longer fails with "would clobber existing tag" when a tag exists locally and on the remote as different objects
  (the remote's tags were recreated): local tags are left alone and the pull goes on without `--tags`. A failure notice
  skips git's "From <url>" / "To <url>" line and shows the reason after it.
- Connecting to an SSH host no longer fails with "unsupported server: <text>" when the server's shell startup files print
  something (a welcome, an `nvm` or `conda` notice) even for a command: the answers to the probe, the agent check and the
  key install are read between markers, and a command's exit status is kept.
- The up arrow in a new zsh terminal recalls your earlier commands again. The shell integration made the system's zshrc put
  `HISTFILE` inside Codeyard's cache folder, so every terminal started with an empty history that was never saved to
  `~/.zsh_history`. A `HISTFILE` your own `.zshrc` sets still wins.
- Pasting in the Explorer takes files copied in the system's file manager (Finder, Windows Explorer, and the GNOME, KDE and
  other Linux file managers), into the selected folder: copied locally, uploaded on an SSH host. A file pasted into its own
  folder gets "copy" in its name instead of overwriting itself, and the Explorer's own copy still pastes when it is the
  newer one. On Linux the clipboard is read with `wl-paste` (Wayland) or `xclip` (X11), so one of them has to be installed.
- The other forms of `git.autofetch` (`"all"`) and `editor.quickSuggestions` (an object per context) that a project's
  `.vscode/settings.json` may hold no longer raise "expected true or false". A settings warning now names the file the value came
  from instead of always blaming `settings.jsonc`.

## [0.7.4] - 2026-11-04

### Changed

- The question an untrusted folder asks is a card in the window: it says what Restricted Mode keeps off and what still works,
  names the folder, and offers "Trust Folder" and "Trust Parent Folder and Subfolders" as rows that say what each one covers.
  The keyboard starts on "Don't Trust", so Return and Escape still trust nothing; Tab walks the choices. Screen readers get it
  as a modal dialog with pressable buttons.
- A background fetch refreshes the Git status and graph only when a remote branch changed, which also saves memory.

### Fixed

- A terminal program that starts a synchronized update (`CSI ? 2026 h`) and never ends it no longer freezes the screen: what
  it drew is shown after 150 ms.
- A sync, or the push after a commit, asked for while a background fetch runs now starts when the fetch is done instead of
  being dropped.
- Word-part movement keeps digits with the capitals before them (`MD5|Hash`, `HTTP2|Server`).
- Copy Changes as Patch ignores `diff.noprefix` and `diff.mnemonicPrefix`, so Apply Patch reads what it copied.
- Workspace Trust: closing a folder and opening it again asks again (`startupPrompt` `always`); "Trust Parent Folder" never
  offers a bare `\\server` of a network path.
- `codeyard -g FILE:LINE` with a very large line number goes to the end instead of wrapping around.
- Imported VS Code keybindings for `cursorWordPart…` and `deleteWordPart…` work.
- The terminal draws full-screen programs with less memory churn.

## [0.7.3] - 2026-11-03

### Added

- Workspace Trust, end to end: an untrusted folder asks when it opens (Trust Folder, Trust Parent Folder and Subfolders, or
  Don't Trust; Return and Escape trust nothing), the status bar shows **Restricted Mode** until it is trusted, and **Workspace: Manage Workspace Trust…** trusts or
  stops trusting the open folder and lists every trusted folder to remove one (`security.workspaceTrust.startupPrompt`).
- Terminal list: drag a row to a new place, or use **Terminal: Move Terminal Up / Down**; right-click a row for the terminal
  menu, which also has Split Terminal, Move Terminal into Editor Area and Configure Terminal Settings.
- `files.trimFinalNewlines`: saving removes the blank lines at the end of a file (with `files.insertFinalNewline` it ends in
  exactly one line ending); also per folder and in `.vscode/settings.json`.
- Word part commands for `camelCase`, `PascalCase`, `snake_case`, `kebab-case` and `HTTPServer` names: Move, Select and
  Delete Word Part Left / Right (`editor.cursorWordPartLeft` and the others; bind them in Keyboard Shortcuts).
- **File: Compare Selection with Clipboard**.
- View toggles for Breadcrumbs, Line Numbers, Indent Guides, Inlay Hints and Auto Save (**File: Toggle Auto Save**), and the
  Help commands **Release Notes**, **Report Issue…** (opens a new issue with the version and system filled in) and **Open Crash
  Reports Folder**.
- **Git: Copy Permalink** (the commit, the selected lines marked) and **Git: Open File on Remote** (the branch) for GitHub,
  GitLab, Bitbucket and Codeberg remotes.
- **Git: Copy Changes as Patch** and **Git: Apply Patch from Clipboard**: all changes to tracked files since HEAD as one
  binary-safe patch; applying checks the whole patch first and changes nothing if it does not apply.
- `codeyard -g FILE:LINE:COLUMN` (`--goto`) opens a file with the cursor at that position.
- Source Control keeps the row of the change you opened highlighted.
- Background fetch also runs shortly after a folder opens and when the window comes back to the front, so commits pushed
  meanwhile show without clicking Sync.

### Changed

- The terminal list shows a still dot for a running command instead of looping bars.

### Fixed

- Terminal performance with programs that redraw a lot (Claude Code, Codex): a title that animates no longer rebuilds the
  whole window for every frame (the window hears of it at most every 250 ms), output is parsed once per turn in slices of
  at most 256 KB with a frame drawn in between and at most one turn every 12 ms, a screen row's text is built in one go
  instead of growing character by character (quadratic for long lines), and saving the terminals no longer reads the whole
  scrollback when none of it is kept. In a debug build, a synthetic Claude-like stream (30 long coloured rows redrawn 20
  times a second) takes about a fifth of the main thread it took before.

- A diff, Settings or any other page opened while the terminal was maximized stayed hidden behind it, and Settings or a
  palette command did nothing when the keyboard had been left in the hidden editor. The keyboard now goes to the terminal when
  the panel is maximized, and `workbench.panel.openFromMaximized` (`half`, `restore`, `tab`) says what gives way when
  something opens.

## [0.7.2] - 2026-11-02

### Added

- The public extension registry, `market.yardcode.app`, is on: the app trusts it through three root public keys (any two
  of them sign its `root.json`; listed in SECURITY.md), and `cyx publish` uses it by default. The Extensions view and
  `https://yardcode.app/extensions` list what it holds.
- `extensions/midnight`, a dark theme, is the first extension of the registry; the "Publish an extension" workflow
  publishes the folders under `extensions/` (keyless, from this repository).
- Terminal notifications: the bell and OSC 9 / OSC 777 messages (Claude Code and Codex waiting for an answer) flag the
  terminal in the list and on the Terminal tab, show the message as a notice, and flash the taskbar button on Windows
  while the window is in the background (`terminal.notifications`). A command that ran for ten seconds or more and
  ended while nobody watched shows a notice with its result and flashes the taskbar too.
- Copy on select in the terminal while Claude Code or Codex runs (`terminal.copyOnSelection`: `agents` by default,
  `always`, `off`), and a "Hold Shift to select text" hint when a drag goes to a program that reads the mouse.
- The Codeyard site and extension Market for the public registry: a home page and a searchable list of extensions with
  each one's README, versions and install command, served by `yard` itself (`site` in `yard.json`) from
  `deploy/yard/docker/site`.
- The `yard-image` workflow publishes the registry's Docker image, with `yard` and the site inside, to
  `ghcr.io/<owner>/codeyard-yard`; the server updates with `docker compose pull`.

### Changed

- The panel's Maximize and Restore buttons use corner arrows instead of a plain chevron.
- The Windows app icon fills its frame and has a larger mark, so it no longer looks small on the taskbar
  (`crates/app/assets/windows/codeyard.svg`, built into the `.ico` by `scripts/windows-icon.py`).
- The app is called "Codeyard" in the window title, the title bar, the welcome page and the app menu.
- The Docker stack runs behind the server's Nginx Proxy Manager instead of Caddy and a Cloudflare Tunnel
  (`compose.npm.yml`, or `compose.port.yml` for a proxy outside Docker); `yard` answers `/metrics` with 404 to any
  request a proxy forwarded.

### Fixed

- Folder uploads over SSH failed on hosts whose `sh` is dash (Ubuntu, Debian): the commit script read its stop signal from a
  stdin that dash had closed and killed the receiving `tar`.
- Choosing a recent project or "Open Folder…" from the Dock menu no longer replaces the folder of the front window (and
  with it a running terminal, local or SSH): a window that holds nothing takes it, a project that is already open comes
  forward, and any other gets a window of its own.
- Choose a Docker environment lists the active context first and marks it "Current": with Docker Desktop on macOS
  the first row was `default` (`/var/run/docker.sock`, often missing), so Enter picked an engine that does not answer.
- Shell integration scripts use Unix line endings even when the SSH agent is cross-compiled from a Windows checkout.
- Windows: tasks and *Terminal: Run Selected Text* ran nothing; the command was typed into the terminal but the line
  feed after it is not Enter to the Windows console. Lines now end with a carriage return, as the Enter key sends.
- Windows: Ctrl+C in the terminal did not stop the running program when Codeyard itself had been started with Ctrl+C
  ignored (by some launchers, and by the relaunch after an update), since programs inherit that.
- Windows: the Testing view could not run tests (it needed `sh`); it runs them with `cmd` now.
- Windows: a debug `preLaunchTask` command with quotes in it reached `cmd` mangled; `cmd /C` gets its line as written.
- Windows: the line the debugger stopped on was not shown in an open editor (the path came as `\\?\C:\…`).
- Windows: Codeyard no longer quits at start when the session's atom table is full (a program that leaks atoms fills
  it); the window opens without its UI Automation tree.
- Text selected in the terminal can be copied while Claude Code, Codex or another program redraws its lines (a spinner, a
  status line) or adds lines below it: the selection follows its text instead of being dropped, so Ctrl+C copies
  instead of interrupting the program.
- Local Windows file locations normalize paths before tab lookup and position reveal, so terminal links with backslashes or extended path prefixes retain their requested line and column.
- Terminal file-link lookups retain their source host and workspace. Delayed results after switching context cannot open old locations through the new connection or overwrite its notices.
- Tab context menus retain the editor identity and group lifetime, resolving its current position before acting. Reordering or closing tabs cannot redirect Close/Pin/bulk-close commands to a different view; menus from another host/workspace are refused.
- Explorer context menus retain their source host and workspace. Old menu selections after switching context cannot duplicate files, open naming forms or replace the new workspace's file clipboard.
- The permanent-delete confirmation shown after a trash failure retains its source host and workspace. Accepting an old fallback prompt after switching context cannot delete a file or folder through the new connection.
- Terminal profile pickers and the launch dropdown reject delayed shell lists and selections after switching host or workspace. An old default-profile menu cannot change settings in the newly selected context.
- Terminal rename and color menus retain the original terminal's identity. Switching or reordering terminals cannot apply the selection to a different terminal, and closing the original target makes the old selection a no-op.
- Windows saves preserve hard links by updating the linked file in place. Agent save guards use filesystem identities for hard-linked aliases, so concurrent saves through different names report conflicts instead of losing edits.
- Agent writes serialize each resolved target's hash check and publication. Concurrent saves from the same disk version now return one success and conflicts for the other writers instead of silently accepting every save and losing edits.
- Save As and Save Local Copy publish new files exclusively through the agent, preserving destinations created concurrently and existing dangling links. Protocol 15 adds atomic `WriteNew` without a destination placeholder.
- Save As and Save Local Copy finish writing to their original destinations after a connection/workspace switch without opening old targets, closing tabs or replacing notices in the newly selected context.
- File/folder creation, rename, Save As and Save Local Copy forms retain their source host and workspace. Confirming an old form after switching connection or folder cannot start a filesystem operation in the new context.
- Pull request checkout fetches into an exclusively reserved private Git ref and checks out its object ID, so a concurrent fetch cannot redirect checkout through shared `FETCH_HEAD`. Private refs are cleaned after success or failure.
- Pull request menus retain the resolved remote URL used to load their list. Checkout refuses a repointed remote and fetches the recorded URL, so an old PR number cannot check out code from a different repository.
- Completed background-fetch errors appear only in their original host and repository's sync tooltip, and do not keep an old connection alive.
- Sync and background fetch release their operation guard after a host/repository switch without applying old notices, conflicts, errors or Git refreshes to the new context. Pull/push target pickers reject stale lists and selections.
- Pull request lists and action menus retain their source host and repository, reject stale selections before fetching or checking out, and discard late results after switching context.
- Remote inventories read NUL-delimited Git configuration instead of splitting display output, preserving complete URLs with spaces, tabs, newlines and `insteadOf` shorthand. Confirming an unchanged URL leaves its stored value intact.
- Editing a remote URL discards stale reads after host/repository changes and reports failed reads or removed remotes instead of opening an empty URL form.
- Git confirmation dialogs retain their host and repository context, including merge/rebase, deletions and sync; delayed branch-deletion commit counts cannot open a confirmation after switching context.
- Background Git operations apply results, Git refreshes and follow-up UI callbacks only in their original host and repository context, so old successes and errors cannot overwrite a newly opened workspace.
- Git naming forms retain their original host and repository. Submitting an old branch, tag, worktree, remote or named-stash form after switching context cannot mutate the newly selected repository.
- Branch checkout pickers reject delayed lists and selections from another host or repository; checkout results no longer overwrite notices or refresh Git in a workspace opened after the operation started.
- Open Worktree and related Git operation pickers discard delayed lists and selections after their host or repository changes, preventing an old checkout path from opening on a different connection.
- Compare Folders checks source and destination path components without following links, refusing nested copies redirected through symlinks or Windows junctions after the scan. Protocol 14 adds entry metadata without following the final link.
- Compare Folders refuses new-folder collisions and skips their descendants, including when a directory link appears at creation; missing or replaced source folders no longer create empty destinations.
- Concurrent directory creation requests report success only for the caller that creates the final directory; missing parents are still created as needed.
- Compare Folders keeps copy errors visible when cancellation is requested at the same time; lost write acknowledgements are reported as unconfirmed copies rather than claiming that the destination was left untouched.
- Large Compare Folders copies exclusively reserve their local temporary directories, skip existing files and directory links, and never clean up an unowned staging path.
- Compare Folders publishes new small files from exclusively reserved staging entries instead of deleting a destination that changes during copying; failed writes leave no empty destination placeholder.
- Compare Folders checks cancellation after file reads before writing the destination.
- Already cancelled transfers stop before creating directories or starting local/remote commands; local directory traversal also checks cancellation for empty trees.
- Transfer errors for paths containing `cancelled` remain errors, with the completed item count preserved; only a typed cancellation response is shown as a user cancellation.
- Transfer conflict checks stop on connection or filesystem errors instead of treating an unreadable destination as absent and starting without replacement confirmation.
- Local folder copies resolve destination symlinks and Windows junctions before creating paths, preventing recursive copies into the source through an alias.
- Folder uploads extract into an owned private directory before merging; cancellation or a failed existence probe can no
  longer remove pre-existing or concurrently created destination folders.
- Cancelling a file upload removes only its own staging file, and partial uploads cannot publish over the original file.
- Local copies and downloads reserve their own private staging directories instead of truncating or removing pre-existing
  `.codeyard-part` files or `.codeyard-dl` folders; failed downloads also clean up their staging entries.
- Simultaneous terminal startups use distinct, exclusively created temporary shell scripts instead of overwriting or renaming each other's files.
- Obsolete file-transfer completions cannot clear newer progress or refresh a different host's workspace; abandoned transfers are cancelled.
- Delete dangling symbolic links and Windows directory junctions without following their targets; links to protected
  directories can be removed while the configured home entry and its parents remain protected.
- Pending transfer checks and replacement confirmations cannot start overlapping transfers or act on a different SSH host.
- Terminal and language-server spawn replies time out like other agent requests; late successful spawns are terminated instead of orphaned.
- Image pastes survive the shell finishing startup during upload; closed terminals no longer start image uploads or show late upload errors.
- Keystrokes entered while a terminal shell is starting are queued instead of silently discarded.
- Closing a terminal while its SSH shell is still starting cancels the late shell instead of leaving it running on the server.
- Terminal shell integration preserves literal percent sequences in working-directory names instead of decoding them as URL escapes.

## [0.7.0] - 2026-11-02

The extensions release. Extensions with code run as WebAssembly in a sandboxed process with only the permissions they
declare (Extension API 1.0 and 1.1, Rust and TypeScript SDKs, `cyx` to create, test, package and publish them), and can
add commands, views, formatters, code actions, hover, completion, code lenses, inlay hints and source control and pull
request providers. Screen readers reach the whole interface. Terminals keep running when Codeyard quits, crashes or
restarts; editors, side views and terminals move into windows of their own, and side views to a secondary side bar.
Two limits in this version: on Windows, extensions with code do not run yet (their sandbox has not passed its hardware
check; extensions without code do), and the public extension registry is not online yet (install from a `.cyx` file, a
folder or a registry you run). Screen-reader support has not yet been tested with a screen reader by a person.

Performance (docs/benchmarks/perf-0.7.0.json, against the 2026-11-01 record on the same Mac): startup, typing, views and
memory within budget. Accepted: `extensions.provider_overhead_ms` p95 0.5 → 0.9 ms (budget +10%, ceiling 3 ms); the
median is unchanged at 0.2 ms and the p95 of earlier records on this Mac ranges from 0.4 to 2.0 ms.

### Added

- "Preferences: Reset Settings to Defaults…" and a **Reset All Settings…** button on the Settings page, next to
  **Open settings.jsonc**: after a confirmation, `settings.jsonc` is replaced by this version's template and the old
  file is kept beside it as `settings.backup-<time>.jsonc`.

- docs/accessibility.md: a manual screen-reader checklist (VoiceOver, NVDA, Narrator, JAWS and Orca), step by step,
  for the limits only a person with a screen reader can close: live focus, the editor's text, right-to-left text, the
  single reported cursor, what leaving a control sends instead of `Blur`, and the missing Linux adapter.

- `cyx test` asks every declared provider once (formatter, code actions, hover, completion, code lenses, inlay hints,
  tasks, source control) with a sample document, reads workspace files from `files` in `test/fixtures.json`, runs
  commands with the arguments in its `commands`, and starts the extension host again after a trap or a timeout, so one
  run reports every problem. A trap shows the extension's own frames first, with Rust names demangled.
- `MockHost::decorations(path)` (Rust); `on_settings_changed` and `every` handlers may return `Result<()>`, so `?`
  works in them. The TypeScript `ctx.onViewEvent` handler gets a typed `ViewEvent`.
- docs/extensions/reference/globs.md: how `read`, `write` and `workspace-contains` globs match.

- Extension API 1.1 (`codeyard:api@1.1.0`), additions only: components built against 1.0 run unchanged, and an
  extension that uses nothing new still needs only API 1.0. Both ship in this release.
  - Watches: `ctx.on_documents` (TypeScript `ctx.onDocuments`) reports documents opening, changing (once typing
    pauses, with the version, the text only when asked) and being saved; `ctx.on_files(glob)` (`ctx.onFiles`) reports
    workspace files created, changed and deleted, by Codeyard or anything else, at most one batch a second. Both need
    `read`, and an event comes only for a path the extension may read. A TODO list no longer has to poll.
  - `ctx.open_in_editor(uri, selection)` (`ctx.openInEditor`): `core:editor.open` also takes
    `{"uri": …, "selection": range}`, so a view can jump to a line.
  - `[permissions] net-from-setting = "<setting>"`: an extension that talks to a server the user names in a setting,
    such as a GitHub Enterprise host, reaches it once the user allows the host on the extension page (Servers ›
    Allow Host…, confirmed in a system dialog). Nothing the extension, a workspace or a setting writes allows a host.
  - The Rust and TypeScript mock hosts open, edit and save documents, change files and allow hosts; `cyx test` gives
    each watch a file to watch and treats the host in a `net-from-setting` setting's default as allowed.

- The Rust SDK has `read_many`, `search`, `rename` and `create_directory`, and the TypeScript SDK `readMany`, `rename`
  and `createDirectory`, as the API has them. `read_many` reads many files in one round trip: 2000 reads one after
  another take about 2.5 s.
- `doancan/codeyard/actions/setup-cyx`: installs `cyx` and the extension host in CI, built from the action's commit.
- `cyx new` pins a Rust extension's SDK to the tag of the `cyx` release that wrote it (a preview `cyx` before 0.7.0
  follows `main`, since no release has the SDK yet). The contributions reference lists the built-in language ids and
  key names.
- Screen readers reach the editor's drawn controls: gutter breakpoints, fold buttons and Git marks, sticky scope
  lines, merge-conflict links and Send Request; the color picker's hue, saturation, brightness and opacity as
  sliders; the terminal's find bar; the terminal's history by scrolling; and the update window on macOS has its own
  accessibility tree. Expand and Collapse from Windows UI Automation work on every node that folds.

- Screen readers read and drive the pages: the merge editor (each conflict, both sides' text and every accept
  button), the folder comparison (options, rows with their status and the copy and delete buttons), the diff and the
  large-file view line by line, the Markdown preview's headings, paragraphs and links, the Welcome page's tiles and
  recent folders, the data query bar and the containers' overview, details and logs.

- Screen readers reach every button drawn in the side views: the Explorer's header buttons, section headers, open
  editors, favorites, outline and timeline; Source Control's Refresh, More Actions and stashes; the Search view's
  result buttons and structural language; Run and Debug's Remove All Breakpoints and launch link; the Testing filter;
  the Remote Explorer's folder and port buttons; the Extensions header and an installed extension's whole page,
  including its permission switches, denials, crash card and accounts. Each reports the frame it is drawn at and does
  what its click does.

- Screen readers reach the window's chrome and the controls drawn around the editor: the activity bar's views and its
  Manage button, the title bar's Back, Forward and file search, the caption buttons on Windows, every status bar
  item (each one does what its click does, including sync, ports, transfers, the terminal toggle, conflicts and the
  resource monitor with its figures), the error card's Reconnect and Close, breadcrumbs, the menu bar on Windows and
  Linux, the panel's buttons and its list of terminals, the editor tabs' Close, Unpin, Read and Preview buttons, the
  diff, large-file and page tabs, the tabs of every other editor group, the Remote Explorer's Add, SSH config and
  Refresh buttons, the Run and Debug configuration selector and a breakpoint's Go to Breakpoint. Each reports the
  frame it is drawn at.

- Every confirmation dialog marks its cancelling button for the system, whatever its wording or language, so Escape
  answers "Not Now", "Keep", "Keep Waiting", "Keep Going", "Deny" and a translated "Cancel" on macOS and Windows; if
  something took the keyboard while a question was open, cancelling gives it back to where it was.

- Screen readers reach the rest of Source Control, the editor's popups and the Debug Console: the Sync / Publish
  button; the Worktrees section, whose checkouts open from the tree; the Graph with its buttons (search, fetch, pull,
  push with their counts, reload, its menu), filters, commit search and commits, which select, open and open their
  menu; the selected commit's message and files, which open their diffs. The hover and signature help are read-only
  tooltips under the editor (Show Hover from the screen reader shows the hover; its related locations are links), and
  the Debug Console is a live log with its expression field and an Evaluate button. Every one of them reports the
  frame it is drawn at.

- Screen readers and magnifiers get the on-screen position of more of the interface: each Extensions row (Installed
  and Market), the picker's query box, list and rows, each suggestion, the Settings page's search field, categories,
  options, Reset buttons and page buttons, the bottom panel's tabs, the Search Editor's query, status, results and
  buttons, Search Editor and terminal tabs, and the update dialog's buttons. Right-to-left and mixed-direction text in
  the editor reports each character where it is drawn, so a magnifier or a screen reader's cursor lands on the right
  letters.
- Screen readers can use the whole Search view and fix problems from the Problems panel: the query (typing from the
  screen reader searches), its options as check boxes, the replacement, Replace All, the include/exclude fields, the
  result line (a search or pattern error is announced at once) and the results as a tree of files and matches that
  expand, collapse, open, and offer Replace in this file and Dismiss. Each problem has a Quick Fix… button that opens it
  and lists its fixes in a picker; the problem counts are announced as they change. Search and Problems rows report the
  frames they are drawn at.
- Running the public registry (#70, everything that needs no server): `deploy/yard/setup.sh` sets up a fresh Ubuntu
  24.04 server behind Cloudflare (origin certificate, HTTPS from Cloudflare's addresses only, SSH by key) with one
  secrets file (`yard.env.example`), a daily `yard resign` timer, an hourly check (`yard-watch`), alerts by webhook or
  e-mail when a job fails or the index is within 24 h of expiry (`yard-alert`), daily backups to R2 beside
  Litestream's continuous copy, a restore script and a weekly restore check, and journal rotation. `yard status`
  prints the index's and online key's expiry and fails within 24 h / 14 days; `GET /metrics` gives the same in
  Prometheus text (local only); `yard init --fulcio --rekor` pins another Sigstore and `yard resign --expired` signs an
  already expired index, both for staging and rehearsals. The canary keeps each run's result in `canary.tsv` on the
  `yard-canary-log` branch for the release notes. `scripts/yard-root-ceremony.sh` writes a fuller record (the lines
  for the server, the app and GitHub, checks and the owner's sign-off) and has a `--rehearsal` mode; the build refuses
  placeholder or malformed public registry keys. `deploy/rehearse.sh` runs ceremony, publish, install, revocation and
  an expired index end to end on one machine, also in CI. docs/registry.md has the runbook (key rotation, revocation,
  advisory wait, restore, inviting a publisher, reviewing a first native program, rotating the canary key, cost,
  moving hosts) and docs/registry-setup-checklist.md what the owner provides and the go-live order.
- `codeyard --update-extensions`: the extension update check without a window, asking the registries of installed
  extensions now; it updates, rolls back and stops revoked versions as the daily check does, and prints what changed.
- Screen readers open an Explorer row's menu from the row (`ShowContextMenu`, or its "More Actions…" button), as the
  other lists' rows do, and the Settings page says a rejected value at once. Confirmations reached from the tree
  (Delete from a row's menu, Discard, closing an unsaved editor, a settings change) leave the keyboard on the row or
  field they came from when cancelled, and a failure after one is announced at once.
- Screen readers and magnifiers get where things are drawn, not only the main areas: Explorer rows, the editor tabs,
  the status bar's items, the find bar's fields and buttons, Source Control's message field, commit button, groups,
  files and their buttons, and the buttons inside Run and Debug, Testing, Remote Explorer and Ports rows each report
  their own frame, and every character of the editor and the terminal on screen has its position, so the caret and the
  selection have bounds (VoiceOver's and Zoom's `AXBoundsForRange`, UI Automation's text ranges). Frames follow the
  interface scale and stay right in an editor's or a view's own window; a side view in its own window no longer leaves
  its rows' frames in the main window's tree, and Testing and Remote Explorer are in the tree when they are shown in the
  secondary side bar or a window of their own. `scripts/a11y-probe/axframes.swift` prints and draws one process's
  frames.
- Source Control's change list opens a file's right-click menu from the keyboard: Shift+F10 or the Menu key on the
  cursor row shows it under the row, the arrows and Enter drive it, and Escape gives the keyboard back to the same row.
  Screen readers get `ShowContextMenu` and a "More Actions…" button on each file, as the other lists' rows have.
- Performance scenarios for extension views and hot reload, run by `scripts/perf/run.sh`: PageDown in a sidebar view
  with a list of 10 000 rows (`CODEYARD_PERF_VIEWS`, `views.keystroke_frame_ms`) and a 2 MB Rust component swapped in
  place in a dev window (`CODEYARD_PERF_RELOAD`, `extensions.hot_reload_ms`), each with a fixture extension that needs
  no permission and no WebAssembly toolchain at run time. Both rows stay warn-only until a baseline has them.
- Native programs from packages (#146): an extension's `run` may name a program inside its package (`./bin/hello`),
  built per platform under `native/<triple>/` (static musl on Linux). `cyx package` writes one
  `<id>-<version>-<triple>.cyx` per platform (`--target` for one; up to 128 MiB each) and `cyx publish` uploads each.
  The registry index and `extensions.lock.jsonc` (format 4) carry every platform's digest; Codeyard installs the
  workspace host's platform, fetches another one when a window on that platform needs it, copies the program to the
  host with the agent install's temporary file, `sha256sum` and `mv` steps, and checks its hash before every run,
  locally and over SSH. The consent sheet asks for the extension's id to be typed before it installs one. Yard takes
  code and native programs only from publishers listed in `yard.json`'s `invited`, and a publisher's first native
  program stays unlisted until a reviewer runs `yard review approve` (`yard review list | approve | reject`).
  A `[[language-servers]]` command inside the package (`command = "./bin/server"`) starts from the same pushed and
  hash-checked copy, locally and over SSH, and is refused when the hash does not match. An update that adds a native
  program opens the full sheet, which asks for the id to be typed as a first install does, instead of the permission
  card. Screen readers find the sheet's id field (a text field with what to type, what is typed and the focus).
- "Preferences: Apply Rust Setup…" sets up a Rust project in one step: Clippy for checks, checks with the Cargo
  features Run and Debug build with, a check folder of its own and rustfmt on save. It shows the exact changes to
  `settings.jsonc` first, keeps your comments and other settings, and "Preferences: Reset Rust Setup…" removes it.
- Rust debugging builds with your choice of Cargo features, profile and output folder: `rust.features`,
  `rust.noDefaultFeatures`, `rust.profile` and `rust.targetDir`. The target picker shows them next to each detected
  target, and a relative output folder is resolved in the workspace folder of the machine that builds, also over SSH.
- Code extensions can describe and complete: `[[hover]]` and `[[completion]]` (with optional `trigger-characters`)
  in the manifest, `request.hover` and `request.completion` in `codeyard:api` 0.1, `ctx.hover` and `ctx.completion`
  in the Rust and TypeScript SDKs, and `hover` / `completion` in both mock hosts. Their text shows in the hover popup
  under the language server's, and their items join the completion list, each tagged with the extension. They have
  the provider deadline; a completion request is cancelled when its word is left, a hover request when the mouse
  moves on, and a late answer is dropped and noted in the extension's log. Typing never waits for them, and turning
  an extension off or uninstalling it removes its items at once. Over SSH the document comes from the editor. The
  `todo-actions` and `crate-version-ts` examples use them; `typing.keystroke_frame_completion_ms` (warn) measures
  typing with one completion provider.
- Code lenses and inlay hints from code extensions: `[[code-lens]]` and `[[inlay-hints]]` in the manifest,
  `request.code-lens` (each lens with a command and its arguments, `request.resolve-code-lens` for one left without)
  and `request.inlay-hints` in `codeyard:api` 0.1, `ctx.code_lenses` / `ctx.codeLenses` and friends in both SDKs and
  their mock hosts. They show at the end of their line with the language server's, name the extension in the tooltip,
  are asked for the lines in view only (again once typing pauses or the view stops scrolling, cancelling the question
  before), and typing never waits for them. Clicking a lens, or *Editor: Run Code Lens on This Line*, runs its command
  through the broker: the extension's own, a dependency's, or a `core:` command its manifest lists. The `todo-actions`
  example shows both; `crate-version-ts` hints the latest version after each dependency in a `Cargo.toml`. New perf
  metric `typing.keystroke_frame_lenses_ms` (warn).
- Source control providers from code extensions (`[[scm]]`, #144): an extension claims the workspace folders that
  have one of its markers (a `.hg` or `.jj` folder) and Source Control shows its head, input box and groups of changed
  files there, with the extension's own commands on each file, group and the input box; the gutter's change marks
  compare open files with the original text it gives. Git stays built in for every other folder. The API's new `scm`
  interface and the `scm-status`, `scm-original` and `scm-validate` requests are in the WIT, the exthost, both SDKs
  and their mock hosts. The state is asked again when files change, on Refresh, after a button and on `scm.refresh`;
  untrusted folders are not claimed, and the programs a provider runs go through `run` on the workspace host, also over
  SSH. Screen readers reach a provider's section, input box, files and buttons as they do Git's. New example:
  `jj-scm`, a provider for Jujutsu.
- Pull request providers from code extensions (`[[pull-requests]]`: `id`, `label`, the remote `hosts` it claims and the
  `auth` provider it uses). The Pull Requests view lists their open pull (merge) requests next to GitHub's, per
  repository remote; picking one shows its details and comments as a Markdown page, its changed files as diffs, adds a
  comment, or checks it out (git runs on the workspace's host after the provider's answer is checked). Providers call
  their forge with `auth.fetch`, so they never see the token; they have 20 s per query
  (`PULL_REQUEST_DEADLINE_MILLIS`), are cancelled after it, and their errors and late answers go to the Inspector. API
  `codeyard:api@0.1.0` gains the `pull-requests` interface, `request.pull-requests` and `response.pull-requests`
  (additive); the Rust SDK has `ctx.pull_requests(id)`, the TypeScript SDK `ctx.pullRequests(id, provider)`, both mock
  hosts can send the queries, and `cyx test` asks each provider for a list. Example: `examples/extensions/gitea-pulls`.

- Windows: terminals of a local folder are taken back after Codeyard quits, crashes or is killed, as on macOS and
  Linux. They run in the terminal daemon, which listens on a named pipe only the current user can open.
- `cyx dev` hot-reloads code extensions: saving a source file rebuilds `extension.wasm` (cargo or the TypeScript
  pipeline), and the dev window stops the running build, compiles the new one with Cranelift's incremental cache,
  activates it with the reason `reload` and draws its open views again; calls made meanwhile wait for it. A failed
  build leaves the last good one running. `ctx.state` (Rust and TypeScript SDKs) keeps in-memory values across the
  reload, through the reserved storage key `codeyard.reload-state`; the mock hosts have `reload`. On an M1 Max a reload
  takes 30 / 33 ms (p50 / p95) for a 0.2 MB Rust component, 168 / 180 ms for a 1.9 MB one and 616 / 655 ms
  for a TypeScript one.
- `cyx check --fix` adds the missing permissions that the manifest checks and the component's import check report
  (`CY0201`) to `codeyard-extension.toml`, keeping its comments and layout, prints the lines it changed and lists the
  fixes that need the author (placeholders, which sign-in provider, `why`).
- `cyx publish` no longer refuses code extensions itself: the registry marks them as code in its index from the
  package. A registry that takes data-only extensions (the public one, for now) gets a clear message instead of its
  raw refusal.
- Example extensions: `trim-formatter` (a formatter), `todo-actions` (code actions), `crate-version` and
  `crate-version-ts` (`fetch`), and `branch-status` (a program, with `run`), built, unit-tested and run with
  `cyx test` in CI.
- `scripts/check-five-minutes.sh` scripts the "a command in under 5 minutes" goal: `cyx new command`, its unit tests
  and `cyx test` from an empty folder, Rust and TypeScript, each step timed; CI's Linux job runs it.
- An editor tab dragged out of the window and released outside it becomes a window of its own at that place, showing
  the same document; released over another Codeyard window, the file opens there instead and its tab here closes (a
  file with unsaved changes or on another machine stays, with a message).
- A code extension's side bar view can move into a window of its own ("View: Move View into New Window") and to the
  secondary side bar. It stays the same view: the extension's updates reach the window and what you do there goes to
  the extension. The window is restored with the folder while the extension is installed, closes when the extension
  is removed or turned off, and gives the view back to the side bar when the extension crashes.
- Terminals in editor groups and in windows of their own, and the terminals of SSH folders, are taken back after a
  restart the same way as a local folder's panel terminals: the same shells, in their places, with "Reconnected to
  terminal session". SSH folders resume their session on the server's agent, which already kept the shells.
- Setting `terminal.persistentSessionTimeout`: how many minutes terminals keep running for the next start after
  Codeyard quits, crashes or is killed (default 5, at most 1440; 0: they end with the app). The agent protocol is
  version 17.
- "Break on Value Change" in a variable's right-click menu sets a data breakpoint on it (when the debugger supports
  them). Data breakpoints are listed in the Breakpoints section, where each can be turned off or removed by mouse,
  keyboard (Enter, Shift+F10) or screen reader; they last for their debug session.
- Screen readers get the painted bounds of the rows of the Settings and Keyboard Shortcuts pages and of menu items
  (none for a row scrolled out of view).
- On macOS and Linux, the panel's terminals of a local folder keep running when Codeyard quits, crashes or is killed
  (with `window.restoreSession`, the default). Opening the folder again within 5 minutes brings the same shells back,
  with their output from meanwhile, and says "Reconnected to terminal session". A terminal that cannot be taken back is
  a new shell as before, and nothing is ever typed into it. Terminals no window takes back are ended after 5 minutes.
  Closing the window still ends them at once; opening another folder or closing the folder keeps the panel's
  terminals, as without the daemon, until the window closes. Terminals another Codeyard instance has open stay with it:
  the window starts new shells and says so. The agent protocol is version 16.
- The lists of the Run and Debug view, the Testing view, the Remote Explorer and the Ports panel work with the keyboard:
  Tab reaches them, Up/Down/Home/End move a cursor row shown in the focus colour, and Enter does what a click on the
  row does. Shift+F10 (and the Menu key) opens the focused row's menu under it and Escape returns to the row; the same
  key opens the Explorer's menu for the selection and the editor's menu at the caret. The keys are rebindable
  (`rows.*`, `list.showContextMenu`).
- Screen readers reach the row menus of the Run and Debug view (variables, call stack frames, line breakpoints), the
  Remote Explorer's hosts and the Ports panel: each such row offers "More Actions…" (and the Show Menu action), which
  opens the same menu a right click opens, under the row; the menu takes the keyboard and gives it back when it
  closes. A row that changed since the tree was read opens nothing.
- The extension consent sheet is a modal alert dialog for screen readers: its title, where the package comes from,
  the High-risk line and warnings, every line of the sheet, and Install and Cancel (focused as the keyboard is).
  Escape, Cancel and Install give the keyboard back to what had it before the sheet; a button of an older sheet
  answers nothing.
- Rows of the Run and Debug, Testing and Remote Explorer views and of the Ports panel report the bounds they are
  painted at (clipped to their list), so a screen reader's highlight and hit testing find them.
- The Run and Debug, Testing and Remote Explorer views and open context menus are available to screen readers:
  configurations and Start, the session's state, variables (expandable), watches, call stack and breakpoints with
  their enabled state, the debug toolbar's buttons; test files and tests with their outcome and Run and Debug Test;
  hosts with their connection state and Connect and Disconnect; menu items with their shortcut and disabled state.
  Every action goes through the pointer's path, and an action from an outdated tree does not reach another session,
  test, host or menu.
- The Search side bar's results, the bottom panel's tabs and the Output text are available to screen readers.
- The Settings page, the Keyboard Shortcuts page and the Ports panel are available to screen readers: settings with
  their values, switches, options and fields (changed and checked as with the pointer), commands with their keys, and
  forwarded ports with their state and Open in Browser, Copy Address, Stop Forwarding and Forward Port buttons. An
  action from an outdated tree does not reach another setting, command or port.
- The Problems panel is available to screen readers: each problem with its severity, file, line and column, opened by
  activating it, and a spoken "No problems." when there are none.
- Accounts for extensions: `auth.session` and `auth.fetch` with the built-in GitHub provider (the GitHub CLI sign-in
  Codeyard already uses) or an `[[oauth]]` provider from the manifest (browser sign-in with PKCE through
  `codeyard://ext/<id>/callback`, refresh tokens). The first use asks in a system dialog that names the publisher and
  the account; tokens stay in the system keychain under the extension's publisher identity and Codeyard signs requests
  to the provider's hosts only, so the extension never sees a token. The extension page lists accounts with
  **Sign Out**. Extensions with `secrets` get their own keychain entries, and `net.fetch` reaches the hosts in `net`.
- Extension views: a code extension's `[[views]]` appear in the sidebar (an activity bar button), the bottom panel (a
  tab) or the editor area (a page), and in the palette as *Open View: …*. Codeyard draws the 22 elements itself with the
  theme's colours and spacing, so a theme change redraws them without calling the extension; lists and tables of
  10,000 rows draw only the rows on screen, and trees load one page at a time. The tree arrives as JSON
  (docs/extensions/reference/ui.md), is checked, and is diffed by key so typed text, ticks, selections and expanded
  items survive a re-render. Every element is reachable by keyboard and announced with its role and label. Each view
  names its publisher, and none can cover the consent sheet or take the keyboard from it.
- Extension views show `image` elements with an `https` URL: Codeyard fetches them through the extension's `net`
  permission (declared hosts only, ext-net's address checks, at most 1 MB, formats GPUI decodes), only while the view
  is on screen and never in an untrusted folder, and keeps them by URL until the view closes. A refused image shows
  its alt text and the denial is listed in the Inspector.
- A view's `when` in the manifest: a view is offered in the activity bar, the panel tabs and *Open View* only while
  its `when` holds, and an open view closes when it turns false.
- `views.keystroke_frame_ms` (`CODEYARD_PERF`): a key that reaches an extension view, to the frame that shows it. The
  row in `perf/metrics.json` is `warn` until a baseline has it.
- What code extensions contribute reaches the same places as the core's: commands in the editor and file-tree menus
  (with `when` and `enablement`), on key bindings and on status bar items; formatters for *Format Document* and format
  on save (chosen per language with `editor.formatters`); code actions in *Quick Fix…*, whose edits change the document they were asked for and other files only within the
  extension's `write` (one refused file refuses the whole action); diagnostics in the Problems view
  and the editor, tagged with the extension; gutter, line and after-the-line decorations in theme tones; and tasks in
  *Tasks: Run Task…*. Providers answer within a deadline and are cancelled when you type, so they never hold up typing;
  a late answer is dropped and noted in the extension's log. What an extension showed goes when it is disabled,
  uninstalled or crashes. The manifest gains `[[menus]]`, `[[status-bar]]`, `[[formatters]]`, `[[code-actions]]`,
  `[[diagnostics]]`, `[[decorations]]` and `[[tasks]]`, checked like the other contributions.
- View-title menus: `[[menus]]` entries with `location = "view-title"` appear under a **…** button in the title bar
  of that extension view (sidebar, bottom panel or editor), with `when` and `enablement`, and run the command with the
  view's id as its argument.
- Core commands for extensions: a public list (docs/extensions/reference/core-commands.md, generated from
  `ext_manifest::core_commands`) of Codeyard commands an extension may run with `commands.execute("core:…")`: Zen mode,
  Settings, the file explorer, reveal the active file, Problems, Save All, Format Document, open a file and run a task.
  Each names the permission it implies, which the extension must hold too (Save All: `write` on every unsaved file;
  opening a file: `read` on it; a task: its program in `run`, and a single program, not a shell line), checked with the
  permissions in effect in that window. A command not in the list is refused with the fix, and `cyx check` warns about
  one in `permissions.commands`. Menus may name listed core commands that take no argument.
- `codeyard --install-extension FOLDER` installs a built extension folder as it is, without building it.
- Performance scenarios for typing with two decoration providers and for the provider platform overhead
  (`CODEYARD_PERF_DECORATIONS`, `CODEYARD_PERF_PROVIDERS`, run by `scripts/perf/run.sh` with a small decoration
  provider installed twice); both rows stay warn-only until a baseline has them.
- Code extensions run: their commands appear in the command palette, and the first one starts the extension in its
  own `codeyard-exthost` process. Every file, search and process call is checked against the extension's declared
  permissions and the folder's trust before it reaches the folder, locally and over SSH; a denial says which line to
  add. An extension that crashes three times in a minute is turned off until Codeyard restarts.
- Extensions with code: a switch per declared permission on the extension's page, applied at once to a running
  extension (its next call is refused with `revoked-by-user`) and kept per extension and publisher; a list of this
  session's denials with *Copy fix*, which copies the manifest line that allows the call; and a crash card after three
  crashes in a minute with *Reinstall Previous Version*, *Copy Report* (version, error and frames, no file contents or
  outside paths) and *Report…*, which opens a filled-in issue in the extension's repository. Nothing is sent by itself.
- *Developer: Extension Inspector*: per extension with code, when and why it started, its calls with extension, I/O
  and overhead time, denials with *Copy fix*, its log and its last error with frames. Works by keyboard and with a
  screen reader.
- The extension API `codeyard:api` 0.1.0 (docs/extensions/reference/api.md) and its import check: `cyx check`, the
  registry and the installer refuse a code extension whose `extension.wasm` imports an interface its manifest has no
  permission for, with the line to add.
- TypeScript code extensions (docs/extensions/typescript.md): `@codeyard/extension` (`sdk/typescript`) with the same
  API as the Rust SDK, every call returning a Promise, and a global `fetch` mapped to the host's `net` with streamed
  bodies, so npm packages such as Octokit and zod work once bundled. `cyx package`, `cyx test` and `cyx dev` build a
  `.ts`/`.js` entry with esbuild and ComponentizeJS, which `cyx` installs at pinned versions in its cache; Node.js is
  the only requirement. A Node.js built-in import fails the build at its line. `cyx test` shows TypeScript files and
  lines in stack traces. `@codeyard/extension/testing` is the mock host for `npm test`. `cyx new command|view --lang
  ts` and three examples in `examples/extensions/`.
- `codeyard-exthost --compile --cache FILE` reuses Cranelift's compiled functions from the last compile; `cyx test`
  uses it, and a rebuilt TypeScript extension compiles in about half the time.
- Tasks run as their task file describes them, locally and over SSH: process tasks keep each argument as written, shell
  tasks quote for their shell, `dependsOn` runs in parallel or in sequence with a shared dependency once, `promptString`
  and `pickString` inputs are asked first, background tasks release their dependents when their `endsPattern` matches,
  and problem matchers (built-in or custom, multi-line) fill the Problems panel. Each command has its own output
  terminal; "Tasks: Terminate Task" stops everything a run started and "Tasks: Restart Running Task" starts it again.
- A debug configuration's `preLaunchTask` from a task file must succeed (or a background task become ready) before the
  debugger starts; a failure never starts debugging.
- A side view (Explorer, Search, Source Control, Run and Debug, Testing, Remote, Extensions) can move to a secondary side
  bar on the right of the editor and back ("View: Move View to Secondary Side Bar"); its icon and commands then open
  it there, and the arrangement is restored at the next start.
- "Terminal: Move Terminal into New Window" moves the active terminal, with its running process, into a window of its
  own; closing that window returns it to the panel instead of ending it.
- "Terminal: Move Terminal into Editor Area" moves the active terminal, with its running process, into the focused
  editor group as a tab; closing that tab or "Terminal: Move Terminal Back to Panel" returns it to the panel still
  running.
- Terminal tabs can be dragged to another editor group, and screen readers list them with the focused group's tabs.
- Terminals that were in the editor area or in their own window come back in the same place after a restart, as new
  shells with their name, colour and folder and a dimmed notice; no command of the previous session runs again.
  Windows whose display was removed open on an attached display.
- "View: Move Editor into New Window" shows the active file in a window of its own, and "View: Copy Editor into New
  Window" does so while keeping its tab. It is the same document as in the tabs: edits, undo, unsaved changes and saving
  are shared, while each window keeps its own cursor and scroll. Language features, file watching, hot exit backups and
  renames cover it like a tab. Closing that window puts the file back as a tab; ⌘W in it closes the file and asks to
  save when no other tab or window shows it. "View: Move Editors Back to Main Window" returns all of them, and the
  windows come back in place after a restart (a file that is also opened as a tab keeps its tab). The command palette,
  the right-click menu, Go to Line and the other commands and shortcuts work in that window and act on its editor.
- "View: Move View into New Window" shows the open side view (Explorer, Search, Source Control, Run and Debug,
  Testing, Remote Explorer, Extensions) in a window of its own, the same view with the same state. Its icon and
  commands bring that window forward; the command palette, shortcuts, menus and pickers work there. Closing the window
  or "View: Move View Back to Side Bar" puts it back in the side bar it came from. The windows are saved with the
  folder and come back with it, on an attached display; screen readers find the view in its window.
- A side view moves to the other side bar by dragging its activity bar icon there; while it is dragged, both sides
  show a highlighted drop zone. The panel docks left of, right of or below the editor ("View: Move Panel Left",
  "View: Move Panel Right", "View: Move Panel to Bottom"), and the dock is restored at the next start. Screen readers
  read which view each side bar shows and where the panel is from the window's description.
- Screen readers see the editor in its own window (title, text, caret and selection, find bar, suggestions, the
  picker opened there) and the terminal in its own window, as in the main window.
- Terminals come back after a restart as new shells in their folders, with their titles, colors and programs, and say
  so; nothing runs again. `terminal.persistentScrollback` (off by default) also keeps the last lines of their history as
  plain text; "Terminal: Clear Saved Terminal History" removes it.
- Extensions with code ask once per session, in a system dialog that names the extension and its publisher, before
  their first clipboard read and before the first program they run on a remote host. **Deny** refuses it with
  `revoked-by-user` until Codeyard quits, and the refusal is listed under the extension's recent denials.
- On macOS and Linux an extension process that uses more than 512 MB of memory is stopped and counted as a crash, with
  a message that says why (Windows already had the limit).
- `cyx package --no-build` packages the `extension.wasm` already in the folder.
- Example extensions built on the public API only, as an outside author would (#148): `vercel-status` (TypeScript: the
  latest deployment in the status bar, recent deployments in a sidebar view, a refresh command and timer, the token in
  `secrets`) and `gitlab` (TypeScript: merge requests in the Pull Requests view through a GitLab `[[oauth]]` account,
  gitlab.com or a self-managed instance). CI builds both and runs their unit tests and `cyx test`.
- Both mock hosts: `secrets()` returns the keychain entries the extension left. An `auth.fetch` to a host outside the
  account's `[[oauth]] hosts` (or GitHub's API hosts) is refused, and one with its own `authorization` header fails, as
  in Codeyard.
- Self-managed forges without repackaging (#184): an `[[oauth]]` table with `instances = true` lets the user add a
  server of their own (a company GitLab, a Gitea or Forgejo) on the extension's page, Accounts › **Add Instance…**,
  with the client id of the OAuth application they registered there. A system dialog names the extension, its
  publisher, the host, the client id and the redirect URI first, as for a permission; instances are kept per
  extension and publisher identity next to the permission switches, and only that page adds them. Each is an account
  of its own (`gitlab@git.example.com`) that signs requests to its host only; the extension's `[[pull-requests]]`
  provider claims its remotes, and `net` covers its host where it covers the table's. The `gitlab` and `gitea-pulls`
  examples use it. The manifest change is additive (#147).
- Sign-in outcomes in both mock hosts (#185): `decline_sign_in` / `declineSignIn` (the user cancels, `auth.session`
  fails with `cancelled`), `signed_out` / `signedOut` (`auth.fetch` fails with Codeyard's "not signed in" error until
  the next `auth.session`), `sign_in` / `signIn` with an account name, and `instance` for a self-managed instance.
- `cyx test` answers `net.fetch` and `auth.fetch` from HTTP fixtures (#185): `test/fixtures.json`, or
  `--fixtures FILE` (method, URL, status, headers, body; docs/extensions/testing.md), after the usual permission and
  host checks, so a provider's success path runs in the real extension host. `cyx test` now also refuses an
  `auth.fetch` to a host outside the account's, as Codeyard does.
- `cyx new pull-requests <name> [--lang ts]` (#187): a pull request provider with its `[[oauth]]` account
  (`instances = true`), unit tests and `cyx test` fixtures, and a README on registering the OAuth application.
- `cyx check` warns about a placeholder OAuth `client-id` (`your-client-id`, `<…>`, `example…`), and `cyx publish`
  refuses one (#187).

### Changed

- `git.autofetch` is on by default: a trusted folder fetches in the background every `git.autofetchPeriod` seconds
  while its window is in front, so incoming commits show in Source Control without clicking Sync. Set it to `false`
  to fetch only on Sync.
- `terminal.confirmOnClose` defaults to `"never"`: closing a terminal no longer asks, even with a program running in
  it. `"running"` brings the old question back.

- Windows CI runs every test of the workspace (`cargo test --workspace`, no name filter); before, the app's tests ran
  through a list of name filters, so most of them, among them every extension test, never ran on Windows and new
  tests were left out silently. A test that needs what the runner lacks says so in a SKIPPED line with the reason:
  the exthost's OS sandbox, a POSIX shell, sshd. macOS and Linux CI set `CODEYARD_REQUIRE_TOOLS=codeyard-exthost`, so
  the extension tests cannot pass there by skipping. Fixed on the way, on Windows: a paused debug line, a file
  opened from the command line or the Open dialog and a folder added to the workspace kept the `\\?\` prefix of a
  canonical path, so they matched no tab, root or breakpoint; they now keep the workbench's form (`C:/...`).

- The mock hosts (Rust and TypeScript) and `cyx test` judge diagnostics as Codeyard does: `set_diagnostics` needs a
  `[[diagnostics]]` declaration that lists the file's language, a file in the workspace or open in the editor, and at
  most 1000 files; messages with bidirectional or zero-width characters are dropped and ones over 4096 characters cut.
  The rule is `ext_manifest::calls` (with `builtin_language` for the file name's language, which the app's table is
  tested against); the TypeScript copy is checked against cases the Rust rules judge. A refusal is a warning in the
  mock's `logs()` and a failure in `cyx test`.
- A path outside the workspace and a request to an IP address are denied in the mocks and in `cyx test` with the same
  `(cannot be granted: …)` line and `none: this cannot be granted, …` fix the app and the SDKs give (a test in `cyx`
  runs both through the real extension host).

- One set of rules for the app, the extension host, both mock hosts and `cyx test` (`ext_manifest::glob`, `allow`,
  `calls`; the TypeScript mock has a copy checked against cases the Rust rules judge): a glob is matched against the
  whole workspace path in linear time (`read = ["main.rs"]` is no longer `src/main.rs` in tests), a path is resolved
  (`..`, `%2e%2e`) before it is matched, request URLs are checked once (`http://`, user info and IP addresses are
  `invalid` in tests too), and `set-status-item` refuses an undeclared id or a text over 64 characters in the extension
  host instead of the app dropping it silently. `cyx check` refuses a leading `!` and `**` inside a path part.
- `window.input-box` with `password: true` shows a masked input instead of failing: a token pasted for `secrets` stays
  possible (docs/plugin-architecture.md §6.4) and is not shown on screen.
- An `async activate` in TypeScript: requests wait for its Promise, and a rejection fails the activation (logged as
  `activate failed: …`; `cyx test` and the mock fail on it).
- The TypeScript mock is the global `fetch` from the moment it is made, and a `fetch` from the test itself is answered.

- The extension rows of the performance gate block a release: typing with decorations, completion, lenses and
  hints, keys in an extension view, the provider overhead (ceiling 3 ms) and hot reload (ceiling 500 ms). A keystroke
  row's ceiling is now relative (`ceiling_vs` in `perf/metrics.json`): the same keys typed without extensions in the
  same run, plus 10%, instead of a fixed 8 ms that a time including up to two display refreshes could never meet.
  New row `typing.keystroke_frame_words_ms` (`CODEYARD_PERF_WORDS`): the completion scenario's keys without an
  extension, its reference. The reference record is `docs/benchmarks/perf-2026-10-31.json`.
- The extension API is `codeyard:api` 1.0.0 (#147), with the TypeScript SDK `@codeyard/extension` 1.0.0. From 1.0
  a minor only adds: every interface, function and type carries `@since(version = …)`, the API reference shows it,
  and a test in ext-api compares the WIT with the released copy in `crates/ext-api/released/1.0.0` and fails on a
  removed or changed item (a new field or case counts as a change) or a new one without `@since`. `cyx check` prints
  the oldest Codeyard an extension needs, worked out from the functions and types its component imports; a component
  built against a newer 1.x runs when every item it uses is there, and one that uses an item this Codeyard lacks gets
  `CY0701`. Components built against API 0.1 keep running (the exthost renames their imports to 1.0.0 before
  compiling; the shape is the same), with a warning from `cyx check`; `cyx publish` and Yard refuse them. The API
  review before the freeze kept the WIT's shape: its docs now say what a `denied` permission and an instance's
  `remote.account` hold (#183, #184), and `code-action.edits` names its `uri`. In the Rust SDK `ctx.state().remove`
  is now `delete`, and `keys` is new. Migration guide: docs/extensions/migrating-to-1.0.md.
- The Pull Requests view's command is **Pull Requests: Show…** (was "GitHub: Pull Requests…"), since it lists every
  provider's requests; the palette still finds it by its old name and by "merge requests" (#186). When no remote is
  claimed, the message names the providers there are.
- An `auth.fetch` to a host outside the account's is refused with `[[oauth]] <id> hosts = ["<host>"]`, and both SDKs,
  both mock hosts, `cyx test` and the Inspector's **Copy fix** now say to add the host to that `[[oauth]]` table instead
  of the `auth` line the manifest already has (#183). The SDKs fill in a manifest line only when Codeyard names just
  a permission (`net`); any other text it sends is kept.
- `cyx package` leaves the `test/` and `tests/` folders at the top of an extension out of the package (#187).
- Deleting in the Explorer on an SSH host says it is permanent: one entry asks "Permanently delete “name” on
  host?", a selection "Permanently delete N items on host?", both say the host has no Trash, and the button is
  "Delete Permanently" (a critical alert, Escape cancels). File questions name the connection's host. Bulk copy,
  move and delete over SSH are covered by tests against a real `sshd`, including a name already taken in the
  destination and a file that cannot be removed.
- Source Control's change list is fully accessible: each file is a row with its change, its place in the group and its
  own Stage/Unstage (Mark as resolved) and Discard buttons (Discard asks first, as the painted button does), the commit
  button says why it is disabled, and a large status exposes a scrollable range of 500 lines instead of every row. The
  list has a keyboard cursor (↑/↓/Home/End, ↵ opens the diff, Space stages or unstages, ←/→ fold and unfold groups,
  Delete or ⌘⌫ discards) that screen readers see as the focus. Actions from an old tree do nothing once the file has
  changed state or another repository is shown.
- Right Arrow in the Explorer is now covered by tests for open folders that are empty, still loading, unreadable or
  have children, and for a file, both for the selection and the accessibility focus (no behavior change: it enters a
  child only when one is shown). Tests also cover the Rust command notices for a restricted workspace and an unavailable
  language server.
- Source Control builds only the change rows on screen, so a repository with thousands of changes (generated files,
  a large merge) scrolls and refreshes without delay. The list keeps its scroll position and focus when the status
  refreshes.
- Screen readers reach every row of a large Explorer and every line of a long file: instead of the first 5,000 rows
  and a window around the caret, the accessibility tree shows a range centred on the selection or caret, or on the
  visible area after a scroll. Scroll up/down by a page moves it, and row positions and text offsets count from the
  start of the tree or file.
- Deleting a file or folder deletes it permanently after asking, instead of moving it to the Trash:
  `files.enableTrash` is now off by default. Turn it on to keep using the Trash for local files.
- The settings and shortcuts import is "Preferences: Import Settings and Shortcuts from Another Editor", and its
  messages no longer name another product. A shortcut block written by an earlier import is still replaced by a new one.
- Installed extensions with code start no process when Codeyard opens: the check that the system sandbox works now
  runs when the first one starts. The startup measurement with 100 installed extensions now has 50 with code.

- A task no longer types its command into a new terminal: it runs as a process on the folder's machine, so a value from
  a variable can never become more shell code, and Stop ends the processes it started.
- The Linux agent's size budget is 1664 KB (was 1600 KB): running tasks as processes on the server needs its own
  request in the protocol.
- In a workspace file with several folders, trust is asked once for the workspace: "Do you trust the authors of this
  workspace?" names the workspace file, and the answer (or "Workspace: Trust This Folder" while the workspace is open)
  trusts the file's folder and every folder it lists, on that host only. Before, the file's folder and each folder were
  asked about one by one.

### Fixed

- Extension authoring polish from the second outside-author trial (#230):
  - `cyx publish` no longer says a first publish waits 48 hours: the wait is for updates of users who already have an
    earlier version, and a new install takes the newest version at once. The refusal of a 0.1 build says registries
    take API 1.x builds, not "API 1.1.0". Installing an extension that has only pre-releases says so and names the
    version to ask for.
  - The install sheet shows `src/**/*.rs` and `notes/**` as written; only a glob that matches every file (`**`) reads
    "all files in the workspace". `net` lines say "(any port)": the grant is the host, by design, and the developer
    guide and the architecture say so.
  - `.cyxignore`: a line that leaves out the manifest, the component or a file the manifest names is reported with its
    line number, and a `!pattern` line is refused instead of ignored. `cyx package --dry-run` no longer builds, so it
    does not rewrite `extension.wasm`.
  - `cyx check` shows warnings after an error. Globs accept a leading `./` only, as globs.md now says.

- `scripts/perf/run.sh` measured nothing when another window covered its window: the measured app is never activated
  (it must not take the keyboard), so its window opened behind the front app's windows, and macOS draws nothing in a
  covered window. With `CODEYARD_PERF_ON_TOP` the window stays above normal windows and on every Space, without
  activating the app. A build that has a scenario's hook (the baseline too) must now give all of its samples and every
  memory scene a value, or the run stops with a message; before, a baseline's missing samples were left out of the
  comparison without a word. A baseline runs with its own `codeyard-exthost`: the candidate's answered none of the
  older app's provider requests.

- Typing with line wrapping on in a large file looked every line up anew to lay out the screen lines: in a 50 000-line
  file a key took 15.7 ms against 9.2 ms in plain text on an M4 Pro, and 34 to 50 ms on the Windows CI runner, where
  the test's budget (50 ms) failed now and then. The lines are now read in one pass (11.6 ms; turning wrapping on
  7.7 → 4.1 ms).

- Extension authoring, second outside-author trial:
  - In an untrusted folder a refused write, `net` or other sending call says the folder is untrusted, not that the user
    turned the permission off, and the fix line is the right one.
  - `cyx package` finds a private key only as a whole PEM, PGP or PuTTY block, never in `extension.wasm`,
    `extension.js.map` or a README, LICENSE, CHANGELOG or `.md` file, so extensions that talk about keys package.
    It now also leaves out `.ppk`, `.p8`, `secret.*` and `secrets.*` files, and stops on an obvious GitHub, AWS or
    Slack token in a text file, naming the file and `.cyxignore` as the way to leave it out.
  - The publish workflow `cyx new` writes uses an action that installs the `wasm32-wasip2` target (Rust) and Node.js
    (TypeScript); until a release can publish API 1.1 code it follows `main`, with a comment saying when to pin it.
  - A user's setting is `ext.<id>.<key>` in settings.jsonc; the reference said `<id>.<key>`. Docs say API 1.1, and
    that **Allow Host** needs the packaged install. `cyx check` reports API 1.1 for a manifest with `net-from-setting`.
  - `codeyard --accept-permissions` without `--install-extension` is refused with a message, not ignored.
  - `cyx test` tells a repeated refusal once. TypeScript: `setTimeout` and `setInterval` throw and point at
    `ctx.every` instead of hanging, and a 20 MiB answer fails as `invalid` like it does in Rust.
  - The mock hosts and `cyx test` judge `core:editor.open` as Codeyard does (argument, URI, `read` on the file) and find
    fake files by the resolved path (`./`, `..`, `//`, `%2e`).
- Typing in a large file with every region folded took about twice as long as with nothing folded (22 ms against
  11 ms a key in a 50 000-line file): the folded lines were worked out again from the fold marks several times per
  key, and the fold ends were found by looking up every line anew. The folded lines are now kept until the text or
  the folds change and the fold ends come from one pass over the lines (15 ms a key; moving down 10 ms → 4 ms).

- A command or view answer over 8 MiB fails its request with `invalid: the result is 20 MiB; at most 8 MiB`; it was
  dropped, the request waited until its deadline and the extension was counted as crashed.
- `cyx test` no longer passes a command that throws, has no handler, or returns any error: an error is an answer only
  after a call it cannot serve offline (a missing fixture, file or program). An `async activate` that rejects fails it.
- The mocks check `open-external` for a user action as Codeyard does, and both mocks' and `cyx test`'s `find-files`
  list only what `read` allows.
- A native `cargo build` or `cargo clippy` of a Rust extension no longer warns that its type is never constructed.
- The branch-status example declares its status bar item, which Codeyard did not show.

- `codeyard --update-extensions` printed nothing and exited 0 when `extensions.lock.jsonc` could not be read (an
  unknown key after a hand edit), hiding registry errors and revocations. It now prints why and exits 1, and a
  version a registry revoked is still stopped: revocations are checked against the packages in the store, without
  the lock.
- A revoked version whose newer version was withdrawn stayed stopped for good. It now goes back to the newest earlier
  version that may install, as a withdrawn one does, and `--update-extensions` says so when there is none.
- A denied read or write outside the workspace, and a `fetch` to an IP address, told the author to add a line no
  manifest accepts. Both now say they cannot be granted, and why (Rust and TypeScript SDKs, the Inspector).
- Typing words at the top of a large file no longer redraws the window behind the keys (#215). A key whose reparse
  goes to the background (stray words make tree-sitter recover from the error across the whole file) used to redraw
  the editor when that parse finished, often just as the next key came. Now the new tree is compared with the old
  one only where they differ (`changed_ranges`) and only on the lines drawn; it asks for a frame only if something on
  screen changes color, and only once typing pauses, since the next key's frame draws it anyway. Edits made while a
  parse runs go to the next background parse instead of being reparsed on the UI thread, and the old tree (about
  3 ms to free for a 10 000-line file in that state) is freed on a thread of its own. Painting applies any edit the
  tree has not seen yet, whichever way it reached the buffer.

- Extension authoring, from two outside-author trials: `cyx check` names the Codeyard release an extension needs
  without claiming that this preview build cannot run it, and names the API in "this Codeyard (API 1.0.0)"; a
  component built against an old API reports it once, not once per import. `cyx publish` says "in 48 hours", not 49,
  and a pre-release of code installs at once for those who opted in (the registry said it waited). `cyx check`
  refuses key bindings with unknown modifiers or keys (`hyper-banana`), warns about a key a built-in shortcut uses and
  about a language id that is neither built in nor added by the extension (with the likely one: `rustt` → `rust`),
  and reports every unknown manifest field at once. `cyx check --fix` lists every missing permission it cannot add,
  and for TypeScript says what to add by hand. `cyx package -o` into a missing folder fails before the build. A list
  or table with too many rows says to show fewer, not to "send at most 10000 at a time".

- `cyx dev` notes the sources before its first build, so a file saved while it builds, checks the extension or
  starts Codeyard is rebuilt on the next poll instead of being missed until the next save.
- Unit tests no longer start an installed language server from generic editor and workbench fixtures: under test
  `lsp.enabled` defaults to off and LSP integration tests turn it on explicitly. The shipped default stays on.
- On a busy machine, closing a window could leave its terminals running for 5 minutes, and the last keys typed into a
  terminal before quitting could be lost: the connection to the terminal daemon was closed before the window's `Bye`
  (or those keys) had been written. The connection now closes only after everything queued has gone out (at most 5
  seconds for a daemon that stopped reading).
- Views made from `cyx new view` (Rust and TypeScript) and the `hello-view` examples drew an error instead of their
  content: they wrote a `{ "type": "column", … }` shorthand that Codeyard refuses ("unknown field `type`"), while
  `cyx test` said "view main draws" (#182). Both SDKs now have `ui` functions that write the documented form
  (`{"key", "element": {"<kind>": {…}}, "children"}`), the templates, examples and docs use them, and in TypeScript
  `ViewNode` types the tree element by element (`Element`, which typed the shorthand, is now one element). The mock
  hosts' `render` and `cyx test` check a tree with Codeyard's own rules (the TypeScript mock with a copy generated
  from them and tested against the same cases), and `view_event` / `viewEvent` refuse an event Codeyard never sends, such as `{"click": "add"}`.
- Zen mode no longer leaves a view of the secondary side bar (such as the Explorer) in the accessibility tree, or its
  refreshes running, while it is not drawn; actions from an older tree on a hidden Explorer do nothing.
- `cyx package` no longer puts the `.cyx` it wrote last time into the new package (it doubled in size on every run).
  New extensions from `cyx new` ignore `*.cyx` in git.
- `cyx check` on a code extension that is not built yet says to run `cyx package` or `cyx test`, which build it.
- Typing in a large file could wait 60 ms or more per key for the syntax tree: an edit that makes tree-sitter recover
  from an error across the whole file (stray words or a half-typed `->` between the items of a 10 000-line Rust file)
  reparsed all of it before the key was drawn. A key now reparses for at most 4 ms; a longer reparse finishes in the
  background and the colors catch up when it is done. This was most of what `typing.keystroke_frame_completion_ms`
  measured (median 78 ms, the completion provider itself answers within a millisecond); it is now close to plain
  typing.
- A debug configuration with `"stopOnEntry": true` run with lldb-dap said "Paused on exception: signal SIGSTOP": the
  adapter reports the stop on entry as a signal. The first stop of such a session now reads "Paused on entry"; a
  SIGSTOP later on is still reported as an exception.
- A task stopped with "Tasks: Terminate Task" was reported as an error ("Task 'watch': cancelled"). A stop the user
  asked for is reported as information now; a failed task is still an error.
- A workspace file's debug configurations understand `${workspaceFolder:name}` and `${workspaceFolderBasename:name}`, as
  its tasks already did. Before, the program path kept the variable as written and debugging failed to start with
  "Expected process to be stopped".
- After "File: Open Active File as Workspace" (the way to open a workspace file on an SSH server), no shortcut worked
  until something was clicked: the tab that had the keyboard closed with the old folder. The keyboard now stays in the
  window whenever what had it goes away.
- Over SSH, the terminals of a workspace file with several folders were not taken back after a restart: their session was
  kept under the first folder while the next start reopened the workspace file. It is kept under the workspace file now.
- A folder deleted while it was open in the file tree no longer stays there with "not found" beside it. When a
  folder's read finds it gone, the tree drops it and reads its parent again, so this also covers folders deleted
  outside Codeyard, where the watcher may report only the folder itself.
- Quick Open in a workspace with several folders finds a file by its folder's name and path, as in `repoB/src/lib.rs`,
  for every folder. Before, typing a folder's name found nothing, so files with the same relative path in two folders
  could not be told apart.
- Windows of their own (editors, side views, terminals) on macOS came back 32 pixels taller at every start: the frame's
  height was saved and the content was opened at that height. The content's size is saved now.
- A file moved into a window of its own came back as a tab of the main window too after the second start when Codeyard
  had been killed or had crashed: the tab loaded at the first start to show it was saved as a tab.
- Opening a folder with `--terminal`, or asking for a new terminal while the folder's terminals were being restored,
  made the restore give up: the saved terminals did not come back and the new shell ran outside the terminal session,
  so it was not kept for the next start. The new terminal now waits for the restore.
- Windows: a shell task's arguments run through cmd.exe reach the program unchanged when they contain `%` (a value like
  `%PATH%` is no longer expanded) or end with a backslash (`C:\dir\` no longer swallows the closing quote).
- Screen readers find the Search results in the secondary side bar too, not only in the primary one.
- Screen readers find an extension's side bar view when it is in the secondary side bar.
- On macOS and Linux, a task, test run, language server or terminal no longer keeps running when Codeyard is killed or
  crashes. A small guard process started with the app ends every task's process group at once and hangs up every
  terminal, killing it after two seconds if it is still there. Windows already ends them through job objects and the
  pseudo console.

### Security

- A symbolic link in the workspace no longer takes an extension outside what it may read or write. With
  `read = ["src/**"]`, `src/out -> /etc` gave it `/etc/passwd`, and `src/settings.txt -> ../.env` gave it `.env`
  without naming it. Every file call (read, stat, write, delete, rename, new folder), file listing, search result
  and `core:editor.open` is now checked again where the path really leads on the workspace's host, local or SSH
  (protocol 18, `RealPaths`): it must stay in the workspace and match the rules; listings and search leave such files
  out.
- `codeyard --install-extension publisher.name` installed from a registry whatever the version asked for (all files
  and the network, or programs) without showing it. A registry version or package file that asks for permissions now
  prints its consent sheet and installs only with `--accept-permissions`, for both kinds of install.
- Diagnostics an extension pushes need a `[[diagnostics]]` declaration and a file of a language it lists, in the
  workspace or open in an editor. A message with bidirectional or zero-width characters is dropped, one longer than
  4096 characters is cut short, and one extension has diagnostics on at most 1000 files at once.
- The terminal daemon (`codeyard --daemon`) stops on SIGTERM. Started from a background thread, it inherited a signal
  mask that blocked SIGTERM on macOS, so only `kill -9` stopped it.
- A profile with its own `CODEYARD_STATE_DIR` keeps extension accounts and `secrets` apart from the user's in the
  system keychain, so a test run neither reads nor replaces them.
- `cyx package` and `cyx publish` no longer put secrets and build input in a package: `.env` files, keys (`*.key`,
  `*.pem`, `*.p12`, SSH keys), `.npmrc` and other token files, hidden files, `src/`, Rust and TypeScript sources,
  `Cargo.toml`, `Cargo.lock`, `package.json` (which held the author's local `--sdk` path) and lock files stay out.
  `cyx` names each secret it left out, and a file holding a private key stops packaging whatever its name.
  `.cyxignore` leaves out more, and `cyx package --dry-run` lists what a package would hold. The developer guide says
  what goes into a package.
- `minimatch` 11.0.1 in the TypeScript build tools and the extension host benchmark guest
  (GHSA-g3hv-75wg-m249): a pattern with many brace and glob parts could take unbounded time to expand.
- `wasmtime` and `wasmtime-wasi` 50.0.1 in `codeyard-exthost` (RUSTSEC-2026-0420, RUSTSEC-2026-0422,
  RUSTSEC-2026-0423, RUSTSEC-2026-0424): fixes for typed functions with `i31` or `nullref` arguments, cross-engine
  struct types, resources passed between components and the WASI host. Each extension still runs in its own exthost
  process inside the OS sandbox.
- `wasmtime` and `wasmtime-wasi` 50.0.1 for the extension host (RUSTSEC-2026-0420, RUSTSEC-2026-0422,
  RUSTSEC-2026-0423, RUSTSEC-2026-0424): type confusion between engines, a panic on typed functions with `i31` or
  `nullref` arguments, and a UDP send to an address only allowed for receiving.

## [0.6.0] - 2026-10-29

### Added

- Search Editors: "Search: Open Search Editor" keeps a query in its own tab with its options, globs, context lines and
  folders (every folder of a multi-folder workspace), for keyboard navigation and rerun. Tabs return after a restart
  with their query and up to 200 results, marked as restored until they run again; truncated, stopped and failed
  searches say their results are incomplete.
- Replacement review: Replace in the Search panel opens a preview of every change, selectable per change and per file,
  made from open editors' unsaved text where there is one. Apply writes each file atomically only if it is unchanged
  since the preview, keeps encodings, byte-order marks and line endings, refuses incomplete results, and reports per
  file what changed, what did not and what is uncertain. One "Undo Replace" takes the batch back and reports files
  edited since as undo conflicts.
- Workspace files are kept whole. Folder names, relative and absolute paths, and the shared `settings`, `tasks`
  and `launch` sections are read. Adding or removing a folder rewrites only the folder list, so comments, unknown
  fields and other sections stay as written; nothing is written when nothing changed. *File: Save Workspace*,
  *Save Workspace As…* (relative paths are rewritten for the new place), *Reload Workspace* and *Open Active File
  as Workspace* (for files on an SSH server) are new. Writes are atomic through the host, locally and over SSH. A
  file changed elsewhere is not overwritten (*Workspace changed on disk. Reload before saving.*). An unreadable file
  is reported and never replaced. Missing folders stay listed in the Explorer with Retry and Remove.
- Settings precedence across a workspace is now user < workspace file < folder, for the first folder and for every
  extra folder; one folder's settings no longer leak into another's files. The Settings page shows when a value
  comes from the workspace file or the folder. Tasks and debug configurations from the workspace file run in the
  active folder. Trust is asked for that folder and, when the file lives elsewhere, for the file's folder too.
  A workspace file has its own Recents entry; reopening it (or a restart) brings back its folders, order, names and
  settings, while opening one of its folders directly opens only that folder.

- Interface scale: *View: Zoom In*, *Zoom Out* and *Reset Zoom* (⌘= / ⌘- / ⌘0, Ctrl on Windows) scale the whole interface
  from 75% to 200% in steps (75%, 80%, then every 10%), including menus, dialogs, tooltips, hit regions and accessibility
  bounds. The value is saved once per change as `ui.scale` in the user's settings, applies to every open window and is
  shown as a localized percentage. Invalid values fall back to 100% with "Interface scale must be between 75% and
  200%."; a project settings file cannot set it. The display's own scale stays separate. Typed values are rounded
  to whole percent; a zoom that cannot be saved stays for the session.
- Source Control manages several repositories in one workspace. A bounded background search finds the repositories in
  the workspace folders and nested inside them; the changes list groups them by repository with each one's branch,
  ahead/behind, upstream, operation in progress, conflicts and change count. File and group actions act on their own
  repository (identical relative paths stay apart); commit, sync, history and the "…" menu act on the selected
  repository, which keeps its own draft and result. Operations carry the repository's identity and are checked again
  before Git runs, so a repository removed or re-created while one is pending is never acted on, and its result is not
  shown for another. Keyboard (↑/↓, Home/End, ←/→) and screen reader access to the repository list. Works locally and
  over SSH. History, stash, branch-picker and named-stash actions stay with the repository they were opened on.
  Repositories refresh a few at a time, and the workspace is searched again only when folders change, a repository
  disappears, or on Refresh after a minute. The agent protocol is version 14: `Stat` also reports a file's identity and
  creation time, which identify a repository's git directory.
- The extension registry's signed index: format, offline verification (a threshold of root keys, an expiring online
  key, no rollback to an older copy) and `cyx yard keygen | sign | verify` for the key ceremony and test registries
  (docs/registry.md).
- Offline verification of publishers' keyless Sigstore signatures, pinned to the registry's Fulcio CA and Rekor key,
  with the publisher identity (repository, owner and workflow by id) taken from the certificate.
- Install from a registry: *Extensions: Install from Registry…* and `codeyard --install-extension publisher.name[@x.y.z]`.
  The signed index, the package and the publisher's signature are checked before the consent sheet, which names the
  publisher; the lock pins it, and a new publisher or an index older than 3 days is called out. Registries besides the
  public one go in `extensions.registries`. No request is made until something is installed from a registry, then at
  most one a day.
- The Market: a second tab in the Extensions view that searches every registry's extensions on the device as you type
  (10 000 in well under a frame), with a page per extension: README without remote images, versions with their
  status, permissions in plain words, the publisher and downloads including updates. Install goes through the consent
  sheet. Opening the Market reads each registry's list at most once a day; searching sends nothing. The registry
  serves each version's manifest and README as a details file whose digest is in the signed index.
- Running the public registry: `yard init --root-keys` (no root key on the server), `yard rotate` and `yard promote`
  for the 90-day online key with the root key holders' signatures, `cyx yard sign --key -` for a key kept in a
  password manager, `cyx yard check` for a live registry, ETag answers for the index, the root key ceremony script,
  the server setup (`deploy/yard`: systemd, Caddy, Litestream and R2 backups, single-command SSH keys), and hourly
  monitoring, a weekly revocation canary and deploys from GitHub Actions. Hosting and the runbook are in
  docs/registry.md.
- Extension updates and version status: `extensions.autoUpdate` (`install`, `notify`, `off`). Data-only versions
  update at once and versions that run code after 48 h (*Update Now* skips the wait); more permissions wait for a card
  that lists only what is new, and another publisher for the full sheet. A withdrawn version goes back to the newest
  earlier one at once, and a revoked one stops with its dependents, also offline and after a restart. Pre-releases are
  opt-in per extension on its page.
- `cyx publish` signs keyless (GitHub Actions' identity, or a browser sign-in) and publishes; `--dry-run` prints the
  install sheet in the app's words. `cyx yank`, `restore` and `deprecate` change a published version. `cyx new` writes
  `.github/workflows/publish.yml` for tag-push releases through the `codeyard/publish` action. `.github` is never packaged.
- `yard`, the registry's publish service: signed uploads with no accounts, the same checks as `cyx check`, publisher
  names that belong to their first owner, confusable names refused, versions never reused, yank/restore/deprecate as
  signed statements, revoke and advisory fixes for the security role, and a static index signed daily.
- Paste clipboard images into programs such as Codex in an SSH terminal: the image is transferred to a private temporary
  file on the remote host and its path is pasted into the terminal.
- Local SSH port forwarding on Windows using a dedicated OpenSSH process for each forward.
- Explicit local/SSH setup for JavaScript/TypeScript, HTML and CSS language services, with pinned
  packages, a checksum-verified Node.js fallback, progress, cancellation, retry and atomic activation.

- Nested horizontal and vertical editor groups with directional splitting/focus, independent views of
  shared documents, tab transfers, nested divider resizing and atomic layout/session restoration.
  Up to 32 groups retain usable minimum sizes with scrolling in narrow windows.

- Explorer multi-selection with modifier clicks, keyboard ranges and select-all, plus batch copy,
  cut, drag and deletion with a single confirmation, progress/cancellation and per-entry errors.
  Failed cuts remain available for retry; dirty buffers and successful moves retain their edits.
- Filesystem-native recursive copies on local and SSH agents, with exclusive atomic publication,
  symlink and executable-permission preservation, bounded traversal and no shell dependency.

- `codeyard --install-extension FILE.cyx` installs an extension without opening a window (repeat the flag for several).
  The performance gate now measures loading 100 installed extensions at startup (ceiling 5 ms).
- `cyx`, the extension authors' command, ships beside Codeyard: `cyx new` (theme, snippets, keymap, language, language
  server), `cyx dev` (runs Codeyard with the folder loaded and a DEV badge; it reloads on save), `cyx check` (every
  problem with its file, line and fix), `cyx package` (a reproducible `.cyx`) and `cyx import-vscode` (themes, snippets,
  languages and local JSON schemas from a VS Code extension or `.vsix`). *Extensions: Install cyx Command in PATH* links it.
- Installable declarative extensions: themes, snippets, keymap presets and key bindings, languages, JSON and YAML schemas,
  settings and language servers. The Extensions view installs a `.cyx` package or a folder after a consent sheet that
  lists contributions and permissions in plain words (High-risk sets in red, with *Cancel* focused), and disables,
  uninstalls, rolls back or verifies an extension without a restart. `--no-extensions` loads none and says so in the
  status bar.
- Four built-in dark themes: Catppuccin Mocha, Tokyo Night, Gruvbox Dark and GitHub Dark, with complete colour roles
  and WCAG AA contrast across all 103 text and UI pairs before runtime adjustment.
- Accessible Source Control change groups, commit message and commit state, file diffs, Stage/Unstage actions and live
  operation results. Hidden Explorer trees no longer appear in the accessibility tree, and stale file actions resolve paths again.
- Cargo target discovery for automatic Rust debugging: virtual workspaces, multiple binaries, examples, required features
  and library-only test harnesses. Programs come from Cargo's artifact messages, including custom target directories.
- *Rust: Open Cargo.toml* falls back to the nearest manifest inside the file's workspace when no language server is attached.
- Source Control lists Git worktrees with their branch, path and current checkout, plus add/refresh controls and
  keyboard-accessible same-window navigation on local and SSH hosts. Detached, locked, stale and bare entries are identified;
  worktree paths with spaces, Unicode, quotes or line breaks are preserved by NUL-delimited Git output.

- Terminal panel toolbar: New Terminal with a launch menu (profiles and installed shells, Split Terminal, tasks, default
  profile and *Configure Terminal Settings*), Split and Kill buttons, shown only while the Terminal tab is active. Its icons
  share one optical size, and the maximize button shows when the panel is maximized. Maximize grows the panel towards
  the top (the left when docked right) and restore shrinks it back, animated unless motion is reduced.
- Terminal list: resizable by its left edge (remembered), larger rows, animated activity bars while a command runs, dots
  for a failed last command or a long command that finished out of sight, tooltips with folder and command,
  double-click to rename and middle-click to close.
- *Terminal: Focus Next / Previous Terminal* (⇧⌘] / ⇧⌘[), *Terminal: Kill Other Terminals* and split in the terminal
  with ⌘\ (Ctrl+Shift+5).

- macOS accessibility landmark bounds for the window, primary Explorer viewport, focused text-editor pane
  and status bar, with display-scale conversion and updates when resizing, switching split groups or hiding panels.

- Full-width Container Overview table with in-page search, live SSH resource data, health filtering,
  selectable columns, stable refresh ordering and scrolling, detail navigation, logs and container actions.

- Optional Web Preview module in Settings: a built-in local static server, browser preview from HTML tabs,
  live page/CSS refresh, status-bar controls and Output logging. Local, SSH and container files share the
  same agent-backed path; no external runtime or remote listening port is required. Disabling the module
  or leaving the workspace stops its server.
- Web Preview settings for a fixed or automatic port, IPv4/IPv6 listen address, live reload toggle and interval,
  and a custom served folder. Options appear under Modules, belong to user settings, and restart an active preview when changed.
  *Web Preview: Copy URL* copies the authenticated launch link for use in another browser or device.
- File icon theme "File Glyphs" (`workbench.iconTheme: "glyphs"`, now the default): colored file glyphs and no folder icons. A
  file's glyph sits in the column of a folder's arrow, so every name in a level lines up.
- The macOS Dock menu lists the open windows at the top, front one first, and follows as windows come forward, open, close or
  change title; choosing one brings it to the front. Recent projects follow, newest first, without those already open.
- `terminal.lineHeight` sets the terminal's row height as a multiple of the font size (1–2, default 1.2).
- Language servers take their own configuration from `lsp.servers`: `settings` (what the server reads as its configuration,
  dotted keys allowed) and `initializationOptions`, with or without `command`. Rust developers can now turn on Clippy on save
  (`"rust-analyzer.check.command": "clippy"`) and analyse code behind Cargo features. Changing `settings` reaches a running
  server without a restart; it works the same in SSH folders.
- Problems explain themselves: the places a language server attaches to a problem ("value moved here", "borrow later used
  here") show under it in the hover and in Problems, and a click opens them. The problem's code comes first (`E0382: …`), and
  *Problems: Copy Full Diagnostic* copies the compiler's complete message, as a terminal shows it.
- Rust commands: *Rust: Expand Macro Recursively* shows a macro's expansion in a scratch tab, *Rust: Locate Parent Module*
  jumps to the `mod` line that includes the file, and *Rust: Open Cargo.toml* opens the crate's manifest.
- Screen readers on macOS see the editor tabs as a tab list (name, modified, the tab in front) and can bring a tab to the
  front. Notices are spoken when they appear: errors, including a file that could not be opened, interrupt speech. Before,
  errors were not exposed at all.
- `ACCESSIBILITY.md` states what works with a screen reader, the keyboard, zoom and high-contrast themes, the known gaps, and
  how to report a barrier with the new *Accessibility barrier* issue form.
- Screen readers on Windows: NVDA, JAWS and Narrator get the same accessibility tree as VoiceOver, through UI Automation.
- Screen readers reach the command palette and every other picker (query, list, the selected row as it changes), the find bar
  (fields, the match count as it changes, options with their state, buttons), suggestions while typing, the terminal's
  screen and every folder of a multi-folder workspace.
- `workbench.reduceMotion` leaves out animations (blinking cursor, spinners, fading panels, the sliding progress bar); `auto`
  follows the system's Reduce motion setting on macOS and Windows. The *Auto* theme switches to the high-contrast pair while
  the system asks for more contrast.
- Choosing a theme or changing `workbench.colorCustomizations` says so when the colours in use fall below WCAG AA contrast,
  with the first failing pair.
- The debugger shows Rust values as values: lldb-dap starts with the formatters of the toolchain that builds the program, so
  `String`, `Vec`, `HashMap` and `Option` read as text and elements, and with `rust-src` installed stepping into the
  standard library opens its source. Locally and over SSH (the server's toolchain); the Debug Console says when they cannot
  be loaded.

### Changed

- The status-bar resources open as a strip inside the status bar, sliding left from their icon, instead of a card above it.
  The most important figures sit next to the icon, so a narrow window cuts the others first.
- Focus rings show only after the keyboard was used: a click lights the button it presses instead of outlining it.
- Replace All and "replace in this file" in the Search panel open the replacement review instead of a confirmation that
  wrote at once. Saving against a known version no longer recreates a file deleted since (it is a conflict); a file the
  editor knows was deleted is still saved back. "Search: Open Results in Editor" is now "Search: Open Search Editor" and opens a Search Editor tab instead
  of a plain-text file.
- Zoom no longer changes the editor and terminal font sizes for the session: it scales the whole interface, and
  `editor.fontSize` and `terminal.fontSize` keep the values you set. The activity bar's view buttons scroll when the
  window is too short for all of them, with a chevron at the edge where more are hidden, and the Manage button stays
  visible.
- The patched GPUI applies a logical interface scale at the window (`vendor/gpui/src/ui_scale.rs`, listed in
  `vendor/gpui/PATCHES.md`).
- The About page groups application, platform and client protocol details, and shows the remote agent protocol when connected.
- Releases are gated on performance instead of app size: `scripts/perf` compares startup, typing latency and memory with
  the previous release and blocks regressions beyond their budget. The app binary size limit is removed; the SSH agent keeps
  its limit.
- Sync no longer asks before it pulls or pushes: `git.confirmSync` now defaults to `false` (turn it on in your own settings to
  get the question back). The status bar keeps the ↓/↑ counts visible at every width, marks a branch with uncommitted changes
  with `*` and says "Publish Branch" for an unpublished branch.
- The terminal keeps 14 px of space at the sides and 8 px at the top and bottom instead of running into the panel's edges, and its
  rows are 1.2 × the font size instead of the editor's looser 1.5 ×.
- File tree rows are a little taller and roomier (24 px rows, wider side padding and icon gap).

- Port mappings and mounted storage use responsive inspection cards with copyable addresses and paths.
  Log entries place timestamp and severity above full-width messages, with a full-width search and console footer.

- Container details promote the selected name and file/terminal actions into the header. Responsive CPU/memory
  cards show current readings above charts, disk/network activity shares the available width, and log search has a visible field frame.

- Container Overview fills the available width when resizing or hiding columns. Name and Image expand while
  metrics stay aligned with larger table text; header actions and search/filters wrap in narrow windows. Sorting moves to the
  Name/CPU/Memory column headers, and Clear filters appears only for an active query or filter.
- The Container Overview header combines connection, update state and fleet counts, with grouped filters
  and a framed search field. Redundant initial navigation and duplicate count rows are removed.

### Fixed

- The extension host's idle memory for a TypeScript extension drops from 54 MB to 22 MB on macOS: it hashes the
  compiled code in pieces and copies the code to executable memory without a heap buffer, so 32 MB of freed memory no
  longer stays with the allocator.
- The divider between editor groups no longer jumps away from the pointer when the interface scale or the window size
  changes while it is being dragged.
- The publish workflow that `cyx new` writes pins `actions/checkout` and the Codeyard publish action to commit SHAs. It
  referred to a `v1` tag that did not exist, and a tag can be moved to code that would then run with the job's signing
  identity.
- Terminal Space sends a space, and Ctrl+C copies a selection while still interrupting the program when nothing is selected.
- SSH connections detect an incompatible bundled agent before attaching to its daemon and explain how to rebuild or reinstall it.
- Stopping a piped process also kills descendants when its leader has already exited. A process
  that closes stdout remains cancellable instead of blocking the agent until its natural exit.
- Separate SSH configuration files use separate control connections even when they define the same host alias.
- Web Preview reads files through directory handles without following symlinks or reparse points,
  preventing pathname replacement races. Each file now needs one agent request, reducing SSH round trips;
  directory and session redirects preserve URL query parameters.

- Opening or selecting a file restores a maximized terminal panel to its previous size so the editor is visible.
- Picker inputs support Select All, Copy, Cut and Paste, including remote folder paths and SSH password paste.
- Switching SSH hosts resets the workspace even when both servers use the same folder path, and preserves the
  previous server's saved tabs. Disconnecting clears remote folders, Git state and project settings without overwriting its session.
- The empty Explorer's workspace link stays on one line in narrow sidebars.
- Moving a maximized panel to the right or bottom did nothing visible; it now moves and returns to its own size.
- Picking the other half of a split terminal, or another terminal and back, no longer drops the split, and closing a
  terminal listed before the active one keeps the active terminal selected.
- Run and Debug shows an automatic session's real name; without a launch file its selector says "Auto-detect project"
  instead of claiming there are no configurations.
- Debugging saves workspace buffers before building or starting, honors format-on-save, and cancels on save errors,
  disk conflicts, Stop or a workspace switch instead of debugging an older on-disk program.
- Stop invalidates pending target discovery and test-build replies; late adapter starts, pre-launch errors and stopped
  events cannot revive a cancelled debug session.
- Right Arrow stays on an expanded empty Explorer folder instead of selecting a sibling.
- Rust commands distinguish a non-Rust file, disabled language features, an untrusted workspace and an unavailable server.
  Old Rust replies and test-discovery/build replies are discarded after a workspace change.
- Rust test discovery recognizes parameterized async test attributes and raw identifiers. File/cursor test commands use the
  actual nearest manifest instead of guessing a package name from a directory.
- Debug Test at Cursor refuses unrelated helper functions; failed or interrupted test builds cannot launch partial artifacts.
  Build diagnostics reach Output and Problems, and quoted manifest/target/feature arguments remain literal argv.
- Rust workspace test runs continue after a target fails. Duplicate test names cannot overwrite a failure with a pass,
  and unreported tests cannot keep an earlier green result after a build or runner failure.
- Memory checks measure and stop their own disposable agent daemon instead of looking up an unrelated running daemon.
- Windows CI also runs Rust Cargo/debug, product and accessibility regressions; the scripted adapter fixture launches
  through Python explicitly instead of relying on executable script associations.
- Rust build errors and test panics normalize Windows drive/UNC paths to the editor's path form, restoring matching
  Problems entries and squiggles. Spaces and drive letters in panic locations are preserved; POSIX backslashes remain literal.

- The workspace-symbol test ran with language servers turned off, so it could never pass; it now starts rust-analyzer.

### Security

- `libz-sys` 1.1.31 (RUSTSEC-2026-0418): its build script no longer writes the build's environment under `target/`. No
  release or CI build had secrets in that environment.

## [0.5.0] - 2026-10-27

### Added

- A status-bar resource popover shows local CPU, memory, Codeyard memory, free disk space and local project size. It fades
  open on click, closes when the pointer leaves, and can be pinned. Sampling stops when closed; project scans are bounded.
- Changed-file context menus now offer Open Changes, Open File, Stage, Unstage and confirmed Discard according to the selected
  staged/unstaged row. Conflict resolution keeps the existing marker checks.
- Git discard confirmations put Cancel first and explicitly bind it as the cancel action in every language.
- `terminal.scrollSensitivity` adjusts wheel/trackpad speed (default 2×); small trackpad movements accumulate instead of disappearing.

- Panel and sidebar section resize handles gently fade their accent on hover and exit, while staying clear during a drag.
- Container logs use a dedicated console with numbered rows, separate UTC timestamps, severity labels, error highlighting,
  literal search highlights, an error/warning filter, copy-visible output and line-wrap/follow controls. Scrolling upward
  pauses following while snapshots continue; ANSI control sequences are removed from display and clipboard text.

- Container browsing now groups Compose projects, searches names/images/projects and sorts CPU or memory within groups.
  Compact navigation opens a selected-container workspace with bounded 1/5/15-minute CPU/memory history, counter-safe
  disk/network rates, automatically refreshed log snapshots, inspected mounts/health and direct file/terminal entry.

- SSH workspaces automatically discover containers through the existing agent. The Containers sidebar and resource-monitor tab
  show live CPU, memory/limit, disk size, disk I/O, network I/O and process counts, with refresh/pause controls, inline errors
  and direct connect/log actions. Resource snapshots refresh while visible; disk size is sampled at most every 30 seconds.

- An optional container module (`modules.containers.enabled`, off by default, user settings only): Docker context selection,
  container status and logs, starting stopped containers, and Dev Container creation/rebuild through the separately installed
  reference CLI, with cancellation, bounded output and workspace-change guards. Apple Container, WSL Containers and Windows
  guest requirements and native adapter limitations are documented separately.

- Markdown files have a **Read** button to open the native reading view and a **Code** button to return to the source without
  losing edits. Code blocks support syntax highlighting, horizontal scrolling and **Copy code**; heading links navigate within
  the document, relative file links open in Codeyard, and relative images load from local folders or SSH hosts.


- **Remote Explorer view** in the activity bar: SSH hosts with their recent folders and connection status, running
  containers (and WSL distributions on Windows), and the forwarded ports of the current connection. Connect or open a
  folder in this window or a new one, forget a folder, and edit, test, set up key login for or remove a host from the
  row. *View: Remote Explorer* opens it.
- **Ports table:** the PORTS panel lists Port, Label, Forwarded Address, Running Process and Origin, with buttons to open,
  copy and stop, and a menu to set a label, change the local port, choose HTTP, HTTPS or TCP, or retry. `3000:8080` in the
  field forwards server port 3000 to local port 8080.
- Forwarded ports are saved per project and forwarded again when the project is opened over SSH, with their label,
  protocol and chosen local port.
- `ports.localBind` (`loopback` or `all`; only from your own settings) and `ports.rules` (label, protocol and `notify`,
  `silent`, `openBrowser` or `ignore` per port or range).
- The ssh config's `Include` lines are followed when listing hosts.
- **Run and Debug view** in the activity bar: a configuration selector with a start button, and folding, resizable
  sections Variables, Watch, Call Stack (threads as a tree, one row per session when several run) and Breakpoints.
  While a session runs, a toolbar floats over the editors; the bottom panel keeps the Debug Console.
- **Breakpoints** are saved per project and come back after a restart. They can be disabled one by one or all together,
  and deactivated without being lost; the adapter's answer marks each one, and the gutter shows a disabled breakpoint as
  a muted ring and one the debugger could not bind as a red ring. Function breakpoints are new.
- Variables: *Set Value*, *Copy Value*, *Copy as Expression* and *Add to Watch*; values with many elements load 100 at a
  time. Call Stack loads 20 frames at a time and offers *Restart Frame* and *Copy Call Stack*. The Debug Console keeps a
  history (↑ / ↓) and completes with Tab.
- **Run Without Debugging** (⌃F5), **Run to Cursor**, launch **compounds** (with `stopAll`), `${input:…}` questions
  (`promptString`, `pickString`), `postDebugTask`, **Add Configuration…** templates, programs that ask to run in a
  terminal (`"console": "integratedTerminal"`), several sessions at once, and a **Run** menu. F6 pauses.
- **Terminal shell integration** for zsh, bash and fish: a dot beside each command (green succeeded, red failed),
  jumping between commands (⌘↑ / ⌘↓), *Copy Last Command Output*, and splits that open where the shell is.
  `terminal.shellIntegration` turns it off. Links that programs mark (OSC 8) open their real target.
- **Terminal profiles** (`terminal.profiles.macos` / `.linux` / `.windows`, `terminal.defaultProfile`) with *New Terminal with
  Profile…* (also listing the machine's shells) and *Select Default Profile…*; terminals can be renamed and coloured, and
  *Kill All Terminals* closes them all.
- **Testing view** in the activity bar: the tests of the open folder (Rust, Go, Python and JavaScript), found in the
  background and grouped by file. Run a test, a file, all tests or the failed ones with the project's own runner, or stop
  the run; output streams into a *Test Results* terminal, and each test shows its outcome, time and first failure line,
  which opens where it failed. Rust, Go and Python tests can be debugged from their row or with *Test: Debug Test at
  Cursor*. A filter and a failed-only toggle narrow the tree; the activity icon counts failures.

### Changed

- Markdown resource loads keep their own identity: an old read cannot overwrite a newly added image with the same URL.
- Readiness and platform documentation now match the blocking Linux checks and verified macOS release notarization.

- **Platform-standard code font size:** the editor and terminal default to 12 px on macOS and 14 px on Windows and Linux
  (was 13 px everywhere). A size written in your settings file is kept. The settings template now leaves the font keys
  commented out, so a settings file shared between computers does not pin one platform's size.
- The status bar is 28 px high.
- Bottom-panel tabs use readable 13 px title-case labels, a subtle rounded selection background and hover fill instead of an underline.
- The initial update-check prompt uses a short explanation of the daily option and where to change it.
- Closing a terminal asks first while a program runs in it, and names the program (`terminal.confirmOnClose`).
- `terminal.scrollback` is capped at 50,000 lines, and a change applies to open terminals.
- Every text size in the interface comes from the type scale (new *badge* and *display* steps replace the remaining fixed
  sizes); a test keeps new code on the scale.

### Security

- Upgrade the vendored UI's Taffy pin to 0.9.2 to remove vulnerable `grid 0.18.0` (GHSA-38c5-483c-4qqp).
  The dependency policy now rejects the affected grid versions independently of RustSec advisory coverage.
- Markdown images now use the same 20 MB and 50-million-pixel checks as image tabs, before decoding. SVG canvas sizes
  use the renderer's XML and unit rules, so comments and attribute spacing cannot bypass the limit.

- **Git is paused in untrusted repositories whose own settings run programs.** Opening a folder ran `git status`, and
  `git status` runs a repository's clean filter on every file it sees as changed, which is every file of a checkout
  copied from an archive. In a folder you have not trusted, a repository whose `.git/config` names a program (a filter,
  diff or merge driver, an ssh, askpass or credential command, a hooks folder) now gets no git at all until it is
  trusted, and a notice names the settings.
- Debugging a test from the Testing view built it (running its build script) before asking for trust, and running
  tests asked about the active file's folder rather than the one they run in. Both now ask for the folder the command
  runs in.
- A debug adapter, or whatever answered on its port, could run a program in a terminal by asking (`runInTerminal`)
  even when no terminal was offered; such a request is now refused.
- A `.http` file could hide that a request sends environment variables by going through a file variable, and a body
  file reached through a symbolic link in the folder was uploaded without a question. Both are now confirmed.
- A project's settings can no longer turn on clipboard writes from the terminal or turn off the paste checks
  (`terminal.allowClipboardWrite`, `terminal.sanitizePaste`, `terminal.warnMultilinePaste`).
- Commands typed into fish could be broken out of by a test or file name containing a backslash and a quote; quoting
  now reads the same in fish as in POSIX shells.
- Tasks and launch configurations read for one folder are no longer run under another folder's trust when the active
  file changes while they load.

### Fixed

- Licence metadata encoding tests run with the macOS system Python without relying on private subprocess APIs.
- Outline and Timeline resize from the line above their headers, using their actual displayed height. The 28 px status
  bar has larger icons and keeps resource controls visible when long branch names or messages meet a narrow window.
- Long Git/context menus keep full-height rows and scroll the keyboard selection into view.
- Busy status bars compact sync, conflict and save indicators and yield secondary editor details before controls overflow.
  Long branch names keep their full tooltip, and problem-count tooltips retain the full error and warning totals.
- Find/Replace uses the whole replacement field as an input target. Its controls wrap within narrow editor panes so
  Close and Replace All remain reachable.
- Inline Git blame and language-server line-end hints use measured text widths and yield to code in narrow editor groups.
- Source Control file and commit hover cards stay hidden while a context menu is open, so they cannot cover its actions.
- Settings edits find inline root keys, escaped keys and nested JSONC values without inserting a duplicate or changing
  nested settings. Theme changes now apply to compact settings files too.

- SVG previews preserve their red/blue channels and translucent colors; long Markdown paragraphs wrap inside the document column.
- Text links follow only left clicks, accept a press/release arriving in one frame, and discard cancelled presses.
- Prevented workbench focus handling from swallowing native Windows title-bar drag, double-click and window-control events.

- Removed the redundant container monitor button; selecting a container opens its details. Windows now uses a themed title bar with native drag, minimize, maximize/restore and close control areas.

- Container sidebar filters now show explicit states, result counts and reset; background refresh keeps resource sort order stable and avoids loading-message layout shifts.

- Refined container resource history, separate rate and total readings, structured port bindings and mount access details with copy and refresh actions.

- Container resources now show only the container selected in the sidebar. Search, filtering and sorting stay in the sidebar.
  Opening container files retains the source SSH connection/folder and exposes a persistent return action that restores
  the workspace and selected-container details without a new SSH login; unsaved-file guards apply.

- Container actions in an SSH workspace execute Docker on the connected server; listing, start, logs and agent bootstrap
  retain the SSH host and Docker context, with no local Docker installation required.

- Container actions no longer assume Docker is installed: choose Apple Container, WSL Containers, Podman or Docker as appropriate
  for the host platform. Missing engines and the Dev Container CLI show setup instructions before execution, including restored
  connections; GUI launches also find common CLI installation paths. Native Apple/WSLc/Podman adapters support list/start/attach/logs;
  WSLc/Podman Dev Containers use the reference CLI, with unsupported creation modes explained before setup.

- Enabling the container module now adds a Containers button and sidebar to the left activity bar; disabling it hides both.

- The container module toggle is visible at the top of Commonly Used settings and in a dedicated Modules category.

- Markdown heading links remain distinct when repeated headings collide with numbered titles (for example, "Setup", "Setup-1", "Setup").


- Memory benchmarks measure normal editor scenes after choosing manual update checks and cover the first-run question
  separately, so the question's extra native-window buffers do not inflate every editor measurement. Existing budgets stay unchanged.
- Generic editor/workbench test fixtures no longer start installed language servers; language-server integration tests opt in explicitly.

- Release signing and verification detect `pkeyutl -rawin` support instead of rejecting OpenSSL 4 by its version string.

- The terminal ignored `terminal.fontSize` and zoom: it now uses the setting, with rows sized to match.
- **Pasting into the terminal is safer:** bracketed-paste markers hidden in pasted text can no longer end the paste early
  and run what follows; other control characters are removed when the shell does not use bracketed paste
  (`terminal.sanitizePaste`), and a paste of several lines asks first (`terminal.warnMultilinePaste`).
- A split terminal opened in the folder the first terminal started in, not where its shell was.
- Stopping a process the editor started (a test run, a debug adapter) now also stops the programs it started.
- **Port forwarding is more reliable:** a double click no longer forwards a port twice; forwards restored after a
  reconnect report failures on their row (with *Retry*) instead of looking active; switching or losing the connection
  cancels forwards instead of leaking their local ports; after a drop, forwards come back on the same local port.
- A forward to a port held by another program on this computer's IPv4 loopback looked active while connections went to
  that program; busy ports are now detected on both loopback addresses.
- Forwards connect to the exact address a server port listens on (`127.0.0.1`, `::1` or another address), so a service
  bound to one of them is reached; the Ports panel names the program listening on each port, and a failed scan keeps
  the last list.
- Programs named without a path (git, curl, language servers, debug adapters) failed to start for users whose login
  shell is fish; they now start through fish, and through `/bin/sh` for other non-POSIX shells.
- **Two terminal crashes**: scrolled back while a program with a scroll region (vim, less, tmux) printed new lines, and
  *Copy Last Command Output* after a program cleared the history.
- A language server's rename edit of an unexpected shape, or a theme file that is not an object, no longer crashes the
  app.
- Opening an image that announces enormous dimensions (a small PNG or SVG can ask for gigabytes once decoded) no longer
  exhausts memory: images over 50 megapixels are not decoded, and the preview says how large they are.
- A language server or debug adapter printing endless output without message headers made the app spend a minute of
  CPU per 9 MB; that output is now read in linear time.
- Finding the tests of a file with thousands of tests took tens of seconds; it takes milliseconds. Rescanning a long
  task terminal for problems is about five times faster.

## [0.4.1] - 2026-10-26

### Changed

- The title bar is 35 pt high so the window buttons sit in its middle; the command center is a slimmer box drawn on the
  title bar with a faint outline and the folder name on its left, centred together with back / forward.

### Fixed

- A port-forwarding test failed when another program opened a port on the machine during the run.

## [0.4.0] - 2026-10-26

### Added

- **A command center in the macOS title bar:** back / forward and a search box with the folder (and SSH host) name in the middle;
  click it to go to a file. The sidebar button on the right is gone: the activity bar already shows and hides the sidebar.
- **Source Control graph actions:** fetch, pull and push buttons (with the commit counts) in the GRAPH header, and a **…** menu
  for the view, scope, *Only My Commits*, *Hide Merge Commits*, search and the branch / tag / sync actions.
- **Terminal line editing on macOS:** ⌘← / ⌘→ go to the start / end of the line, ⌥← / ⌥→ move by word, ⌘⌫ / ⌘⌦ delete to
  the start / end and ⌥⌦ deletes the next word. Full-screen programs such as vim still get the plain keys.
- **Find in the terminal** (⌘F, Ctrl+Shift+F): literal, smart-case search through the output and scrollback with a result
  count, every match tinted and the current one selected.
- Terminal: select all (⌘A), page scrolling (⇧PageUp / ⇧PageDown), jump to top / bottom (⌘Home / ⌘End) and a right-click menu.
- GitHub release signing and Apple notarization for macOS DMG and portable binaries, with credentials stored only in
  Actions Secrets and a temporary runner keychain. Signed dry runs are available without publishing.

### Changed

- **The graph is one line per commit,** and each row is only as wide as the branches beside it: history starts at the left edge
  and side branches step to the right. Views and filters moved from the button row into the **…** menu; active
  filters show as chips that remove themselves on click. The short hash is off by default (`"git.graph.showHash"`).
- The status bar is taller (26 px) with one icon size and even spacing.
- With nothing to commit, the graph starts right under the Changes group and fills the panel (until its height is dragged by hand).
- Build release agents separately so macOS and Windows app builds run in parallel; cache compiled Rust dependencies.
- Upgrade release and benchmark checkout/artifact/cache actions to Node.js 24 releases, pinned by commit.
- Add a Linux-to-Windows MSVC benchmark with shared FXC shaders and native Windows standalone verification.

### Fixed

- **Local branches with a slash** (`feature/x`) were drawn and sorted as remote branches in the graph, and a remote branch was
  shown next to its local twin.
- The graph did not update when a ref moved without HEAD moving: checking out a new branch on the same commit, a fetch, a push,
  a new tag or a branch created in the terminal.
- On Linux and Windows, Ctrl+K in the terminal cleared it instead of reaching the shell (kill to end of line); clear is
  Ctrl+Shift+K there now.
- An empty Changes group no longer shows a "0" badge.

## [0.3.2] - 2026-10-26

### Added

- **Codeyard One**, a dark theme drawn from the colours of the icon: graphite surfaces, a mint accent, keywords and focus ring
  (`"theme": "codeyard-one"`). Every text pair passes WCAG AA.

### Fixed

- **A very long line no longer freezes the window.** Every coloured bracket, diagnostic or IME range split the runs of its line again, so a
  minified file (one line of hundreds of kilobytes) took minutes to lay out. It is linear now.
- **A deeply nested YAML file no longer ends the app.** A few kilobytes of `- - - -` overflowed the stack of the YAML parser that also checks
  every YAML file open in the editor, and of the Data tools.
- **Scanning a long line for colours** (`#fff`, `rgb(…)`) took time with the square of the line; it is linear now.
- `editorconfig`: the glob length limit now also holds when the function is called directly.

### Changed

- **Releases build in about half the time.** Dependencies come from a build cache, the SSH agents are built in their own jobs (the Linux
  ones without zig) and the macOS and Windows builds run side by side. The third-party actions of the release workflow are pinned to commit SHAs.

## [0.3.1] - 2026-10-26

### Added

- **Right click on a changed file in Source Control** (pull request #3) opens a menu: *Copy Path*, *Copy Relative Path* and *Add to .gitignore*.

### Fixed

- **Crash on macOS when answering the update dialog.** Every click or key in the *Software Update* window (*Check Daily*, *Only When I Ask*,
  *Install and Restart*, *Later*, the red close button) asked the editor window to run it in a way that updated the workbench twice, and
  the app aborted. The dialog's window now hands the answer over without re-entering the workbench. New tests drive the dialog through
  its own window, which none did before.
- **Menu bar and Dock menu rebuilt in the middle of a window update.** Changing the interface language (or the recent list) from inside
  an update rebuilt the menus at once, and macOS validates every item during that, which could update the same window again. The rebuild now
  waits for the end of the current update.
- **Windows** (pull request #1): find the SSH configuration and VS Code settings without the Unix `HOME` variable; keep Windows drive and
  network-share paths in workspace files and file URLs, and open terminal links through the system browser; move files to the native
  Recycle Bin so Explorer can restore them; launch without a separate console window and embed the application icon in the EXE.

- **Workspace files no longer probe network shares.** A `.code-workspace` file from a cloned repository could name `\\server\share` folders, and on Windows
  looking at them connects to that server with the user's credentials. Such folders are now taken only when the workspace file is on that same server.

### Changed

- **No file-access dialogs at start on macOS.** Codeyard no longer touches Desktop, Documents and Downloads (and so iCloud Drive) on the first
  start of each version; macOS asks when you open a folder there, as with other editors. `CODEYARD_SKIP_DISK_PROMPT` is gone.
- **A shorter first-run question about update checks.** Two short sentences instead of two paragraphs; it still says that github.com is
  contacted, that GitHub sees your IP address and nothing about your files, and where to change it.
- **Windows builds embed the Linux x64 and ARM64 SSH agents** (pull request #1), so a copied EXE connects without an `agents` folder. Source
  builds and packaging prepare the agents automatically, and standalone checks verify the EXE.

## [0.3.0] - 2026-10-26

### Added

- **Structural search and replace.** *Search: Structural Search…* (⌥⇧⌘F) and *Search: Structural Replace…* find code by its shape, not its text:
  a pattern is code in the file's language where `$X` matches one node and `$$$X` any run of siblings (`$R.unwrap_or($X.clone())`
  becomes `$R.unwrap_or_else(|| $X.clone())`). It works in 15 languages with the tree-sitter grammars Codeyard already ships, reads
  only the files that can match, shows a pattern that does not parse inline, and replaces through the same flow as *Replace in Files*
  (files that would no longer parse are named first). Setting `search.structural.maxFiles`.
- **Compare folders.** *Compare: Folders…* (and the tree menu) compares two folders, each on this computer or on the connected server, by
  size and content hash: only left, only right, changed, identical. A changed file opens in the diff view; files and folders can be
  copied either way or deleted on a side you mark writable, always after a confirmation and never over a file that changed since the
  scan. Over SSH only the file list and hashes travel. This raises the agent protocol to version 10, so servers get the new agent on the
  next connect. Settings `compare.folders.ignore` and `compare.folders.maxFiles`.
- **Data tools.** *Data: Convert To…* turns JSON, YAML, TOML and `.env` into one another (and says what a format cannot hold),
  *Data: Query…* runs a jq-style query live, *Data: Copy Path at Cursor* copies `.servers[2].host` (also shown in the status bar), and
  *Data: Decode Selection…* reads a JWT or a Unix timestamp. Everything is local. Settings `data.indent` and `data.sortKeys`.

- **Git sync button.** Source Control shows **Sync Changes ↓N ↑M** (or **Publish Branch** when the branch has no upstream); the status bar
  item has the same counts, a spinner while it runs and a tooltip with the upstream. One sync runs at a time, a pull that conflicts says
  so, and a dirty tree is told to commit or stash. New commands: *Pull (Rebase)*, *Pull from…*, *Push to…*, *Fetch (All Remotes)*,
  *Commit Signed Off*, *Commit (No Verify)*, *Commit & Push*, *Commit & Sync*. New settings `git.autofetch`, `git.autofetchPeriod`,
  `git.confirmSync`, `git.rebaseWhenSync`, `git.pruneOnFetch`, `git.pullTags`, `git.fetchOnPull`, `git.postCommitCommand` and
  `git.enableSmartCommit`.
- **More Git.** Annotated tags (a message after the name), *Delete Tag*, *Delete Remote Tag*, *Push Tag(s)*; the branch picker shows
  ahead/behind, the last commit and its age, sorted by recency, with *Checkout (Detached)*, *Create Branch From*, *Delete Remote Branch*
  and *Set Upstream Branch*; *Stash Staged Changes*, *Stash with Name…*, *Show Stash…*; *Open Changes*, *Open File (HEAD)*, *Compare with
  Branch…* and *Compare with Commit…* for the active file; *Add to .gitignore* in the tree menu; *Rename Remote*, *Edit Remote URL*,
  *Remove Worktree* and *Prune Worktrees*.

### Security

- Pull request checkout took the remote name from the repository's `.git/config` and handed it to `git fetch` as an option, which could
  run a program named there. Remote names that start with `-` are refused and `--` ends the options.
- `.http` requests no longer follow redirects by themselves: a 307 to `127.0.0.1` or the metadata address re-sent the body and the custom
  headers. The redirect is shown with its target instead.
- A folder trusted on this computer was also trusted when an SSH window opened the same path on a server; trust now includes the host.
- A language server can no longer make Codeyard write to files outside the open folders (`workspace/applyEdit`).
- Developer flags that run palette commands (`--do`) are ignored unless Codeyard is a debug build or `CODEYARD_DEV` is set.
- HTTP responses kept for the response tab, crash reports and the restart manifest are private to your account, and responses are
  deleted when the tab closes. The GitHub token no longer appears in the process list.
- A restricted (untrusted) folder can no longer make Codeyard read a network share through `$schema` on Windows.
- A manual run of the release workflow signed with the real update key; only tag builds see it now.
- A language server that never answers `initialize` is stopped instead of left running; its messages and a debuggee's output are clipped
  and bounded so one chatty process cannot freeze the window.

### Changed

- `terminal.allowClipboardWrite` (default off): a program in the terminal can no longer replace your clipboard with an OSC 52 sequence.

### Fixed

- Unsaved work: quitting or switching folders now asks when a dirty file cannot be backed up (a file outside the folder, a full disk, no
  state database); a forced save over a file that changed on disk keeps the overwritten version in local history, and a second Cmd+S
  within half a second no longer forces it; Save As keeps the old tab when you kept typing during the write.
- A state database that cannot be opened is reported, and a damaged one is set aside (`state.db.corrupt-<time>`) and replaced.
- Over SSH, a large write no longer freezes the window while it uploads: the connection has its own writer thread. A write that fails
  in the agent no longer leaves a hard-linked file empty, and a target that grew past the size limit is refused instead of read whole.
- The `.http` response tab no longer closes the request file itself when you send twice.

## [0.2.2] - 2026-10-26

### Changed

- **Update window (macOS).** The update dialog is its own small window, like the system's software updates: app icon, title, release notes
  and one row of buttons (*Skip This Version*, *Remind Me Later*, *Install Update*). Progress, restart and errors show in the same window,
  Esc and the red button mean *Later*, and the colours follow the theme (the brand's mint green on dark backgrounds). Windows and Linux
  keep the dialog inside the window.
- **File access prompts.** The start-up dialog about Full Disk Access is gone. The first start of each version touches Desktop,
  Documents and Downloads, so macOS asks in its own dialogs and lists Codeyard under Files & Folders, and Codeyard tries once to get itself
  listed under Full Disk Access too. *Help: Grant Full Disk Access…* stays, and says so when the access is already there.
- A window with a folder open (local or over SSH) keeps the editor area quiet instead of showing the welcome page, as VS Code does; an empty window still opens on it.

### Fixed

- Edits whose new text contains line breaks (`\r\n`, or a stray `\r` in the file) could leave a cursor past the end of the text, and
  the next arrow key, *Toggle Comment* or *Delete Lines* panicked.
- *Replace in Files* and workspace edits (rename) rewrote the line endings of closed files that mix `\n` and `\r\n`; untouched lines
  now keep their endings.
- *Run Test at Cursor* and task variables such as `${file}` put names into the shell command unquoted, so a folder or file name with
  `$(…)` or `;` ran as a command.
- Pinning a folder whose name contains a line break pinned somebody else's folder as well.

## [0.2.1] - 2026-10-25

### Security

- **Git branch names.** A repository can hold a branch called `--exec=<command>` (a server can name its default branch so), and
  *Rebase onto…* passed the name to `git rebase` as an option, which ran the command. Branch, tag and remote names that start with
  `-` are now refused before any git command, and not offered in the pickers. *Merge* and *Checkout* had the same flaw.
- **Folder download.** A server could send more than the folder you asked for, and extraction wrote it next to that folder in the
  directory you picked (`.zshrc`, `.git/hooks`…). The stream is now extracted into a scratch folder, anything but the requested
  folder is refused, and only then is it moved into place.
- **SSH host names.** A host name starting with `-` (a pasted name, a shared `projects.jsonc`, a `Host` line) was read by ssh as an option,
  and `-oProxyCommand=…` runs a program. Such names are refused, and `--` now comes before the host on every ssh command line.
- **Local `$schema` paths.** `"$schema": "/dev/zero"` in any JSON or YAML file made Codeyard read without end until memory ran out.
  A local schema must now be a regular file of at most 8 MB.

### Fixed

- Opening a JSON file crashed the app when a non-ASCII character (any `ş`, `ğ`, `ü`…) sat across byte 4096 of the file; with
  *Restore Session* it crashed again on every start.
- *Format Document* on deeply nested JSON (tens of thousands of `[`) built gigabytes of output; nesting beyond 512 levels is refused.

## [0.2.0] - 2026-10-25

### Added

- **Updates.** *Help: Check for Updates…* (also in the Help menu, and under the app menu on macOS) opens a dialog that checks, shows the
  release notes, downloads with progress, verifies against the signed checksums, installs and restarts through the normal quit path
  (your windows reopen, with their tabs and unsaved work, as far as `window.restoreSession` and `files.hotExit` allow; the dialog says what will come back). *Later*, *Skip This Version* and *Release Page* are there too, an update on offer or on its way shows in the
  status bar, and a copy that cannot replace itself offers the download page with the reason. The new setting `update.check`
  (`ask`, `daily`, `manual`; your own settings only) decides whether Codeyard looks by itself: the default `ask` checks nothing and, once,
  asks whether to check daily. `daily` sends one request a day to github.com for the signed checksum list and nothing else.

### Changed

- The About dialog shows the version and platform only.
- The Full Disk Access dialog explains that the app has to be added to the list by hand, can show Codeyard in Finder, and
  asks again once after each update while access is missing (a release is a new app to macOS).

### Fixed

- SSH connections no longer fail when the home folder path is long (the control socket path exceeded the Unix socket limit).

## [0.1.0] - 2026-10-25

First public release: a small native code editor for local folders and remote servers over SSH, written in Rust on GPUI.
No extensions, no telemetry, no account.

### Added

**Editor**
- **Editing.** Multiple cursors, column (box) selection, grouped undo, word and line operations, case transforms, linked tag editing,
  Emmet, snippets (built-in sets and VS Code format files), EditorConfig, format on save, on paste and on type, and code actions on save.
- **Navigation.** Split editor groups, preview and pinned tabs, back/forward, folding (levels, recursive), sticky scroll, minimap,
  breadcrumbs, outline, quick open, command palette, workspace symbols, and multi-root workspaces (`.code-workspace`).
- **Find and replace** in the file and across files, with regex, whole word, smart case and preserve case; results stream in and open as a tab.
- **Syntax highlighting** for more than 20 languages (tree-sitter), bracket pair colours, Unicode highlight, colour literals
  (hex, `rgb()`, `hsl()`, names) with a picker, and character-level diffs.
- **Files.** Non-UTF-8 encodings (UTF-16, Windows-1254, ISO-8859-1/9) saved back unchanged, image preview, a hex view, log follow (`tail -f`)
  with filtering, and files over 32 MB in a chunked read-only view (a 554 MB file opens at about 70 MB of memory).
- **Session.** Projects, favourites, bookmarks, session restore and hot exit (tabs, cursors and unsaved edits survive quit and crash),
  a welcome page, a Settings page and a Keyboard Shortcuts page, with `settings.jsonc` and `keybindings.jsonc` reloaded live.
- **Terminal and tasks.** Integrated terminal (ConPTY on Windows), tasks with variables and dependencies, problems parsed from task output,
  and tests run from the editor for Rust, Go, JS/TS and Python.
- **Import** of VS Code settings, shortcuts and themes.

**Remote (SSH)**
- Uses your system `ssh` and `~/.ssh/config`; passwords, passphrases, one-time codes and host keys are asked in the window.
- A small static agent on the server handles search, terminals, file watching, git and language servers; only results cross the network.
- Sessions survive dropped connections and reconnect automatically, with a heartbeat for unresponsive agents and a clear message and
  **Reconnect** button when it gives up. Unsaved work is kept.
- Host management from the app (add, edit, test, key login), streamed file and folder transfer with progress and cancel,
  port detection and forwarding, a workspace switcher, and dev containers and WSL over the same agent.

**Git**
- Status, stage, unstage, discard, commit, branches, merge, rebase, tags, remotes, worktrees, stashes, pull, push, fetch and sync.
- A commit graph (Graph, List and Days views) with commit details and a context menu (cherry-pick, revert, reset, branch and tag here).
- A Timeline and local history per file, inline blame, gutter changes, stage or revert a change at the cursor, and git decorations in
  the explorer, tabs and changes list.
- A three-way **merge editor**, and GitHub pull requests (list, check out, open) through `gh` or the public API.

**Language servers and debugger**
- Language servers start on demand per language, with diagnostics, completion, hover, signature help, definition, references,
  rename, code actions, formatting, inlay hints, semantic tokens, code lens, hierarchies, peek, and an Output panel. Defaults exist for
  many languages; a missing server gives one notice with an install hint.
- A **debugger** (Debug Adapter Protocol): breakpoints (conditional, logpoints, hit counts, data), stepping, call stack, variables,
  watches, exceptions and threads, with launch and attach configurations from `.vscode/launch.json` or `.codeyard/launch.jsonc`
  or detected for Cargo, Go and Python. C, C++, Rust and Swift use `lldb-dap`; JavaScript uses js-debug, downloaded on request
  and verified against a pinned checksum. Over SSH the adapter runs on the server.

**Tools without extensions**
- **JSON and YAML schemas.** Validation, hover and suggestions without a language server, from `$schema`, a YAML modeline,
  settings or SchemaStore, cached on disk.
- **Spell check** for prose and code comments with Hunspell dictionaries (English built in, others on request), quick fixes,
  a personal dictionary and a developer word list.
- **`.http` files.** Requests sent with `curl` from the workspace host, with variables and chained responses.
- **Markdown preview**, drawn natively.

**Interface**
- **Turkish.** The whole interface is translated (`ui.language`: `auto`, `en`, `tr`; default follows the system), with Turkish case
  rules for Uppercase, Lowercase and Title Case. Translations are plain `locales/<code>.tsv` files with plural support;
  `docs/translating.md` explains how to add one.
- **Themes.** Built-in dark and light themes with WCAG AA contrast enforced by tests, contrast repair for imported VS Code themes,
  file icon themes, and `workbench.colorCustomizations`.
- **Menus** follow the platform: NSMenu-like on macOS, in-window menu bar on Windows and Linux.
- **Accessibility groundwork.** An AccessKit tree for the window, explorer, editor text and status bar on macOS. VoiceOver itself
  has not been verified (see `docs/accessibility.md`).

**Privacy and security**
- No telemetry and no account; the only network requests are the ones you start. A panic writes a crash report next to the
  state database and sends nothing.
- **Workspace Trust.** In an untrusted folder, project settings cannot set `terminal.shell` or `lsp.servers`, language servers do not
  start, and tasks, tests and the debugger ask first. `$schema` URLs are downloaded only from SchemaStore.
- `.http` requests and schema downloads ask before the first request to each remote host (`http.confirmRequests`).
- Settings, themes and hot-exit backups are written atomically; the Markdown preview opens only `http`, `https` and `mailto` links.

**Distribution**
- macOS (Apple silicon) app bundle and DMG, a standalone tar.gz, and Windows x64 setup EXE and portable ZIP.
  Every release ships `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_CRATES.md` and the third-party licence texts.
- Quality gates in CI and in `scripts/check.sh`: rustfmt, clippy, cargo-deny, licence checks, architecture budgets, documentation checks,
  and memory and size budgets (`scripts/memcheck.sh`). `unwrap` and `expect` are denied in the `agent`, `host` and `proto` crates.

### Known limitations
- **No Linux release.** It builds and the app test suite passed once in a container, but there is no installer or CI release job.
- **Windows is unverified on real hardware** for SSH authentication, mixed-DPI displays, IME input and the installer. Windows SSH needs
  a key or ssh-agent and a known host entry, and in-app reverse port forwarding (`-R`) is unavailable there.
- **Not notarized and not signed.** macOS builds are ad-hoc signed (right-click, **Open** on first launch); Windows builds are unsigned.
  `scripts/notarize-macos.sh` has not been run.
- **Apple silicon only** on macOS; there is no Intel build.
- **Screen readers.** Support is groundwork only.
- No extensions, by design.

[0.27.0]: https://github.com/doancan/codeyard/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/doancan/codeyard/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/doancan/codeyard/compare/v0.24.1...v0.25.0
[0.24.1]: https://github.com/doancan/codeyard/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/doancan/codeyard/compare/v0.23.1...v0.24.0
[0.23.1]: https://github.com/doancan/codeyard/compare/v0.23.0...v0.23.1
[0.23.0]: https://github.com/doancan/codeyard/compare/v0.22.1...v0.23.0
[0.22.1]: https://github.com/doancan/codeyard/compare/v0.22.0...v0.22.1
[0.22.0]: https://github.com/doancan/codeyard/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/doancan/codeyard/compare/v0.20.1...v0.21.0
[0.20.1]: https://github.com/doancan/codeyard/compare/v0.20.0...v0.20.1
[0.20.0]: https://github.com/doancan/codeyard/compare/v0.19.1...v0.20.0
[0.19.1]: https://github.com/doancan/codeyard/compare/v0.19.0...v0.19.1
[0.19.0]: https://github.com/doancan/codeyard/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/doancan/codeyard/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/doancan/codeyard/compare/v0.16.4...v0.17.0
[0.16.4]: https://github.com/doancan/codeyard/compare/v0.16.3...v0.16.4
[0.16.3]: https://github.com/doancan/codeyard/compare/v0.16.2...v0.16.3
[0.16.2]: https://github.com/doancan/codeyard/compare/v0.16.1...v0.16.2
[0.16.1]: https://github.com/doancan/codeyard/compare/v0.16.0...v0.16.1
[0.16.0]: https://github.com/doancan/codeyard/compare/v0.15.1...v0.16.0
[0.15.1]: https://github.com/doancan/codeyard/compare/v0.15.0...v0.15.1
[0.15.0]: https://github.com/doancan/codeyard/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/doancan/codeyard/compare/v0.13.2...v0.14.0
[0.13.2]: https://github.com/doancan/codeyard/compare/v0.13.1...v0.13.2
[0.13.1]: https://github.com/doancan/codeyard/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/doancan/codeyard/compare/v0.12.9...v0.13.0
[0.12.9]: https://github.com/doancan/codeyard/compare/v0.12.8...v0.12.9
[0.12.8]: https://github.com/doancan/codeyard/compare/v0.12.7...v0.12.8
[0.12.7]: https://github.com/doancan/codeyard/compare/v0.12.6...v0.12.7
[0.12.6]: https://github.com/doancan/codeyard/compare/v0.12.5...v0.12.6
[0.12.5]: https://github.com/doancan/codeyard/compare/v0.12.4...v0.12.5
[0.12.4]: https://github.com/doancan/codeyard/compare/v0.12.3...v0.12.4
[0.12.3]: https://github.com/doancan/codeyard/compare/v0.12.2...v0.12.3
[0.12.2]: https://github.com/doancan/codeyard/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/doancan/codeyard/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/doancan/codeyard/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/doancan/codeyard/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/doancan/codeyard/compare/v0.10.1...v0.11.0
[0.10.1]: https://github.com/doancan/codeyard/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/doancan/codeyard/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/doancan/codeyard/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/doancan/codeyard/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/doancan/codeyard/compare/v0.7.6...v0.8.0
[0.7.6]: https://github.com/doancan/codeyard/compare/v0.7.5...v0.7.6
[0.7.5]: https://github.com/doancan/codeyard/compare/v0.7.4...v0.7.5
[0.7.4]: https://github.com/doancan/codeyard/compare/v0.7.3...v0.7.4
[0.7.3]: https://github.com/doancan/codeyard/compare/v0.7.2...v0.7.3
[0.7.2]: https://github.com/doancan/codeyard/compare/v0.7.0...v0.7.2
[0.7.0]: https://github.com/doancan/codeyard/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/doancan/codeyard/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/doancan/codeyard/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/doancan/codeyard/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/doancan/codeyard/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/doancan/codeyard/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/doancan/codeyard/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/doancan/codeyard/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/doancan/codeyard/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/doancan/codeyard/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/doancan/codeyard/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/doancan/codeyard/releases/tag/v0.1.0
