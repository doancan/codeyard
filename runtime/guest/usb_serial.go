package main

import (
	"errors"
	"os"
	"regexp"

	"golang.org/x/sys/unix"
)

// Only publish serial nodes created by a USB TTY driver in this dedicated VM.
var usbTTYName = regexp.MustCompile(`^tty(USB|ACM)[0-9]+$`)

func mirrorUSBSerialNodes() error {
	watch, err := unix.InotifyInit1(unix.IN_CLOEXEC)
	if err != nil {
		return err
	}
	defer unix.Close(watch)
	if _, err := unix.InotifyAddWatch(watch, "/dev", unix.IN_CREATE|unix.IN_DELETE|unix.IN_MOVED_FROM|unix.IN_MOVED_TO); err != nil {
		return err
	}
	dest, err := unix.Open(root+"/dev", unix.O_DIRECTORY|unix.O_CLOEXEC|unix.O_NOFOLLOW, 0)
	if err != nil {
		return err
	}
	defer unix.Close(dest)
	// Conventional dialout group used by Alpine, Debian and Ubuntu.
	if err := unix.Setgid(20); err != nil {
		return err
	}
	unix.Umask(0007)
	published := make(map[string]uint64)
	var events [8192]byte
	for {
		entries, err := os.ReadDir("/dev")
		if err != nil {
			return err
		}
		live := make(map[string]uint64)
		for _, entry := range entries {
			name := entry.Name()
			if !usbTTYName.MatchString(name) {
				continue
			}
			var st unix.Stat_t
			if err := unix.Lstat("/dev/"+name, &st); err == nil && st.Mode&unix.S_IFMT == unix.S_IFCHR {
				live[name] = st.Rdev
			}
		}
		for name, dev := range published {
			if live[name] == dev {
				continue
			}
			var st unix.Stat_t
			if unix.Fstatat(dest, name, &st, unix.AT_SYMLINK_NOFOLLOW) == nil && st.Mode&unix.S_IFMT == unix.S_IFCHR && st.Rdev == dev {
				if err := unix.Unlinkat(dest, name, 0); err != nil && !errors.Is(err, unix.ENOENT) {
					return err
				}
			}
			delete(published, name)
		}
		for name, dev := range live {
			if published[name] == dev {
				continue
			}
			if err := unix.Mknodat(dest, name, unix.S_IFCHR|0660, int(dev)); err != nil {
				if errors.Is(err, unix.EEXIST) {
					continue
				}
				return err
			}
			published[name] = dev
		}
		// Reconcile after each batch, including inotify queue overflows.
		if _, err := unix.Read(watch, events[:]); err != nil && !errors.Is(err, unix.EINTR) {
			return err
		}
	}
}
