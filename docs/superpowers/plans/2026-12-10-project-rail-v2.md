# Projects rail v2, restore after update, Git clone — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A truthful, coloured, keyboard-driven Projects rail with user folders and opt-in notifications; every terminal and agent back after an update; a Git clone that works.

**Architecture:** Pure, GPUI-free decision modules (`project_status`, `rail_notify`, `project_folders`, `agent_ref`) carry the logic and the unit tests; GPUI code only gathers snapshots and executes effects. Status and notices react to `TerminalEvent`s and connection changes; the 1 Hz rail tick remains only for elapsed time and limit scans. App-wide state (folders, mute, mode, `Seen`) lives in globals written through one store.

**Tech Stack:** Rust 2024, GPUI (vendored), alacritty_terminal, serde/serde_json, objc2 (UserNotifications), crate `app` (`crates/app`), `agent` (daemon/proc).

**Spec:** `docs/superpowers/specs/2026-12-10-project-rail-v2-design.md` — §9 "Review amendments" supersedes earlier sections wherever they differ.

## Global Constraints

- Every source file ≤ 1500 lines, `*_tests.rs` ≤ 2500 (`scripts/arch-check.sh`); `terminal.rs` (1493), `main.rs` (1406), `settings.rs` (1347) must not grow — put new code in sibling modules.
- All UI strings through `t()` / `tf()` / `tn()`, with entries added to `crates/app/locales/template.tsv` and Turkish in `crates/app/locales/tr.tsv`.
- Colours only from palette roles: Idle `text_muted`, Running `info`, Attention `warning`, Limit `warning`, Failed `danger`, Done `success`, Connecting `text_muted`, Lost `danger`.
- Never persist terminal env, agent args or secrets; terminal output is not written to disk unless `terminal.persistentScrollback > 0` (default stays 0).
- New settings are documented in `docs/settings.md`; user-facing behaviour in `docs/user-guide.md` (Projects section).
- Verification for every task: `cargo test -p app <filter>`, then `cargo clippy -p app --all-targets -- -D warnings` and `scripts/arch-check.sh` before commit.
- Commits: conventional style as in `git log`; end with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_01G7q9Chv7BD94RSKGt5srjv`.

## Review Focus

1. A shell without OSC 133 (bash without integration, a reattached terminal, a launcher agent): its bell must still mark Attention (prompt state `Unknown`). → Task 1 test `bel_without_shell_integration_counts`.
2. Ctrl+C on a long command (exit 130) must not turn the row red or post "stopped with an error". → Task 1 test `interrupted_commands_are_neither_failed_nor_done`.
3. An SSH project whose link is down must keep its folder and mute (key on `conn_alias`, not `host_alias`). → Task 8 test `folder_membership_survives_a_lost_link`.
4. Two Codex sessions started in the same folder: no session id is persisted rather than a wrong one. → Task 5 test `codex_id_is_kept_only_when_one_new_session_appeared`.
5. A revived clone terminal must not run `git clone` again after restart. → Task 4 test `clone_terminals_are_not_persisted`.

---

### Task 1: Pure project status with three-state prompt and BEL rule

**Files:**
- Create: `crates/app/src/project_status.rs` (+ `mod project_status;` where workbench modules are declared)
- Modify: `crates/app/src/terminal_marks.rs` (prompt state, BEL rule, exit-130/143 rule, last-output instant)
- Modify: `crates/app/src/terminal.rs:495` (Bell → `self.on_bell()`, one line; no growth)
- Modify: `crates/app/src/workbench_project_rail.rs:121-160, 308-360` (replace `status_of`, gather snapshots)
- Modify: `crates/app/src/workbench_terminals.rs:~925` (clear `unseen` when the finished terminal is on screen in the shown, active window)
- Test: `crates/app/src/project_status.rs` (`#[cfg(test)] mod tests`), `crates/app/src/tests.rs` for the BEL/terminal behaviour

**Interfaces:**
- Produces:
  - `pub enum PromptState { Unknown, AtPrompt, Running }` and `TerminalView::prompt_state(&self) -> PromptState` (Unknown until the first OSC 133;A is seen).
  - `TerminalView::on_bell(&mut self)` — calls `ask_attention(None)` unless `prompt_state() == AtPrompt`.
  - `TerminalView::last_output_at(&self) -> Option<std::time::Instant>` (updated on every PTY output chunk).
  - `pub struct TermSnapshot { pub exited: bool, pub exit_code: Option<i32>, pub launcher: bool, pub unseen: Option<Finished>, pub activity: Activity, pub quiet_for: Option<Duration> }`
  - `pub fn project_status(terms: &[TermSnapshot], link: Option<&Link>, limit: bool) -> (Status, Option<usize> /* urgent tab */)`
  - `Status` and `Link` move into `project_status.rs` (re-exported from the rail module).

