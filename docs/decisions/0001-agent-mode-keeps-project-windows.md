# 0001. Keep each project in its own window, hidden while agent mode is on

- **Status:** Superseded on 2026-12-08: agent mode was removed for the projects list (docs/user-guide.md, "Projects"), which keeps
  this decision's core (each project stays in its own window) and shows that window itself instead of drawing it in a hub.
- **Date:** 2026-11-30

## Context

A person with ten projects (five local, five on SSH hosts) has ten Codeyard windows and gets lost between them. Agent mode shows
every project in one window, but a project is a `Workbench`, and a `Workbench` is drawn by a window: it owns the terminals, the
folder, the Git state and the SSH connection. The hub reads the other windows' `WeakEntity<Workbench>` and draws their terminals
and views itself. Adding projects from the hub means deciding what holds a project that nobody looks at in a window.

Measured on macOS: a window created with `show: false` exists, runs its terminal, is read by the hub and draws only twice (at
creation) while the hub draws many times. `activate_window()` shows it. Nobody has seen the screen (see the feature spec).

## Decision

A project stays a window. Windows that agent mode makes are created without being shown (`open_workbench_window_shown(cx, false)`),
are remembered in the mode (`AgentMode::hidden`), and are brought to the front when the mode ends, when the hub window closes, or when
the person asks for the project's own window. Closing a project closes its window through the same path as any window close
(hot exit or the unsaved-changes question, asked in the hub where the person is looking). The hub's own window is the hub and is
left with the mode, not closed from the list.

## Alternatives

- **A project without a window** (a `Workbench` with no `Window`): the cleaner model and no hidden windows to lose. Rejected for now:
  the `Workbench` is built around `Window` in its constructor, its views and its overlays, so it is a large change with a risk to
  every feature of the editor. It can still replace this later; the list, the keys and the stored set do not depend on which it is.
- **Keep the windows visible and only list them** (what agent mode did): leaves ten windows on screen next to the hub, which is the
  problem the person has.
- **Minimise every window**: works for windows that already exist (the platform cannot hide a window after creation, see the spec) but
  fills the Dock with minimised windows. Used only for those, not for windows the mode makes.

## Consequences

- **Positive:** no change to how a project works; its terminals, connection and session behave exactly as in a window of their own;
  the hub's views already read windows, so nothing about them changes.
- **Cost:** a window nobody sees is a window that can be lost if the way back is broken. Giving the windows back is therefore part of
  ending the mode and of closing the hub (`reveal_windows`), and has tests. Closing a hidden project asks its question in the hub.
- **Follow-up:** the on-screen result of a hidden window (nothing flashes, nothing in the Dock) is not verified and needs one manual
  check on macOS; Windows and Linux were not tried. `CHANGELOG.md` describes the behaviour.
