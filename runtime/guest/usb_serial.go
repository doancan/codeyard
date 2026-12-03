package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"

	"golang.org/x/sys/unix"
)

// Only publish serial nodes created by a USB TTY driver in this dedicated VM.
var usbTTYName = regexp.MustCompile(`^tty(USB|ACM)[0-9]+$`)

func mirrorUSBSerialNodes() error {
	dest, err := unix.Open(root+"/dev", unix.O_DIRECTORY|unix.O_CLOEXEC|unix.O_NOFOLLOW, 0)
	if err != nil {
		return err
	}
	defer unix.Close(dest)
	return mirrorSerialDirectory(dest)
}

func mirrorSerialDirectory(dest int) error {
	watch, err := unix.InotifyInit1(unix.IN_CLOEXEC)
	if err != nil {
		return err
	}
	defer unix.Close(watch)
	if _, err := unix.InotifyAddWatch(watch, "/dev", unix.IN_CREATE|unix.IN_DELETE|unix.IN_MOVED_FROM|unix.IN_MOVED_TO); err != nil {
		return err
	}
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

// The OCI createRuntime hook runs after runc mounted /dev and before the
// application starts. Pin that directory in the correct mount namespace.
func sendSerialDirectory(bundle string) error {
	var state struct{ Pid int }
	if err := json.NewDecoder(os.Stdin).Decode(&state); err != nil {
		return err
	}
	dev := fmt.Sprintf("/proc/%d/root%s/rootfs/dev", state.Pid, bundle)
	fd, err := unix.Open(dev, unix.O_DIRECTORY|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	var fs unix.Statfs_t
	if err := unix.Fstatfs(fd, &fs); err != nil {
		return err
	}
	if fs.Type != unix.TMPFS_MAGIC {
		return fmt.Errorf("expected OCI tmpfs at /dev")
	}
	sock, err := unix.Socket(unix.AF_UNIX, unix.SOCK_DGRAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(sock)
	return unix.Sendmsg(sock, []byte{1}, unix.UnixRights(fd), &unix.SockaddrUnix{Name: filepath.Join(bundle, "serial.sock")}, 0)
}

func receiveSerialDirectory() error {
	control := make([]byte, unix.CmsgSpace(4))
	_, n, _, _, err := unix.Recvmsg(3, make([]byte, 1), control, unix.MSG_CMSG_CLOEXEC)
	if err != nil {
		return err
	}
	messages, err := unix.ParseSocketControlMessage(control[:n])
	if err != nil || len(messages) != 1 {
		return fmt.Errorf("missing USB serial directory descriptor")
	}
	fds, err := unix.ParseUnixRights(&messages[0])
	if err != nil || len(fds) != 1 {
		return fmt.Errorf("invalid USB serial directory descriptor")
	}
	defer unix.Close(fds[0])
	return mirrorSerialDirectory(fds[0])
}

func startSerialMirror(bundle string) (func(), error) {
	path := filepath.Join(bundle, "serial.sock")
	fd, err := unix.Socket(unix.AF_UNIX, unix.SOCK_DGRAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	file := os.NewFile(uintptr(fd), path)
	defer file.Close()
	if err := unix.Bind(fd, &unix.SockaddrUnix{Name: path}); err != nil {
		return nil, err
	}
	cmd := exec.Command("/codeyard-agent", "usb-serial-receive")
	cmd.ExtraFiles = []*os.File{file}
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	return func() { cmd.Process.Kill(); cmd.Wait() }, nil
}
