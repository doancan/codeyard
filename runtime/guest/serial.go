package main

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"codeyard/runtime/shared"
	"github.com/hashicorp/yamux"
	"golang.org/x/sys/unix"
)

var bindSession *yamux.Session

func serialControl(template []byte) error {
	ports, err := filepath.Glob("/sys/class/virtio-ports/*/name")
	if err != nil {
		return err
	}
	for _, port := range ports {
		name, err := os.ReadFile(port)
		if err != nil || strings.TrimSpace(string(name)) != "org.codeyard.control" {
			continue
		}
		device, err := os.OpenFile(filepath.Join("/dev", filepath.Base(filepath.Dir(port))), os.O_RDWR, 0)
		if err != nil {
			return err
		}
		defer device.Close()
		session, err := yamux.Server(device, nil)
		if err != nil {
			return err
		}
		defer session.Close()
		// Let the host start its management session as soon as this port is open.
		if _, err := session.Ping(); err != nil {
			return err
		}
		_, clusterErr := os.Stat("/codeyard-k3s")
		if template != nil {
			bindSession = session
		}
		slots := make(chan struct{}, 16)
		for {
			stream, err := session.Accept()
			if err != nil {
				return err
			}
			go func() {
				defer stream.Close()
				if template != nil || clusterErr == nil {
					// The port relay passes a duplex socket directly to nsenter.
					pair, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
					if err != nil {
						return
					}
					local := os.NewFile(uintptr(pair[0]), "serial-relay")
					defer local.Close()
					go serveGuest(os.NewFile(uintptr(pair[1]), "guest-client"), template, slots)
					go func() {
						io.Copy(local, stream)
						raw, err := local.SyscallConn()
						if err == nil {
							raw.Control(func(fd uintptr) { unix.Shutdown(int(fd), unix.SHUT_WR) })
						}
					}()
					io.Copy(stream, local)
					return
				}
				var req shared.Request
				dec := json.NewDecoder(io.LimitReader(stream, 4<<20))
				if dec.Decode(&req) == nil {
					handleProcessRequest(stream, dec, req, true)
				}
			}()
		}
	}
	return fmt.Errorf("guest control port is unavailable")
}
