package main

import (
	"strconv"
	"strings"
)

func (e *engine) networksFor(c *container) object {
	networks := object{}
	for _, ep := range c.endpoints() {
		if n := e.networks[ep.NetworkID]; n != nil {
			networks[n.Name] = object{"NetworkID": n.ID, "IPAddress": ep.IPAddress, "IPPrefixLen": 24, "Aliases": ep.Aliases}
		}
	}
	return networks
}
func portSummary(c *container) []object {
	ports := []object{}
	for key, bindings := range c.Spec.HostConfig.PortBindings {
		number, protocol, _ := strings.Cut(key, "/")
		private, err := strconv.Atoi(number)
		if err != nil {
			continue
		}
		for _, binding := range bindings {
			public, _ := strconv.Atoi(binding.HostPort)
			ports = append(ports, object{"PrivatePort": private, "PublicPort": public, "IP": "127.0.0.1", "Type": protocol})
		}
	}
	return ports
}
func mountSummary(c *container) []object {
	mounts := []object{}
	add := func(kind, src, dst string, ro bool) {
		m := object{"Type": kind, "Source": src, "Destination": dst, "RW": !ro}
		if kind == "volume" {
			m["Name"] = src
		}
		mounts = append(mounts, m)
	}
	for _, m := range c.Spec.HostConfig.Mounts {
		add(m.Type, m.Source, m.Target, m.ReadOnly)
	}
	for _, bind := range c.Spec.HostConfig.Binds {
		parts := strings.Split(bind, ":")
		if len(parts) < 2 {
			continue
		}
		kind := "volume"
		if strings.HasPrefix(parts[0], "/") {
			kind = "bind"
		}
		add(kind, parts[0], parts[1], len(parts) == 3 && parts[2] == "ro")
	}
	return mounts
}
