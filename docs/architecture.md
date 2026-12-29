# Architecture

Codeyard is a native code editor written in Rust on GPUI. Design goals: low memory, fast start, one code path
for local and SSH workspaces, no telemetry, no embedded web view. The core is complete on its own; extensions are optional and
follow the design in [plugin-architecture.md](plugin-architecture.md): Wasm code in a separate sandboxed process
(`codeyard-exthost`), never in the app. This page lists the extension crates; how they work (runtime, permissions,
sandbox, registry) is described in plugin-architecture.md and [registry.md](registry.md).

## Workspace layout

```
crates/
  buffer/   rope buffer, edits, undo, cursors and selections; no UI dependency
  proto/    agent protocol: request/response types, frame codec, VERSION
  agent/    remote binary: file system, search, watch, pty, child processes, big-file index, daemon
  test-home/ test-only: gives a test process, and all it starts, a scratch home folder
  host/     `Host` trait: LocalHost (agent in a thread) and RemoteHost (system ssh); askpass bridge,
            file transfer, ~/.ssh/config editing
  syntax/   tree-sitter grammars and highlight queries
  schema/   JSON/YAML schema engine (parse with spans, validate, hover, completion, SchemaStore)
  spell/    Hunspell dictionaries, tokenizer rules, personal dictionary, dictionary download
  state/    local SQLite state (`schema.sql`)
  task-engine/ bounded task definitions, dependency plans, scheduling and variable resolution; no UI or process side effects
  ext-manifest/ extension manifest (`codeyard-extension.toml`): parsing, validation with author-facing errors,
            activation, permissions and risk; shared by the app, `cyx` and the registry (see plugin-architecture.md)
  ext-pkg/  extension packages (`.cyx`): reproducible writer, strict reader, content digest
  ext-ui/   extension views: the 22-element tree and its wire form, validation and caps, keyed diff, input state kept
            by the host, accessibility roles, events; the GPUI renderer is in `app`
  ext-core/ installed extensions: content-addressed store, `extensions.lock.jsonc`, install / update / rollback /
            uninstall as crash-safe transactions, the startup index, permissions ∩ Workspace Trust; the registry's
            signed index (`yard.rs`) and publisher signatures (`publisher.rs`), verified offline
  ext-api/  the extension API: the `codeyard:api` WIT package, the permission each interface needs, its values in Rust
  ext-proto/ frames between the app and an extension host process: handshake, size cap, byte-rate budget
  ext-host/ `codeyard-exthost`, which runs one code extension's WebAssembly component; the only binary with wasmtime;
            ships beside the app
  ext-net/  network for extensions: HTTPS to the hosts in `net` only, every connection's peer address checked,
            re-checked redirects, byte budgets, timeout and cancellation (hyper + rustls)
  ext-sdk/  `codeyard-extension`, the Rust SDK extension authors depend on: async calls over tickets, built for
            wasm32-wasip2 (wit-bindgen) or, on the host target, against the mock host (not in the app)
  ext-test/ `codeyard-extension-test`, the mock host for extensions' native unit tests (not in the app)
  cyx/      the extension authors' command: new, dev (`--extension-dev`, hot reload), check, package (builds Rust
            extensions), test (runs one in `codeyard-exthost`), import-vscode; ships beside the app
  yard/     the extension registry's publish service (`yard` binary, hyper + SQLite): signed uploads, registry checks,
            the static signed index; runs on the registry's server, not with the app (see registry.md)
  theme/    colour tokens -> Rust constants (`design/tokens*.json`, `build.rs`), built-in themes
  app/      GPUI views, commands, keybindings, the workbench; the only crate that depends on GPUI
vendor/
  gpui/     GPUI 0.2.2 with local patches (see vendor/gpui/PATCHES.md)
  xattr/    local patch so the vendored GPUI compiles on Linux
```

Rule: nothing except `app` depends on GPUI. `agent` also has no UI or network dependency; it is a static
musl binary of about 1.5 MB.

## The workbench

`crates/app/src/workbench.rs` owns the `Workbench` entity. To keep it reviewable it follows three rules:

1. **Topic files.** Behaviour lives in `workbench_<topic>.rs` files (`workbench_git`, `workbench_hosts`,
   `workbench_http`, `workbench_schema`, `workbench_spell`, `workbench_pulls`, `workbench_transfer`, …). They are
   child modules included with `#[path]`, so they read the workbench's private fields with `use super::*`.
   The editor is split the same way (`editor_*.rs`), and so is `Buffer` (`lines.rs`, `transform.rs`,
   `occurrences.rs`). A large topic has sub-topic files of its own: Run and Debug is `workbench_debug.rs` (sessions,
   stack, variables, console) with `workbench_debug_breakpoints.rs`, `workbench_debug_launch.rs`,
   `workbench_debug_view.rs` and the test-only `workbench_debug_testing.rs`; they reach the workbench through
   `super::super`. The git status refresh is `workbench_vcs.rs`, separate from the git commands in `workbench_git.rs`.
2. **State groups.** New state goes into a group struct in `workbench_state.rs` (`TabsState`, `LspState`,
   `GitState`, `ChromeLayout`, `NavState`, `ConfigState`, `PersistState`, `RemoteState`, `RootsState`,
   `TaskState`, `DebugUi`), not into `Workbench` itself. `LspState` also carries the schema, spell and `.http`
   state. The `Workbench` struct stays under 80 lines.
