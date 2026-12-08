package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"unsafe"

	"golang.org/x/sys/unix"
)

// The shared runner snapshots its minimum root size once at VM boot. Each
// persistent root has exclusive ownership here until the workload unmounts it.
func mountRootDisk(path, dir string) error {
	raw, err := os.ReadFile("/codeyard-root-bytes")
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	if err == nil {
		size, err := strconv.ParseInt(string(raw), 10, 64)
		if err != nil {
			return err
		}
		info, err := os.Stat(path)
		if err != nil {
			return err
		}
		if info.Size() < size {
			if err := os.Truncate(path, size); err != nil {
				return err
			}
		}
	}
	if err := mountDisk(path, dir); err != nil {
		return err
	}
	if err := growMountedRoot(dir); err != nil {
		unix.Unmount(dir, 0)
		return err
	}
	return nil
}

// Grow ext4 to the actual device size, including on a retry after an
// interrupted boot. A lower new setting never shortens the backing disk.
func growMountedRoot(dir string) error {
	root, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer root.Close()
	fd := int(root.Fd())
	var st unix.Stat_t
	if err = unix.Fstat(fd, &st); err != nil {
		return err
	}
	raw, err := os.ReadFile(fmt.Sprintf("/sys/dev/block/%d:%d/size", unix.Major(st.Dev), unix.Minor(st.Dev)))
	if err != nil {
		return err
	}
	sectors, err := strconv.ParseUint(strings.TrimSpace(string(raw)), 10, 64)
	if err != nil {
		return err
	}
	if sectors <= (2<<30)/512 {
		return nil
	}
	var fs unix.Statfs_t
	if err = unix.Fstatfs(fd, &fs); err != nil {
		return err
	}
	blocks := sectors * 512 / uint64(fs.Bsize)
	// EXT4_IOC_RESIZE_FS = _IOW('f', 16, __u64).
	const resizeFS = 0x40086610
	_, _, errno := unix.Syscall(unix.SYS_IOCTL, root.Fd(), resizeFS, uintptr(unsafe.Pointer(&blocks)))
	if errno != 0 {
		return fmt.Errorf("grow ext4 root to %d blocks: %w", blocks, errno)
	}
	return nil
}
