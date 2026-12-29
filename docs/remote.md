# Remote development

A remote workspace runs the same code as a local one. The UI talks to a `Host` (`crates/host`); a local host runs
the agent in a thread of the app, a remote host runs it on the server over `ssh` stdio. Everything that touches
files, search, terminals, git and language servers goes through that one interface.

## Connection

- Transport: the system `ssh` with `ControlMaster=auto` and `ControlPersist=600`. Control sockets are named `cm-<16 hex>` (a hash of the host alias and, when set, the absolute `CODEYARD_SSH_CONFIG` path) and live in
  `~/.cache/codeyard`; when that path is too long for a Unix socket (limit 104 bytes on macOS, 108 on Linux, and ssh adds 17 while
  binding) they go to `/tmp/cy-<uid>` (mode 0700). The app refuses that directory if it is a symlink or belongs to another user,
  and then connects without sharing. Control masters opened by the app are closed on exit.
- Scripts the app runs on the server are wrapped in `sh -c`, so they do not depend on the user's login shell.
  Programs (git, language servers) are found through the login shell so the user's `PATH` applies: `exec "$0" "$@"` in
  POSIX shells, `exec $argv` in fish, and `/bin/sh` for any other shell; the program and its arguments are passed as
  arguments, never inside the script.
- Agent install: on first connect the app detects the architecture (`uname -sm`) and installs the static agent
  (`codeyard-agent-<triple>`) as `~/.cache/codeyard/agent-v<VERSION>-<sha12>`. Release apps record the agents' SHA-256
  hashes and use a matching local copy when available. The macOS DMG includes a Linux ARM64 copy for offline use.
  Otherwise the server downloads the agent from the app's own release with `curl` or `wget`, and when it cannot (no
  internet access, no downloader), the app downloads it, keeps it in its cache folder (`codeyard/agents`) and copies it over
  ssh. Source builds and `CODEYARD_AGENT_DIR` copy a local file. Either way the server verifies the SHA-256 before
  running it, so a server without internet access still works (the app's computer needs it once per missing agent version,
  then the cache serves every server). `CODEYARD_AGENT_BASE_URL` downloads from a mirror instead of GitHub. The version
  in the path lets agents of different protocol versions coexist; `proto::VERSION` is checked in the `Hello` handshake.
- Published agents take precedence over old sidecar files; an explicit `CODEYARD_AGENT_DIR` overrides them for
  development. An app update brings new hashes, so the next connect fetches the matching agent.
- ssh runs with a raised open-file limit (8192, capped by the hard limit) for itself only: a GUI app on macOS starts at 256 and the
  shared connection holds two listeners per forward. `host::ssh_problem` sorts ssh's error output into kinds; a stale control
  socket (`Control socket connect`, `mux_client_*`) closes the shared connection, removes the socket and retries once.
  `Remote: Reconnect` / `Developer: Reload Window` connects again with the window's saved session (terminals, folder, tabs).
- `Remote: Test SSH Connection…` reports reachability, architecture and whether this app has an agent for it.
- Workspaces are identified by both host and folder path. Switching servers resets the editor even when their
  absolute folder paths match, and each server keeps its own saved tabs. Disconnect saves that session and clears
  its folders, Git state, language servers and project settings from the window.

## Authentication prompts

The app acts as `SSH_ASKPASS` (`SSH_ASKPASS_REQUIRE=force`): `ssh` starts the app's own binary in client mode
(`host::askpass`), which forwards the question over a Unix socket in a 0700 directory to an overlay in the window
(masked for passwords and passphrases, yes/no for unknown host keys, free text for one-time codes). The answer is
never written to disk, environment or argv. When no bridge is available the app uses `BatchMode=yes`, so the CLI
and tests can never hang on a prompt.

`crates/app/tests/ssh_askpass.rs` exercises the whole chain against a real `sshd` started by the test (a
passphrase-protected key stands in for a password because a non-root `sshd` cannot verify system passwords).

## Agent and protocol

`crates/proto` defines the messages; frames are length-prefixed `postcard`, requests carry an id, so many calls and
streams are multiplexed. Current protocol version: **19**.

