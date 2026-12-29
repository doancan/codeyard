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
- `CleanSetAside` runs on connect, at the start of the app and after each delete or undo that filled the folder. Entries older than
  7 days go, then the oldest until 1 GB is left. One entry over 1 GB is not counted with the others and goes itself: it must not
  push out what was promised to stay. An entry younger than 10 minutes stays over the size limit, or undoing the delete of
  something large would fail at once. An entry is renamed before it is removed, so two clients cleaning at once, or one restoring
  meanwhile, find it whole or not at all.
- **Undo of a create or a copy** (`DeleteUnchanged`) moves the entry to the same folder instead of deleting it, on SSH hosts and on
  this computer, whatever `files.enableTrash` says: that setting is about deletes the user asks for, this is about never losing an
  edit nobody knew of. The entry goes only if names, sizes, times, identities and link targets are those it was left with. It is
  compared where it is, then moved, then compared again: an edit made during the first comparison is found, and the entry is moved
  back. If something new has its name by then, both stay and the message says where the old one is.
- **An undo never deletes for good without asking.** Where the entry cannot be moved to the folder (another disk), the agent changes
  nothing and says so (`Unsupported`). The app then asks, naming the items, with Cancel as the default, and sends `DeleteUnchanged`
  again with `for_good`. After Cancel the step can be undone later. The question is needed because the comparison cannot see every
  edit (see below).
- How a copy was left is recorded from its private stage, before it has its name. A new file or folder, or a pasted image, has to
  be as it was made (empty, or these bytes) when it is looked at after its `Fingerprint` was taken. So an edit made right after
  the operation counts as an edit.
- **Removing is done by handles.** On Unix each folder is opened as itself (`O_NOFOLLOW`), given its owner's permissions through that
  handle (on Linux by its path in `/proc/self/fd`), and emptied relative to it, so a folder swapped for a link meanwhile leads nowhere else. On Windows the standard
  library's `remove_dir_all` does the same (`NtOpenFile` relative to the parent, reparse points not followed, the read-only
  attribute ignored on NTFS). Not covered there: a single file's read-only attribute is cleared by its path.

## Consequences

- The protocol version stays 19, so an update keeps the terminals that the older release's local daemon holds. The new messages
  are at the end of their enums, and that daemon never gets them: file operations on this computer go to the agent in the app's
  own process, the daemon only to terminals. Agents on SSH hosts, in containers and in WSL are installed per build and know them.
- **What can still be lost in an undo of a create or a copy:** nothing where the entry can be moved to the folder; what a program with
  the file still open writes goes to the kept file. On another disk than the folder, after the user agreed, the entry is hidden beside
  its place, compared twice and deleted for good. A program that opened a file before that and writes to it after the second comparison of that file
  loses what it writes. That is the time between the comparison and the removal of a tree: milliseconds, longer for thousands of
  files.
- Contents are not compared: an edit that keeps a file's length and falls into the same tick of the file system's clock as the copy
  is not seen. The tick is milliseconds or less on APFS, ext4 and NTFS, but 1 second on HFS+ and 2 seconds on FAT, which external
  disks often use. The entry with the edit is then in the folder. Where it cannot be kept, it is gone, but only after the question.
- A crash or a power cut while an entry is being deleted for good can leave it beside its place as `.codeyard-undo-<process>-<count>`.
  Nothing removes it: it may hold an edit that was not compared yet, and the agent does not know which folders to search. It can be
  renamed back or deleted by hand.
- Deleting does not free disk space at once, and what was deleted, secrets too, can be read by the user (and root) on the server for
  up to 7 days. Entries stay longer when nobody connects any more. The user guide says how to empty the folder.
- **The clock.** The age is in the entry's name, by the machine's clock. When that is put forward, entries of earlier connections go
  too early; those of the running one do not, since an entry cannot be older than the process that made it. Entries made while the
  clock was ahead stay longer.
- The undo history is in the window's memory. After a restart the files are still in the folder and can be moved back by hand.

## Alternatives

- **The freedesktop.org Trash on the server:** visible to desktops, but never cleaned on a server, and it needs a folder per
  disk whose rights are often missing.
- **Copy when the rename fails:** slow, needs the space twice, and a half-finished copy is worse than a question.
- **Deleting on undo after a comparison:** an edit during the comparison was deleted with the copy (seen with 5,000 files).
- **The Trash for undo of a copy on this computer:** the comparison after the move would have to read the Trash, which macOS can
  refuse to programs without Full Disk Access.
- **A hidden sibling next to the file:** always the same disk, but it litters projects, shows up in Git and searches, and cannot be
  cleaned up reliably.
