package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	oci "github.com/opencontainers/runtime-spec/specs-go"
	"golang.org/x/sys/unix"
)

func nativeVolumeTransfer(ctx context.Context, bundle, method, path string, in io.Reader, out io.Writer) (bool, error) {
	cmd := exec.CommandContext(ctx, "/proc/self/exe", "native-volume-archive", bundle, method, path)
	cmd.SysProcAttr = &syscall.SysProcAttr{Unshareflags: syscall.CLONE_NEWNS}
	cmd.Cancel = func() error { return cmd.Process.Signal(syscall.SIGTERM) }
	cmd.WaitDelay = 5 * time.Second
	return runNativeTransfer(cmd, in, out)
}

// Construct the same volume attachments as startup. Only persistent mounts
// enter this view, so runtime tmpfs contents are absent after the workload exits.
func nativeVolumeArchive(bundle, method, path string) error {
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM)
	defer stop()
	dir := filepath.Dir(bundle)
	stage, release, err := nativeLaunchBundle(filepath.Dir(filepath.Dir(dir)), dir, nil)
	if err != nil {
		return err
	}
	defer release()
	if stage == bundle {
		return fmt.Errorf("expected a native volume bundle")
	}
	raw, err := os.ReadFile(filepath.Join(stage, "config.json"))
	if err != nil {
		return err
	}
	var spec oci.Spec
	if err := json.Unmarshal(raw, &spec); err != nil {
		return err
	}
	view := filepath.Join(stage, "view")
	if err := os.Mkdir(view, 0700); err != nil {
		return err
	}
	defer os.Remove(view)
	if err := unix.Mount(spec.Root.Path, view, "", unix.MS_BIND, ""); err != nil {
		return err
	}
	defer unix.Unmount(view, unix.MNT_DETACH)
	root, err := os.OpenRoot(view)
	if err != nil {
		return err
	}
	defer root.Close()
	readOnly := method != "PUT" && method != shared.ArchivePutOwned
	for _, m := range spec.Mounts {
		if m.Type != "bind" || filepath.Dir(m.Source) != stage {
			continue
		}
		if err := archiveVolumeMount(root, m, readOnly); err != nil {
			return fmt.Errorf("attach %s: %w", m.Destination, err)
		}
	}
	flags := uintptr(unix.MS_REMOUNT | unix.MS_BIND | unix.MS_NOSUID | unix.MS_NODEV | unix.MS_NOEXEC)
	if spec.Root.Readonly || readOnly {
		flags |= unix.MS_RDONLY
	}
	if err := unix.Mount("", view, "", flags, ""); err != nil {
		return err
	}
	fd, err := os.Open(view)
	if err != nil {
		return err
	}
	defer fd.Close()
	cmd := exec.CommandContext(ctx, "/proc/self/exe", "native-archive-view", method, path)
	cmd.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGKILL}
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	cmd.ExtraFiles = []*os.File{fd}
	err = cmd.Run()
	var exited *exec.ExitError
	if errors.As(err, &exited) && exited.ExitCode() == 44 {
		return os.ErrNotExist
	}
	return err
}

func archiveVolumeMount(root *os.Root, m oci.Mount, readOnly bool) error {
	rel := strings.TrimPrefix(m.Destination, "/")
	info, err := os.Stat(m.Source)
	if err != nil {
		return err
	}
	if _, err := root.Stat(rel); os.IsNotExist(err) {
		if info.IsDir() {
			err = root.MkdirAll(rel, 0755)
		} else if err = root.MkdirAll(filepath.Dir(rel), 0755); err == nil {
			var f *os.File
			f, err = root.OpenFile(rel, os.O_CREATE|os.O_EXCL, 0600)
			if err == nil {
				err = f.Close()
			}
		}
		if err != nil {
			return err
		}
	}
	dir, err := root.Open(".")
	if err != nil {
		return err
	}
	defer dir.Close()
	fd, err := unix.Openat2(int(dir.Fd()), rel, &unix.OpenHow{Flags: unix.O_PATH | unix.O_CLOEXEC, Resolve: unix.RESOLVE_IN_ROOT | unix.RESOLVE_NO_MAGICLINKS})
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	var recursive uint
	if slices.Contains(m.Options, "rbind") {
		recursive = unix.AT_RECURSIVE
	}
	tree, err := unix.OpenTree(unix.AT_FDCWD, m.Source, recursive|unix.OPEN_TREE_CLONE|unix.OPEN_TREE_CLOEXEC)
	if err != nil {
		return err
	}
	defer unix.Close(tree)
	flags := uint64(unix.MOUNT_ATTR_NODEV | unix.MOUNT_ATTR_NOEXEC | unix.MOUNT_ATTR_NOSUID)
	if readOnly || slices.Contains(m.Options, "ro") {
		flags |= unix.MOUNT_ATTR_RDONLY
	}
	if err := unix.MountSetattr(tree, "", recursive|unix.AT_EMPTY_PATH, &unix.MountAttr{Attr_set: flags}); err != nil {
		return err
	}
	return unix.MoveMount(tree, "", fd, "", unix.MOVE_MOUNT_F_EMPTY_PATH|unix.MOVE_MOUNT_T_EMPTY_PATH)
}