| Group | Requests | Notes |
| --- | --- | --- |
| handshake | `Hello`, `Ping`, `Bye` | versions, OS and architecture, session resume; `Bye` says "closing on purpose" so the daemon ends the session at once instead of waiting out the grace period |
| files | `ReadDir`, `Stat`, `Lstat`, `Read`, `Write`, `WriteNew`, `CreateFile`, `CreateDir`, `Rename`, `Copy`, `Delete`, `Fingerprint`, `DeleteUnchanged`, `SetAside`, `CleanSetAside`, `ListFiles` | `Write` carries the expected hash and answers `Conflict` when the disk changed; writes are temp file + fsync + rename, keeping mode, owner, group and symlink target (in place when the owner, the group or a hard link could not be kept); reads are streamed, whole-file limit `proto::MAX_FILE` (32 MB). Version 13 adds filesystem-native recursive copies, with private staging and exclusive atomic publication; symlinks are preserved, not followed, and copying has no whole-file read limit. Moves also use exclusive native rename operations. Version 14 adds the file identity (device and inode on Unix) and creation time to `Stat`, so Source Control can tell a repository created again at the same path from the one it knew. Version 19 adds `Lstat`: metadata for the entry itself, including broken links and Windows directory junctions; Compare Folders uses it to check each relative path component before copying. It also adds `WriteNew`: exclusive atomic publication for new files, refusing existing entries (including dangling links) without changing them; Save As and Save Local Copy use it so a destination created concurrently is not overwritten. Added at the end of version 19, and never sent to the local terminal daemon, which may be of an older release: what undo in the Explorer needs ([decision 0007](decisions/0007-deleted-files-on-ssh-hosts.md)): `Fingerprint` and `DeleteUnchanged` remove a created or copied entry only if it is as it was left, `SetAside` moves a deleted entry to the server's folder of deleted files, and `CleanSetAside` keeps that folder within 7 days and 1 GB. |
| preview | `ReadPreview` | Version 12 adds one bounded read beneath a root through directory handles. Symlinks, reparse points, hidden paths and special files are refused; the opened file supplies both metadata and content. No per-component SSH requests are needed. Older agents are replaced on reconnect. |
| search | `Search`, `Cancel` | `ignore` + `regex`, results streamed in chunks, cancellable; `Cancel` also interrupts staged copies, which acknowledge cleanup with `Cancelled`, and a running `Exec`, which stops with its child processes and answers `Cancelled` ([decision 0002](decisions/0002-cancel-stops-an-exec.md)) |
| watch | `Watch` | polls the given path set once a second; change events are pushed |
| terminals | `PtySpawn`, `PtySpawnEx`, `PtyInput`, `PtyResize`, `PtyKill`, `PtyStatus`, `ListShells`, `PtyToken`, `PtyAttach`, `PtyList` | output is a pushed event; the agent keeps 256 KB of scrollback per pty for resume. `PtySpawnEx` (version 11) takes a profile's shell, arguments and environment and turns on shell integration; `PtyStatus` names the foreground program and the shell's folder (asked before closing a busy terminal and for splits); `ListShells` reads `/etc/shells` for the profile picker; `PtyToken`, `PtyAttach` and `PtyList` (version 16) let a restarted client take a daemon session's terminals back with a per-terminal token and learn how much output it missed, and `KeepFor` (version 17) sets how long the daemon keeps the session after its connection ends (`terminal.persistentSessionTimeout`; docs/architecture.md, "Who owns local processes") |
| files a terminal names | `OpenFile`, `AcceptOpens`, `OpenAnswer` | `codeyard FILE` in a terminal of the server, see below. `OpenFile` is the only first frame besides `Hello`; the events are `OpenFile` and `OpenEnded` |
| real paths | `RealPaths` | Version 18: where each path really is, every symbolic link followed (a dangling one too) and missing parts kept, so the extension broker checks what a file call would reach (docs/plugin-architecture.md §6.2). |
| processes | `Exec`, `ProcSpawn`, `TaskSpawn`, `ProcInput`, `ProcKill` | `Exec` runs a one-shot command with bounded output (git, curl for `.http`, helper scripts); `Proc*` runs long-lived processes (language servers, debug adapters); `TaskSpawn` runs a task with literal arguments or a shell line, its own environment changes and stdout and stderr in one stream |
| folders | `HashTree`, `Cancel` | Compare Folders: one pass walks a folder (`.gitignore` and extra globs, symlinks never followed) and streams size, mtime and link target; a second pass hashes only the files the client names. Version 10 added it, so agents from earlier releases are replaced on the next connect |
| big files | `LineIndex`, `ReadLines` | the agent samples a byte offset every 4096 lines and extends the index incrementally; used by the large-file view and log follow |

Compare Folders works with the window's one connection: a side is a folder on this computer or on the connected host. Comparing two
SSH hosts would need a second connection per window and is left for a later version.

