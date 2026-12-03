package main

import (
	"codeyard/runtime/shared"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"runtime"
	"slices"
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
	ports  []guestPort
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
		if err == nil {
			forwarding := "0"
			if role == "router" {
				forwarding = "1"
			}
			err = os.WriteFile("/proc/sys/net/ipv4/ip_forward", []byte(forwarding), 0600)
		}
		if err == nil && role == "container" {
			// Allow GID 0 to send ICMP echo datagrams without a raw socket.
			err = os.WriteFile("/proc/sys/net/ipv4/ping_group_range", []byte("0 0"), 0600)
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

type guestPort struct {
	network string
	index   int
	gateway net.IP
	link    netlink.Link
	release func()
}

var activeNet = map[string]*networkNS{}

// The VLAN terminates inside the project's router namespace. Its Ethernet
// frames share br0 with the container veths, independently of the NAT uplink.
func (b *projectBridge) attachTrunk(tag uint16, mtu int) error {
	parent, err := netlink.LinkByName("eth1")
	if err != nil {
		return err
	}
	if err = netlink.LinkSetUp(parent); err != nil {
		return err
	}
	vlan := &netlink.Vlan{LinkAttrs: netlink.LinkAttrs{MTU: mtu, Name: "external", ParentIndex: parent.Attrs().Index, Namespace: netlink.NsFd(b.ns.fd)}, VlanId: int(tag)}
	if err = netlink.LinkAdd(vlan); err != nil {
		return err
	}
	link, err := b.ns.handle.LinkByName("external")
	if err != nil {
		return err
	}
	if err = b.ns.handle.LinkSetMaster(link, b.bridge); err != nil {
		return err
	}
	return b.ns.handle.LinkSetUp(link)
}

// Host-mode applications share one namespace, separate from the guest agent
// and project trunks. The final participant releases its private NAT interface.
var hostNetworkNS *networkNS
var hostParticipants int
var hostLoopbackContext context.Context
var cancelHostLoopback context.CancelFunc

func attachNetwork(container, peer string, host bool, primary shared.Attachment, extra []shared.Attachment) (string, func(), error) {
	projectMu.Lock()
	defer projectMu.Unlock()
	if host {
		if peer != "" && (hostNetworkNS == nil || activeNet[peer] != hostNetworkNS) {
			return "", nil, fmt.Errorf("host network peer has stopped")
		}
		if hostNetworkNS == nil {
			ns, err := newNetworkNS("container")
			if err != nil {
				return "", nil, err
			}
			// Within the reserved uplink range, outside the router slot pool.
			err = ns.attachInterface(shared.Attachment{Network: "host", Address: "10.239.255.250", Gateway: "10.239.255.249", Prefix: 30})
			if err != nil {
				ns.close()
				return "", nil, err
			}
			hostNetworkNS = ns
			hostLoopbackContext, cancelHostLoopback = context.WithCancel(context.Background())
		}
		hostParticipants++
		activeNet[container] = hostNetworkNS
		return fmt.Sprintf("/proc/%d/fd/%d", os.Getpid(), hostNetworkNS.fd), func() {
			projectMu.Lock()
			defer projectMu.Unlock()
			delete(activeNet, container)
			hostParticipants--
			if hostParticipants == 0 {
				cancelHostLoopback()
				for _, p := range hostNetworkNS.ports {
					_ = hostNetworkNS.handle.LinkDel(p.link)
					p.release()
				}
				hostNetworkNS.close()
				hostNetworkNS = nil
			}
		}, nil
	}
	if peer != "" {
		target := activeNet[peer]
		if target == nil {
			return "", nil, fmt.Errorf("network namespace container has stopped")
		}
		fd, err := unix.FcntlInt(uintptr(target.fd), unix.F_DUPFD_CLOEXEC, 0)
		if err != nil {
			return "", nil, err
		}
		ns := &networkNS{fd: netns.NsHandle(fd)}
		activeNet[container] = ns
		return fmt.Sprintf("/proc/%d/fd/%d", os.Getpid(), fd), func() {
			projectMu.Lock()
			defer projectMu.Unlock()
			delete(activeNet, container)
			ns.close()
		}, nil
	}
	ns, err := newNetworkNS("container")
	if err != nil {
		return "", nil, err
	}
	cleanup := func() {
		// A sidecar may still hold this namespace after its owner exits.
		// Withdraw interfaces before the engine can reassign their addresses.
		for _, port := range ns.ports {
			_ = ns.handle.LinkDel(port.link)
			port.release()
		}
		ns.close()
	}
	if primary.Network != "" {
		for _, ep := range append([]shared.Attachment{primary}, extra...) {
			if err := ns.attachInterface(ep); err != nil {
				cleanup()
				return "", nil, err
			}
		}
	}
	activeNet[container] = ns
	release := func() {
		projectMu.Lock()
		defer projectMu.Unlock()
		delete(activeNet, container)
		cleanup()
	}
	return fmt.Sprintf("/proc/%d/fd/%d", os.Getpid(), ns.fd), release, nil
}

// The first external attachment owns the default route.
func defaultPort(ports []guestPort) int {
	return slices.IndexFunc(ports, func(p guestPort) bool { return p.gateway != nil })
}

func changeNetwork(id string, op *shared.Control) error {
	projectMu.Lock()
	defer projectMu.Unlock()
	ns := activeNet[id]
	if ns == nil || ns == hostNetworkNS || ns.handle == nil || op.Attachment == nil {
		return fmt.Errorf("no active project namespace or attachment")
	}
	for i, port := range ns.ports {
		if port.network != op.Attachment.Network {
			continue
		}
		if op.Action == "connect" {
			return fmt.Errorf("network already connected")
		}
		nextDefault := defaultPort(ns.ports[i+1:])
		switchDefault := i == defaultPort(ns.ports) && nextDefault >= 0
		if switchDefault {
			next := ns.ports[i+1+nextDefault]
			if err := ns.handle.RouteReplace(&netlink.Route{LinkIndex: next.link.Attrs().Index, Gw: next.gateway}); err != nil {
				return err
			}
		}
		if err := ns.handle.LinkDel(port.link); err != nil {
			if switchDefault {
				return errors.Join(err, ns.handle.RouteReplace(&netlink.Route{LinkIndex: port.link.Attrs().Index, Gw: port.gateway}))
			}
			return err
		}
		port.release()
		ns.ports = append(ns.ports[:i], ns.ports[i+1:]...)
		return nil
	}
	if op.Action == "disconnect" {
		return fmt.Errorf("network is not connected")
	}
	return ns.attachInterface(*op.Attachment)
}

func projectIPv6(cidr string) (*netlink.Addr, error) {
	addr, err := netlink.ParseAddr(cidr)
	if err != nil {
		return nil, err
	}
	if addr.IP.To4() != nil {
		return nil, fmt.Errorf("expected IPv6 project address")
	}
	// IPAM assigns each address exclusively before the interface joins the link.
	addr.Flags = unix.IFA_F_NODAD
	return addr, nil
}
func (ns *networkNS) attachInterface(ep shared.Attachment) error {
	id, addr := ep.Network, ep.Address
	prefix := ep.Prefix
	if prefix == 0 {
		prefix = 24
	}
	ip := net.ParseIP(addr).To4()
	if ip == nil {
		return fmt.Errorf("invalid project IP: %s", addr)
	}
	mac, macErr := shared.EndpointMAC(ip, ep.MacAddress)
	if macErr != nil {
		return macErr
	}
	gateway := net.IPv4(ip[0], ip[1], ip[2], 1)
	if ep.Gateway != "" {
		gateway = net.ParseIP(ep.Gateway).To4()
		if gateway == nil {
			return fmt.Errorf("invalid gateway")
		}
	}
	b := bridges[id]
	if b == nil {
		ns, err := newNetworkNS("router")
		if err != nil {
			return err
		}
		link := &netlink.Bridge{LinkAttrs: netlink.LinkAttrs{MTU: ep.MTU, Name: "br0"}}
		if err = ns.handle.LinkAdd(link); err == nil {
			err = ns.handle.LinkSetUp(link)
		}
		if err != nil {
			ns.close()
			return err
		}
		b = &projectBridge{ns: ns, bridge: link}
		if !ep.Internal {
			err = connectUplink(b, gateway, prefix, ep.IsolatePeers)
		} else if !ep.OmitBridgeIPv4 {
			err = ns.handle.AddrAdd(b.bridge, &netlink.Addr{IPNet: &net.IPNet{IP: gateway, Mask: net.CIDRMask(prefix, 32)}})
		}
		if err != nil {
			ns.close()
			return fmt.Errorf("project uplink: %w", err)
		}
		if ep.Tag != 0 {
			if err := b.attachTrunk(ep.Tag, ep.MTU); err != nil {
				ns.close()
				return fmt.Errorf("attach project VLAN: %w", err)
			}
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
	index := 0
	for slices.ContainsFunc(ns.ports, func(p guestPort) bool { return p.index == index }) {
		index++
	}
	iface := fmt.Sprintf("eth%d", index)
	var token [5]byte
	_, err := rand.Read(token[:])
	linkName := "v" + hex.EncodeToString(token[:])
	link := &netlink.Veth{LinkAttrs: netlink.LinkAttrs{MTU: ep.MTU, Name: linkName}, PeerMTU: uint32(ep.MTU), PeerName: iface, PeerNamespace: netlink.NsFd(int(ns.fd))}
	if err == nil {
		err = b.ns.handle.LinkAdd(link)
	}
	created := err == nil
	if err == nil {
		err = b.ns.handle.LinkSetMaster(link, b.bridge)
	}
	if err == nil && ep.IsolatePeers {
		err = b.ns.handle.LinkSetIsolated(link, true)
	}
	if err == nil {
		err = b.ns.handle.LinkSetUp(link)
	}
	var eth netlink.Link
	if err == nil {
		eth, err = ns.handle.LinkByName(iface)
		if err == nil {
			err = ns.handle.LinkSetHardwareAddr(eth, mac)
		}
		if err == nil {
			err = ns.handle.AddrAdd(eth, &netlink.Addr{IPNet: &net.IPNet{IP: ip, Mask: net.CIDRMask(prefix, 32)}})
		}
		if err == nil {
			err = ns.handle.LinkSetUp(eth)
		}
		if err == nil && ep.IPv6CIDR != "" {
			var addr *netlink.Addr
			addr, err = projectIPv6(ep.IPv6CIDR)
			if err == nil {
				err = ns.handle.AddrAdd(eth, addr)
			}
		}
		if err == nil && !ep.Internal && defaultPort(ns.ports) < 0 {
			err = ns.handle.RouteAdd(&netlink.Route{LinkIndex: eth.Attrs().Index, Gw: gateway})
		}
	}
	if err != nil {
		if created {
			err = errors.Join(err, b.ns.handle.LinkDel(link))
		}
		releaseBridge()
		return fmt.Errorf("connect project bridge: %w", err)
	}
	if ep.Internal {
		gateway = nil
	}
	b.uses++
	ns.ports = append(ns.ports, guestPort{id, index, gateway, eth, func() {
		b.uses--
		releaseBridge()
	}})
	return nil
}

func forwardSharedPort(conn *os.File, req shared.Request) {
	projectMu.Lock()
	network := activeNet[req.ID]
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
	protocol := "tcp4"
	if req.UDP {
		protocol = "udp4"
	}
	if req.ForwardIPv6 {
		protocol = protocol[:3] + "6"
	}
	scope := "loopback"
	if req.ForwardWildcard {
		scope = "interface"
	}
	cmd := exec.Command("/bin/busybox", "nsenter", "--net=/proc/self/fd/3", "/codeyard-agent", "network-relay", protocol, scope, strconv.Itoa(int(req.Forward)))
	cmd.ExtraFiles = []*os.File{ns}
	cmd.Stdin, cmd.Stdout = conn, conn
	if _, err := conn.Write([]byte{1}); err != nil {
		return
	}
	_ = cmd.Run()
}
