package main

import (
	"fmt"
	"net"
	"os"

	"github.com/google/nftables"
	"github.com/google/nftables/expr"
	"github.com/vishvananda/netlink"
	"github.com/vishvananda/netns"
)

var guestRouterReady bool

func natRules(fd int, outbound string, isolate bool) error {
	conn, err := nftables.New(nftables.WithNetNSFd(fd))
	if err != nil {
		return err
	}
	table := conn.AddTable(&nftables.Table{Name: "codeyard", Family: nftables.TableFamilyIPv4})
	nat := conn.AddChain(&nftables.Chain{Name: "postrouting", Table: table, Type: nftables.ChainTypeNAT, Hooknum: nftables.ChainHookPostrouting, Priority: nftables.ChainPriorityNATSource})
	match := func(key expr.MetaKey) []expr.Any {
		var name [16]byte
		copy(name[:], outbound)
		return []expr.Any{&expr.Meta{Key: key, Register: 1}, &expr.Cmp{Op: expr.CmpOpEq, Register: 1, Data: name[:]}}
	}
	conn.AddRule(&nftables.Rule{Table: table, Chain: nat, Exprs: append(match(expr.MetaKeyOIFNAME), &expr.Masq{})})
	if isolate {
		drop := nftables.ChainPolicyDrop
		fwd := conn.AddChain(&nftables.Chain{Name: "forward", Table: table, Type: nftables.ChainTypeFilter, Hooknum: nftables.ChainHookForward, Priority: nftables.ChainPriorityFilter, Policy: &drop})
		// Only the external NIC routes traffic. Project-to-project forwarding is dropped.
		for _, key := range []expr.MetaKey{expr.MetaKeyOIFNAME, expr.MetaKeyIIFNAME} {
			conn.AddRule(&nftables.Rule{Table: table, Chain: fwd, Exprs: append(match(key), &expr.Verdict{Kind: expr.VerdictAccept})})
		}
	}
	return conn.Flush()
}

func connectUplink(b *projectBridge, gateway net.IP, prefix int, isolatePeers bool) error {
	if !guestRouterReady {
		host, err := netns.Get()
		if err != nil {
			return err
		}
		defer host.Close()
		if err := natRules(int(host), "eth0", true); err != nil {
			return err
		}
		if err := os.WriteFile("/proc/sys/net/ipv4/ip_forward", []byte("1"), 0600); err != nil {
			return err
		}
		guestRouterReady = true
	}
	used := map[int]bool{}
	for _, other := range bridges {
		used[other.uplink] = true
	}
	slot := 1
	for used[slot] {
		slot++
	}
	if slot > 254 {
		return fmt.Errorf("too many active project networks")
	}
	b.uplink = slot
	link := &netlink.Veth{LinkAttrs: netlink.LinkAttrs{Name: fmt.Sprintf("cy%d", slot)}, PeerName: "uplink", PeerNamespace: netlink.NsFd(int(b.ns.fd))}
	if err := netlink.LinkAdd(link); err != nil {
		return err
	}
	addr := func(n byte) *netlink.Addr {
		return &netlink.Addr{IPNet: &net.IPNet{IP: net.IPv4(10, 239, byte(slot), n), Mask: net.CIDRMask(30, 32)}}
	}
	if err := netlink.AddrAdd(link, addr(1)); err != nil {
		return err
	}
	if err := netlink.LinkSetUp(link); err != nil {
		return err
	}
	h := b.ns.handle
	up, err := h.LinkByName("uplink")
	if err != nil {
		return err
	}
	if err := h.AddrAdd(up, addr(2)); err != nil {
		return err
	}
	if err := h.LinkSetUp(up); err != nil {
		return err
	}
	if err := h.RouteAdd(&netlink.Route{LinkIndex: up.Attrs().Index, Gw: addr(1).IP}); err != nil {
		return err
	}
	if err := h.AddrAdd(b.bridge, &netlink.Addr{IPNet: &net.IPNet{IP: gateway, Mask: net.CIDRMask(prefix, 32)}}); err != nil {
		return err
	}
	return natRules(int(b.ns.fd), "uplink", isolatePeers)
}
