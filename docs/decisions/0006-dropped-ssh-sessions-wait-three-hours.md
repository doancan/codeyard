# 0006: Dropped SSH sessions wait three hours

- **Status:** Accepted
- **Date:** 2026-12-28

## Context

An SSH project's terminals run in the agent daemon on the server, which ends a session that no client is attached to after a
while. That time was `terminal.persistentSessionTimeout`, 5 minutes, the same as after quitting the app, and the app gave up
reconnecting after 5 minutes too. A closed lid, a train or a VPN that dropped over lunch ended every shell and what ran in it.

The server sees only that the connection is gone. It cannot tell a network that is away from an app that crashed or a computer
that lost its power.

## Decision

- A dropped connection has a time of its own, `terminal.disconnectedSessionTimeout`: 180 minutes by default, at most 1440, 0 to
  end the terminals with the connection. VS Code waits 3 hours by default too.
- The client sends it with the existing `KeepFor` whenever it has an SSH session, and tries to reconnect as long.
- Quitting keeps `terminal.persistentSessionTimeout`; closing the window ends the session at once. The daemon's own `GRACE`
  stays 5 minutes for clients that send nothing. Both have to reach the server: the quit waits up to a second for its answer
  before it closes the ssh connections.

## Consequences

- After a crash of the app or the computer, what ran in the terminals keeps running on the server for up to 3 hours. The same
  goes for quitting the app or closing the window while the connection is down: the server cannot be told, whatever
  `terminal.persistentSessionTimeout` says. Starting the app again takes the terminals back after a crash or a quit; who does
  not want this sets a shorter time.
- Reload Window and Remote: Reconnect take terminals back only with `window.restoreSession` on. With it off the terminals close.
- No protocol change: agents that know `KeepFor` need no update.

## Alternatives

- **A longer `terminal.persistentSessionTimeout`:** would also keep what the user left behind on purpose by quitting.
- **A longer `GRACE` in the daemon:** applies to the local terminal daemon too and cannot be set by the user.
