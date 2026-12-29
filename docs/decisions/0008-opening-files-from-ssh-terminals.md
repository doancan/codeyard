# 0008: `codeyard FILE` in SSH terminals asks through the agent daemon

- **Status:** Accepted
- **Date:** 2026-12-29

## Context

On this computer `codeyard FILE` hands the file to the running app, and `codeyard --wait` makes Codeyard Git's editor. In a
terminal on a server there was no such command: `git commit` opened `vi` there.

What asks for a file runs on the server, among programs the user may not know well, and the file opens on the user's screen. The
connection may drop, or the window may reload, while Git waits for a commit message.

## Decision

- **The command is the agent.** A private folder beside the agent (0700) holds a link `codeyard` to it. The agent puts that folder
  first on the `PATH` of the terminals it starts, and the zsh, bash and fish integration scripts put it first again after the
  user's startup files. Other shells have only the value they were started with.
- **A request, not terminal output.** The command connects to the daemon's socket and sends `OpenFile` as its first frame,
  never `Hello`, which would take the session from its window. An escape sequence would have been simpler, but then `cat` of a file
  or a remote program's output could open files.
- **A token of its own.** Each terminal has 128 random bits in its environment, which name it for this request only. They are not
  the secret that takes a terminal back (`PtyToken`), never leave the server and are not printed or saved.
- **The daemon keeps the request** until the window says how it ended, the command goes away or the session ends. The client says
  `AcceptOpens` on every connection and gets what is not over (again), under the same number. That message also opts the session
  in: without it terminals get no command and no variables.
- **Anything but a closed tab is a failure** (non-zero exit): the app quit, the session ended, the file could not be opened. Git
  then aborts instead of committing what it finds.
- **Only the terminal the user is in opens files.** A file that opens takes the keyboard, so what the user types next goes into it.
  A request from the terminal with the focus opens at once, and so does the next one within two seconds, or within two
  seconds of the user closing the file it waited for: `git rebase` starts one editor after another. The user's place is checked
  again when the file has been read. Any other waits: its terminal and project are marked, one message
  says so, and it opens when the user goes there. No request brings another project or Codeyard itself to the front. A terminal
  gets at most ten files a minute; the command fails for more, and one message says so.
- **`GIT_EDITOR` is a wrapper**, unless the user has set it. Git asks `GIT_EDITOR` before anything else, so the wrapper looks for the
  user's own choice in Git's order (`git help var`): `core.editor`, `VISUAL` (not on a dumb terminal), `EDITOR`. Only
  without one the file opens in Codeyard, and in `vi` when no window can be asked.
- **No new protocol version.** The new messages come last, and only clients made by `ssh::connect_session` send them: their
  agent is the one this version of the app installed, by its hash. The local terminal daemon can be older and never hears of them.

## Consequences

- Any program of the same user can read the token (from the environment of its own terminal, and on most systems of others') and
  ask for a file to be shown. That is all it can do: it opens a tab with a file of that server, grants no trust, runs nothing, and
  waits while a dialog is up or the user is elsewhere. At most 32 requests of a session are kept. Another user of the server cannot reach the socket.
- `sudo` and a further `ssh` do not pass the variables on, so there the command is missing or says why. In `tmux` it works
  as long as the terminal that started the server is open.
- Folders, `--diff` and standard input are refused with a message.
- A reload or a folder change takes tabs away without the user closing them: files that are waited for open again, with
  their unsaved changes.

## Alternatives

- **An escape sequence** (as iTerm2 and others have): output could open files, and an answer for `--wait` would have to be typed
  into the terminal.
- **`Hello` with the session's id:** the daemon serves one client per session, so the command would push the window out.
- **Setting `core.editor`:** changes the user's configuration on the server and stays when Codeyard is gone.
