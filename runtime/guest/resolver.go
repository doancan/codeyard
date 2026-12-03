package main

import (
	"os"
	"strings"

	"codeyard/runtime/shared"
)

// Keep DHCP settings for each directive that the workload did not override.
func configureResolver(workload, defaults string, config shared.DNSConfig) error {
	base, err := os.ReadFile(defaults)
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	if os.IsNotExist(err) && !config.Configured() {
		return nil
	}
	lines := []string{}
	for _, line := range strings.Split(strings.TrimSuffix(string(base), "\n"), "\n") {
		fields := strings.Fields(line)
		if len(fields) == 0 {
			continue
		}
		switch fields[0] {
		case "nameserver":
			if len(config.DNS) > 0 {
				continue
			}
		case "search", "domain":
			if len(config.DNSSearch) > 0 {
				continue
			}
		case "options":
			if len(config.DNSOptions) > 0 {
				continue
			}
		}
		lines = append(lines, line)
	}
	for _, ip := range config.DNS {
		lines = append(lines, "nameserver "+ip)
	}
	if len(config.DNSSearch) > 0 {
		lines = append(lines, "search "+strings.Join(config.DNSSearch, " "))
	}
	if len(config.DNSOptions) > 0 {
		lines = append(lines, "options "+strings.Join(config.DNSOptions, " "))
	}
	fs, err := os.OpenRoot(workload)
	if err != nil {
		return err
	}
	defer fs.Close()
	if err := fs.MkdirAll("etc", 0755); err != nil {
		return err
	}
	if err := fs.Remove("etc/resolv.conf"); err != nil && !os.IsNotExist(err) {
		return err
	}
	return fs.WriteFile("etc/resolv.conf", []byte(strings.Join(lines, "\n")+"\n"), 0644)
}
