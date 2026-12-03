package main

import (
	"context"
	"hash/fnv"
	"io"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	"github.com/go-git/go-billy/v5"
	nfs "github.com/willscott/go-nfs"
)

type finderFS struct {
	engine  *engine
	started time.Time
}
type finderInfo struct {
	entry  shared.BrowseEntry
	fileID uint64
}

func (i finderInfo) Name() string { return string(i.entry.Name) }
func (i finderInfo) Size() int64  { return i.entry.Size }
func (i finderInfo) Mode() os.FileMode {
	mode := os.FileMode(0444)
	if i.IsDir() || i.entry.Mode&0111 != 0 {
		mode |= 0111
	}
	return i.entry.Mode.Type() | mode
}
func (i finderInfo) IsDir() bool        { return i.entry.Mode.IsDir() }
func (i finderInfo) ModTime() time.Time { return time.Unix(0, i.entry.MtimeNS) }
func (i finderInfo) Sys() any {
	return &syscall.Stat_t{Ino: i.fileID, Nlink: 1, Uid: uint32(os.Getuid()), Gid: uint32(os.Getgid())}
}
func finderNode(id, name string, entry shared.BrowseEntry) os.FileInfo {
	hash := fnv.New64a()
	io.WriteString(hash, id+":"+name)
	return finderInfo{entry, hash.Sum64()}
}
func (f *finderFS) guest(name string) (id, guest string, err error) {
	first, rest, _ := strings.Cut(strings.TrimPrefix(path.Clean("/"+name), "/"), "/")
	if first == "" {
		return "", "/", nil
	}
	f.engine.mu.Lock()
	defer f.engine.mu.Unlock()
	var c *container
	if strings.HasPrefix(first, "@") {
		c = f.engine.containers[first[1:]]
	} else {
		for _, candidate := range f.engine.containers {
			if candidate.Name == first {
				c = candidate
				break
			}
		}
	}
	if c == nil || c.Status != "running" || c.Paused {
		return "", "", os.ErrNotExist
	}
	return c.ID, "/" + rest, nil
}
func (f *finderFS) fetch(id, op, p string, offset int64, count int) (shared.BrowseReply, error) {
	r, err := f.engine.browseContainer(context.Background(), id, shared.BrowseRequest{Operation: op, Path: []byte(p), Offset: offset, Count: count})
	if err != nil {
		return r, err
	}
	switch r.Errno {
	case 0:
		return r, nil
	case 2:
		return r, os.ErrNotExist
	default:
		return r, os.ErrPermission
	}
}
func (f *finderFS) rootEntry(name string, id string) os.FileInfo {
	return finderNode(id, "/", shared.BrowseEntry{Name: []byte(name), Mode: os.ModeDir, MtimeNS: f.started.UnixNano()})
}
func (f *finderFS) Lstat(name string) (os.FileInfo, error) {
	id, p, err := f.guest(name)
	if err != nil {
		return nil, err
	}
	if id == "" {
		stamp := f.started.UnixNano()
		f.engine.mu.Lock()
		j := &f.engine.events
		if j.count > 0 {
			stamp = j.history[(j.count-1)%uint64(len(j.history))].TimeNano
		}
		f.engine.mu.Unlock()
		return finderNode("", "/", shared.BrowseEntry{Name: []byte("/"), Mode: os.ModeDir, MtimeNS: stamp}), nil
	}
	r, err := f.fetch(id, "stat", p, 0, 0)
	if err != nil {
		return nil, err
	}
	if len(r.Entries) != 1 {
		return nil, syscall.EIO
	}
	return finderNode(id, p, r.Entries[0]), nil
}
func (f *finderFS) Stat(name string) (os.FileInfo, error) { return f.Lstat(name) }
func (f *finderFS) ReadDir(name string) ([]os.FileInfo, error) {
	id, p, err := f.guest(name)
	if err != nil {
		return nil, err
	}
	var entries []os.FileInfo
	if id == "" {
		f.engine.mu.Lock()
		for _, c := range f.engine.containers {
			if c.Status == "running" && !c.Paused {
				entries = append(entries, f.rootEntry(c.Name, c.ID))
			}
		}
		f.engine.mu.Unlock()
	} else {
		var cookie int64
		for {
			r, err := f.fetch(id, "list", p, cookie, 0)
			if err != nil {
				return nil, err
			}
			for _, e := range r.Entries {
				entries = append(entries, finderNode(id, path.Join(p, string(e.Name)), e))
			}
			if r.EOF {
				break
			}
			if r.Next == cookie {
				return nil, syscall.EIO
			}
			cookie = r.Next
		}
	}
	sort.Slice(entries, func(i, j int) bool { return entries[i].Name() < entries[j].Name() })
	return entries, nil
}
func (f *finderFS) Readlink(name string) (string, error) {
	id, p, err := f.guest(name)
	if err != nil {
		return "", err
	}
	r, err := f.fetch(id, "readlink", p, 0, 0)
	if err != nil {
		return "", err
	}
	parent := path.Dir(p)
	target := string(r.Data)
	if !path.IsAbs(target) {
		target = path.Join(parent, target)
	}
	// Send a relative target confined to this container's directory on the Mac.
	return filepath.Rel(parent, path.Clean(target))
}

