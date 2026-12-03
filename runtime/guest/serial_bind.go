package main

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

// The kernel's 9p fd transport needs a bidirectional fd. Each mount has its
// own stream, so detaching one container cannot revoke another's mount.
func mountSerialBind(v shared.Volume) (string, func(), error) {
	stream, err := bindSession.Open()
	if err != nil {
		return "", nil, err
	}
	stream.SetDeadline(time.Now().Add(5 * time.Second))
	err = json.NewEncoder(stream).Encode(map[string]any{"Slot": v.Slot, "Key": v.Name})
	if err == nil {
		var ready [1]byte
		_, err = io.ReadFull(stream, ready[:])
		if err == nil && ready[0] != 1 {
			err = fmt.Errorf("invalid bind response")
		}
	}
	if err != nil {
		stream.Close()
		return "", nil, fmt.Errorf("open host bind (check diod in engine.log): %w", err)
	}
	stream.SetDeadline(time.Time{})
	pair, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		stream.Close()
		return "", nil, err
	}
	kernel := os.NewFile(uintptr(pair[0]), "9p-kernel")
	defer kernel.Close()
	relay := os.NewFile(uintptr(pair[1]), "9p-relay")
	go func() { io.Copy(stream, relay); stream.Close() }()
	go func() { io.Copy(relay, stream); relay.Close() }()
	dir, err := os.MkdirTemp("/binds", "mount-")
	if err == nil {
		flags := uintptr(syscall.MS_NODEV | syscall.MS_NOSUID)
		if v.ReadOnly {
			flags |= syscall.MS_RDONLY
		}
		opts := fmt.Sprintf("trans=fd,rfdno=%d,wfdno=%d,version=9p2000.L,aname=/proc/self/cwd/.,access=client,msize=65536", kernel.Fd(), kernel.Fd())
		err = syscall.Mount("codeyard-bind", dir, "9p", flags, opts)
	}
	if err != nil {
		os.Remove(dir)
		relay.Close()
		stream.Close()
		return "", nil, err
	}
	return dir, func() {
		if err := syscall.Unmount(dir, 0); err != nil {
			fmt.Fprintln(os.Stderr, "unmount bind:", err)
			return
		}
		os.Remove(dir)
	}, nil
}
