package shared

import (
	"fmt"
	"net/netip"
	"strings"
)

// SplitExtraHost accepts Docker's name:address and name=address spellings.
func SplitExtraHost(value string) (string, string, error) {
	sep := strings.IndexAny(value, ":=")
	if sep <= 0 {
		return "", "", fmt.Errorf("expected hostname:address in %q", value)
	}
	name, address := value[:sep], value[sep+1:]
	for _, r := range name {
		if r < 33 || r > 126 || r == '#' {
			return "", "", fmt.Errorf("invalid extra host name %q", name)
		}
	}
	if address == "host-gateway" {
		return name, address, nil
	}
	if strings.HasPrefix(address, "[") && strings.HasSuffix(address, "]") {
		address = address[1 : len(address)-1]
	}
	ip, err := netip.ParseAddr(address)
	if err != nil || ip.Zone() != "" {
		return "", "", fmt.Errorf("invalid extra host address %q", address)
	}
	return name, ip.String(), nil
}

func ExtraHostRows(entries []string, gateway string) (string, error) {
	var out strings.Builder
	for _, entry := range entries {
		name, address, err := SplitExtraHost(entry)
		if err != nil {
			return "", err
		}
		if address == "host-gateway" {
			if gateway == "" {
				return "", fmt.Errorf("no host gateway available for %s", name)
			}
			address = gateway
		}
		fmt.Fprintf(&out, "%s %s\n", address, name)
	}
	return out.String(), nil
}
