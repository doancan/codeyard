# Projects rail v2, session restore across updates, and Git clone fixes

Date: 2026-12-10 · Branch base: `develop` · Status: draft for review

## Intent

The Projects rail (right-hand list of open projects, `crates/app/src/workbench_project_rail.rs`) is liked and used to run several
agents (Claude, Codex) and long commands in parallel. The owner wants to see at a glance which project needs them, move between
projects by keyboard, organise projects into their own folders, get a macOS notification the moment a terminal wants input (as
Ghostty does), and, after an app update, find every terminal and agent session back as it was. Git clone is unreliable and must be
fixed. Four developer personas (Rust, iOS, React, DB) and a UI/UX reviewer gave feedback; this design keeps what survives YAGNI.

Success: the colour stripe tells the truth (blue really runs, yellow really waits, red really failed), a bell rings only when a
program wants the person, an update loses nothing, clone works for private repos and large repos.

## Goals

1. Status that is correct (fixes found by all four personas).
2. Full-height status stripe with colours; current project still distinguishable without colour.
3. Assignable keyboard navigation between projects.
4. Opt-in macOS notifications whenever a terminal wants input, including while the app is in front.
5. User folders: create, rename, delete, reorder; move projects between folders; reorder projects.
6. UX polish of the rail (header actions, context menu, keyboard focus, tooltip, resizable width).
7. After quit/update/relaunch: every project, terminal and agent session comes back; agents resume their conversation.
8. Git clone that handles credentials, large repositories, progress, cancel, and opens as a new project.

## Non-goals (cut by YAGNI, with reason)

| Proposal | Why cut |
|---|---|
| Production-environment marker on projects (DB) | Projects are not linked to DB profiles; needs a new link concept. Revisit when such a link exists. |
| Database Manager jobs feeding the status (DB) | Separate subsystem; terminal statuses cover the reported pain first. |
| Heuristic prompt detection (`Password:`, `[y/N]`) without a bell (DB) | False positives on output that merely contains the words; a wrong yellow is worse than none. |
| Banner action buttons (open / mute 1h) (iOS) | A click already opens the project; per-project mute lives in the rail menu. |
| "Serving" status for dev servers, port on the row (React) | Needs process/port inspection per terminal; elapsed time + calm (non-animated) blue covers most of it. |
| Re-run last command from the rail (Rust) | One click into the project does it; adds a second command surface. |
| MRU order for Next Project (Rust) | Go to Project (Cmd+Alt+P) is already most-recent-first. |
| Drag-hover auto-expand of folded folders (UX) | Drop on the folded header works; timing UI is extra complexity. |
| Two-line rows (iOS, Rust) | Replaced by elapsed time on the right and a richer tooltip; keeps 28px rows and density. |

## Design

### 1. Correct status (A1–A3, C1, C5)

`status_of` / `rail_project` today derive `Failed`/`Done` only from the agent launcher's session; other terminals only contribute
`Attention` and `Running`, and only the main terminal's exit is read.

- Every terminal of the project contributes; the project status is the most urgent (`Status` order is already urgency order).
- A terminal whose last command ended with a non-zero exit and that the person has not looked at since
  (`marks.unseen == Some(Finished::Failed)`) contributes `Failed`; `Some(Finished::Succeeded)` after a notable run (existing
  `NOTIFY_RUN` threshold) contributes `Done`. Looking at that terminal clears it, as today for attention.
- `Link::Lost` makes the project `Failed` (red, `plug` glyph) and posts the "stopped with an error" notice.
- **Bell vs. notification:** OSC 9 / OSC 777 always mean attention. A bare BEL means attention only while a command is running in
  that terminal (OSC 133 says not at the prompt); a BEL at the prompt (zsh completion beep) is ignored for status, Dock, and
  notifications. No new setting. Claude Code and Codex run as foreground commands, so their bells still count.
- **Decouple visual state from notifications:** `terminal.notifications = false` no longer calls `mark_seen()` on attention; it only
  suppresses notices/banners. The yellow state always shows.

### 2. Status stripe and row (B1, C3, elapsed time)

- A stripe on every row at the rail's left edge, full row height (`top(0)`, `bottom(0)`), 3px, no radius; rows have no vertical gap
  so stripes form a continuous gutter. Current project: 5px stripe + `surface_active` background (+ accessibility "current").
- Colours (palette roles, valid on all themes): Idle `text_muted` (not literal white, which vanishes on light themes), Running
  `info`, Attention `warning`, Limit `warning`, Failed `danger`, Done `success`, Connecting `text_muted`, Lost `danger`.