Git and language servers are **not** agent features: the agent only runs processes, and parsing, diffing and
JSON-RPC are in the app. That keeps the agent small and gives local and remote exactly one code path. Port
forwarding does not go through the agent either: it adds `ssh -O forward` rules to the existing control master; the
listening ports are found by `Exec`-ing `ss`, a read of `/proc/net/tcp*` or `lsof`.

### Port forwarding

- **Target address.** Each listening port is read with the address it is bound to. `127.0.0.1` and `::1` are forwarded to
  exactly that address, a wildcard bind to `localhost`, and any other address to itself, so a service bound to only one
  loopback address is reached.
- **Local side.** Before a forward is added, the local port is tried on both `127.0.0.1` and `::1`: a port another program
  holds on either one is reported busy instead of silently reaching that program. `ports.localBind` (user settings only)
  decides between loopback and every interface.
- **One owner of the state.** Forwards are kept by a small state machine (`port_forwards::ForwardSet`). Every change (a
  click, a detection, a reconnect, a disconnect) returns the `ssh -O forward` / `-O cancel` effects to run, in order, on
  a background thread. Opening the same port twice is impossible; a stale rule is cancelled before its port is reused; a
  dropped connection cancels its rules; and forwards come back on the same local port after a reconnect.
- **Persistence.** Forwards made by hand are saved per project (label, protocol, local port) in the state database and
  added again when the project is opened over SSH.

## Robustness rules the agent keeps

- **Concurrency.** Streaming work (search, `Exec`, large-file index, terminals, processes) runs on its own threads and file
  operations (`ReadDir`, `Read`, `Write`, `Delete`, `ListFiles`, …) on a pool of 4 workers, so a slow directory walk cannot
  delay `Cancel`, `Watch` or keystrokes; answers carry their request id. Input to a terminal is queued
  without waiting and written by a thread of that terminal; past 16 MB unread it is refused and the terminal says so. Input to
  a process goes through a bounded queue (a stopped language server with a full pipe returns `WouldBlock`). Neither holds the
  session's other terminals.
- **Terminal output is paced by receipts** ([decision 0004](decisions/0004-terminal-output-receipts.md)): the client confirms every
  64 KB of a terminal's output, and the agent stops reading a terminal that is 256 KB ahead of its receipts. A terminal that
  prints without end cannot fill the connection's buffers ahead of the other terminals' echo.
  When no receipt comes for 15 s (a connection that went dead unnoticed), output goes on without them, so programs on the
  server keep running.
- **Deadlines.**
  The host side gives every call a deadline (2 min; 15 min for `Exec` and large-file scans) and reports a clear error.
- **Heartbeat.** Every 15 s the host sends `Ping` (answered by the dispatch thread itself, independent of the worker pool and
  of running processes). Two misses in a row (20 s each) drop the ssh process, which starts the normal reconnect; ssh's own
  keep-alive catches dead networks, this catches a hung agent behind a healthy one.
- **Daemon start-up** is serialised by an `flock` on `<socket>.lock`, so two bridges starting together cannot delete each other's
  fresh socket.
- **Saving** writes a new file exclusively (`O_EXCL`, unpredictable name, so a planted symlink is refused, never followed);
  an existing file's content is only ever in a temp file readable by its owner (0600) until the final permissions are applied;
  long names are shortened so the temp name cannot exceed `NAME_MAX`.
- `Read`, `LineIndex` and `ReadLines` accept regular files only (a FIFO or `/dev/zero` would block the one dispatch thread) and
  never read more than `MAX_FILE` bytes even if the file grows after the size check.
