package main

import (
	"crypto/sha256"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	nfs "github.com/willscott/go-nfs"
	"github.com/willscott/go-nfs/helpers"
	"golang.org/x/sys/unix"
)

type finderMount struct {
	Path   string
	ID     unix.Fsid
	Source string
}

func finderMounted(dir string) (finderMount, error) {
	n, err := unix.Getfsstat(nil, unix.MNT_NOWAIT)
	if err != nil {
		return finderMount{}, err
	}
	stats := make([]unix.Statfs_t, n+8)
	n, err = unix.Getfsstat(stats, unix.MNT_NOWAIT)
	if err != nil {
		return finderMount{}, err
	}
	for _, s := range stats[:min(n, len(stats))] {
		if unix.ByteSliceToString(s.Mntonname[:]) == dir {
			return finderMount{dir, s.Fsid, unix.ByteSliceToString(s.Mntfromname[:])}, nil
		}
	}
	return finderMount{}, nil
}

func startFinder(e *engine) (func(), error) {
	nothing := func() {}
	dir := os.Getenv("CODEYARD_FINDER_DIR")
	if dir == "" {
		support, err := os.UserConfigDir()
		if err != nil {
			return nothing, err
		}
		if e.root != filepath.Join(support, "Codeyard", "runtime") {
			return nothing, nil
		}
		home, err := os.UserHomeDir()
		if err != nil {
			return nothing, err
		}
		private := filepath.Join(home, "Codeyard")
		if err := os.Mkdir(private, 0700); err != nil && !os.IsExist(err) {
			return nothing, err
		}
		info, err := os.Lstat(private)
		if err != nil || !info.IsDir() {
			return nothing, fmt.Errorf("Finder parent must be a directory")
		}
		dir = filepath.Join(private, "Containers")
	}
	if !filepath.IsAbs(dir) || filepath.Clean(dir) != dir || dir == "/" {
		return nothing, fmt.Errorf("invalid Finder directory")
	}
	parent, err := filepath.EvalSymlinks(filepath.Dir(dir))
	if err != nil {
		return nothing, err
	}
	// The kernel mount is shared by local users. Keep it beneath a private
	// directory, in addition to protecting the server's Unix socket.
	info, err := os.Stat(parent)
	if err != nil {
		return nothing, err
	}
	if info.Mode().Perm()&0077 != 0 || info.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) {
		return nothing, fmt.Errorf("Finder mount requires a private parent directory owned by this user")
	}
	dir = filepath.Join(parent, filepath.Base(dir))
	// A stable socket identifies this store's mount even after an engine crash.
	store, err := filepath.EvalSymlinks(e.root)
	if err != nil {
		return nothing, err
	}
	hash := sha256.Sum256([]byte(store))
	private := filepath.Join("/tmp", fmt.Sprintf("cy-finder-%d-%x", os.Getuid(), hash[:12]))
	socket := filepath.Join(private, "nfs.sock")
	source := "<" + socket + ">:/"
	mounted, err := finderMounted(dir)
	if err != nil {
		return nothing, err
	}
	if mounted.Path != "" {
		if mounted.Source != source {
			return nothing, fmt.Errorf("%s already has a filesystem mounted", dir)
		}
		if err := unix.Unmount(dir, unix.MNT_FORCE); err != nil {
			return nothing, err
		}
	}
	if err := os.Mkdir(dir, 0700); err != nil && !os.IsExist(err) {
		return nothing, err
	}
	info, err = os.Lstat(dir)
	if err != nil {
		return nothing, err
	}
	if !info.IsDir() {
		return nothing, fmt.Errorf("Finder mount point must be a directory")
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nothing, err
	}
	for _, entry := range entries {
		if entry.Name() != ".DS_Store" && entry.Name() != ".localized" {
			return nothing, fmt.Errorf("Finder directory %s contains existing files", dir)
		}
	}
	if err := os.Mkdir(private, 0700); err != nil && !os.IsExist(err) {
		return nothing, err
	}
	parentInfo, err := os.Lstat(private)
	if err != nil || !parentInfo.IsDir() || parentInfo.Mode().Perm() != 0700 || parentInfo.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) {
		return nothing, fmt.Errorf("invalid private Finder socket directory")
	}
	if stale, err := os.Lstat(socket); err == nil {
		if stale.Mode()&os.ModeSocket == 0 {
			return nothing, fmt.Errorf("unexpected file at Finder socket")
		}
		if err := os.Remove(socket); err != nil {
			return nothing, err
		}
	} else if !os.IsNotExist(err) {
		return nothing, err
	}
	l, err := net.Listen("unix", socket)
	if err != nil {
		os.Remove(private)
		return nothing, err
	}
	closeServer := func() { l.Close(); os.Remove(private) }
	fs := &finderFS{e, time.Now()}
	cache := helpers.NewCachingHandlerWithVerifierLimit(helpers.NewNullAuthHandler(fs), 32768, 32)
	handles := finderHandles{cache, cache.(nfs.CachingHandler), fs}
	go nfs.Serve(l, handles)
	opts := "vers=3,proto=ticotsord,port=" + socket + ",mountport=" + socket + ",rdonly,nodev,nosuid,noexec,nobrowse,nolocks,soft,intr,timeo=10,retrans=2,noac,nonegnamecache"
	if out, err := exec.Command("/sbin/mount_nfs", "-o", opts, "<>:/", dir).CombinedOutput(); err != nil {
		closeServer()
		return nothing, fmt.Errorf("mount Finder: %w: %s", err, strings.TrimSpace(string(out)))
	}
	mounted, err = finderMounted(dir)
	if err != nil || mounted.Source != source {
		closeServer()
		return nothing, fmt.Errorf("Finder mount did not appear at %s", dir)
	}
	e.finderDirectory = func() string {
		if current, err := finderMounted(dir); err == nil && current == mounted {
			return dir
		}
		return ""
	}
	closeMount := func() {
		if current, err := finderMounted(dir); err == nil && current == mounted {
			if err := unix.Unmount(dir, unix.MNT_FORCE); err != nil {
				fmt.Fprintln(os.Stderr, "unmount Finder:", err)
			}
		}
		closeServer()
	}
	return closeMount, nil
}