- The existing glyphs stay and take the status colour (not colour-only). The "no status colours" comment is updated.
- Running glyph is static (no spin) when `workbench.reduceMotion` is on.
- Right side of the row, one 16px slot, priority: close `x` on hover/focus › `bell-off` when the project is muted › elapsed time of
  the running/waiting command (`3:12`, tabular digits, `text_muted`) › twin disambiguator.
- Twins (same name, same group): show the **branch** instead of the parent folder when branches differ; parent folder otherwise.
- Tooltip lines: name · status + duration · branch + changes · path + host · last OSC message (not raw terminal output) ·
  notification state · shortcut hint.

### 3. Keyboard navigation (B2)

- Existing commands stay (`workbench.nextProject` Cmd+`, `previousProject` Cmd+Shift+`, `nextProjectNeedingMe`, `goToProject`
  Cmd+Alt+P, `toggleProjectRail`). Verify each shows in the Shortcuts page and can be rebound; add a default for toggle if free.
- New `workbench.goToProject1` … `goToProject9`: the n-th project in rail order (folded folders included), default Ctrl+1…9 if free
  (check conflicts in `crates/cyx/src/builtin_keys.txt` and `main.rs` defaults; leave unbound if taken).
- `nextProjectNeedingMe` with nobody waiting: no notice, nothing happens (React: noise while navigating).
- The list gets a focus handle: ↑/↓ move, ←/→ fold/unfold folder, Enter switch, F2 rename folder, Alt+Cmd+↑/↓ move item,
  Shift+F10 / context-menu key opens the menu. Focus ring 2px `focus_ring` inset.

### 4. Notifications (B3, C10)

- Setting `terminal.systemNotifications`: `"off" | "whenInactive" | "always"`, default `"whenInactive"` (today's behaviour).
  `"always"` posts a banner whenever a project other than the one being looked at (or the shown project while the app is inactive)
  changes to Attention/Limit/Failed/Done — Ghostty-like.
- Per-project mute: rail context menu "Notify When Waiting ▸ Default / On / Off", persisted by workspace key; muted rows show
  `bell-off`. Mute affects banners, chime and Dock bounce, not the status colour.
- Banner body: the OSC 9/777 message when one was sent, otherwise empty. Never the terminal's last line (it can hold query results,
  secrets; banners show on the lock screen).
- `threadIdentifier` = project, so banners stack per project; switching to a project removes its delivered banners.
- Banner sound follows `terminal.notificationSound`.
- Settings page shows when macOS denied notification permission, with a button to open System Settings › Notifications.

### 5. User folders and ordering (B4)

- Model (app-global state, persisted like `projects_folded`): an ordered list of folders `{id, name, folded, members: [key]}`
  where `key` is the project's `workspace_key` `(host, path)`; plus an explicit order for ungrouped projects per host group.
  Projects not in a folder stay in their host group ("This computer", each SSH host) as today. Folders render above host groups,
  in their saved order. A folder may hold projects from different hosts; such rows show a 10px `server` glyph.
- Keys survive restarts, so folder membership and order survive restarts; members not currently open are simply not shown (an
  empty folder shows a dashed "Drag projects here" row).
- Actions: New Folder (header `folder-plus`, palette), Rename (F2 / menu, inline edit), Delete Folder (members return to their host
  group; no confirmation needed since nothing is lost), Move Folder Up/Down, drag a folder header to reorder.
- Projects: drag to reorder within a group, drag onto a folder header or into a folder to move, menu "Move to Folder ▸ … / New
  Folder… / Remove from Folder", Move Up/Down. Drop indicator: 2px `accent` line; folder drop target: `selection` fill + 1px
  `accent` border. Switching projects moves to `on_click` so dragging does not switch (A4).
- Folded folder/host header shows a stripe in the most urgent member's colour and the waiting count; the current project stays
  visible as a single row even when its folder is folded.
- `ordered()` / `step_from()` / Go to Project 1–9 all use the displayed order.

### 6. Rail polish (B5, C4)

- Header 40px aligned with the tab bar: "PROJECTS" + `folder-plus`, `plus` (menu: Open Folder…, Connect to SSH Host…, Clone Git
  Repository…), `ellipsis` (Notifications ▸ off/whenInactive/always, Reopen Last Projects, Fold All / Unfold All). The two 28px
  buttons at the bottom go.
- Group headers 24px, `text::XXS` semibold; "This computer" gets a `monitor` icon (add to the icon set), SSH `server`, folders
  `folder`. Counts right-aligned, tabular.
- Context menus — project: Switch, Reveal in Finder, Copy Path, Move to Folder ▸, Move Up/Down, Notify When Waiting ▸, Close Project.
  Folder: Rename, Move Up/Down, Fold, Delete Folder. Host group: Fold, Move Up/Down. Each row also has the accessibility "More
  Actions…" entry required by ACCESSIBILITY.md; every action has a palette command; all strings through `t()` with `tr.tsv`.
