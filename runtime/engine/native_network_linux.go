package main

import (
	"encoding/json"
	"fmt"
	"net/netip"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"syscall"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

func isolateNativeNetwork(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Cloneflags: syscall.CLONE_NEWNET}
}

// The supervisor owns the TAP and runc joins its isolated network namespace.
// Each VLAN is attached to the same engine switch used by VM workloads.
func startNativeInterfaces() (func(), error) {
	port := os.NewFile(5, "project switch port")
	syscall.CloseOnExec(5)
	var attachments []shared.Attachment
	if err := json.Unmarshal([]byte(os.Getenv("CODEYARD_RUNTIME_PROJECT_PORTS")), &attachments); err != nil {
		return nil, err
	}
	tap, err := os.OpenFile("/dev/net/tun", os.O_RDWR, 0)
	if err != nil {
		return nil, err
	}
	ok := false
	defer func() {
		if !ok {
			tap.Close()
			port.Close()
		}
	}()
	req, err := unix.NewIfreq("cytrunk")
	if err != nil {
		return nil, err
	}
	req.SetUint16(unix.IFF_TAP | unix.IFF_NO_PI)
	if err := unix.IoctlIfreq(int(tap.Fd()), unix.TUNSETIFF, req); err != nil {
		return nil, err
	}
	ip := func(args ...string) error {
		out, err := exec.Command("ip", args...).CombinedOutput()
		if err != nil {
			return fmt.Errorf("ip %s: %w: %s", strings.Join(args, " "), err, out)
		}
		return nil
	}
	if err := ip("link", "set", "lo", "up"); err != nil {
		return nil, err
	}
	mtu := 1500
	for _, a := range attachments {
		if a.MTU > mtu {
			mtu = a.MTU
		}
	}
	if err := ip("link", "set", "cytrunk", "mtu", strconv.Itoa(mtu), "up"); err != nil {
		return nil, err
	}
	for i, a := range attachments {
		name := fmt.Sprintf("eth%d", i)
		if err := ip("link", "add", "link", "cytrunk", "name", name, "type", "vlan", "id", strconv.Itoa(int(a.Tag))); err != nil {
			return nil, err
		}
		if a.MTU > 0 {
			if err := ip("link", "set", name, "mtu", strconv.Itoa(a.MTU)); err != nil {
				return nil, err
			}
		}
		addr, err := netip.ParseAddr(a.Address)
		if err != nil || !addr.Is4() {
			return nil, fmt.Errorf("invalid native IPv4 endpoint %q", a.Address)
		}
		octets := addr.As4()
		mac := fmt.Sprintf("02:43:%02x:%02x:%02x:%02x", octets[0], octets[1], octets[2], octets[3])
		if err := ip("link", "set", name, "address", mac, "up"); err != nil {
			return nil, err
		}
		if err := ip("addr", "add", fmt.Sprintf("%s/%d", a.Address, a.Prefix), "dev", name); err != nil {
			return nil, err
		}
		if a.IPv6CIDR != "" {
			if err := ip("-6", "addr", "add", a.IPv6CIDR, "dev", name); err != nil {
				return nil, err
			}
		}
	}
	relay := func(dst, src *os.File) {
		buf := make([]byte, 65536)
		for {
			n, err := src.Read(buf)
			if err != nil {
				return
			}
			if _, err = dst.Write(buf[:n]); err != nil {
				return
			}
		}
	}
	go relay(port, tap)
	go relay(tap, port)
	ok = true
	return func() { unix.Shutdown(5, unix.SHUT_RDWR); port.Close(); tap.Close() }, nil
}