3. **Large enums** (`OverlayKind`, `InputPurpose`, `MenuCmd`) live in `workbench_types.rs`.

Notifications are `notifications.rs` (the bounded log: severity, source, collapsing of repeats, unread counts; no UI and no
clock) and `workbench_notifications.rs` (a child of `workbench_panels.rs`: `Workbench::notify` / `notify_with` are the only way a
message reaches the user; the toast, Do Not Disturb, the list's keyboard and commands) with `workbench_notifications_view.rs` (the bell and
the list). Nothing assigns a toast directly, and the history is never persisted.

A notification's button is a `NoticeAction` (a palette command, `Reveal(path)`, `OpenFile(path, line)` or `Retry(RetryKind)`): plain
data, never a closure or an entity, so the history cannot keep anything alive. `workbench_notification_actions.rs` is the one place that
turns an action into work. `errors.rs` is the pure text of a failed file operation (`describe_io`, `describe_host`: what failed, the path,
the cause, a next step; the raw system text goes to the detail). `persist_failures.rs` queues a failure reported from `&self` code (the
session saves) for the next frame and reports each area once per session.

Compare Folders is three files: `compare_logic.rs` (matching two `HashTree` scans, plans, report; no UI), `compare_folders.rs` (the tab) and `workbench_compare.rs` (picker, trust gate, copies and deletes checked against the scan).

The Explorer's tree (`tree.rs`) keeps its rows and events; the filter and file nesting hang off it as `#[path]` children:
`tree_match.rs` (case-insensitive, Turkish-i-aware name matching), `tree_universe.rs` (every path of the workspace in tree order,
built once on a worker thread, scanned per keystroke), `tree_filter.rs` (the box, its state, the host's file list),
`tree_nesting.rs` (the rules and the grouping of one folder's entries, pure) and `tree_nest_rows.rs` (open parents and the
per-folder grouping cache). The image viewer is `large_image.rs` (reading, decoding, drawing; a child of `large.rs`) with
`large_image_zoom.rs` (scale and pan as numbers) and `large_image_info.rs` (format, size and animation read from the bytes).
Decoding happens off the UI thread after the header checks refuse what would take gigabytes; SVG is rasterised again per zoom
through `SvgRenderer` (exported by a small GPUI patch, see `vendor/gpui/PATCHES.md`).

Source Control: Open All Changes is `changes_view.rs`, a child of `diff.rs` opened as a page by `workbench_changes.rs`. It cuts
each file with the single-file diff's text model (`diff_model.rs`) and draws its lines with the same cells (`diff_cells.rs`);
`changes_list.rs` (pure apart from reading through the `Host`) lists the files of both sections within 300 files and 32 MB, flattens
them into one `uniform_list`, and colours the syntax on a worker after the page shows. A block is staged with `diff_stage::write`.

Source Control's diff of a file that is not text is `diff_media.rs`, a child of `diff.rs`: both sides are read as bytes
(`git::show_bytes_checked` keeps "not there" apart from "could not be read"), sorted by what they hold and not by the file name
alone (an LFS pointer named `.png` stays a text diff), and decoded on the worker with the image tab's limits (`image_size`) before the
view draws them. History is rewritten in `git/rewrite.rs`: the plan is checked without writing, the new commits are built in a
temporary worktree and installed with one `update-ref` that names the old tip, so the checkout's index and files are never touched;
the graph (`scm_graph.rs`) picks the run and the commit hover card, which reads a commit's changes once through `graph::commit_detail`
when the tooltip shows. `git/explain.rs` holds the sentences for failures with a usual cause and `OpState` (`repos.rs`) is the one
reader of "Git is in the middle of something"; `git::blocking_operation` is what the commands that would start another operation ask.
Local History's rules are in `history.rs` (secret names, the user's patterns, deleting) and the decision per save in
`workbench_history.rs`, for both ways a copy is written.

`scripts/arch-check.sh` enforces size limits and only ever lowers them: `workbench.rs` ≤ 2600 lines,
`editor.rs` ≤ 1700, `buffer/src/lib.rs` ≤ 1800, every other source file ≤ 1500 (`*_tests.rs` and test helpers ≤ 2500,
`tests.rs` and `qa_*_tests.rs` ≤ 6000), `Workbench` struct ≤ 80 lines. When a
limit is hit, split the file instead of raising the limit. Inline test modules longer than a screen go in a file of
their own beside the code (`host/src/tests.rs`, `settings_tests.rs`), so a limit measures the code itself.

Test-only accessors (`*_for_test`) are in `workbench_testing.rs`, in a topic's own test-only module
(`workbench_debug_testing.rs`) and in the editor's own files; tests never reach into private state any other way.

Rust workspace discovery, target selection and compiler messages share `cargo_project.rs`; `cargo_args.rs` turns
generated test commands back into literal Cargo argv. Debug executable paths come from Cargo artifacts rather than
directory guesses. `workbench_debug_save.rs` coordinates workspace saves before discovery/build/start and cancels
the start on a save error, Stop or a changed workspace. Editor saves keep their hash/conflict protection.