- Resizable width: drag the rail's left edge, 160–360px, persisted (`projects_width`).

### 7. Restore everything after quit / update (new request)

Root causes found (evidence in code, ranked):

1. Agent terminals are not on the terminal daemon: `launch_agent` opens them on the in-process host with `new_with` (keep=false, no
   token) (`workbench_agent_panel.rs:697`), so every quit kills Claude/Codex. Plain shells on the daemon survive.
2. A dead agent PTY comes back as the saved `shell`/`args` with an empty env (`revive_as_new_shell`): `CLAUDE_CONFIG_DIR`,
   `CLAUDE_CODE_PROJECT_DIR_NAME`, `CODEX_HOME` are lost (wrong account), new Claude sessions were started with `--session-id <id>`
   (re-running does not resume), new Codex sessions with only `--no-daemon` (empty session). The real id found later
   (`state.selected`) is never written to the saved record.
3. `terminal.persistentScrollback` defaults to 0, so a revived shell is empty.
4. Startup defaults to Welcome: the last projects are only offered; a project not reopened loses its daemon session after
   `terminal.persistentSessionTimeout` (default 5 min).
5. On a daemon protocol mismatch (`VersionMismatch`) the app runs every terminal in-process with no persistence until the old daemon
   dies (5 + 10 min).
6. The update handover silently falls back to a normal start when its version/time check fails (`cli_extensions.rs:81`).

Design:

- **Keep live PTYs (preferred path).** Agent terminals start on the daemon like shells (`terminal_host()` + `TerminalView::kept`).
  A quit for update keeps the window sessions for at least 60 min; default `terminal.persistentSessionTimeout` becomes 60 min.
  Typed `claude`/`codex` in a shell survive the same way, since their shell lives on the daemon.
- **Revive dead PTYs as they were.** `SavedTerminal` gains `agent: Option<{provider, profile, mode, session_id}>` (no env, no
  secrets). The launcher writes the real session id as soon as it is known. On revive, env is rebuilt with the provider's
  `prepare()` and the agent is started with its resume command (`claude --resume <id>`, `codex resume <id>`); the Agents panel's
  running/lock state is re-attached. Without a known id: the provider's "continue last in this folder" form if it has one, else a
  plain shell with a one-line notice.
- **Scrollback by default.** `terminal.persistentScrollback` default 1000 lines, so even revived shells show what was there.
- **Reopen all projects.** After an update relaunch, every project window of the last run is reopened, including hidden ones, and
  each runs its terminal restore. On a normal relaunch with `restore_session` on and the last run ending with ≥2 projects, they are
  reopened automatically (the "offer" stays only when `restore_session` is off). Handover failure logs why and still takes this path.
- **Version mismatch.** A new app version that cannot speak to the running daemon starts its own daemon on a version-suffixed socket
  (`d-<VERSION>.sock`) so its terminals are persistent from the first launch; terminals of the old daemon are revived via the path
  above. A stable, version-independent terminal sub-protocol is out of scope.

Non-goal: detecting a typed `claude` whose PTY died and guessing its session id from history (the daemon keeps it alive in the
normal case; guessing could resume the wrong conversation).

### 8. Git clone

Today `run_clone` runs `git clone` through `host.exec` with stdin closed, a 600s hard timeout, no progress, and replaces the current
project with `set_root`.

- Run the clone **in a new terminal** of the current project (`git clone -- <url> <target>`, with `~` expanded as today). This gives
  real credential/passphrase/host-key prompts, live progress, Ctrl+C to cancel, and no timeout, on local and SSH hosts alike.
- When that terminal's command finishes with exit 0 (OSC 133 / process exit), open the target **as a new project** in the rail
  (`open_as_new_project`) and say so; on non-zero exit the terminal stays with git's own error, and the notice says "Clone failed — see
  the terminal".
- Validate before starting: URL non-empty and parsable (existing `repo_name`), target folder does not already exist or is empty
  (clear message otherwise).

## Approaches considered

- **Status from every terminal using existing `marks.unseen`** (chosen) vs. a new status engine with per-terminal state machines:
  the marks already track Succeeded/Failed/Attention and "seen"; reuse keeps one source of truth.
- **BEL only while a command runs** (chosen) vs. a setting "bell means attention" vs. OSC-only: the running-command rule removes zsh
  completion beeps without a setting and keeps bell-based agents working.
- **Clone in a terminal** (chosen) vs. keep `exec` and add `GIT_TERMINAL_PROMPT=0`, a longer timeout and a progress parser: the
  terminal solves prompts, progress, cancel and timeouts at once with less code.
