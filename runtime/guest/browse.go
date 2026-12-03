package main

import (
	"codeyard/runtime/shared"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path"
	"strings"
	"syscall"

	"golang.org/x/sys/unix"
)

func browseWorkload(raw string) error {
	var req shared.BrowseRequest
	if err := json.Unmarshal([]byte(raw), &req); err != nil {
		return err
	}
	var reply shared.BrowseReply
	if err := browsePath(req, &reply); err != nil {
		var errno syscall.Errno
		if !errors.As(err, &errno) {
			errno = syscall.EIO
		}
		reply = shared.BrowseReply{Errno: int(errno)}
	}
	return json.NewEncoder(os.Stdout).Encode(reply)
}

func browsePath(req shared.BrowseRequest, reply *shared.BrowseReply) error {
	name := string(req.Path)
	if !path.IsAbs(name) || path.Clean(name) != name || req.Offset < 0 || req.Count < 0 || req.Count > shared.MaxBrowseRead {
		return unix.EINVAL
	}
	// Finder resolves links within its mount. Never follow a guest-supplied
	// symlink in an intermediate component, including procfs magic links.
	fd, err := unix.Openat2(unix.AT_FDCWD, name, &unix.OpenHow{
		Flags: unix.O_PATH | unix.O_CLOEXEC | unix.O_NOFOLLOW, Resolve: unix.RESOLVE_NO_SYMLINKS,
	})
	if err != nil {
		return err
	}
	pinned := os.NewFile(uintptr(fd), name)
	defer pinned.Close()
	info, err := pinned.Stat()
	if err != nil {
		return err
	}
	switch req.Operation {
	case "stat":
		reply.Entries = []shared.BrowseEntry{browseEntry(info)}
		return nil
	case "readlink":
		buf := make([]byte, 4096)
		n, err := unix.Readlinkat(fd, "", buf)
		if err == nil {
			reply.Data = buf[:n]
		}
		return err
	case "list":
		if !info.IsDir() {
			return unix.ENOTDIR
		}
	case "read":
		if !info.Mode().IsRegular() {
			return unix.EACCES
		}
		var fs unix.Statfs_t
		if err := unix.Fstatfs(fd, &fs); err != nil {
			return err
		}
		switch fs.Type {
		case unix.PROC_SUPER_MAGIC, unix.SYSFS_MAGIC, unix.DEBUGFS_MAGIC, unix.TRACEFS_MAGIC, unix.SECURITYFS_MAGIC:
			return unix.EACCES
		}
	default:
		return unix.EINVAL
	}
	f, err := os.Open(fmt.Sprintf("/proc/self/fd/%d", fd))
	if err != nil {
		return err
	}
	defer f.Close()
	if req.Operation == "read" {
		buf := make([]byte, req.Count)
		n, err := f.ReadAt(buf, req.Offset)
		if err != nil && err != io.EOF {
			return err
		}
		reply.Data = buf[:n]
		reply.EOF = err == io.EOF
		return nil
	}
	if _, err := f.Seek(req.Offset, io.SeekStart); err != nil {
		return err
	}
	// One kernel directory page per reply. The offset is the filesystem's
	// opaque directory cookie, including on VirtioFS and overlay mounts.
	buf := make([]byte, 8192)
	n, err := unix.ReadDirent(int(f.Fd()), buf)
	if err != nil {
		return err
	}
	reply.EOF = n == 0
	_, _, names := unix.ParseDirent(buf[:n], -1, nil)
	for _, name := range names {
		if strings.ContainsRune(name, '/') {
			return unix.EIO
		}
		child, err := unix.Openat(int(f.Fd()), name, unix.O_PATH|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
		if err == unix.ENOENT {
			continue
		}
		if err != nil {
			return err
		}
		entry := os.NewFile(uintptr(child), name)
		info, err := entry.Stat()
		entry.Close()
		if err != nil {
			return err
		}
		reply.Entries = append(reply.Entries, browseEntry(info))
	}
	reply.Next, err = f.Seek(0, io.SeekCurrent)
	return err
}

func browseEntry(info os.FileInfo) shared.BrowseEntry {
	return shared.BrowseEntry{Name: []byte(info.Name()), Mode: info.Mode(), Size: info.Size(), MtimeNS: info.ModTime().UnixNano(), Inode: info.Sys().(*syscall.Stat_t).Ino}
}
