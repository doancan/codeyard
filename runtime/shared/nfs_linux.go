package shared

import "golang.org/x/sys/unix"

func (v NFSVolume) Mount(target string) error {
	flags := uintptr(unix.MS_NODEV | unix.MS_NOSUID)
	if v.ReadOnly {
		flags |= unix.MS_RDONLY
	}
	if v.NoAtime {
		flags |= unix.MS_NOATIME
	}
	return unix.Mount(v.Device, target, "nfs", flags, v.Options)
}
