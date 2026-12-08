package shared

import "strings"

// ResolverFile overlays the requested Docker DNS directives on negotiated defaults.
func (config DNSConfig) ResolverFile(defaults string) []byte {
	lines := []string{}
	for _, line := range strings.Split(strings.TrimSuffix(defaults, "\n"), "\n") {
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
	return []byte(strings.Join(lines, "\n") + "\n")
}
