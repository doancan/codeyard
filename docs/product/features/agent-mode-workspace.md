# Agent mode workspace: projects owned by the hub

Status: **draft, waiting for review**. Level: **S2** (new persisted state, a new window lifecycle, SSH flows, more than one module).
Builds on [agent-mode.md](../../agent-mode.md), which describes what agent mode is today.

## Problem

A person who works in five local projects and on five SSH hosts has ten Codeyard windows. Moving between them is where they get lost.
Agent mode shows every open project in one window, but it only *lists* windows that already exist:

- a project cannot be added or closed from the hub (`docs/agent-mode.md`, "Limits of this version");
- the ten windows stay on screen next to the hub, so there are eleven places to be lost in, not one;
- after a restart none of the projects come back (`restore_last` reopens one folder, and only with `window.startup = continue`);
- an SSH project that dropped its connection looks like any other row ("Running" is read from the terminal, not from the connection);
- the order of the list changes as states change, so a key press lands on a different project than the one the eye expected.

The goal is the sentence the person used: **"one window, many terminals, and I move between them"**.

## Goals

1. Open a local folder or an SSH host/folder **from the hub** and have it appear in the list.
2. Close a project from the hub.
3. With agent mode on, project windows do not compete with the hub for attention.
4. The set of projects, their order, the filter, the selection and the right tab **come back after a restart**.
5. The list says whether an SSH project is connected, connecting, reconnecting or failed.
6. A stable order, a key for the Nth project, and a default key for the mode itself.

## Non-goals (and where they go)

- A project without a window of its own (a headless `Workbench`). It is the cleaner design and a large change; it needs its own ADR. This
  feature keeps "a project is its window" ([agent-mode.md](../../agent-mode.md), "How it works").
- Routing the SSH password / passphrase prompt to the project it belongs to, the banner body, limit detection: next batch (reliability).
  They are listed under *Dependencies* because adding SSH projects from the hub makes the askpass question more visible.
- Changing what a project window itself does when agent mode is off.

## Decisions already taken

| Id | Decision | Source |
|---|---|---|
| D-001 | Project windows are kept (the hub reads them) and are kept **out of the way** (hidden or minimised), not removed. | person, "proposal 1 approved" |
| D-002 | After a restart the set of projects and the mode come back. SSH projects are **not** connected on their own: they show *Connect* (a password or passphrase prompt must not appear unasked). | person |
| D-003 | The banner body is generic by default (next batch). | person |

## Assumptions

| Id | Assumption | Status |
|---|---|---|
| A-001 | One user, one app instance; the persisted set belongs to the app, not to a window. | Onaylandı (devredildi) |
| A-002 | At most 32 projects (the limit `update_restart.rs` already uses for reopening windows). | Onaylandı (devredildi) |
| A-003 | A project is identified by `(host alias or none, folder)`, the key `workspace_key` already gives. | Onaylandı (devredildi) |

## Requirements and acceptance criteria

Each criterion is one automated test (gpui test with real windows and terminals unless it says *manual*).

### FR-1 Add a local project

- **Given** agent mode is on, **when** the person chooses *Open folder…* in the list's **+** menu and picks a folder, **then** a project
  for that folder is in the list, shown, and its terminal (or the empty state) has the keyboard.
- **Given** the filter is *SSH*, **when** the **+** menu opens, **then** it offers hosts only; with *Local* it offers folders only; with
  *All* both. (Delivered in two steps: until SSH hosts are added the **+** opens the folder picker directly and is hidden under *SSH*.)
- **Given** the picker is cancelled, **then** nothing changes.
- **Given** the folder no longer exists or cannot be read, **then** a notice says so and no project is added.
- **Given** more than 32 projects are open, **then** *Open folder…* says why it cannot add another.

### FR-2 Add an SSH project

- **Given** agent mode is on, **when** the person chooses a host (from `~/.ssh/config` or a recent) in the **+** menu, **then** a project
  for it is listed at once in state *Connecting*, and becomes a normal row when connected, with the host's folder picker or the recent
  folder.
- **Given** the connection needs a password, passphrase or confirmation, **then** the prompt appears **in the hub's window** and names
  the host (see *Dependencies*), and nothing is typed into a terminal by mistake.
- **Given** the connection fails, **then** the row stays, marked *Failed* with the reason and **Reconnect** / **Remove** actions; it is
  never silently dropped.
- **Given** the host is unreachable and the person closes the row while it connects, **then** the attempt ends.

### FR-3 No duplicates

- **Given** a project with the same `(host, folder)` is already open (in a visible or hidden window), **when** the person adds it,
  **then** that project is shown and no second window is made (the rule `open_recent` already follows).

### FR-4 Close a project

- **Given** a project row, **when** the person closes it, **then** its window closes **through the same path as closing the window**
  (unsaved changes are asked about or backed up as hot exit does; running programs are asked about as closing terminals does).
- **Given** the project shown is closed, **then** the neighbour in the list is shown (not the first one) and has the keyboard.
- **Given** the last project is closed, **then** the empty state shows what to do next; the hub does not close itself.
- **Given** the hub's own row, **then** it has no *Close*: its window is the hub, so closing it would close the hub. It is left with the
  mode (*Back to editor*) or by closing the window as usual, which also gives back the windows the mode made.

