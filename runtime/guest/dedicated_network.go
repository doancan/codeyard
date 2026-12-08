package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"slices"

	"codeyard/runtime/shared"
	"github.com/vishvananda/netlink"
	"github.com/vishvananda/netns"
	"golang.org/x/sys/unix"
)

func setupDedicatedNetworks() error {
	data, err := os.ReadFile("/codeyard-project-ports")
	if err != nil {
		return err
	}
	var ports []shared.Attachment
	if err = json.Unmarshal(data, &ports); err != nil {
		return err
	}
	// The detached boot path parks the NAT interface before the hosts watcher starts.
	if gw := hostGateway(); gw != "" {
		if err = os.WriteFile("/codeyard-project-gateway", []byte(gw), 0600); err != nil {
			return err
		}
	}
	parent, err := netlink.LinkByName("eth1")
	if err != nil {
		return err
	}
	if err = netlink.LinkSetName(parent, "cytrunk"); err != nil {
		return err
	}
	if err = netlink.LinkSetUp(parent); err != nil {
		return err
	}
	for _, port := range ports {
		if err = addDedicatedPort(port); err != nil {
			return err
		}
	}
	nat := defaultNAT() || slices.ContainsFunc(ports, func(p shared.Attachment) bool { return !p.Internal })
	_, err = configureDedicatedLinks(len(ports) > 0 || defaultNAT(), nat)
	return err
}

func addDedicatedPort(ep shared.Attachment) error {
	ip := net.ParseIP(ep.Address).To4()
	if ip == nil || ep.Prefix < 1 || ep.Prefix > 30 || ep.Tag < 1 || ep.Tag > 4094 {
		return fmt.Errorf("invalid project attachment")
	}
	parent, err := netlink.LinkByName("cytrunk")
	if err != nil {
		return err
	}
	mac, err := shared.EndpointMAC(ip, ep.MacAddress)
	if err != nil {
		return err
	}
	link := &netlink.Vlan{LinkAttrs: netlink.LinkAttrs{MTU: ep.MTU, Name: fmt.Sprintf("eth%d", ep.Tag), ParentIndex: parent.Attrs().Index, HardwareAddr: mac}, VlanId: int(ep.Tag)}
	if err = netlink.LinkAdd(link); err != nil {
		return err
	}
	if err = netlink.AddrAdd(link, &netlink.Addr{IPNet: &net.IPNet{IP: ip, Mask: net.CIDRMask(ep.Prefix, 32)}}); err == nil {
		err = netlink.LinkSetUp(link)
	}
	if err == nil && ep.IPv6CIDR != "" {
		var addr *netlink.Addr
		addr, err = projectIPv6(ep.IPv6CIDR)
		if err == nil {
			err = netlink.AddrAdd(link, addr)
		}
	}
	if err != nil {
		return errors.Join(err, netlink.LinkDel(link))
	}
	return nil
}

// Keep disconnected devices outside the workload's network namespace. Their
// backing descriptors stay open so a later connect does not restart the VM.
const parkedLinks = "/codeyard-parked-netns"

func parkedNamespace() (netns.NsHandle, error) {
	fd, err := netns.GetFromPath(parkedLinks)
	if err == nil || !os.IsNotExist(err) {
		return fd, err
	}
	ns, err := newNetworkNS("parked")
	if err != nil {
		return -1, err
	}
	defer ns.close()
	f, err := os.OpenFile(parkedLinks, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return -1, err
	}
	f.Close()
	if err = unix.Mount(fmt.Sprintf("/proc/self/fd/%d", ns.fd), parkedLinks, "", unix.MS_BIND, ""); err != nil {
		os.Remove(parkedLinks)
		return -1, err
	}
	return netns.GetFromPath(parkedLinks)
}

// Park unused physical devices while preserving the project trunk whenever
// the workload still has a VLAN. Restoring NAT also renews its DHCP lease.
func setDedicatedLink(name string, visible bool) (bool, error) {
	_, err := netlink.LinkByName(name)
	if err != nil && !errors.As(err, new(netlink.LinkNotFoundError)) {
		return false, err
	}
	if visible == (err == nil) {
		return false, nil
	}
	current, err := netns.Get()
	if err != nil {
		return false, err
	}
	defer current.Close()
	parked, err := parkedNamespace()
	if err != nil {
		return false, err
	}
	defer parked.Close()
	from, to := current, parked
	if visible {
		from, to = parked, current
	}
	source, err := netlink.NewHandleAt(from, unix.NETLINK_ROUTE)
	if err != nil {
		return false, err
	}
	defer source.Close()
	link, err := source.LinkByName(name)
	if err != nil {
		return false, err
	}
	if err = source.LinkSetNsFd(link, int(to)); err != nil {
		return false, err
	}
	if !visible {
		return true, nil
	}
	restored, err := netlink.LinkByName(name)
	if err == nil {
		err = netlink.LinkSetUp(restored)
	}
	if err == nil && name == "eth0" {
		err = exec.Command("/bin/busybox", "udhcpc", "-q", "-n", "-t", "2", "-T", "1", "-i", name, "-s", "/codeyard-dhcp").Run()
	}
	if err != nil {
		_, rollback := setDedicatedLink(name, false)
		return false, errors.Join(err, rollback)
	}
	return true, nil
}

func configureDedicatedLinks(trunk, nat bool) (func() error, error) {
	movedTrunk, err := setDedicatedLink("cytrunk", trunk)
	if err != nil {
		return nil, err
	}
	movedNAT, err := setDedicatedLink("eth0", nat)
	undo := func() error {
		var a, b error
		if movedNAT {
			_, a = setDedicatedLink("eth0", !nat)
		}
		if movedTrunk {
			_, b = setDedicatedLink("cytrunk", !trunk)
		}
		return errors.Join(a, b)
	}
	if err != nil {
		return nil, errors.Join(err, undo())
	}
	return undo, nil
}

func changeDedicatedPort(op *shared.Control) error {
	if op.Attachment == nil || op.Attachment.Tag == 0 {
		return fmt.Errorf("missing project interface")
	}
	if op.Action == "connect" {
		undo, err := configureDedicatedLinks(true, !op.NoEgress)
		if err != nil {
			return err
		}
		if err = addDedicatedPort(*op.Attachment); err != nil {
			return errors.Join(err, undo())
		}
		return nil
	}
	link, err := netlink.LinkByName(fmt.Sprintf("eth%d", op.Attachment.Tag))
	if err != nil {
		return err
	}
	if err = netlink.LinkDel(link); err != nil {
		return err
	}
	if _, err = configureDedicatedLinks(!op.Last, !op.Last && !op.NoEgress); err != nil {
		return errors.Join(err, addDedicatedPort(*op.Attachment))
	}
	return nil
}