- `Delete` and `SetAside` refuse the root, the home folder **and its parents** (`/home`, `/Users`).
- **Deleted files.** With `files.enableTrash` on, a deleted entry is renamed to `~/.cache/codeyard/deleted/<id>/<name>` (0700; a link
  or another user's folder in its place is refused), never copied: on another disk the app asks before deleting for good. The undo
  of a create or a copy moves the entry there too, whatever the setting, and compares it again after the move; on another disk
  it changes nothing until the app has asked and allows deleting for good (`for_good`). On connect and after deletes the agent removes entries older than 7 days by its own clock, then the oldest
  ones over 1 GB (one that is over it alone goes itself), except those of the last 10 minutes. It reaches what it removes by folder
  handles, follows no link and touches only entries it named itself. See docs/decisions/0007-deleted-files-on-ssh-hosts.md.
- `Exec` and `ProcSpawn` fail when the given working directory does not exist; they never fall back to the agent's own folder.
- A response larger than one frame (`MAX_FRAME`, 64 MB) becomes an error for that request; the link stays up. Reconnect
  replays buffered pty output, exits and file changes only after they were written successfully.
- A killed pty child is reaped (no zombie shells); a failed handshake kills and waits for its ssh process, and the handshake
  has a 30 s deadline so a silent agent cannot stall reconnecting; a window closed during a reconnect never keeps the new
  connection.
- Long-lived processes (`ProcSpawn`, `TaskSpawn`) lead their own process group on Unix (a job object on Windows); `ProcKill` and a dropped connection kill the
  whole group while its leader runs, so a stopped test run or debug session leaves no test binary or debuggee behind.
- Shell-integration scripts are written to `$XDG_CACHE_HOME/codeyard/shell-integration/<hash>` (or `~/.cache/…`), in 0700
  folders with 0600 files. A folder that is a symlink or belongs to another user is refused, and a changed script is
  rewritten before use.
- tar operands are `./name` (download) or `.` inside a resolved `-C` directory (upload), so a folder called `-x…` is never read as an option.

## `codeyard FILE` in a terminal on the server

The terminals of an SSH window, a container or a WSL distribution have a `codeyard` command that opens a file of that machine in
the window ([decision 0008](decisions/0008-opening-files-from-ssh-terminals.md)). It is the agent itself, started through a link in
`<agent>.bin/` (`crates/agent/src/remote_command.rs`; the daemon's side is `opens.rs`, the window's `workbench_remote_open.rs`).

- **Start:** the client says `AcceptOpens` before it starts a terminal. The agent then gives each terminal `PATH` with the link's folder first,
  `CODEYARD_REMOTE_BIN`, `CODEYARD_REMOTE_SOCKET`, `CODEYARD_REMOTE_TOKEN` and, unless it is set, `GIT_EDITOR`. If the link cannot be made
  safely, the terminal starts without all of them.
- **Request:** the command resolves the path against its own folder, says at once what is wrong with it (a folder, no such
  folder for a new file, no permission, control characters) and sends `OpenFile` with the token. The daemon finds the terminal by the token,
  checks the path again and sends the window the event `OpenFile` with a random number. The terminal's id in it is translated
  like every other (`host::ids`).
- **Answers:** `OpenAnswer` with `Opened`, `Closed`, `NotOpened` or `Quit`. The daemon passes it to the command and says `OpenEnded` once
  the request is over; it says so too when the command goes away (Ctrl+C) before that. Without `--wait`, `Opened` ends the request, and the
  command gives up after 30 s.
- **Drops and reloads:** a request stays in the daemon with the session. After each `AcceptOpens` the window gets all that are not
  over and answers again, or opens the file again, with its unsaved changes, when a reload or another folder took its tab. The tab limit does not
  close a file that is waited for. When the session ends the command fails.
- **The window** opens the file as a tab whatever folder is open, one after the other, and not while a dialog, picker or menu is up.
  Only the terminal the user is in opens files at once; for another one, the terminal and its project are marked and the file opens
  when the user goes there (`workbench_open_gate.rs`), if the command still waits: without `--wait` it gives up after 30 seconds.
  A file that took long to read waits as well when the user has gone elsewhere meanwhile. At most ten files a minute open for one terminal. An image or a very large file is shown in a view each editor group has
  one of, so another one in its place ends a `--wait` like closing it.

## Surviving a dropped connection

The agent can run as a daemon on the server (`--daemon SOCK`, socket mode 0600 in a 0700 directory). Each ssh
connection then only runs a bridge (`--attach SOCK`). When ssh drops, the daemon keeps the session's ptys and
watches and exits after `IDLE_EXIT` (10 minutes) with no sessions. How long it keeps them is the client's to say: every SSH
window sends `KeepFor` with `terminal.disconnectedSessionTimeout` (3 hours by default, [0006](decisions/0006-dropped-ssh-sessions-wait-three-hours.md))
when it connects, after every reconnect and when the setting changes, and with `terminal.persistentSessionTimeout` at quit, before the ssh connections are
closed (`workbench::leave_servers`; it waits at most a second for the answer, and an app that is offline cannot tell it). A
client that sent none gets the daemon's own `GRACE` (5 minutes). The client reconnects for as long as the setting says, and at
least 5 minutes, with a 1 s → 15 s back-off on a clock that counts the time the machine slept (`host/src/clock.rs`,
`host/src/reconnect.rs`); after a wake it tries at once and for at least 2 minutes more. It stops at once when only the user can
help (`ssh_problem::needs_the_user`: host key, login, configuration, or an attempt that asked a question and came to nothing).
It sends `Hello{session}` and gets `resumed: true`. Long-lived processes are tied to their
connection: they are killed when it drops and the client restarts them, because a lost message would corrupt the
stream. With `resumed: false` the terminals' views stay and each starts a new shell. A shell is replaced only then: one that ended by itself in a session that is still there stays ended (`Host::pty_remains`), and one the connection could not ask about is looked for again on the next, also after a start of the app (except an agent's terminal: a new shell takes its place). With `resumed: true` the client compares its terminals with the daemon's `PtyList`, because an exit written into a connection that was already dead never arrives; one that ended so is shown as ended, its code unknown (`Shared::check_ends`, `Host::pty_ended_unseen`). A `PtyKill` counts as unheard until the terminal's exit arrives: it is sent again after the reconnect, or by the connection that replaces this one (`Host::retire`). The server numbers terminals and processes per session, from 1 again in a new one. The client therefore gives out numbers of its own, never one twice on a connection's host, and translates them at the connection (`host/src/ids.rs`): an id from a lost session names nothing. Only the saved token holds the server's number (`Host::pty_saved_id`). A shell whose server did not answer in time while the connection is up is asked for five times more, after waits of 112 seconds together (`ASK_AGAIN_AFTER_SECS`); each of the six attempts may itself take up to 120 seconds to go unanswered. If reconnecting fails the user sees the reason and a Reconnect button; open buffers and unsaved changes stay.
A connection whose far end stops reading (a bridge stuck behind an ssh channel that went dead while a terminal kept
printing) does not hold its session: on Unix, a daemon write that makes no progress for `WRITE_STALL` (15 s) ends that
connection, the session buffers its terminal output for the next one (what had already gone into the dead connection is
lost), and the client's reconnect (or the folder opened again, which resumes the same session) is answered. A session
is detached, and later reaped or ended (`KeepFor 0`), only when its last connection ends, so the stalled connection ending
after the new one took over leaves the session to the new one.

