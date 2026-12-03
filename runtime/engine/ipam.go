package main

import (
	"encoding/binary"
	"fmt"
	"net/netip"
)

type poolConfig struct {
	Subnet     string
	Gateway    string            `json:",omitempty"`
	IPRange    string            `json:",omitempty"`
	AuxAddress map[string]string `json:"AuxiliaryAddresses,omitempty"`
}
type networkIPAM struct {
	Driver string
	Config []poolConfig
}

func (n *projectNetwork) pool() (netip.Prefix, netip.Addr) {
	// Older inventories persisted only the third octet of a 172.29.x.0/24.
	if len(n.IPAM.Config) == 0 {
		prefix := netip.PrefixFrom(netip.AddrFrom4([4]byte{172, 29, byte(n.Subnet), 0}), 24)
		return prefix, prefix.Addr().Next()
	}
	return netip.MustParsePrefix(n.IPAM.Config[0].Subnet), netip.MustParseAddr(n.IPAM.Config[0].Gateway)
}
func broadcast(p netip.Prefix) netip.Addr {
	b := p.Masked().Addr().As4()
	binary.BigEndian.PutUint32(b[:], binary.BigEndian.Uint32(b[:])|(^uint32(0)>>p.Bits()))
	return netip.AddrFrom4(b)
}
func (n *projectNetwork) ipv6Pool() netip.Prefix {
	if len(n.IPAM.Config) < 2 {
		return netip.Prefix{}
	}
	return netip.MustParsePrefix(n.IPAM.Config[1].Subnet)
}

func (n *projectNetwork) configurePool(config []poolConfig) error {
	var v4, v6 poolConfig
	for _, cfg := range config {
		p, err := netip.ParsePrefix(cfg.Subnet)
		if err != nil || p != p.Masked() || p.Bits() < 1 {
			return fmt.Errorf("invalid subnet")
		}
		if cfg.IPRange != "" {
			r, err := netip.ParsePrefix(cfg.IPRange)
			if err != nil || r != r.Masked() || r.Bits() < p.Bits() || !p.Contains(r.Addr()) {
				return fmt.Errorf("invalid address range %q for %s", cfg.IPRange, p)
			}
			cfg.IPRange = r.String()
		}
		if p.Addr().Is6() {
			if !n.EnableIPv6 || v6.Subnet != "" || p.Bits() > 127 || !p.Addr().IsGlobalUnicast() || p.Addr().Is4In6() {
				return fmt.Errorf("invalid IPv6 project subnet")
			}
			if cfg.Gateway != "" {
				return fmt.Errorf("IPv6 project bridges support on-link traffic only")
			}
			v6 = cfg
		} else {
			if v4.Subnet != "" || p.Bits() > 30 {
				return fmt.Errorf("invalid IPv4 subnet")
			}
			if p.Overlaps(netip.MustParsePrefix("10.239.0.0/16")) {
				return fmt.Errorf("subnet overlaps the runtime uplink")
			}
			g := p.Addr().Next()
			if cfg.Gateway != "" {
				g, err = netip.ParseAddr(cfg.Gateway)
				if err != nil || !p.Contains(g) || g == p.Addr() || g == broadcast(p) {
					return fmt.Errorf("invalid gateway")
				}
			}
			cfg.Gateway = g.String()
			v4 = cfg
		}
		reserved := cfg.reservations(p)
		for name, value := range cfg.AuxAddress {
			ip, err := netip.ParseAddr(value)
			if err != nil || !p.Contains(ip) || reserved[ip.String()] {
				return fmt.Errorf("invalid or reserved auxiliary address %q for %s", value, p)
			}
			cfg.AuxAddress[name] = ip.String()
			reserved[ip.String()] = true
		}
	}
	if v4.Subnet == "" {
		p := netip.PrefixFrom(netip.AddrFrom4([4]byte{172, 29, byte(n.Subnet), 0}), 24)
		v4 = poolConfig{Subnet: p.String(), Gateway: p.Addr().Next().String()}
	}
	n.IPAM = networkIPAM{"default", []poolConfig{v4}}
	if n.EnableIPv6 {
		if v6.Subnet == "" {
			v6.Subnet = fmt.Sprintf("fd29:6379:%x::/64", n.Subnet)
		}
		n.IPAM.Config = append(n.IPAM.Config, v6)
	}
	return nil
}

// Reserve the parent's network, broadcast and gateway addresses. A subrange
// changes automatic allocation only. Its boundaries can be ordinary host IPs.
func (cfg poolConfig) reservations(p netip.Prefix) map[string]bool {
	reserved := map[string]bool{p.Addr().String(): true}
	if p.Addr().Is4() {
		reserved[broadcast(p).String()] = true
		reserved[cfg.Gateway] = true
	}
	return reserved
}

func (cfg poolConfig) allocate(requested string, used map[string]bool) (string, error) {
	subnet := netip.MustParsePrefix(cfg.Subnet)
	for ip := range cfg.reservations(subnet) {
		used[ip] = true
	}
	for _, ip := range cfg.AuxAddress {
		used[ip] = true
	}
	if requested != "" {
		ip, err := netip.ParseAddr(requested)
		if err != nil || !subnet.Contains(ip) || used[ip.String()] {
			return "", fmt.Errorf("requested address %s is unavailable in %s", requested, subnet)
		}
		return ip.String(), nil
	}
	pool := subnet
	if cfg.IPRange != "" {
		pool = netip.MustParsePrefix(cfg.IPRange)
	}
	for ip := pool.Addr(); pool.Contains(ip); ip = ip.Next() {
		if !used[ip.String()] {
			return ip.String(), nil
		}
	}
	return "", fmt.Errorf("address pool %s is full", pool)
}

func (n *projectNetwork) overlaps(other *projectNetwork) bool {
	a, _ := n.pool()
	b, _ := other.pool()
	return a.Overlaps(b) || n.ipv6Pool().Overlaps(other.ipv6Pool())
}