- **Folders keyed by workspace key in global state** (chosen) vs. per-window state: folders must survive windows closing and restarts.

## Left to the builder

Exact file split (respect the repo's file-size limits — the rail file is already ~1160 lines; split rendering, folders, and
notifications into sibling modules), test names, palette command labels, and migration of the existing `projects_folded` value.

## 9. Review amendments (Fable, approved with changes) — these supersede the sections above

Status and bells
- Prompt state is three-valued per terminal: `Unknown` (no OSC 133 seen: launcher agents run as the PTY program, reattached
  terminals, shells without integration), `AtPrompt`, `Running`. A bare BEL is ignored only in `AtPrompt`.
- Failed/Done use the existing `NOTABLE_RUN` (3 s) `unseen` slot; exit codes 130 and 143 (Ctrl+C / SIGTERM) are neither Failed
  nor Done. `unseen` is cleared when the finished command's terminal is on screen in the shown, active window (not only on tab
  select). The single-slot precedence (Attention > Failed > Succeeded; a later success does not overwrite an unseen failure) is
  explicit and tested.
- Agent idle: a launcher/agent terminal counts as `Running` only while output arrived within the last 5 s; otherwise `Idle`, so blue
  means work and the elapsed time is the current burst, not the session age.

Notifications
- `"always"` requires a `userNotificationCenter:willPresentNotification:` delegate method returning banner+sound; without it macOS
  hides foreground banners.
- Deferred: `threadIdentifier` stacking and the permission-denied settings row.

Keys
- One indexed action `workbench.goToProject { index }` (like `OpenEditorAt`), shipped unbound (Ctrl+1–9 are taken).
  Built as `workbench.goToProjectAt` (`args: { "index": n }` in `keybindings.jsonc`); the index is 1-based (1 is the first
  project in display order), unlike `OpenEditorAt`'s 0-based one; 0 or past the last does nothing. Move Up/Down
  in the list uses Alt+↑/↓ while the list is focused (Cmd+Alt+↑/↓ are Next/Previous Project). Toggle already has a default.

Folders
- Keyed on `conn_alias` + path (stable while an SSH link is connecting or failed), not `host_alias`.
- Order of delivery: model + menu/keyboard moves first (ACCESSIBILITY.md); drag and drop and the resizable width ship last.
  Cross-host folders are allowed but the extra `server` glyph is deferred.

Restore
- `terminal.persistentScrollback` default stays 0 (no terminal output on disk by default; live reattach replays output). The owner
  may opt in.
- The 60 min keep time applies only to the update-restart path; an ordinary quit keeps today's timeout.
- Persist `AgentRef { provider, profile, mode, session_id }` only (never args/env). Revive and live reattach both go through the
  existing `start_agent(Start::Resume(..))` / a re-attach of the panel's `Running` (lock, observer, history watcher). Claude resumes
  by session file via `session_path`; Codex by id in `state.sessions`; Antigravity handled the same way where it can resume.
  A Codex id is persisted only when exactly one new session appeared. No id → plain shell + notice (no "continue last" guess).
- Daemon socket is keyed on `proto::VERSION`; on a mismatch the new app asks the old daemon (pid passed in the handover) to end its
  sessions after the new one has revived them, so no agent runs twice.
- Hidden project windows already take part in the handover; they must reopen hidden (`main.rs:1237`).

Clone
- `git` is spawned as the PTY program with argv (no shell, no typing); the exit code comes from the process as the agent observer
  does; a `None` exit code is a failure; the clone terminal is excluded from `persist_terminals`.

Architecture
- `project_status.rs` (pure; `project_status(&[TermSnapshot], link, limit) -> Status`, table tests), prompt/BEL logic in
  `terminal_marks.rs` (`terminal.rs` is at the size cap), `project_folders.rs` (no GPUI, serde, bounded parse, migration from
  `projects_folded`, `display_order()` as the single ordering source), `rail_notify.rs` (pure `decide(prev, next, Ctx) -> Effects`),
  rail split into model/commands, `rail_view.rs`, `rail_menu.rs`, `workbench_project_rail_tests.rs`. Status and notices react to
  `TerminalEvent`s and connection changes; the 1 Hz tick stays only for elapsed time and limit scans. App globals for folders, mute,
  mode, `Seen`; per-window focus/rename/drag state. `main.rs` and `settings.rs` do not grow.

Build order: (1) project_status (2) notifications (3) stripe/row/tooltip + file split (4) clone (5) agents on daemon + AgentRef +
re-attach (6) revive + update-only keep + hidden reopen (7) proto-versioned socket + old daemon shutdown (8) folders model + menu/
keyboard (9) list focus, go-to-n, header + context menus (10) drag and drop + resizable width.
