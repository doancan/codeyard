package main

import (
	"fmt"
	"io"
	"net"
	"os"
	"strconv"
	"time"

	"golang.org/x/sys/unix"
)

// A dedicated VM socket port maps to exactly one guest loopback TCP port.
func forward(port string) error {
	n, err := strconv.ParseUint(port, 10, 16)
	if err != nil || n == 0 {
		return fmt.Errorf("invalid guest port %q", port)
	}
	fd, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	if err := unix.Bind(fd, &unix.SockaddrVM{CID: unix.VMADDR_CID_ANY, Port: 65536 + uint32(n)}); err != nil {
		return err
	}
	if err := unix.Listen(fd, 32); err != nil {
		return err
	}
	for {
		client, _, err := unix.Accept4(fd, unix.SOCK_CLOEXEC)
		if err == unix.EINTR {
			continue
		}
		if err != nil {
			return err
		}
		go bridge(client, port)
	}
}

func bridge(fd int, port string) {
	stream := os.NewFile(uintptr(fd), "vsock")
	defer stream.Close()
	conn, err := net.DialTimeout("tcp4", net.JoinHostPort("127.0.0.1", port), 3*time.Second)
	if err != nil {
		return
	}
	defer conn.Close()
	done := make(chan struct{})
	go func() {
		io.Copy(conn, stream)
		conn.(*net.TCPConn).CloseWrite()
		close(done)
	}()
	io.Copy(stream, conn)
	unix.Shutdown(fd, unix.SHUT_WR)
	<-done
}
