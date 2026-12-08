package main

import (
	"net"
	"sync"

	"github.com/vishvananda/netlink"
	"github.com/vishvananda/netns"
	"golang.org/x/sys/unix"
)

// Route the reserved destination through lo with a loopback source so the
// output NAT rule can redirect mapped ports to ::1. Assigning the address
// itself would also deliver unmapped ports to wildcard workload listeners.
// The TCP and UDP helpers share this route within one workload namespace.
type bridgeRouteKey struct {
	namespace uint64
	address   string
}

type bridgeRoute struct {
	users  int
	remove func()
}

var bridgeRoutees = make(map[bridgeRouteKey]*bridgeRoute)
var bridgeRouteMu sync.Mutex

func acquireBridgeRoute(ns netns.NsHandle, address string) (func(), error) {
	var st unix.Stat_t
	if err := unix.Fstat(int(ns), &st); err != nil {
		return nil, err
	}
	key := bridgeRouteKey{st.Ino, address}
	bridgeRouteMu.Lock()
	defer bridgeRouteMu.Unlock()
	entry := bridgeRoutees[key]
	if entry == nil {
		handle, err := netlink.NewHandleAt(ns, unix.NETLINK_ROUTE)
		if err != nil {
			return nil, err
		}
		lo, err := handle.LinkByName("lo")
		if err != nil {
			handle.Close()
			return nil, err
		}
		route := &netlink.Route{LinkIndex: lo.Attrs().Index, Dst: &net.IPNet{IP: net.ParseIP(address), Mask: net.CIDRMask(128, 128)}, Src: net.IPv6loopback}
		if err := handle.RouteAdd(route); err != nil {
			handle.Close()
			return nil, err
		}
		entry = &bridgeRoute{remove: func() {
			_ = handle.RouteDel(route)
			handle.Close()
		}}
		bridgeRoutees[key] = entry
	}
	entry.users++
	return func() {
		bridgeRouteMu.Lock()
		defer bridgeRouteMu.Unlock()
		entry.users--
		if entry.users == 0 {
			entry.remove()
			delete(bridgeRoutees, key)
		}
	}, nil
}
