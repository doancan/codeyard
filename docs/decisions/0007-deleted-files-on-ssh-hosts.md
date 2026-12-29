# 0007: Deleted files on SSH hosts are kept in a folder on the server

- **Status:** Accepted
- **Date:** 2026-12-29

## Context

Undo in the Explorer has to bring back a deleted file. On this computer the Trash keeps it. A server has none that can be relied
on: a desktop's Trash (`~/.local/share/Trash`) means nothing on most servers, and nobody would empty it. `Delete` removed the
file for good.

## Decision

- With `files.enableTrash` on, a delete on an SSH host moves the entry to `~/.cache/codeyard/deleted/<id>/<name>` (`SetAside`).
  The setting stays off by default, and then a delete is permanent, as before.
- The agent only renames. It never copies between disks: a delete must not take minutes or fill the home folder's disk. When the
  rename fails, the app asks the question about deleting permanently.
- The folder and each place in it are `0700`. The folder has to be a real folder of the same user, not a link. What `Delete`
  refuses is refused here too: the root, the home folder and its parents; so are the folder itself and what holds it.
- Moving back is the ordinary `Rename`, which never overwrites. The app first compares the entry's identity.
- `CleanSetAside` runs on connect and after each delete: entries older than 7 days go, then the oldest until 1 GB is left. The age
  is in the entry's name, written and read by the server's clock. An entry younger than 10 minutes stays over the size limit,
  or undoing the delete of something large would fail at once. An entry is renamed before it is removed, so two clients cleaning at
  once, or one restoring meanwhile, find it whole or not at all.
- `Fingerprint` and `DeleteUnchanged` take back a create or a copy: the entry is removed only if names, sizes, times, identities and
  link targets are still those it was left with. The agent compares right before it deletes.

## Consequences

- The protocol version stays 19, so an update keeps the terminals that the older release's local daemon holds. The new messages
  are at the end of their enums, and that daemon never gets them: file operations on this computer go to the agent in the app's
  own process, the daemon only to terminals. Agents on SSH hosts, in containers and in WSL are installed per build and know them.
- Deleting does not free disk space at once, and what was deleted can be read by the user (and root) on the server for up to 7 days.
  Entries stay longer when nobody connects any more.
- The undo history is in the window's memory. After a restart the files are still in the folder and can be moved back by hand.

## Alternatives

- **The freedesktop.org Trash on the server:** visible to desktops, but never cleaned on a server, and it needs a folder per
  disk whose rights are often missing.
- **Copy when the rename fails:** slow, needs the space twice, and a half-finished copy is worse than a question.
- **A hidden sibling next to the file:** always the same disk, but it litters projects, shows up in Git and searches, and cannot be
  cleaned up reliably.
