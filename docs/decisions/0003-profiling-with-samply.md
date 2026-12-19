# 0003. Profiling is samply only, and the viewer runs on the machine in front of the user

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

A Rust developer who wants to know where a test or a program spends its time needs a sampling profiler and a viewer. Two tools
were considered: samply (records with the platform's own sampler and shows the result in the Firefox Profiler) and flamegraph
(a `perf` or `dtrace` wrapper that writes an SVG). Measured on the development Mac with a small `fib` program:

- `samply record --save-only --unstable-presymbolicate -o prof.json.gz -- ./bin` needs no `sudo`, writes the profile and a
  `prof.json.syms.json` sidecar, and prints the program's output (samply 0.13.1).
- flamegraph on macOS needs root for `dtrace`.

Two ways to show a profile were weighed: open it in the external Firefox Profiler (which needs a browser and, for the page itself,
the network), or draw a flamegraph inside Codeyard. The second is a viewer of our own to build and keep.

## Decision

- **One tool: samply.** flamegraph is not used and not offered.
- **Recording runs on the machine that holds the project** (local or SSH), through the host's command runner: the release build
  with debug information (`cargo build|test --release --config profile.release.debug=true --message-format=json`), then
  `samply record --save-only --unstable-presymbolicate` on the executable Cargo reports. The profile is saved in
  `target/codeyard-profile/<runnable>.json.gz`, inside `target`, which Git already ignores.
- **The viewer runs on this computer:** `samply load --address 127.0.0.1 <file>` serves the profile on the loopback address only, stated
  explicitly instead of relying on samply's default, and opens the browser. Over SSH the
  profile and its symbols sidecar are first copied to a folder of its own under the temporary folder. The profiler page itself
  loads from profiler.firefox.com (network); the profile never leaves the machine. The docs say so. Copies are not kept for
  ever: each run first removes the copies of earlier runs that were last written more than 24 hours ago (its own are never
  touched). A viewer that another Codeyard instance has had open for more than a day may therefore lose its copy and stop
  being able to load symbols; profile again to get a fresh one.
- **A missing samply is detected** by `samply --version` on the host that records (and a `samply load` that fails on this computer says to
  install it with the same command). Codeyard shows `cargo install --locked samply` in a notice and never runs it.
- Profiling builds the project (build scripts and proc macros run), so it asks for trust in the folder first, like Debug.
- Everything shows in one "Profile" terminal; closing it stops the build, the recording or the viewer's server.
- **Stop is final, also while a process is still starting.** Stop (or closing the terminal) kills the process the run waits on
  and takes the "Building for profiling…" notice away. When Stop lands while the host is still starting the build or the
  recording, the process is killed the moment it exists, so no orphan keeps running. A build that cannot start at all (for
  example `cargo` is not on the PATH) is reported once, with the usual cargo hint, not as a failed build.
- **Not on a Windows host over SSH:** the commands run through `sh`, which such a host does not have, so Codeyard says
  "Profiling is not supported on a Windows host yet" before running anything. A local Windows machine uses `cmd`.

## Consequences

- No viewer code to maintain, and the sidecar keeps function names when a profile is opened on another machine.
- A local `samply` is needed to view an SSH project's profile; without it the notice says how to install it.
- Not verified here: Linux (`perf_event_paranoid` can refuse recording), Windows (samply needs an elevated terminal for ETW),
  macOS programs that are signed with the hardened runtime (`samply setup` may be needed), and a real SSH host. The commands and the
  copy are exercised only against captured output and a fake host.
