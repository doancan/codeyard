package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

// Populate a freshly mounted, empty volume before exposing it to a workload.
func seedVolume(image string, v shared.Volume) error {
	data, release, err := mountSharedVolume(v)
	if err != nil {
		return err
	}
	defer release()
	if v.NoCopy {
		return nil
	}
	mountsMu.Lock()
	defer mountsMu.Unlock()
	// Existing bind mounts must keep their directory inode. Legacy disks may
	// also keep user data directly at the filesystem root.
	if !v.Bind && (volumeRefs[v.Name] != 1 || filepath.Base(data) != "data") {
		return nil
	}
	entries, err := os.ReadDir(data)
	if err != nil || len(entries) > 0 {
		return err
	}
	layer, err := sharedImage(image)
	if err != nil {
		return err
	}
	root, err := os.Open(layer)
	if err != nil {
		return err
	}
	defer root.Close()
	fd, err := unix.Openat2(int(root.Fd()), v.Target, &unix.OpenHow{Flags: unix.O_RDONLY | unix.O_DIRECTORY | unix.O_CLOEXEC, Resolve: unix.RESOLVE_IN_ROOT | unix.RESOLVE_NO_MAGICLINKS})
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	src := os.NewFile(uintptr(fd), v.Target)
	defer src.Close()
	stage := data
	if !v.Bind {
		stage, err = os.MkdirTemp(filepath.Dir(data), ".seed-")
		if err != nil {
			return err
		}
		defer os.RemoveAll(stage)
	}
	cmd := exec.Command("/bin/busybox", "cp", "-a", "/proc/self/fd/3/.", stage)
	cmd.ExtraFiles = []*os.File{src}
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("populate %s: %w: %s", v.Target, err, strings.TrimSpace(string(out)))
	}
	if v.Bind {
		return nil
	}
	return unix.Rename(stage, data)
}
