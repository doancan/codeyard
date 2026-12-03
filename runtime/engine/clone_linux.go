package main

import (
	"errors"
	"os"
	"path/filepath"

	"golang.org/x/sys/unix"
)

// Publish the clone only after FICLONE succeeds.
func cloneVolume(template, disk string) error {
	src, err := os.Open(template)
	if os.IsNotExist(err) {
		return unix.ENOENT
	}
	if err != nil {
		return err
	}
	defer src.Close()
	dst, err := os.CreateTemp(filepath.Dir(disk), ".clone-")
	if err != nil {
		return err
	}
	defer os.Remove(dst.Name())
	err = unix.IoctlFileClone(int(dst.Fd()), int(src.Fd()))
	if closeErr := dst.Close(); err == nil {
		err = closeErr
	}
	if errors.Is(err, unix.EOPNOTSUPP) || errors.Is(err, unix.ENOTTY) || errors.Is(err, unix.EINVAL) {
		return unix.ENOTSUP
	}
	if err != nil {
		return err
	}
	return os.Link(dst.Name(), disk)
}

func moveVolumeExclusive(src, dest string) error {
	return renameExclusiveAt(unix.AT_FDCWD, src, unix.AT_FDCWD, dest)
}

func renameExclusiveAt(srcDir int, src string, destDir int, dest string) error {
	return unix.Renameat2(srcDir, src, destDir, dest, unix.RENAME_NOREPLACE)
}
