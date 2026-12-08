package main

import "golang.org/x/sys/unix"

func cloneVolume(template, disk string) error {
	return unix.Clonefile(template, disk, 0)
}

func moveVolumeExclusive(src, dest string) error {
	return renameExclusiveAt(unix.AT_FDCWD, src, unix.AT_FDCWD, dest)
}

func renameExclusiveAt(srcDir int, src string, destDir int, dest string) error {
	return unix.RenameatxNp(srcDir, src, destDir, dest, unix.RENAME_EXCL)
}
