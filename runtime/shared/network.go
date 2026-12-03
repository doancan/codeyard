package shared

import (
	"bytes"
	"fmt"
	"net"
)

// ProjectMAC assigns a locally administered MAC to an IPv4 project interface.
func ProjectMAC(ip net.IP) net.HardwareAddr {
	v4 := ip.To4()
	if v4 == nil {
		return nil
	}
	return net.HardwareAddr{0x02, 0xcd, v4[0], v4[1], v4[2], v4[3]}
}

// EndpointMAC returns the requested Ethernet address, or the stable IPv4-based default.
func EndpointMAC(ip net.IP, requested string) (net.HardwareAddr, error) {
	if requested == "" {
		return ProjectMAC(ip), nil
	}
	mac, err := net.ParseMAC(requested)
	if err != nil || len(mac) != 6 || mac[0]&1 != 0 || bytes.Equal(mac, make([]byte, 6)) {
		return nil, fmt.Errorf("invalid unicast Ethernet address %q", requested)
	}
	return mac, nil
}
