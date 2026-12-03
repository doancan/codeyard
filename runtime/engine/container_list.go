package main

import (
	"fmt"
	"net/http"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
)

func (e *engine) listContainers(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	filters, err := parseFilters(q.Get("filters"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	limit := 0
	if raw := q.Get("limit"); raw != "" {
		limit, err = strconv.Atoi(raw)
		if err != nil {
			problem(w, 400, "invalid container limit")
			return
		}
	}
	for _, status := range filters["status"] {
		if !slices.Contains([]string{"created", "running", "paused", "restarting", "removing", "exited", "dead"}, status) {
			problem(w, 400, "unknown container status: "+status)
			return
		}
	}
	all := q.Get("all") == "1" || q.Get("all") == "true" || limit > 0 || len(filters["status"]) > 0

	var names []*regexp.Regexp
	for _, name := range filters["name"] {
		pattern, err := regexp.Compile(name)
		if err != nil {
			problem(w, 400, err)
			return
		}
		names = append(names, pattern)
	}
	delete(filters, "name")
	exits := map[int]bool{}
	for _, raw := range filters["exited"] {
		code, err := strconv.Atoi(raw)
		if err != nil {
			problem(w, 400, "invalid exit code: "+raw)
			return
		}
		exits[code] = true
	}
	delete(filters, "exited")
	networks := filters["network"]
	volumes := filters["volume"]
	delete(filters, "network")
	delete(filters, "volume")

	portFilters, err := parsePortFilters(filters)
	if err != nil {
		problem(w, 400, err)
		return
	}

	e.mu.Lock()
	defer e.mu.Unlock()
	ordered := make([]*container, 0, len(e.containers))
	for _, c := range e.containers {
		ordered = append(ordered, c)
	}
	sort.Slice(ordered, func(i, j int) bool {
		if ordered[i].Created.Equal(ordered[j].Created) {
			return ordered[i].ID < ordered[j].ID
		}
		return ordered[i].Created.After(ordered[j].Created)
	})
	start, end := 0, len(ordered)
	for _, key := range []string{"before", "since"} {
		for _, ref := range filters[key] {
			pivot := e.lookup(strings.TrimPrefix(ref, "/"))
			if pivot == nil || ref == "" {
				problem(w, 404, "No such container: "+ref)
				return
			}
			idx := slices.Index(ordered, pivot)
			if key == "before" {
				start = max(start, idx+1)
			} else {
				end = min(end, idx)
			}
		}
		delete(filters, key)
	}
	result := []object{}
	for i := start; i < end; i++ {
		c := ordered[i]
		if !all && c.Status != "running" && c.retry == nil {
			continue
		}
		if len(names) > 0 && !slices.ContainsFunc(names, func(p *regexp.Regexp) bool { return p.MatchString(c.Name) || p.MatchString("/"+c.Name) }) {
			continue
		}
		if len(exits) > 0 && (c.state() != "exited" || !exits[c.ExitCode]) {
			continue
		}
		if len(networks) > 0 && !e.matchesContainerNetwork(c, networks) {
			continue
		}
		if len(volumes) > 0 && !slices.ContainsFunc(c.mounts(), func(m mount) bool {
			return slices.Contains(volumes, m.Target) || (m.Source != "" && slices.Contains(volumes, m.Source))
		}) {
			continue
		}
		if matchesContainerFilters(c, filters) && (len(portFilters) == 0 || portFilters.matches(portSummary(c))) {
			result = append(result, e.containerSummary(c))
			if limit > 0 && len(result) == limit {
				break
			}
		}
	}
	reply(w, 200, result)
}

func (e *engine) matchesContainerNetwork(c *container, values []string) bool {
	mode := c.Spec.HostConfig.NetworkMode
	if mode == "host" || mode == "none" {
		return slices.Contains(values, mode)
	}
	if c.joinsNetwork() {
		return false
	}
	// Standalone dedicated VMs use an implicit NAT uplink for the default bridge.
	if c.Backend == "dedicated" && !c.sharedGuest() && c.DefaultNAT {
		if bridge := e.network("bridge"); bridge != nil {
			for _, value := range values {
				if value == bridge.Name || value != "" && strings.HasPrefix(bridge.ID, value) {
					return true
				}
			}
		}
	}
	for _, ep := range c.endpoints() {
		n := e.networks[ep.NetworkID]
		for _, value := range values {
			if value != "" && (strings.HasPrefix(ep.NetworkID, value) || n != nil && n.Name == value) {
				return true
			}
		}
	}
	return false
}

type portFilter struct {
	first, last int
	protocol    string
	published   bool
}

type portFilters []portFilter

func parsePortFilters(filters map[string][]string) (portFilters, error) {
	var ranges portFilters
	for _, key := range []string{"expose", "publish"} {
		for _, value := range filters[key] {
			ports, protocol, specified := strings.Cut(value, "/")
			if !specified {
				protocol = "tcp"
			}
			start, end, span := strings.Cut(ports, "-")
			if !span {
				end = start
			}
			lo, err1 := strconv.ParseUint(start, 10, 16)
			hi, err2 := strconv.ParseUint(end, 10, 16)
			if err1 != nil || err2 != nil || lo == 0 || lo > hi || !slices.Contains([]string{"tcp", "udp", "sctp"}, protocol) {
				return nil, fmt.Errorf("invalid %s filter %q", key, value)
			}
			ranges = append(ranges, portFilter{int(lo), int(hi), protocol, key == "publish"})
		}
		delete(filters, key)
	}
	return ranges, nil
}

func (ranges portFilters) matches(ports []listedPort) bool {
	for _, port := range ports {
		for _, r := range ranges {
			number := port.PrivatePort
			if r.published {
				number = port.PublicPort
			}
			if port.Type == r.protocol && number >= r.first && number <= r.last {
				return true
			}
		}
	}
	return false
}