### FR-5 Windows out of the way

- **Given** agent mode is on, **when** a project is added from the hub, **then** its window is created **hidden** (`WindowOptions { show: false, focus: false }`) and never flashes on screen.
- **Given** agent mode is turned on with other project windows already visible, **then** they are **minimised** (the platform can hide a
  window at creation, not afterwards: see *Open questions*), except the hub.
- **Given** a project row, **when** the person chooses *Open in its own window*, **then** that window is shown and in front.
- **Given** agent mode is turned off, **then** the windows the mode hid or minimised are shown again, in their old place.
- A hidden project's terminals keep running and its state (status, branch, changes, connection) keeps being read. *Manual:* a project
  added from the hub and never shown still draws its terminal in the hub (to be spiked first, see *Risks*).

### FR-6 Restore after a restart

- **Given** agent mode was on when the app quit, **when** it starts, **then** the projects come back in the same order, in hidden
  windows, with the same filter, selection and right tab, and the hub is in the mode.
- **Given** a restored project is local and the folder exists, **then** it opens like `reopen` does (its own session, tabs and unsaved
  edits come back as `window.restoreSession` / `files.hotExit` already say).
- **Given** a restored project is on an SSH host, **then** it is listed with state *Not connected* and a **Connect** action; nothing
  connects and nothing asks for a password before the person acts (D-002).
- **Given** a restored folder is gone, **then** its row says so and offers **Remove**; the others are unaffected.
- **Given** agent mode was off at quit, **then** nothing changes from today (the welcome screen or `window.startup`).
- **Given** the stored set is corrupt or from a newer version, **then** the app starts as it does today and says nothing misleading.

### FR-7 Connection state in the row

- **Given** an SSH project, **then** its row shows *Connected*, *Connecting*, *Reconnecting (attempt n)* or *Failed* in addition to
  the terminal state, as text and not by colour alone.
- **Given** the connection is *Reconnecting* or *Failed*, **then** the project is listed under *Attention* and counts for the Dock.
- **Given** the connection comes back, **then** the row returns to its place with no notice left behind.
- **Given** the daemon on the server expired while the machine slept (`GRACE`), **then** the row says the terminals were closed,
  which is what the project's own window already says.

### FR-8 Order and keys

- **Given** any states, **then** the order that **keys** walk (*Cmd+Alt+Up/Down*, *Cmd+Alt+1…9*) is the order the projects were
  added, and does **not** change when a state changes. The *Attention* group stays as the way the list is drawn.
- **Given** *Cmd+Alt+N* (N = 1…9), **then** the Nth project of that order is shown; fewer than N projects does nothing.
- **Given** the list, **then** each row shows its number for the first nine.
- **Given** the mode is off, **when** the person presses its default key, **then** it turns on; on, the same key (or Escape in the
  list) turns it off and the keyboard goes where it was. The key does not clash with the editor's own keys (*Open question Q-002*).

### FR-9 Empty and first-use states

- **Given** no project is listed, **then** the list says what to do (**+** → *Open folder…* / *Connect to a host…*) and a filter with no
  projects says which filter is on, not "open here".
- **Given** the keyboard only, **then** every action above has a command in the palette (*Agent Mode: Add Project…*, *Close
  Project*, *Open Project in Its Own Window*, *Go to Project 1…9*).

## State and failure

| Question | Answer |
|---|---|
| What is stored | The mode's `on` flag, and for each project `(host alias or none, folder)` in order, the filter, the selected project, the right tab. No secrets, no terminal content. |
| Where | The app's state database (`crates/state`), next to recents. One row set per app (A-001), not per window. |
| Written when | The set, order, filter, selection or right tab changes, or the mode turns on/off; debounced; also at quit. Not while the mode is off (the last state is kept, `on = false`). |
| Shared or per instance | Per app instance. Two windows both in the mode show the same list (they read the same windows) and write the same set; the last write wins. |
| After a restart | FR-6. A crash is the same as a quit: the last written set is used. |
| Failure of the store | The mode works without it; the person is told once that the set will not be remembered. |

## Security and privacy

- A stored host is an alias from `~/.ssh/config`; a stored folder is a path. Same sensitivity as the recents list the app already keeps
  locally. Nothing leaves the machine.
- No credentials are stored or logged. SSH authentication stays with the system `ssh` and the askpass bridge.
- A restored SSH project never connects without the person's action (D-002): no prompt appears out of nowhere, and no connection is made
  to a host the person did not ask for in this session.
- Hidden windows are still windows of the same process and the same user: no new trust boundary, no listening port.

## Dependencies and risks

- **Askpass routing (next batch).** `main.rs` sends a prompt to the active window, else the first project window. From the hub the
  active window is the hub, which is right for FR-2, and the prompt is drawn while the mode is on (spike A). What is still wrong is that
  the prompt does not always say which host it is for, and that a prompt arriving while another window is active goes to that window.