func (f *finderFS) Open(name string) (billy.File, error) {
	id, p, err := f.guest(name)
	if err != nil {
		return nil, err
	}
	file := &finderFile{fs: f, id: id, name: p}
	return file, nil
}
func (f *finderFS) OpenFile(name string, flags int, _ os.FileMode) (billy.File, error) {
	if flags != os.O_RDONLY {
		return nil, syscall.EROFS
	}
	return f.Open(name)
}
func (f *finderFS) Join(parts ...string) string { return path.Join(parts...) }
func (f *finderFS) Capabilities() billy.Capability {
	return billy.ReadCapability | billy.SeekCapability
}
func (f *finderFS) Create(string) (billy.File, error)           { return nil, syscall.EROFS }
func (f *finderFS) Rename(string, string) error                 { return syscall.EROFS }
func (f *finderFS) Remove(string) error                         { return syscall.EROFS }
func (f *finderFS) MkdirAll(string, os.FileMode) error          { return syscall.EROFS }
func (f *finderFS) Symlink(string, string) error                { return syscall.EROFS }
func (f *finderFS) TempFile(string, string) (billy.File, error) { return nil, syscall.EROFS }
func (f *finderFS) Root() string                                { return "/" }
func (f *finderFS) Chroot(string) (billy.Filesystem, error)     { return nil, billy.ErrNotSupported }

type finderFile struct {
	fs       *finderFS
	id, name string
	offset   int64
}

func (f *finderFile) Name() string { return f.name }
func (f *finderFile) ReadAt(b []byte, off int64) (int, error) {
	n := 0
	for n < len(b) {
		r, err := f.fs.fetch(f.id, "read", f.name, off+int64(n), min(len(b)-n, shared.MaxBrowseRead))
		if err != nil {
			return n, err
		}
		n += copy(b[n:], r.Data)
		if n < len(b) && (r.EOF || len(r.Data) == 0) {
			return n, io.EOF
		}
	}
	return n, nil
}
func (f *finderFile) Read(b []byte) (int, error) {
	n, err := f.ReadAt(b, f.offset)
	f.offset += int64(n)
	return n, err
}
func (f *finderFile) Seek(off int64, whence int) (int64, error) {
	switch whence {
	case io.SeekStart:
	case io.SeekCurrent:
		off += f.offset
	case io.SeekEnd:
		info, err := f.fs.Stat("@" + f.id + f.name)
		if err != nil {
			return 0, err
		}
		off += info.Size()
	default:
		return 0, syscall.EINVAL
	}
	if off < 0 {
		return 0, syscall.EINVAL
	}
	f.offset = off
	return off, nil
}
func (f *finderFile) Close() error              { return nil }
func (f *finderFile) Write([]byte) (int, error) { return 0, syscall.EROFS }
func (f *finderFile) Truncate(int64) error      { return syscall.EROFS }
func (f *finderFile) Lock() error               { return billy.ErrNotSupported }
func (f *finderFile) Unlock() error             { return billy.ErrNotSupported }

// Keep old handles bound to the container ID across removal and name reuse.
type finderHandles struct {
	nfs.Handler
	nfs.CachingHandler
	fs *finderFS
}

func (h finderHandles) ToHandle(fs billy.Filesystem, parts []string) []byte {
	if len(parts) > 0 && !strings.HasPrefix(parts[0], "@") {
		id, _, err := h.fs.guest(parts[0])
		if err != nil {
			return nil
		}
		parts = append([]string(nil), parts...)
		parts[0] = "@" + id
	}
	return h.Handler.ToHandle(fs, parts)
}