Reload Window and Remote: Reconnect make a second connection to the window's own session. The replaced host is held while that is
made and retired once it is there (`Host::hold_reconnect`, `Host::retire`); without that the two would take the session from each
other for ever. The terminals' views are parked in memory (`workbench_term_park.rs`) and go on with the shell whose token they
hold: what the old connection had already received is shown first, then the new one's output. The position in `PtyAttached` tells
what neither brought; that is said in the terminal. During a reconnect of the same host there is no such answer, so output
that was lost in the dead connection is not reported.

`CODEYARD_RECONNECT_WINDOW_SECS`, `CODEYARD_DAEMON_GRACE` and `CODEYARD_DAEMON_IDLE` shorten the windows for tests.

## `~/.ssh/config` editing (`host::ssh_config`)

Add, edit and remove hosts without touching anything else in the file:

- every write keeps the previous file as `config.codeyard-bak` and replaces the file atomically;
- a symlinked config is edited through the link (the symlink stays), CRLF files stay CRLF;
- values with spaces are quoted (`IdentityFile "…"`), duplicate aliases are rejected case-insensitively;
- a host defined in an `Include`d file is reported as such instead of being edited blindly;
- read-only and missing files produce explanations, not panics.

`Remote: Set Up Key Login…` creates `~/.ssh/id_ed25519` when there is no key, then appends the public key to the
server's `authorized_keys` (newline-safe, skipped when the same key blob is already present), asking for the password
through the askpass bridge.

## File transfer (`host::transfer`)

Uploads and downloads are streamed over the shell. Uploads first use a private, exclusively created staging entry;
single files use `cat` and folders use `tar`. Publication starts only after receipt succeeds. Folder publication
streams a second tar archive into the destination and checks both archive processes. Downloads and local copies
also reserve their own local staging directories. A top-level upload symlink is resolved by the client.
Publication uses a separate shell invocation: Unix connections reuse ControlMaster; Windows may authenticate again.
Properties the tests lock in:

- a file and a folder of the same name never replace each other (detected before anything is copied);
- cancellation and failure cleanup remove only owned staging entries; existing or concurrently created destination
  folders are never recursively removed. If folder publication has started, completed destination changes remain and
  an interrupted or failed merge reports an uncertain outcome;
- a source file that cannot be read fails the whole transfer with the reason and leaves no half-copied new folder;
- a dropped connection reports what was and was not copied;
- progress is reported per chunk and the cancel flag is checked between chunks and during folder publication.

Cleanup after connection loss is best effort; an unreachable server may retain a private staging entry.

## Dev containers and WSL

`Remote: Connect to Dev Container…` and `…WSL Distro…` use the same agent over `docker exec` / `wsl.exe`. Port
forwarding stays SSH-only. The WSL path has only been unit-tested (output parsers); it has not been run on Windows.
