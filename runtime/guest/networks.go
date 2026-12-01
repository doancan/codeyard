package main

import (
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"net"
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"sync"
	"time"

	"github.com/vishvananda/netlink"
	"github.com/vishvananda/netns"
	"golang.org/x/sys/unix"
)

// A project bridge resides in its own network namespace, so two projects
// can use overlapping addresses without a route between them.
type networkNS struct {
	fd     netns.NsHandle
	handle *netlink.Handle
}

func newNetworkNS(role string) (*networkNS, error) {
	// Namespace changes apply to one OS thread. On a restore failure the locked
	// goroutine exits and Go retires that thread instead of reusing it.
	type result struct {
		ns  *networkNS
		err error
	}
	ready := make(chan result, 1)
	go func() {
		runtime.LockOSThread()
		origin, err := netns.Get()
		if err != nil {
			runtime.UnlockOSThread()
			ready <- result{err: err}
			return
		}
		defer origin.Close()
		fd, err := netns.New()
		if err != nil {
			runtime.UnlockOSThread()
			ready <- result{err: err}
			return
		}
		ns := &networkNS{fd: fd}
		ns.handle, err = netlink.NewHandle(unix.NETLINK_ROUTE)
		if err == nil && role == "router" {
			err = os.WriteFile("/proc/sys/net/ipv4/ip_forward", []byte("1"), 0600)
		}
		if err == nil {
			var link netlink.Link
			link, err = ns.handle.LinkByName("lo")
			if err == nil {
				err = ns.handle.LinkSetUp(link)
			}
		}
		if restore := netns.Set(origin); restore != nil {
			ns.close()
			ready <- result{err: restore}
			return
		}
		runtime.UnlockOSThread()
		if err != nil {
			ns.close()
			ready <- result{err: err}
			return
		}
		ready <- result{ns: ns}
	}()
	r := <-ready
	return r.ns, r.err
}
func (ns *networkNS) close() {
	if ns.handle != nil {
		ns.handle.Close()
	}
	ns.fd.Close()
}

type projectBridge struct {
	ns     *networkNS
	bridge *netlink.Bridge
	uses   int
	uplink int
	idle   *time.Timer
}

var projectMu sync.Mutex
var bridges = map[string]*projectBridge{}

var activeNet = map[string]*networkNS{}

func attachNetwork(container, id, addr string) (string, func(), error) {
	ip := net.ParseIP(addr).To4()
	if ip == nil {
		return "", nil, fmt.Errorf("invalid project IP: %s", addr)
	}
	projectMu.Lock()
	defer projectMu.Unlock()
	b := bridges[id]
	if b == nil {
		ns, err := newNetworkNS("router")
		if err != nil {
			return "", nil, err
		}
		link := &netlink.Bridge{LinkAttrs: netlink.LinkAttrs{Name: "br0"}}
		if err = ns.handle.LinkAdd(link); err == nil {
			err = ns.handle.LinkSetUp(link)
		}
		if err != nil {
			ns.close()
			return "", nil, err
		}
		b = &projectBridge{ns: ns, bridge: link}
		if err = connectUplink(b); err != nil {
			ns.close()
			return "", nil, fmt.Errorf("project uplink: %w", err)
		}
		bridges[id] = b
	}
	if b.idle != nil {
		b.idle.Stop()
		b.idle = nil
	}
	releaseBridge := func() {
		if b.uses != 0 {
			return
		}
		var timer *time.Timer
		timer = time.AfterFunc(10*time.Second, func() {
			projectMu.Lock()
			defer projectMu.Unlock()
			if b.idle == timer && b.uses == 0 && bridges[id] == b {
				b.ns.close()
				delete(bridges, id)
			}
		})
		b.idle = timer
	}
	ns, err := newNetworkNS("container")
	if err != nil {
		releaseBridge()
		return "", nil, err
	}
	var token [5]byte
	_, err = rand.Read(token[:])
	linkName := "v" + hex.EncodeToString(token[:])
	link := &netlink.Veth{LinkAttrs: netlink.LinkAttrs{Name: linkName}, PeerName: "eth0", PeerNamespace: netlink.NsFd(int(ns.fd))}
	if err == nil {
		err = b.ns.handle.LinkAdd(link)
	}
	if err == nil {
		err = b.ns.handle.LinkSetMaster(link, b.bridge)
	}
	if err == nil {
		err = b.ns.handle.LinkSetUp(link)
	}
	if err == nil {
		var eth netlink.Link
		eth, err = ns.handle.LinkByName("eth0")
		if err == nil {
			err = ns.handle.AddrAdd(eth, &netlink.Addr{IPNet: &net.IPNet{IP: ip, Mask: net.CIDRMask(24, 32)}})
		}
		if err == nil {
			err = ns.handle.LinkSetUp(eth)
		}
		if err == nil {
			err = ns.handle.RouteAdd(&netlink.Route{LinkIndex: eth.Attrs().Index, Gw: net.IPv4(172, 29, 0, 1)})
		}
	}
	if err != nil {
		ns.close()
		releaseBridge()
		return "", nil, fmt.Errorf("connect project bridge: %w", err)
	}
	b.uses++
	activeNet[container] = ns
	return fmt.Sprintf("/proc/%d/fd/%d", os.Getpid(), ns.fd), func() {
		projectMu.Lock()
		defer projectMu.Unlock()
		delete(activeNet, container)
		ns.close()
		b.uses--
		releaseBridge()
	}, nil
}

func forwardSharedPort(conn *os.File, container string, port uint16) {
	projectMu.Lock()
	network := activeNet[container]
	if network == nil {
		projectMu.Unlock()
		return
	}
	fd, err := unix.FcntlInt(uintptr(network.fd), unix.F_DUPFD_CLOEXEC, 0)
	projectMu.Unlock()
	if err != nil {
		return
	}
	ns := os.NewFile(uintptr(fd), "container-network")
	defer ns.Close()
	cmd := exec.Command("/bin/busybox", "nsenter", "--net=/proc/self/fd/3", "/codeyard-agent", "relay", strconv.Itoa(int(port)))
	cmd.ExtraFiles = []*os.File{ns}
	cmd.Stdin, cmd.Stdout = conn, conn
	if _, err := conn.Write([]byte{1}); err != nil {
		return
	}
	_ = cmd.Run()
}