- [ ] **Step 1: Write failing table tests in `project_status.rs`**

```rust
#[test] fn the_most_urgent_terminal_wins()            // [Running, unseen Attention] -> (Attention, Some(1))
#[test] fn an_unseen_failure_in_any_tab_is_failed()   // shell tab, unseen Failed, not launcher -> Failed
#[test] fn an_unseen_long_success_is_done()           // unseen Succeeded -> Done
#[test] fn a_lost_link_is_failed()                    // link Some(Lost("x")) -> Failed
#[test] fn an_agent_quiet_for_5s_is_idle()            // launcher, alive, quiet_for 6s -> Idle; quiet_for 1s -> Running
#[test] fn limit_outranks_failed_but_not_attention()  // Attention < Limit < Failed < Running < Done < Idle
```

- [ ] **Step 2: Write failing terminal tests in `tests.rs`** (follow the existing helper around `tests.rs:2883` that feeds bytes)

```rust
#[gpui::test] fn bel_at_the_prompt_is_ignored()                 // feed OSC133 A, then \x07 -> unseen_finish() == None
#[gpui::test] fn bel_while_a_command_runs_counts()              // A, C, \x07 -> Some(Finished::Attention)
#[gpui::test] fn bel_without_shell_integration_counts()         // \x07 only -> Some(Finished::Attention)
#[gpui::test] fn interrupted_commands_are_neither_failed_nor_done() // A,C, wait >3s (fake clock), D;130 -> unseen None, long_finish None
#[gpui::test] fn an_unseen_failure_is_not_overwritten_by_a_later_success()
```

- [ ] **Step 3: Run** `cargo test -p app project_status bel_ interrupted unseen_failure` — expect FAIL (missing items).
- [ ] **Step 4: Implement.** Precedence in `unseen`: Attention > Failed > Succeeded (a success never replaces an unseen Failed). Exit codes 130 and 143 set neither `unseen` nor `long_finish`. Agent-idle threshold `const AGENT_QUIET: Duration = Duration::from_secs(5)`. In `rail_project`, build one `TermSnapshot` per terminal and call `project_status`; delete `status_of`. Keep the main-terminal limit detection as is and pass `limit`.
- [ ] **Step 5: Run** the tests above and the existing rail tests `cargo test -p app rail` — expect PASS (update `a_waiting_terminal_outranks_a_running_one` to the new API).
- [ ] **Step 6: Commit** `feat(projects): status from every terminal, bells only off the prompt, Ctrl+C is not a failure`

### Task 2: Notification policy, mode setting, foreground banners

**Files:**
- Create: `crates/app/src/rail_notify.rs`
- Modify: `crates/app/src/terminal.rs:500-504` (stop calling `mark_seen()` when notifications are off — visual state is independent)
- Modify: `crates/app/src/workbench_project_rail.rs` `rail_tick` → executes `Effects` only; status changes come from `TerminalEvent`s (`workbench_terminals.rs:313-315`) and connection changes, the tick keeps elapsed time and limits
- Modify: `crates/app/src/system_notifications.rs` (body param is the OSC message or empty; `willPresentNotification` returns banner + sound; sound only when `terminal.notificationSound`; remove delivered banners of a project on switch)
- Modify: `crates/app/src/settings_terminal.rs` (+ reader/docs) for `terminal.systemNotifications`
- Test: `crates/app/src/rail_notify.rs` tests

