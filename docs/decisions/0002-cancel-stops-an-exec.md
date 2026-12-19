# 0002. `Cancel` also stops an exec, with no change to the wire

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

The app gives up on a host command after a limit of its own (5 s for a probe such as `cargo nextest --version`, 15 s for
`cargo metadata`, 60 s for `cargo audit`). Until now giving up only stopped the app from waiting: the question ran on a thread
that was left to finish, `Host::exec` could not tell the agent anything, and the agent ran the command until its own 10 minute
limit. A `cargo metadata` that waits for a package-cache lock, or an audit that fetches a database, kept running (and holding the
lock) long after its answer was no longer wanted. On a Windows host a timeout killed only the command, not the programs it
started (cargo's `rustc`).

`Request::Cancel { id }` already exists for searches, folder walks and copies, and the agent answers it with `Done` even for an id
it does not know. The agent protocol is positional (postcard) and a client and an agent must have the same `VERSION`; a daemon
started by an older build of the same `VERSION` serves a newer app, and a frame an agent cannot decode ends its connection.

## Decision

`Cancel` also stops an `Exec`. No request or response is added and `VERSION` does not change.

- **Agent:** an `Exec` with a request id registers a flag in the table `Cancel` already uses. The command is polled together with
  its timeout; on a cancel it is stopped the way a timeout stops it, and the request is answered with `Error::Cancelled`. The
  flag leaves the table before the answer is sent, so a cancel that races a normal finish finds nothing and no request gets two
  answers. On Unix the command leads its own process group, which gets `SIGTERM`, then `SIGKILL` after 3 s (git removes its lock
  files on `SIGTERM`). On Windows the command is started suspended and assigned to a job object before it runs; a timeout or a
  cancel closes the job, which ends the whole tree. A command that finishes by itself releases the job without ending it, so a
  background helper it left running (as on Unix) survives.
- **Host:** `Host::exec_cancellable(.., cancel: &AtomicBool)` is `exec` that sends `Cancel` for its request when the flag is set
  or its call limit passes, and returns `Cancelled` (or the "did not answer" error) at once, without waiting for the agent's
  grace period. The default implementation runs the command to its end like `exec`, as `copy_path_cancellable` does for hosts
  that cannot cancel.
- **App:** `rust_probe::within` gives its question a flag and sets it when the limit passes; the eight probes that wrap a host
  command pass the flag to `exec_cancellable`. A question with several commands (`cargo metadata` and then the audit) stops
  at the first limit, since they share one flag.
- The local host is the in-process agent, so it takes the same path.

## Alternatives

- **A new request (`ExecCancel`) or a deadline field on `Exec`:** an older agent with the same `VERSION` cannot decode it and drops
  the connection, so it needs a `VERSION` bump: every SSH host reinstalls its agent and a running `d-19.sock` daemon is not
  reattached, which loses the terminals of the previous session. More cost than `Cancel` and no gain.
- **A per-call time limit instead of a flag:** each command of a multi-command question would get the full limit again, so the
  question could run several times as long as it says.

## Consequences

- **Compatibility:** a new app with an agent from an earlier release (same `VERSION`) sends a `Cancel` that the agent answers
  with `Done` and ignores; the caller is released as before and the command ends on its own, when the agent reaps it. Checked
  against the real v0.22.1 agent (the ignored test `an_older_agent_runs_a_cancelled_exec_to_its_end_and_keeps_the_connection`).
  An older app with a newer agent never sends the cancel.
- **Contract:** a `Cancel` for an id the agent does not know is a no-op that is answered with `Done` (pinned by
  `cancelling_an_unknown_request_is_answered_and_changes_nothing`). The app relies on it when it cancels on an older agent.
- A command that ignores `SIGTERM` holds the agent's thread for the 3 s grace period; the caller does not wait for it.
