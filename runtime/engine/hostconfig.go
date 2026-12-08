package main

import (
	"codeyard/runtime/shared"
	"encoding/json"
	"fmt"
	"net/netip"
	"strings"
)

const defaultShmSize = 64 << 20

// Docker clients send long zero-valued configurations. Reject any requested
// non-default host feature that this engine cannot enforce.
func (h *hostConfig) UnmarshalJSON(data []byte) error {
	type fields hostConfig
	var known fields
	if err := json.Unmarshal(data, &known); err != nil {
		return err
	}
	var options map[string]any
	if err := json.Unmarshal(data, &options); err != nil {
		return err
	}
	for key, v := range options {
		switch key {
		case "ConsoleSize", "Tmpfs", "PublishAllPorts", "PortBindings", "Binds", "Mounts", "AutoRemove", "Privileged", "ReadonlyRootfs", "NetworkMode", "PidMode", "IpcMode", "CapAdd", "CapDrop", "Devices", "SecurityOpt":
			continue
		case "CpuShares":
			if err := validateCPUShares(known.CPUShares); err != nil {
				return err
			}
			continue
		case "NanoCpus":
			if err := validateNanoCPUs(known.NanoCPUs); err != nil {
				return err
			}
			continue
		case "Memory":
			if known.Memory < 0 || known.Memory > 0 && known.Memory < 6<<20 {
				return fmt.Errorf("memory limit must be zero or at least 6 MiB")
			}
			continue
		case "MemorySwappiness":
			if v == float64(-1) {
				continue
			}
		case "ShmSize":
			if known.ShmSize < 0 {
				return fmt.Errorf("shared memory size must be nonnegative")
			}
			continue
		case "VolumesFrom", "Links", "ExtraHosts", "RestartPolicy", "Init", "PidsLimit", "Dns", "DnsOptions", "DnsSearch":
			continue
		}
		if specified(v) {
			return fmt.Errorf("unsupported host configuration: %s", key)
		}
	}
	for _, entry := range known.ExtraHosts {
		if err := validateExtraHost(entry); err != nil {
			return err
		}
	}
	for _, server := range known.DNS {
		if _, err := netip.ParseAddr(server); err != nil || strings.Contains(server, "%") {
			return fmt.Errorf("invalid DNS server %q", server)
		}
	}
	for _, domain := range known.DNSSearch {
		if domain == "." {
			continue
		}
		if len(strings.TrimSuffix(domain, ".")) > 253 {
			return fmt.Errorf("DNS search domain is too long")
		}
		for _, label := range strings.Split(strings.TrimSuffix(domain, "."), ".") {
			if !validDNSLabel(label) {
				return fmt.Errorf("invalid DNS search domain %q", domain)
			}
		}
	}
	for _, option := range known.DNSOptions {
		if option == "" || strings.IndexFunc(option, func(r rune) bool { return r < 33 || r > 126 || r == '#' || r == ';' }) >= 0 {
			return fmt.Errorf("invalid DNS option %q", option)
		}
	}
	*h = hostConfig(known)
	return nil
}

// Application guests have one virtual CPU and Linux requires at least 1 ms
// of quota in the 100 ms scheduling period.
func validateNanoCPUs(n int64) error {
	if n != 0 && (n < 10_000_000 || n > 1_000_000_000) {
		return fmt.Errorf("CPU limit must be between 0.01 and 1 CPU")
	}
	return nil
}

func validateExtraHost(entry string) error {
	_, _, err := shared.SplitExtraHost(entry)
	return err
}

func validateCPUShares(n int64) error {
	if n != 0 && (n < 2 || n > 262144) {
		return fmt.Errorf("CPU shares must be zero or between 2 and 262144")
	}
	return nil
}

func specified(value any) bool {
	switch v := value.(type) {
	case nil:
		return false
	case string:
		return v != ""
	case bool:
		return v
	case float64:
		return v != 0
	case []any:
		for _, item := range v {
			if specified(item) {
				return true
			}
		}
	case map[string]any:
		for _, item := range v {
			if specified(item) {
				return true
			}
		}
	}
	return false
}