**Interfaces:**
- Consumes: `Status` (Task 1).
- Produces:
  - `#[derive(Deserialize)] pub enum NotifyMode { Off, WhenInactive, Always }` — setting `terminal.systemNotifications`, default `"whenInactive"`.
  - `pub enum Mute { Default, On, Off }` (per project, persisted in Task 8's store; until then always `Default`).
  - `pub struct Ctx { pub mode: NotifyMode, pub mute: Mute, pub watching: bool, pub app_active: bool, pub sound: bool }`
  - `pub struct Effects { pub banner: bool, pub chime: bool, pub bounce: bool, pub notice: bool }`
  - `pub fn decide(prev: Option<Status>, next: Status, ctx: &Ctx) -> Effects`
  - `system_notifications::post(title: &str, body: Option<&str>, project: u64, sound: bool)`, `system_notifications::clear_project(project: u64)`.

- [ ] **Step 1: Failing tests** — `fn off_posts_no_banner_but_keeps_the_notice()`, `fn when_inactive_posts_only_with_the_app_in_background()`, `fn always_posts_for_another_project_while_in_front()`, `fn always_skips_the_project_being_watched()`, `fn mute_off_silences_banner_chime_and_bounce()`, `fn mute_on_overrides_mode_off()`, `fn idle_and_running_transitions_say_nothing()`.
- [ ] **Step 2: Run** `cargo test -p app rail_notify` — FAIL.
- [ ] **Step 3: Implement** `decide`; call sites execute effects. Banner body: `marks.attention` message (thread it through `TerminalEvent::Attention(Option<String>)`), never `last_line`.
- [ ] **Step 4: Run** `cargo test -p app rail_notify` and `cargo test -p app notification` — PASS. Manually: bundled app, mode `always`, a second project rings → banner while in front.
- [ ] **Step 5:** docs/settings.md, user-guide, tsv strings. **Commit** `feat(projects): notification modes, foreground banners, no terminal output in banners`

### Task 3: Status stripe, row, tooltip; split the rail file

**Files:**
- Create: `crates/app/src/rail_view.rs` (`project_rail`, `rail_row`, group header), `crates/app/src/workbench_project_rail_tests.rs` (move tests)
- Modify: `crates/app/src/workbench_project_rail.rs` (model/commands only)
- Modify: `crates/app/src/ui.rs` icon list (+ `monitor`, `bell-off` SVGs in `crates/app/assets/icons`, Tabler, MIT)

**Interfaces:**
- Consumes: `Status`, `Link` (Task 1).
- Produces: `fn stripe_color(status: Status, link: Option<&Link>, p: &Palette) -> u32` (pure, tested), `fn right_slot(project: &Project, hovered: bool) -> RightSlot` with `enum RightSlot { Close, Muted, Elapsed(Duration), Twin(String), None }`. `Project` gains `elapsed: Option<Duration>`, `osc_message: Option<String>`, `muted: bool`.

- [ ] **Step 1: Failing tests** — `fn every_status_has_its_palette_role()` (8 cases from Global Constraints), `fn twins_show_the_branch_when_branches_differ()`, `fn the_close_button_wins_the_right_slot_on_hover()`, `fn elapsed_shows_for_running_and_waiting_only()`.
- [ ] **Step 2: Run** `cargo test -p app rail_` — FAIL.
- [ ] **Step 3: Implement** stripe: `absolute().left(px(-theme::SPACE[2])).top_0().bottom_0().w(px(if current {5.} else {3.}))`, no radius; rows without vertical gap; glyph tinted with the stripe colour; static loader when `workbench.reduceMotion`. Tooltip lines in the spec §2 order with the OSC message instead of the raw last line. Group header 24px, `text::XXS` semibold; "This computer" uses `monitor`.
- [ ] **Step 4: Run** tests + `scripts/arch-check.sh` (rail file < 1500) — PASS. Screenshot with the `run` skill.
- [ ] **Step 5: Commit** `feat(projects): full-height status stripe, elapsed time and a richer tooltip`

### Task 4: Git clone in a PTY, opened as a new project

**Files:**
- Create: `crates/app/src/workbench_clone.rs` (move `clone_repository`, `ask_clone_target`, `run_clone` out of `workbench_welcome.rs`)
- Modify: `crates/app/src/workbench_term_daemon.rs:259` (`persist_terminals` skips terminals with `TerminalKind::Clone`)

**Interfaces:**
- Produces: `fn clone_argv(url: &str, target: &str) -> Vec<String>` → `["git","clone","--progress","--",url,target]`; `fn validate_target(host, target) -> Result<(), String>` (missing or empty dir OK); terminal flag `TerminalView::is_transient()`.

- [ ] **Step 1: Failing tests** — `fn clone_argv_never_goes_through_a_shell()`, `fn a_non_empty_target_is_refused()`, `fn clone_terminals_are_not_persisted()`, `fn a_missing_exit_code_is_a_failure()`.
- [ ] **Step 2: Run** `cargo test -p app clone` — FAIL.
- [ ] **Step 3: Implement**: spawn `git` as the PTY program (like `launch_agent`, `workbench_agent_panel.rs:695-702`, with an exit observer), title "git clone <name>", local and SSH via `terminal_host()`. Exit `Some(0)` → `open_as_new_project(target)` + notice; otherwise notice "Clone failed — see the terminal". No `exec`, no timeout.
- [ ] **Step 4: Run** tests — PASS; manual: clone a private HTTPS repo (credential prompt in the terminal), Ctrl+C cancels.
- [ ] **Step 5: Commit** `fix(git): clone in a terminal with real prompts and progress, and open it as a new project`

### Task 5: Agents on the daemon, `AgentRef` persistence, live re-attach

**Files:**
- Create: `crates/app/src/agent_ref.rs`
- Modify: `crates/app/src/workbench_agent_panel.rs:~600-720` (launch on `terminal_host()` with `TerminalView::kept`; write session id when known)
- Modify: `crates/app/src/terminal_session.rs` (`SavedTerminal.agent: Option<AgentRef>`, serde default)
- Modify: `crates/app/src/workbench_term_daemon.rs:440` (`reattached_terminal` re-attaches the panel's `Running` — lock, observer, history watcher — when `agent` is set)

**Interfaces:**
- Produces: `#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)] pub struct AgentRef { pub provider: String, pub profile: u32, pub mode: String, pub session_id: Option<String> }`; `fn new_session_id(before: &[String], after: &[String]) -> Option<String>` (Some only when exactly one new id).

- [ ] **Step 1: Failing tests** — `fn agent_ref_round_trips_without_env_or_args()`, `fn codex_id_is_kept_only_when_one_new_session_appeared()`, `fn old_saved_terminals_without_agent_still_parse()`.
- [ ] **Step 2: Run** `cargo test -p app agent_ref` — FAIL.
- [ ] **Step 3: Implement.** Claude: id is known at launch (`--session-id`); Codex: set via `new_session_id` from `state.sessions`; Antigravity: same pattern where its store lists sessions.
- [ ] **Step 4: Run** tests + `cargo test -p app agent` — PASS; manual: start Claude from the + menu, quit, relaunch within the timeout → same live session.
- [ ] **Step 5: Commit** `feat(agents): agent sessions live on the terminal daemon and are found again after a restart`

### Task 6: Revive through resume; update-only keep time; hidden windows reopen hidden; reopen projects

**Files:**
- Modify: `crates/app/src/workbench_term_daemon.rs:456-483` (`revive_as_new_shell` → if `agent` with id: `start_agent(Start::Resume(..))`; Claude via `session_path`, Codex via id; no id → shell + notice)
- Modify: `crates/app/src/workbench_update.rs` / `update_restart.rs` (keep time 60 min only on the update path), `main.rs:1237` (reopen hidden windows hidden — move logic to a helper in `update_restart.rs` so `main.rs` does not grow)
- Modify: `crates/app/src/workbench_session.rs:~413` (with `restore_session` on and ≥2 last projects, reopen automatically instead of offering)

**Interfaces:**
- Consumes: `AgentRef` (Task 5), `start_agent`.
- Produces: `fn revive_plan(saved: &SavedTerminal) -> Revive` with `enum Revive { Shell, Resume(AgentRef) }`; `const UPDATE_KEEP: Duration = Duration::from_secs(3600)`.

- [ ] **Step 1: Failing tests** — `fn a_saved_agent_with_an_id_is_resumed()`, `fn a_saved_agent_without_an_id_becomes_a_shell()`, `fn only_the_update_restart_keeps_terminals_for_an_hour()`, `fn the_last_projects_reopen_by_themselves_when_restore_session_is_on()`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS; manual: kill the daemon, relaunch → Claude/Codex resume their conversations.
- [ ] **Step 5: Commit** `feat(session): agents resume their conversation and every project comes back after an update`

### Task 7: Daemon socket per protocol version; old daemon ends after revive

**Files:** Modify `crates/agent/src/daemon.rs:282-310` (socket `d-<proto::VERSION>.sock`), `crates/app/src/workbench_term_daemon.rs:149-207` (on `VersionMismatch`, start own daemon; after revive, ask the old daemon by pid from the handover to end its sessions), handover struct in `update_restart.rs`.

**Interfaces:** `fn socket_name(proto_version: u32) -> String`; handover gains `old_daemon_pid: Option<u32>`.

- [ ] **Step 1: Failing tests** — `fn socket_names_carry_the_protocol_version()`, `fn a_mismatch_starts_a_persistent_daemon_of_our_own()` (daemon test harness in `workbench_term_daemon_tests.rs`), `fn the_old_daemon_ends_only_after_revive()`.
- [ ] **Step 2–4:** run FAIL → implement → run PASS.
- [ ] **Step 5: Commit** `fix(terminal): a new protocol keeps terminals persistent and never runs an agent twice`

### Task 8: Folders model, store, migration; menu and keyboard moves

**Files:**
- Create: `crates/app/src/project_folders.rs` (no GPUI)
- Modify: `crates/app/src/workbench_project_rail.rs` (`ProjectsOpen` global uses `Folders`; `ordered`/`step_from` read `display_order`), `rail_view.rs` (folder headers, dashed empty row, inline rename)

**Interfaces:**
- Produces:
  - `pub type ProjectKey = (Option<String> /* conn_alias */, String /* path */);`
  - `#[derive(Serialize, Deserialize)] pub struct Folders { pub version: u32, pub folders: Vec<Folder>, pub order: Vec<ProjectKey>, pub folded_hosts: Vec<Option<String>>, pub mute: Vec<(ProjectKey, Mute)> }`
  - `pub struct Folder { pub id: u64, pub name: String, pub folded: bool, pub members: Vec<ProjectKey> }`
  - methods: `create(&mut self, name) -> u64`, `rename(id, name)`, `delete(id)`, `move_folder(id, delta: isize)`, `put(key, Option<u64>)`, `move_project(key, delta: isize)`, `display_order(&self, open: &[ProjectKey]) -> Vec<Row>` with `enum Row { Folder(u64), Host(Option<String>), Project(ProjectKey) }`, `parse(text) -> Option<Folders>` (bounded like `terminal_session.rs:133`), `migrate_folded(old: &str) -> Folders`.
- `Project.key` is built from `conn_alias` (not `host_alias`).

- [ ] **Step 1: Failing tests** — `fn folders_render_above_host_groups_in_saved_order()`, `fn deleting_a_folder_returns_members_to_their_host()`, `fn folder_membership_survives_a_lost_link()`, `fn closed_members_are_hidden_and_an_empty_folder_shows_a_hint_row()`, `fn the_old_folded_value_migrates()`, `fn oversized_or_damaged_state_is_rejected()`, `fn next_project_follows_display_order()`.
- [ ] **Step 2–4:** run FAIL → implement (+ palette commands New Folder, Rename Folder, Delete Folder, Move to Folder, Move Up/Down; mute persisted here and read by Task 2's `Ctx`) → run PASS.
- [ ] **Step 5: Commit** `feat(projects): folders of your own, ordering, and per-project notification mute`

### Task 9: List focus and keys, go-to-n, header and context menus

**Files:** Create `crates/app/src/rail_menu.rs`; modify `rail_view.rs`, `commands.rs` (`workbench.goToProject` with `{ index }` like `OpenEditorAt`, unbound), `workbench_project_rail.rs` (`next_project_needing_me` with nobody waiting does nothing).

**Interfaces:** `GoToProject { index: usize }` action (rename the existing picker action to `GoToProjectPicker` only if needed to avoid a clash — keep the `workbench.goToProject` id for the picker and add `workbench.goToProjectAt`); `fn project_menu(project: &Project, folders: &Folders) -> Vec<MenuItem>`; `fn folder_menu(..)`, `fn host_menu(..)`.

- [ ] **Step 1: Failing tests** — `fn arrow_keys_move_focus_and_enter_switches()`, `fn alt_up_moves_the_focused_project()`, `fn go_to_project_at_uses_display_order()`, `fn needing_me_with_nobody_waiting_is_silent()`, `fn every_menu_action_has_a_palette_command()`, `fn header_has_new_folder_open_and_more()`.
- [ ] **Step 2–4:** run FAIL → implement (focus ring 2px `focus_ring`; ↑/↓, ←/→ fold, Enter, F2, Alt+↑/↓, Shift+F10; header 40px with `folder-plus`, `plus` menu incl. Clone Git Repository…, `ellipsis` with Notifications ▸ mode, Reopen Last Projects, Fold/Unfold All; remove the two bottom buttons; a11y "More Actions…") → run PASS.
- [ ] **Step 5: Commit** `feat(projects): keyboard navigation, go to project N, header and context menus`

### Task 10: Drag and drop; resizable width

**Files:** modify `rail_view.rs` (switch on `on_click`, drag payload `RailDrag(Row)`), `project_folders.rs` (`drop(row, target)`), persist `projects_width` (160–360px).

- [ ] **Step 1: Failing tests** — `fn dragging_does_not_switch_projects()`, `fn dropping_on_a_folder_header_moves_into_it()`, `fn dropping_between_rows_reorders()`, `fn width_is_clamped_and_remembered()`.
- [ ] **Step 2–4:** run FAIL → implement (drop line 2px `accent`; folder target `selection` fill + 1px `accent` border; ghost `surface_raised` 85%) → run PASS.
- [ ] **Step 5: Commit** `feat(projects): drag projects and folders, and a resizable rail`
