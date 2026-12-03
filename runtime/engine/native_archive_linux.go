package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"

	"codeyard/runtime/shared"
	"codeyard/runtime/shared/fsarchive"
	"golang.org/x/sys/unix"
)

// Export walks the persistent root even while the workload has other mounts.
func nativeBundleFiles(w http.ResponseWriter, r *http.Request, bundle string, preserveOwner, export bool) {
	root, err := os.Open(filepath.Join(bundle, "rootfs"))
	if err != nil {
		problem(w, 500, err)
		return
	}
	defer root.Close()
	transfer := func(method, file string, in io.Reader, out io.Writer) (bool, error) {
		return nativeRootTransfer(r.Context(), root, method, file, in, out)
	}
	if export {
		serveExport(w, func() (bool, error) { return transfer("GET", "/", nil, w) })
		return
	}
	serveFileArchive(w, r, preserveOwner, transfer)
}

type archiveOutput struct {
	io.Writer
	started bool
}

func (w *archiveOutput) Write(p []byte) (int, error) {
	n, err := w.Writer.Write(p)
	if n > 0 {
		w.started = true
	}
	return n, err
}

func nativeRootTransfer(ctx context.Context, root *os.File, method, path string, in io.Reader, out io.Writer) (bool, error) {
	cmd := exec.CommandContext(ctx, "/proc/self/exe", "native-offline-archive", method, path)
	cmd.ExtraFiles = []*os.File{root}
	cmd.SysProcAttr = &syscall.SysProcAttr{Cloneflags: syscall.CLONE_NEWNS}
	if os.Geteuid() != 0 {
		cmd.SysProcAttr.Cloneflags |= syscall.CLONE_NEWUSER
		cmd.SysProcAttr.UidMappings = []syscall.SysProcIDMap{{ContainerID: 0, HostID: os.Geteuid(), Size: 1}}
		cmd.SysProcAttr.GidMappings = []syscall.SysProcIDMap{{ContainerID: 0, HostID: os.Getegid(), Size: 1}}
	}
	return runNativeTransfer(cmd, in, out)
}

func runNativeTransfer(cmd *exec.Cmd, in io.Reader, out io.Writer) (bool, error) {
	result := &archiveOutput{Writer: out}
	cmd.Stdin, cmd.Stdout = in, result
	var msg boundedArchiveError
	cmd.Stderr = &msg
	err := cmd.Run()
	var exited *exec.ExitError
	if errors.As(err, &exited) && exited.ExitCode() == 44 {
		return result.started, os.ErrNotExist
	}
	if err != nil {
		return result.started, fmt.Errorf("native filesystem operation: %w: %s", err, []byte(msg))
	}
	return result.started, nil
}

type boundedArchiveError []byte

func (w *boundedArchiveError) Write(p []byte) (int, error) {
	*w = append(*w, p[:min(len(p), 8192-len(*w))]...)
	return len(p), nil
}

// Bind only the persistent root. Its submounts (proc, dev, tmpfs, etc.) are
// runtime state. A detached clone lets us disable devices and impose read-only
// access without altering any mount in the host or application namespace.
func nativeOfflineArchive(method, file string) error {
	// The inherited descriptor belongs to the engine's mount namespace.
	// Resolve the bundle in this namespace and verify it against the pinned inode.
	pinned := os.NewFile(3, "native-root")
	defer pinned.Close()
	path, err := os.Readlink("/proc/self/fd/3")
	if err != nil {
		return err
	}
	info, err := pinned.Stat()
	if err != nil {
		return err
	}
	mount, err := unix.OpenTree(unix.AT_FDCWD, path, unix.OPEN_TREE_CLONE|unix.OPEN_TREE_CLOEXEC)
	if err != nil {
		return fmt.Errorf("clone native filesystem: %w", err)
	}
	defer unix.Close(mount)
	var stat unix.Stat_t
	if err := unix.Fstat(mount, &stat); err != nil {
		return err
	}
	expected := info.Sys().(*syscall.Stat_t)
	if uint64(stat.Dev) != uint64(expected.Dev) || stat.Ino != expected.Ino {
		return errors.New("native filesystem changed during archive operation")
	}
	flags := uint64(unix.MOUNT_ATTR_NODEV | unix.MOUNT_ATTR_NOSUID | unix.MOUNT_ATTR_NOEXEC)
	if method != "PUT" && method != shared.ArchivePutOwned {
		flags |= unix.MOUNT_ATTR_RDONLY
	}
	if err := unix.MountSetattr(mount, "", unix.AT_EMPTY_PATH, &unix.MountAttr{Attr_set: flags}); err != nil {
		return err
	}
	if err := unix.Fchdir(mount); err != nil {
		return err
	}
	if err := syscall.Chroot("."); err != nil {
		return err
	}
	if err := os.Chdir("/"); err != nil {
		return err
	}
	return fsarchive.Process(method, file)
}
