package main

import (
	"fmt"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"strings"
)

// Check the entire prefix. A private first address alone does not make the
// enclosing supernet private (for example 192.168.0.0/12).
var privateRegistryRanges = []netip.Prefix{
	netip.MustParsePrefix("10.0.0.0/8"), netip.MustParsePrefix("172.16.0.0/12"),
	netip.MustParsePrefix("192.168.0.0/16"), netip.MustParsePrefix("fc00::/7"),
}

func registryNetwork(entry string) (netip.Prefix, error) {
	p, err := netip.ParsePrefix(entry)
	if err != nil {
		return p, fmt.Errorf("invalid registry network %q", entry)
	}
	p = p.Masked()
	if p.Addr().Is4In6() {
		return netip.Prefix{}, fmt.Errorf("use an IPv4 prefix for %q", entry)
	}
	if p.Addr().Is4() && p.Bits() >= 16 || p.Addr().Is6() && p.Bits() >= 48 {
		return p, nil
	}
	for _, block := range privateRegistryRanges {
		if p.Bits() >= block.Bits() && block.Contains(p.Addr()) {
			return p, nil
		}
	}
	return netip.Prefix{}, fmt.Errorf("registry network %q must be private or at least /16 (IPv4) or /48 (IPv6)", entry)
}

func registryAddress(host string) netip.Addr {
	u := url.URL{Host: host}
	ip, _ := netip.ParseAddr(u.Hostname())
	return ip.Unmap()
}

// BuildKit needs concrete registry authorities. Remember the IP and port of
// successful pulls, and recheck the current policy before every build.
func rememberRegistryOrigin(root string, origin registryOriginTransport) error {
	if !registryAddress(origin.host).IsValid() {
		return nil
	}
	dir := filepath.Join(root, "registry-origins")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	return atomicJSON(filepath.Join(dir, origin.host), origin.scheme)
}

func (cfg registrySettings) buildkitOrigins(root string) (map[string]string, error) {
	hosts := map[string]string{}
	hasNetwork := false
	for _, entry := range cfg.Insecure {
		if strings.Contains(entry, "/") {
			hasNetwork = true
			break
		}
	}
	if !hasNetwork {
		return hosts, nil
	}
	dir := filepath.Join(root, "registry-origins")
	entries, err := os.ReadDir(dir)
	if os.IsNotExist(err) {
		return hosts, nil
	}
	if err != nil {
		return nil, err
	}
	for _, entry := range entries {
		host := entry.Name()
		if !entry.Type().IsRegular() || !registryAddress(host).IsValid() || !cfg.allowsPrivate(host) {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, host))
		if err != nil {
			return nil, err
		}
		switch string(data) {
		case `"https"`:
			hosts[host] = "https"
		case `"http"`:
			hosts[host] = "http"
		default:
			return nil, fmt.Errorf("invalid saved registry scheme for %s", host)
		}
	}
	return hosts, nil
}