- **A window that was never shown.** macOS honours `show: false` at creation (`vendor/gpui/src/platform/mac/window.rs`); Windows already
  creates windows hidden. The spike showed it works on macOS (see *Spike result*); what no one has seen is the screen, and Windows and Linux
  were not tried. If a platform shows the window anyway, the fallback is to minimise it right after creation.
- **Windows cannot be hidden after creation** with the platform calls gpui exposes today (only `minimize_window`). Ten windows already
  open when the mode starts are minimised, and the Dock shows ten minimised thumbnails. A small patch to gpui (order a window out) would
  hide them; it needs an entry in `vendor/gpui/PATCHES.md` and `scripts/check-gpui-patches.sh`. See Q-001.
- **`Workbench` size.** The struct has a line limit (`docs/architecture.md`, `scripts/arch-check.sh`); new state goes into `Chrome`/agent
  mode's own struct, not into `Workbench`.
- **Restore ordering.** Many windows opened at start compete for the main thread; the restore must open them one after another and
  not block the first draw (`update_restart::reopen_windows` already does this for updates and is the pattern to follow).

## Spike result (2026-11-30)

Throwaway code, not committed. Two questions, two answers.

**A. Is a password prompt drawn and answered in the hub?** Yes, in the gpui test harness. With a project of another window shown in the hub and
its terminal holding the keyboard, `Workbench::ask` opened the prompt in the hub, the typed answer reached the askpass reply, and
**nothing was typed into the project's shell** (the secret was not on its screen). The routing itself is unchanged: a request goes to the
active window, which is the hub while the person works in it. *Not* checked: a real `ssh` asking, on the real UI. FR-2's test is this
one, plus the host named in the prompt.

**B. Does a window that was never shown work?** Measured on macOS, debug build, with a throwaway state folder, one hub and one window
created with `show: false, focus: false`, a folder opened in it and a terminal started:

| What | Seen |
|---|---|
| The window exists | yes (2 windows in the app) |
| Its terminal runs and the hub shows it | yes: the shell prompt was on the hub's terminal and the grid had 40 rows |
| Renders of the hidden window | 2 (its creation), then none while the hub drew 72 times: a hidden window costs no drawing |
| After `activate_window()` | 2 more renders: it comes to life when shown (`makeKeyAndOrderFront`) |
| The project's state (status, branch, terminals) | read by the hub's tick without the window being drawn, as the *Not verified* section already assumes |

**What the spike does not prove.** There was no screen-capture permission, so *nobody saw the screen*: that nothing flashed, that the
window is not in the Dock or the Window menu, and that it is really not visible are **not verified** (System Events lists it among the
process's windows, which says it exists, not that it is shown). Both windows are 1280×800, so the 40-row grid does not say whether the hub
or the hidden window sized the terminal; the existing tests of `lead_size` cover who leads. FR-5's *manual* criterion stays and must be
done by a person on macOS before FR-5 is called done. Windows and Linux were not tried.

**Consequences for this plan.** Hidden creation needs no gpui patch on macOS (FR-5 stands as written). Only the windows that already
exist when the mode starts need Q-001. Step 1 of *Delivery* is done; the others stand.

## Open questions

| Id | Question | Default if not answered |
|---|---|---|
| Q-001 | Minimise the windows already open, or add a gpui patch to hide them? | Minimise now; the patch only if the Dock clutter is a problem in use. |
| Q-002 | Default key to toggle the mode. | Chosen in step 6, against the keymap **and** the system Window menu. `Cmd+Alt+M` is unbound in Codeyard's keymap but is macOS's *Minimize All*, so it is not the default. |
| Q-003 | Keep the *Attention* group at the top of the list (drawn) while the walking order is stable? | Yes (FR-8). Dropping the group is a bigger change to the mental model. |
| Q-004 | *Close project* closes the window. Should there also be *Remove from the list, keep the window*? | No: with windows hidden it would leave a window nobody can find. |

## Delivery

Each step is green on its own (`scripts/check.sh`), keeps docs and tests in step with the code, and is one change.

1. ~~**Spike**~~ done, see *Spike result*. The manual check of FR-5 (nothing on screen) is still owed.
2. ~~**Add local, close, no duplicates**~~ (FR-1, FR-3, FR-4, FR-5 hidden creation) delivered with the row action *Open in its own window*,
   which FR-5 asks for and which a hidden window needs to be reachable at all, and with the windows given back when the mode ends
   or the hub window closes. Still owed: the manual look at the screen (nothing flashes, nothing in the Dock).
3. **Add SSH and the connection state** (FR-2, FR-7).
4. **Hide / show existing windows** (FR-5 rest).
5. **Restore** (FR-6).
6. **Order, numbered jump, mode key, empty states, palette commands** (FR-8, FR-9).

## Documents this changes

`docs/agent-mode.md` (what it shows, keyboard, limits), `docs/user-guide.md` and the in-app shortcuts list, `docs/settings.md` if a
setting is added, `docs/architecture.md` if a module is added, `docs/testing.md` for the hidden-window test helper, `CHANGELOG.md`, and
an ADR for the window model (**D-001**: windows kept and hidden, headless project deferred).