`Cargo.toml` dependency intelligence lives in `cargo_deps*.rs`, hung off `cargo_project.rs` (`cargo_project::deps`; `main.rs`
is at its size limit). The core (manifest parsing with `toml_edit`, version logic with `semver`, the sparse-index client, the
cache, text edits) knows nothing of GPUI; the network is one trait, `Fetch`, with the system `curl` behind it and a fake in
the tests. `editor_cargo.rs` binds a registry to a manifest's editor (hints, completion, hover); `workbench_cargo.rs`
(a child of `workbench_rust.rs`) refreshes it, runs Quick Fix, the palette commands and `cargo add` / `cargo remove`.
A language server's multi-file edit (rename, quick fix) is reviewed before it is written: `lsp/refactor/` holds the pure parts
(`edit` reads the `WorkspaceEdit`, `plan` makes the checked plan on top of `replace_plan`'s file plans, `apply` runs it as a
transaction with rollback, `env` is the plan's view of a host) and the review page (`preview`, with `a11y_refactor.rs`);
`workbench_refactor.rs` reads the open editors, applies, undoes and answers the server. Tests use a real rust-analyzer answer
kept in `crates/app/testdata/refactor`.
The Rust toolchain integration is split the same way: plain logic in `rust_toolchain.rs` and its children (`rust_runnables`,
`rust_status`, `rust_target`, `rust_nextest`, `rust_explain`, `rust_hints`, `rust_views`; no GPUI) and `lsp/rust.rs` (rust-analyzer's
protocol extensions as data); the workbench side is `workbench_rust.rs` with `workbench_rust_*.rs` sub-topics (status, server
controls, runnables, explain, views, target, nextest). The gutter marks are drawn by `editor_runnables.rs`, the token
modifiers by `editor_semantic.rs` and `editor_overlay::modifier_runs`. Tests use real rust-analyzer and cargo-nextest output
kept in `crates/app/testdata/rust-analyzer` and `crates/app/testdata/nextest`.

## Stack

| Layer | Choice | Why |
| --- | --- | --- |
| Language | Rust 2024, cargo workspace | no GC, predictable memory, one binary |
| UI | GPUI 0.2.2, pinned with `=`, vendored | in an early comparison with Iced (throwaway programs, no longer in the repository) it used about a third of the memory and started 7× faster; API is pre-1.0, so upgrades are deliberate |
| Text | `ropey` | O(log n) edits, constant cost on large files |
| Syntax | `tree-sitter` with highlight queries | incremental, only the visible range is coloured; only the front tab keeps a tree |
| Fuzzy matching | `nucleo-matcher` | quick open and palettes |
| Search | `ignore` + `regex` in the agent | respects `.gitignore`, streams results, cancellable; the same matcher serves find-in-file (Turkish i/ı/İ/I folding) |
| Structural search | `tree-sitter` in the app; the agent's text search picks the files | App-side on purpose: the agent has no tree-sitter and stays a 1.5 MB binary, and no protocol request is added. The agent finds files that contain the pattern's longest token, the app reads only those and parses them one at a time |
| Terminal | `alacritty_terminal`; the agent opens the pty | mature VT emulation, same path locally and over SSH |
| SSH | the system `ssh` with ControlMaster | `~/.ssh/config`, ProxyJump, agents, 2FA and certificates come for free |
| Protocol | length-prefixed `postcard` frames | small and fast; file contents travel as raw bytes |
| Git | the system `git`, run through `Host::exec` | hooks and signing behave exactly as in a shell; parsing lives in the app |
| LSP / DAP | own JSON-RPC clients over `Host::proc_*` | the server runs where the files are |
| File watching | agent polls a small path set once a second | no dependency, identical on NFS and every other file system |
| Encodings | small built-in tables (UTF-16 with BOM, Windows-1254, ISO-8859-9/1) | `encoding_rs` would add about 1 MB |
| Settings | JSONC, comments preserved on write | `~/.config/codeyard/settings.jsonc`, `keybindings.jsonc`, `themes/`, `.codeyard/settings.jsonc` per folder |
| Local state | SQLite (`rusqlite`, bundled), WAL | atomic and crash safe; see `crates/state/schema.sql` |
| System banners (macOS) | `objc2-user-notifications` (only the parts used; same `objc2` family as the Dock and accessibility code, MIT / Apache-2.0 / Zlib) | the projects list says when a project needs the person even while Codeyard is in the background, and a click on the banner opens it (`system_notifications.rs`); nothing is done without an application bundle, off macOS or in tests |
| Allocator | `mimalloc` in the app, system allocator in the agent | lower fragmentation; small agent |
| Schemas | `jsonschema` (no default features), `yaml-rust2` | validation and hover without Node; alias budget bounds YAML expansion |
| Data tools | `serde_json` (key order kept), `toml`, `yaml-rust2` through the schema crate | convert and query JSON, YAML, TOML and .env in `datalens*.rs`; pure functions on text, a query language with no I/O |
| Spelling | `spellbook` (pure Rust Hunspell) | English built in, other languages installable |

Local editing requires no server or account. Outbound requests include the Yard extension registry, SchemaStore and schema downloads (cached 7 days, can be disabled),
dictionary installs, GitHub pull request listing, requests sent from `.http` files, update checks and crates.io lookups for
`Cargo.toml` (index.crates.io and crates.io, only the crate names and what the user types; see
[Cargo dependencies](user-guide.md#cargo-dependencies)). The update check is the one the app starts by itself, and only when the
user chose daily checks (`update.check`); the crates.io lookups also start by themselves, but only after the user turned on
`rust.cargo.dependencyLookups` (off by default, asked once above a `Cargo.toml`), and otherwise run only when the user asks
(*Cargo: Check Dependency Updates*, *Add Dependency…*, an update command). Otherwise a request happens when the user asks
for one. It downloads two small files from github.com (see [Updates](#updates) for exactly what GitHub sees).

## Updates

`update.rs` (check, download, verification) and `update_install.rs` (installing) hold everything except the UI.

- **What is fetched.** From `<repository>/releases/latest/download/` (`CODEYARD_UPDATE_URL` replaces it): `SHA256SUMS.txt` and
  `SHA256SUMS.txt.sig` (at most 64 KiB and exactly 64 bytes). Only when the signed list names a newer version: `RELEASE_NOTES.md`
  (256 KiB) and, when the user agrees, the installer for this platform (400 MiB); these two come from
  `<repository>/releases/download/v<version>/` (the tag of the version the verified list names), so a release published in between
  cannot be mixed with the list. No GitHub API, no token. github.com answers each request with a redirect to
  `release-assets.githubusercontent.com`; what GitHub sees is the IP address and `curl`'s user agent. No cookies, no identifier in
  the URL, nothing about the user's files. The requests are made by the system `curl` (absolute path on macOS; https only, TLS 1.2+,
  five redirects, timeouts, stall detection) and a `404`/`410` is told apart from a connection failure by the status in curl's message
  (curl 8 on macOS ends an HTTP/2 error with exit status 56, not 22). `SHA256SUMS.txt` answering 404 means there is no release to look
  at (`NoRelease`: not an error to retry, not "up to date" either, because the latest release cannot be judged); `SHA256SUMS.txt.sig`
  answering 404 means the release is unsigned (`Unsigned`, like v0.1.0 today). A signed list that names no installer for this
  platform is still an update (`asset: None`: the UI points to the release page); one that names no installer for any platform, or no
  `RELEASE_NOTES.md`, is refused. The list's format is strict and `scripts/verify-release.sh` applies the same rules.
- **What is verified, in this order.** The Ed25519 signature over the exact bytes of `SHA256SUMS.txt` against the public keys
  built into the app (`TRUSTED_KEYS`, a list so that a key can be rotated); only then is the list parsed. The version comes
  from the signed asset names (`x.y.z`, digits only) and is offered only if it is strictly newer than the running one and not
  lower than the highest version this installation was ever offered (`update.highest_seen`, a replayed older list is logged and
  ignored). The notes and the installer must match their signed SHA-256; the installer is hashed again right before it is mounted
  or run.
- **What the signature cannot do.** It has no date and no revocation. Anyone who can answer a client's requests can freeze it on an
  older signed release, and a client that never saw a newer one cannot recognise a replay (`highest_seen` only helps clients that
  did). The remedy is a key rotation in a normal release (see `TRUSTED_KEYS` and [SECURITY.md](../SECURITY.md#updates-and-signatures)).
- **When.** `Policy::Daily` (setting `update.check`) allows one successful check in 24 hours; a failed check does not count, so
  the app looks again every three hours while it runs, at most three failed attempts per rolling day (`retry_allowed`, kept in
  memory: a restart starts fresh). `Ask` and `Manual` never check by themselves. A check never installs anything: download and
  install are separate steps that need the user's confirmation. The first-run question waits for a quiet keyboard (3 s without a key).
- **Installing.** macOS, app bundle in a writable folder: the disk image is mounted read-only at a private mount point, the app
  is copied next to the installed one, then checked (bundle identifier, version, `codesign --verify --deep --strict`), then
  exchanged with it in one atomic step (`renamex_np` with `RENAME_SWAP`), or, where the file system cannot, swapped by two renames
  that are undone on failure; the swapped-out copy is deleted. Nothing clears the quarantine flag: `curl` does not set one, so an
  update installed this way skips Gatekeeper's first-launch check. Tag releases are Developer ID signed and notarized
  (see [platform evidence](platforms.md#macos-specifics)). Leftovers of a run that died
  (`.Codeyard.update-<pid>.app`, `.Codeyard.old-<pid>.app` beside the app, `codeyard-update-mnt-<pid>-*` mount points, an `updates/`
  download folder older than two hours) are removed before staging and at start, never those of a live process, and never the backup
  while the installed app is missing. Windows, Inno installation: the verified setup program runs silently. Everything else (debug
  builds, bare binaries, Linux, a portable zip, a read-only `/Applications`) is `Manual(reason)`: the UI shows the release page and
  says which reason it is. Helper programs are run by absolute path (`/usr/bin/curl`, `hdiutil`, …); tests inject a different `curl`
  through `Config`.
- **The UI.** `workbench_update.rs` is the state machine (`Idle`, `Checking`, `UpToDate`, `Available`, `Downloading`, `Installing`,
  `Ready`, `Error`) and everything the dialog says; `workbench_view_update.rs` draws it; the status bar's **Update to X** button (`workbench_view_status.rs`; one click is `Workbench::click_update_button`) and the activity bar's gear button badge and first menu entry (`workbench_view_explorer.rs`, `workbench_menus.rs`) show it; About and Release Notes reuse the same dialog (`Dialog::About`, `Dialog::WhatsNew`), and `whats_new.rs` reads the running version's notes from the compiled-in CHANGELOG for the dialog shown after an update. The network, the
  installer, the clock and quitting are behind `UpdateBackend` (`update_backend.rs`), so tests script every outcome. Machine-written
  values (time of the last good check, skipped version, installed version, the version that ran last, when the question may come back) are
  keys `update.*` in the state database; the one setting, `update.check`, is user-only like `ui.language`. Restarting goes through the
  normal quit path (hot exit), starts the new version first and quits second.
  **The restart hand-over** (`update_restart.rs`): after hot exit has saved every window and before the relaunch, the old process writes
  `update-restart.json` into the state folder (atomically): the version just installed, the time, and for each window with a folder its
  local path or SSH alias + path, plus which window was in front. The relaunch helper starts the app with `--after-update`
  (macOS: `open -n <app> --args --after-update`, the arguments are positional parameters of the script, never script text; Windows: the
  `[Run]` entry of `codeyard.iss`, unverified there); only with that flag does `main` read the file, and it deletes it first: a second
  start finds nothing. It is ignored (logged, ordinary start) when it is missing, unreadable, not valid, from another version, older than
  ten minutes or from the future, or when a folder or `--connect` is on the command line. It is never read from a project and carries no
  tabs: a window's tabs and unsaved edits come from the per-folder session when `set_root` opens the folder
  (`window.restoreSession`, `files.hotExit`). If the relaunch fails the file is removed again. Why a file and not folder arguments: several
  windows' paths would have to pass through `open --args` and the installer's parameters, with their quoting; and this way the
  consumer can check age and version. While ANY window is swapping the app in, quitting asks in
  every window and that window cannot be closed (its result is the only thing that records the installed version). Closing the dialog
  of a failed update drops the failure, so its status item goes and the next background check is not held back. User-facing
  description: [user guide](user-guide.md#updates).

## Local state

`crates/state/schema.sql` is the single source of the SQLite schema (`hosts`, `workspaces`, `open_editors`,
`file_state`, `backups`, `history`). One user, one process; access control is file permissions. A workspace is
unique per host + path (`coalesce(host_id, 0)` index). Settings and keybindings are not in the database; they are
hand-editable JSONC files.

Safety rules of the state crate: opening runs the first-time schema and every migration in one `IMMEDIATE` transaction
(two windows starting together cannot collide, an interrupted setup leaves nothing half-made); a database written by a
newer Codeyard is refused instead of used; writers use `IMMEDIATE` transactions and a 5 s busy timeout, WAL with
`synchronous = NORMAL`; "remove from recent" only *hides* a workspace (`hidden = 1`), so its unsaved-work backups, tabs and
favourites survive and return when the folder is opened again.

Files the user edits by hand (settings, keybindings, projects, themes) and the hot-exit blobs are written with
`fsutil::write_atomic` (exclusive temp file, `fsync`, `rename`; symlinks and permissions are preserved), never with a
truncating `fs::write`.

## Design decisions that bite

- **No round trip per key press.** Editing happens in the local rope; the network is used for reads, saves,
  searches and process I/O.
- **Save conflicts.** `Write` carries the expected hash. If the disk changed, the agent answers `Conflict` and the
  UI offers overwrite / compare / reload. A dirty buffer is never reloaded automatically.
- **Atomic saves** keep owner, mode and symlink target (the real file is written, via temp file and rename).
- **Large files.** Above 1 MB syntax highlighting is off. Files over 32 MB (`proto::MAX_FILE`) are not loaded into
  a rope: they open in a read-only chunked view backed by the agent's incremental line index, which is also what
  log follow uses. An editable file lives completely in memory; that is a deliberate limit.
- **Multiple cursors.** The buffer keeps a sorted, non-overlapping list of selections plus a primary index. One edit
  group is one undo step (parts apply back to front so coordinates stay valid; undo walks front to back).
- **Unicode.** Cursor movement is by grapheme cluster; LSP positions are UTF-16; CRLF, BOM and the file's own
  encoding are preserved on save.
- **LSP sync.** Incremental `didChange`; results carry an epoch so late answers for another document or a dead
  server are dropped. Whole-document requests are skipped on very large files.
- **Untrusted workspaces.** See "Workspace Trust, in one place" below: nothing in a folder runs, loads or downloads
  anything beyond the table's allowances until the user trusts it.
- **GPUI upgrades** are deliberate: the version is pinned, local patches are listed in `vendor/gpui/PATCHES.md`
  and re-applied on every upgrade.

## Who owns local processes

Locally the agent is a thread of the app (`host::local()`), so the app is the parent of every task, test run, language
server, debug adapter and terminal shell it starts. Each task leads its own process group on Unix (so Stop reaches its
descendants) and runs in a kill-on-close job object on Windows; each terminal shell leads its own session. A normal
quit or a closed terminal ends them through `Drop`. A signal or a crash runs no destructor, though. On Windows the system
still closes the job handles and pseudo consoles, which ends their processes. On Unix nothing did: a process group or
session has no tie to the process that created it.

**Today: a process guard (`agent::guard`).** Before the first window opens, the app starts the same binary again as
`codeyard --process-guard`, in a process group of its own and with only a pipe for standard input. The app keeps the pipe's
write end; Rust opens pipes close-on-exec, so no task, shell or helper inherits it. Every spawn in `agent::proc` and
`agent::pty` sends the guard one line: `t <pgid>` for a task's group, `p <pgid>` for a terminal's session. Before a
leader is reaped the app sends `- <pgid>`: after reaping, the id may be reused, so the guard never holds one that is
free. However the app ends, the kernel closes the pipe. On end of input the guard:

- sends SIGKILL to every task group at once (an orphaned build or test run has no one to report to);
- sends SIGHUP and SIGCONT to every terminal group, then SIGKILL to whatever is still there after `PTY_GRACE` (2 s), so a
  shell can save its history and end its jobs.

Then it exits. The guard ignores SIGHUP and SIGINT meant for the app's terminal. A pipe works the same on macOS, which has
no `PR_SET_PDEATHSIG`. On Linux a death signal would also only follow the creating thread, and it reaches the leader but
not its descendants. The guard costs one process that reads one line per spawn, and starting it takes one `fork`/`exec`
before the first window. It runs the app binary, which branches off before any app or GPUI set-up. Measured on macOS
with a debug build, it uses a 4.7 MB physical footprint and 11.7 MB resident, mostly the binary's shared pages. The same
mode of the much smaller agent binary uses 1.5 MB, so a dedicated helper is the way to shrink it if that matters. The agent binary has the same `--process-guard` mode (4 KB of the static Linux agent: 1620 → 1624 KB, budget
1792 KB). The protocol is unchanged: the guard lives on the owner's side of the connection.

**Closing a terminal (`agent::pty_end`).** The same order while the app runs: SIGHUP and SIGCONT to the shell and to the
program in front, then SIGKILL after 2 s for what is left. A thread waits, never the request or the session's end; a process
that is about to exit (`--stdio`, an idle daemon) waits for those threads. Jobs started with `nohup` or let go with `disown`
live on, as in every terminal. The guard hangs up and ends the program in front as well: with job control it is a group of
its own, and the system forgets which one it was as soon as the terminal closes, so the reader of the output
(`agent::pty_front`) tells the guard whenever it changes, a moment after the output pauses. On Windows the pseudo console is closed (its programs get the close event) and the shell is
terminated after 2 s.

What the guard does not cover:

- A descendant that moves to a process group or session of its own (`setsid`, a daemonizing tool), on any platform.
- A group whose leader was already reaped while descendants still ran.
- The instant between `spawn` and the registration line; for a program that comes to the front of a terminal, 0.3 s.
- Remote hosts: there the daemon (`docs/remote.md`) owns the processes and ties them to the connection.

**Terminals that outlive the app (#82).** A window's terminals, in the panel, in editor groups and in windows of their own,
run in an agent daemon session that can outlive the app. For a local folder (with `window.restoreSession`, Unix) that is
the terminal daemon, the same daemon as over SSH (`agent::daemon`); everything else of a local folder stays on the
in-process agent, so file access and tasks keep their speed and the guard's immediate kill. For an SSH folder it is the
agent daemon on the server, which already keeps sessions across dropped connections: the window connects with the
folder's saved session id (`ssh::connect_session`, the id kept per host and folder) instead of a new one, and the same
tokens and rules apply.

- **Start-up:** the app binary is started as `codeyard --daemon <state>/terminals/d.sock`. The socket is owner-only (mode
  0600, in a 0700 folder) and the daemon runs in its own session, outside the guard.
- **Session:** the window connects straight to the socket and opens a session with a random 128-bit id. Its terminals
  live in that session, and the id is saved with the window's terminals.
- **Tokens:** for each terminal the window asks for a token (`PtyToken`): the daemon process's random instance id plus a
  random 128-bit secret of that terminal. The window saves the token with the terminal and never stores a pid.
- **On restart:** the window takes the session back (`Hello{session}`) and proves each saved terminal with `PtyAttach`
  (`Host::pty_adopt`). The output the daemon replays for terminals nobody has adopted yet is kept per terminal by the
  host connection (bounded: 256 KB each, 16 terminals) and handed over on adoption, so terminals placed later (editor
  groups and windows, restored after the panel) get it too; a terminal already adopted is not adopted twice. A secret or
  instance that does not match is refused (`PermissionDenied`), an ended terminal is `NotFound`, and both become new
  shells as before. `PtyList` finds the session's older terminals that no window took back, and they are ended.
- **Output while away:** the daemon keeps the last 256 KB of each terminal's output while no window is attached. It also
  counts every byte, so `PtyAttached` carries the output sequence number and the bytes cut from the backlog; the view
  shows that gap.
- **One owner:** a session is used by at most one window of the app (a process-wide set). Window session ids start with
  `proto::EXCLUSIVE_SESSION`, and the daemon refuses a second `Hello` for such a session (`PermissionDenied`) while the
  first connection lives. So another app instance never takes a live window's terminals: it retries for a second (a
  killed owner's socket is noticed at once, but not instantly), then opens a session of its own with new shells and says
  why. Sessions without the prefix (SSH) are still taken over by the newest connection, as a reconnect needs when the old
  one is half-open; `Session::run` stops reading from a superseded connection, so the old one cannot type.
- **When a session is kept:** only when the user is expected to come back. `on_app_quit` marks every window's session to
  be kept (⌘Q, Quit, an update's restart); a crash or a kill runs nothing at all. Both leave the session detached, with
  no `Bye`. Leaving on purpose sends `Bye`, and the daemon ends the session and its shells at once: closing a window
  (also the last one, which quits the app only after the window is gone), Close Folder, another folder in the window, or
  a switch to an SSH folder (`close_all_terminals` drops the session).
- **Bounds:** a kept session no window takes back is ended after `terminal.persistentSessionTimeout` minutes (default 5,
  at most 1440): the window sends `KeepFor` when it opens the session and again at quit, and the daemon applies it to
  that session instead of its default grace period; 0 ends the session as soon as its connection does. An SSH window sends `terminal.disconnectedSessionTimeout` (default 180)
  while it is open and this one only at quit (docs/remote.md). The local daemon
  exits 10 minutes after its last session.
- **Protocol:** version 16 added `PtyToken`, `PtyAttach` and `PtyList`; version 17 adds `KeepFor`, and version 18 `RealPaths`
  for the extension broker (docs/plugin-architecture.md §6.2). `OpenFile`, `AcceptOpens` and `OpenAnswer` came later without a
  new version: they are for the agents on servers only, and this daemon, which may be from an older release, is never sent them
  (docs/remote.md, "`codeyard FILE` in a terminal on the server"). The static Linux agent
  stays within its budget (1792 KB).

On Windows the terminal daemon listens on a named pipe instead of a socket (`agent/src/daemon_windows.rs`), with the
same sessions, tokens and rules:

- **Name:** `\\.\pipe\codeyard-<hash>-terminals`, the hash over the user's SID and the state folder.
- **Access:** the pipe is created with a protected DACL that grants access to the user's SID alone and rejects remote
  clients. It is created as the first instance, so a second daemon finds the first. A client refuses a pipe whose
  serving process runs as another user, so a name taken first by someone else is not trusted.
- **I/O:** both ends use overlapped I/O, so a pending read never blocks a write. A client ends its connection at once by
  cancelling its read.
- **Start-up:** the daemon is started as `codeyard --daemon <pipe>` with `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`.
  It also breaks away from the app's job where the job allows it, so it outlives the app. It owns the ConPTY sessions.

Not covered: an SSH folder's session id is kept per host and folder, so two windows of the same SSH folder at quit
cannot both be taken back (the second gets new shells).

## Opening files from the system

Finder's *Open With*, dropping a file or folder on the Dock icon and `open -a Codeyard x` arrive as `file://` URLs through
GPUI's `on_open_urls`; `sysopen.rs` turns them into paths and dispatches: a file becomes a tab of the active window and
never changes the open project (without a project the file's folder opens, as on the command line); a folder activates the
window that already has it, otherwise opens in the empty active window or a new one. The Info.plist declares text, source
and folder document types so macOS offers Codeyard.

## Workspace Trust, in one place

An untrusted folder (anything not opened before the trust gate existed and not trusted since) is restricted like this:

| What | Untrusted | Trusted |
| --- | --- | --- |
| tasks, tests, debugger | ask first (“Do you trust the authors of this folder?”) | run |
| project `terminal.shell`, `lsp.servers`, `json.schemas`, `yaml.schemas` | ignored (the status bar names them) | applied |
| project `terminal.allowClipboardWrite`, `terminal.sanitizePaste`, `terminal.warnMultilinePaste`, `terminal.images`, `ports.localBind` | ignored | ignored too (user settings only) |
| language servers | **not started**; one notice per folder says how to turn them on; trusting starts them at once | start on opening a file |
| `$schema` URLs and schema `$ref`s | downloaded only from SchemaStore (cached copies still work); a network-share path (`//host/share`, `file://host/…`) is never opened, since Windows would log in to that host | any `http(s)` address |
| every Git command (`git::exec`, `git/gate.rs`) | `core.fsmonitor`, hooks (`.git/hooks` and `core.hooksPath`), every transport but `https`, `http`, `ssh` and `git`, automatic cleanup (`gc.auto`, `maintenance.auto`) and going on into submodules turned off; commits and tags are signed only when the user's own settings say so. From the repository's own scopes (local and worktree) and its `.lfsconfig` only settings known to be harmless are accepted, by name and where it matters by value (the list is `is_harmless` in `git/programs.rs`); any other key, an included file and settings that cannot be read pause git, and the notice names the reason. So does a git directory, or a link in it, among the files git changes, a `core.worktree` that is not a submodule's, a path of the git directory with control characters, bytes that are not UTF-8 or white space at its end, and a repository Git does not open (`git/layout.rs`). The answers to these questions are used again only for the commands one action runs one after the other, up to the first that can change files (`gate::Action`). Commands that change files ask the same of every repository found on the disk below the top (up to 300,000 files, ignored ones included; a folder that cannot be listed pauses them); add, commit and unstage ask it of the submodules in the index only. Going on with a rebase, cherry-pick or revert is refused when its state files name a command or a merge strategy. **Limit:** an address can lead back to this computer (`ssh` when the user's keys open it, or a git server that runs here); a push there runs the hooks of the repository it names. `Workbench::tell_git_trust` hands the gate the trust records and open folders; a linked worktree follows its repository, and a folder nothing is known about is untrusted | as in a terminal |
| `git show` / `blame` | `--no-textconv` always (raw bytes are also what hunk staging needs) | same |

`security.workspaceTrust.enabled` (user settings only) turns the whole gate off. Folders recorded in the recent list when the
language-server gate was introduced are trusted once (`trust_migrated_v1`) so existing projects keep working.

A window whose folder is not trusted is in **Restricted Mode**: the status bar shows a "Restricted Mode" item (click it to
manage trust). When a folder opens untrusted it asks once on a card of its own, drawn in the window (`workbench_trust_dialog.rs`; it says what Restricted Mode keeps off, and offers "Trust Folder" and
"Trust Parent Folder and Subfolders" as rows and "Don't Trust" as the button; the keyboard starts on "Don't Trust", so Return and Escape trust nothing, and Tab walks the choices; `security.workspaceTrust.startupPrompt`: `once`, `always`, `never`; `workbench_trust.rs`). A screen reader gets it as a modal dialog (the update dialog's snapshot) whose buttons it can press. "Workspace: Manage
Workspace Trust…" trusts the open folder or its parent, stops trusting the open folder (when it has a record of its own; one trusted through a parent goes with the parent's record), and lists every record to remove one.
A record's value is `1` (that folder) or `tree` (also everything below it); `trust_source` finds the record that covers a
folder. Trust is never offered for a filesystem root.

Trust is recorded per folder and host (`trust:<alias>:<path>`). With a workspace file open, the unit the user answers
for is the workspace (`workspace_trust_scope`): the question names the file, and trusting writes a record for the
file's folder and for every folder it lists, on the file's host. A folder outside that list is still asked about alone.

## Known limitations

Deliberate, with the reason:

- **Interface language is bounded.** `i18n.rs` looks up English text in a table compiled in from `crates/app/locales/<code>.tsv` (parsed
  once on first use, about 500 entries, no dependency; English costs nothing). Only the application menus, palette labels, Welcome
  screen, status bar and Git confirmations go through it (user guide, *Interface language*); everything else is English on purpose, a
  missing key falls back to English, and command ids, settings keys and test accessors never change.
- **Event queues between the connection reader and the UI, one by one.** Search results are bounded by construction:
  `search.maxResults` (at most 100 000) is enforced by the agent with an atomic reservation across its worker threads, so a
  slow client queues at most that many matches. Terminal output is capped at 32 MB of unparsed bytes (the excess is dropped with
  a visible note; the exit event is never dropped). File-change reports and language-server diagnostics/progress are *folded*
  while the UI is busy (`ui::bridge_coalescing`: one entry per watched path, one diagnostics list per file, one progress line),
  which loses nothing because a later report replaces an earlier one. Language servers and debug adapters use
  `Host::service_spawn` on local and SSH connections. Each service queues up to 1,024 process events carrying at most
  64 KiB each (64 MiB of raw payload). On overflow the reader disconnects that stream and requests termination of
  the affected process. This keeps the shared reader available for heartbeats, terminals and other services.
  Ordinary task output and subsequent UI events such as questions and log lines have separate queues outside this cap.
- **Diff drivers.** The editor never runs `git diff` itself (it diffs with `similar`), so external diff programs are not
  reached; `git log --follow` and `--name-only` run no drivers.
- Remote `.http` requests and `$schema` downloads in a trusted folder ask once per new host and session (`http.confirmRequests`,
  default `remote`; `never` restores the old silence, `always` confirms every `.http` request). The host is the one the request
  starts with. Redirects are not followed (no `curl -L`), so no unapproved host receives the request. Headers of an `.http` request
  (an `Authorization` token, say) are curl arguments and so visible in `ps` to other users of the machine it runs on; on a shared
  server keep secrets out of the request file or send from your own computer (`http.runOn`: `local`).
- Windows passes its native check script but has not been verified interactively on a physical machine (SSH login, IME, mixed
  DPI, installer); macOS tag releases are signed and notarized (ordinary local dry runs remain ad-hoc signed); no screen-reader testing (see
  `platforms.md`, `accessibility.md`).

## Budgets and gates

Measured by `scripts/memcheck.sh` (macOS `footprint`, 1280×800 @2x; the screen buffers are part of the number):

| Scenario | Budget |
| --- | --- |
| terminal open | 85 MB |
| empty window (welcome screen) | 85 MB |
| first-run update question (extra native window) | 95 MB |
| small Rust file (360 KB, in a repo) | 125 MB |
| 10k lines, plain text | 95 MB |
| 10k lines, syntax highlighting | 130 MB |
| remote agent daemon, idle | 8 MB |
| agent binary (Linux musl) | 1792 KB |

The app binary has no size budget: it grows with features, and users feel time and memory, not bytes. Its size is
printed by `scripts/memcheck.sh` for the record. The agent keeps its budget because it is copied to every server.

**Regression gate.** `scripts/perf/run.sh --baseline <previous tag>` builds the previous release and the candidate and
runs them interleaved on the same Mac: startup to first frame and key press to drawn frame in a 10k-line Rust file
(20 runs each) and the settled memory of three scenes (5 runs). `scripts/perf/compare.py` checks each metric of
`perf/metrics.json` against its budget (p95 +10% for times, median +5% for memory) and fails only when the change is
also outside the noise of the baseline (a bootstrap interval of the same statistic). The result is committed as `docs/benchmarks/perf-<version>.json`. Details:
`scripts/perf/README.md`.

Before a release all of these must pass: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D
warnings`, `cargo deny check` (licences, advisories, sources), `scripts/arch-check.sh`, `cargo test --workspace`,
`scripts/memcheck.sh`, `scripts/perf/compare.py` against the previous release. A new feature that adds 10 MB or more is investigated first; a budget is only raised as a
last resort and the reason is written next to it in the script.

## Dependencies

Direct dependencies are kept at their latest stable version; `Cargo.lock` is committed. `cargo-deny` rejects
unknown licences, known vulnerabilities, yanked crates and wildcard versions, so path dependencies carry an explicit
`version = "x.y.z"` that is bumped with every release.
