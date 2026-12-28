# 0004: Receipts pace terminal output

Status: accepted, 2026-12-27

## Context

All terminals of a window share one connection to their agent, and all windows on an SSH host share one ssh connection. The
agent read every terminal as fast as it printed, so one that printed without pause filled every buffer on the way (ssh's
channel window alone is 2 MB), and the echo of a key typed in another terminal waited behind all of it. Measured with a real
`sshd` behind a 1 MB/s link: 2.6 s in the same project, 1.2 s in another project on the host, 2.5 s for Ctrl+C.

## Decision

- The client confirms each 64 KB (`PTY_RECEIPT`) of a terminal's output it has received. The agent stops reading a terminal once
  256 KB (`PTY_WINDOW`) are unconfirmed; its program then waits, as on a slow screen. The window is per terminal, so a quiet
  terminal never waits for a loud one.
- A receipt is a `PtyStatus` with id 0. That request had no effect: id 0 means that nobody waits for the answer.
- The agent holds output back only on a connection that has given a receipt. The client gives one for terminal 0, which does not
  exist, when a connection opens.
- While no client is attached, and once the session is ending, nothing waits.
- A terminal waits at most 15 s for a receipt (`RECEIPT_STALL`). A connection can go dead unnoticed (a sleeping laptop, a frozen
  link) with room left in its buffers; a build on the server must not stop with it. Its output then goes on as before receipts,
  until the next one comes.

Measured the same way afterwards: about 0.3 s for all three.

## Alternatives

- **A request of its own:** needs a `VERSION` bump, so a running local terminal daemon would not be reattached after the update and
  its terminals would be lost ([0002](0002-cancel-stops-an-exec.md) weighs the same cost).
- **Counting what the window has drawn instead of what arrived:** would also bound the client's own backlog, which is already
  capped at 32 MB, but every reader of a terminal's events would have to confirm.
- **An ssh connection per terminal:** more logins and processes, and they still share the network link.

## Consequences

- **Compatibility:** an older agent looks up the terminal's status and drops the answer; an older client gives no receipt and gets
  its output as before. Both are free of the wait only when both sides are new: a terminal daemon left running by the previous
  version keeps the old behavior until it ends.
- One terminal's output is limited to 256 KB per round trip (about 2.5 MB/s at 100 ms).
- Large answers other than terminal output (a big file opened over a slow link) still go ahead of what is queued behind them.
