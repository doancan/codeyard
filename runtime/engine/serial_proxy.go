package main

import (
	"io"
	"net"
	"os"
	"path/filepath"

	"github.com/hashicorp/yamux"
	"golang.org/x/sys/unix"
)

// stdin is a private socketpair connected to a single VM's virtio port.
func serialProxy(path string, binds bool) error {
	// The socketpair exists before QEMU boots. Start yamux keepalives only
	// once the guest has sent its first frame. Poll leaves that frame intact.
	fds := []unix.PollFd{{Fd: int32(os.Stdin.Fd()), Events: unix.POLLIN}}
	for {
		_, err := unix.Poll(fds, -1)
		if err == unix.EINTR {
			continue
		}
		if err != nil {
			return err
		}
		if fds[0].Revents&unix.POLLIN == 0 {
			return nil
		}
		break
	}
	session, err := yamux.Client(os.Stdin, nil)
	if err != nil {
		return err
	}
	defer session.Close()
	if binds {
		go serveBindStreams(session, filepath.Join(filepath.Dir(path), "binds"))
	}
	listener, err := net.Listen("unix", path)
	if err != nil {
		return err
	}
	defer listener.Close()
	go func() { <-session.CloseChan(); listener.Close() }()
	for {
		local, err := listener.Accept()
		if err != nil {
			if session.IsClosed() {
				return nil
			}
			return err
		}
		go func() {
			defer local.Close()
			stream, err := session.Open()
			if err != nil {
				return
			}
			defer stream.Close()
			go func() { io.Copy(stream, local); stream.Close() }()
			io.Copy(local, stream)
		}()
	}
}
