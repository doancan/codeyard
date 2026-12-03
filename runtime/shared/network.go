package shared

import "net"

// ProjectMAC assigns a locally administered MAC to an IPv4 project interface.
func ProjectMAC(ip net.IP) net.HardwareAddr {
	v4 := ip.To4()
	if v4 == nil {
		return nil
	}
	return net.HardwareAddr{0x02, 0xcd, v4[0], v4[1], v4[2], v4[3]}
}
