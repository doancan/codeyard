package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"

	"codeyard/runtime/shared"
	"github.com/vishvananda/netlink"
	"golang.org/x/sys/unix"
)

func isolateNativeNetwork(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Cloneflags: syscall.CLONE_NEWNET}
}

// The supervisor owns the TAP and runc joins its isolated network namespace.
// Each VLAN is attached to the same engine switch used by VM workloads.
type nativeLinks struct {
	mu               sync.RWMutex
	endpoints        []shared.Attachment
	forwarding       context.Context
	cancelForwarding context.CancelFunc
}

func (links *nativeLinks) primaryAddress() (string, context.Context) {
	links.mu.RLock()
	defer links.mu.RUnlock()
	if len(links.endpoints) == 0 {
		return "", nil
	}
	return links.endpoints[0].Address, links.forwarding
}

func (links *nativeLinks) change(action string, a *shared.Attachment) error {
	if a == nil || a.Tag == 0 || a.Tag > 4094 {
		return fmt.Errorf("invalid native project attachment")
	}
	links.mu.Lock()
	defer links.mu.Unlock()
	i := slices.IndexFunc(links.endpoints, func(ep shared.Attachment) bool { return ep.Tag == a.Tag })
	switch action {
	case "connect":
		if i >= 0 {
			return fmt.Errorf("native project interface already exists")
		}
		if err := addNativeInterface(*a); err != nil {
			return err
		}
		if len(links.endpoints) == 0 {
			links.forwarding, links.cancelForwarding = context.WithCancel(context.Background())
		}
		links.endpoints = append(links.endpoints, *a)
	case "disconnect":
		if i < 0 {
			return fmt.Errorf("native project interface does not exist")
		}
		if err := nativeIP("link", "del", nativeInterfaceName(a.Tag)); err != nil {
			return err
		}
		links.endpoints = slices.Delete(links.endpoints, i, i+1)
		if i == 0 {
			// An address released by this process may be allocated to a peer.
			links.cancelForwarding()
			if len(links.endpoints) > 0 {
				links.forwarding, links.cancelForwarding = context.WithCancel(context.Background())
			}
		}
	default:
		return fmt.Errorf("unknown project operation %q", action)
	}
	return nil
}

func nativeInterfaceName(tag uint16) string { return fmt.Sprintf("eth%d", tag-1) }

func (links *nativeLinks) start() (func(), error) {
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
	if err := nativeIP("link", "set", "lo", "up"); err != nil {
		return nil, err
	}
	if err := nativeIP("link", "set", "cytrunk", "up"); err != nil {
		return nil, err
	}
	for _, a := range attachments {
		if err := links.change("connect", &a); err != nil {
			return nil, err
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

func nativeIP(args ...string) error {
	out, err := exec.Command("ip", args...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("ip %s: %w: %s", strings.Join(args, " "), err, out)
	}
	return nil
}

func addNativeInterface(a shared.Attachment) (result error) {
	name := nativeInterfaceName(a.Tag)
	mtu := a.MTU
	if mtu == 0 {
		mtu = 1500
	}
	trunk, err := net.InterfaceByName("cytrunk")
	if err != nil {
		return err
	}
	if mtu > trunk.MTU {
		if err := nativeIP("link", "set", "cytrunk", "mtu", strconv.Itoa(mtu)); err != nil {
			return err
		}
	}
	if err := nativeIP("link", "add", "link", "cytrunk", "name", name, "type", "vlan", "id", strconv.Itoa(int(a.Tag))); err != nil {
		return err
	}
	defer func() {
		if result != nil {
			result = errors.Join(result, nativeIP("link", "del", name))
		}
	}()
	if err := nativeIP("link", "set", name, "mtu", strconv.Itoa(mtu)); err != nil {
		return err
	}
	addr, err := netip.ParseAddr(a.Address)
	if err != nil || !addr.Is4() {
		return fmt.Errorf("invalid native IPv4 endpoint %q", a.Address)
	}
	mac, err := shared.EndpointMAC(net.IP(addr.AsSlice()), a.MacAddress)
	if err != nil {
		return err
	}
	if err := nativeIP("link", "set", name, "address", mac.String(), "up"); err != nil {
		return err
	}
	if err := nativeIP("addr", "add", fmt.Sprintf("%s/%d", a.Address, a.Prefix), "dev", name); err != nil {
		return err
	}
	if a.IPv6CIDR != "" {
		if err := nativeIP("-6", "addr", "add", a.IPv6CIDR, "dev", name); err != nil {
			return err
		}
	}
	return nil
}

// slirp blocks access to host loopback. Ask the kernel for the host's source
// address on its outbound route so aliases can reach services bound there.
func nativeHostAddress() string {
	routes, err := netlink.RouteGet(net.IPv4(192, 0, 2, 1))
	if err == nil {
		for _, route := range routes {
			if ip := route.Src.To4(); ip != nil && ip.IsGlobalUnicast() {
				return ip.String()
			}
		}
	}
	return ""
}

// Preserve image-local names when overlaying an isolated workload's hosts.
// Pin the image inode before opening it for reading, including absolute links
// resolved relative to the workload root.
func nativeIsolatedHosts(bundle, path string, entries []string) error {
	extra, err := shared.ExtraHostRows(entries, "")
	if err != nil {
		return err
	}
	dir, err := os.Open(filepath.Join(bundle, "rootfs"))
	if err != nil {
		return err
	}
	defer dir.Close()
	var original io.Reader = strings.NewReader("127.0.0.1 localhost\n::1 localhost\n")
	fd, err := unix.Openat2(int(dir.Fd()), "etc/hosts", &unix.OpenHow{Flags: unix.O_PATH | unix.O_CLOEXEC, Resolve: unix.RESOLVE_IN_ROOT | unix.RESOLVE_NO_MAGICLINKS | unix.RESOLVE_NO_XDEV})
	if err == nil {
		pin := os.NewFile(uintptr(fd), "image hosts")
		defer pin.Close()
		info, err := pin.Stat()
		if err != nil {
			return err
		}
		if !info.Mode().IsRegular() {
			return fmt.Errorf("expected a regular image hosts file")
		}
		if info.Size() > 0 {
			file, err := os.Open(fmt.Sprintf("/proc/self/fd/%d", fd))
			if err != nil {
				return err
			}
			defer file.Close()
			original = file
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		return err
	}
	out, err := os.OpenFile(path, os.O_CREATE|os.O_TRUNC|os.O_WRONLY|syscall.O_NOFOLLOW, 0644)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, io.MultiReader(strings.NewReader(extra), original))
	return errors.Join(err, out.Close())
}
