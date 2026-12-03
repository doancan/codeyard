package main

import (
	"codeyard/runtime/shared"
	"crypto/sha256"
	"fmt"
	"maps"
	"net"
	"slices"
	"strconv"
	"strings"
)

func endpointID(containerID, networkID string) string {
	return fmt.Sprintf("%x", sha256.Sum256([]byte(containerID+"/"+networkID)))
}

func (e *engine) networkDetails(n *projectNetwork) any {
	members := object{}
	prefix, _ := n.pool()
	for _, c := range e.containers {
		if c.Status != "running" {
			continue
		}
		if n.Name == "bridge" && e.implicitBridge(c) == n {
			members[c.ID] = object{"Name": c.Name, "EndpointID": endpointID(c.ID, n.ID)}
		}
		for _, ep := range c.endpoints() {
			if ep.NetworkID == n.ID {
				members[c.ID] = object{"Name": c.Name, "EndpointID": endpointID(c.ID, n.ID),
					"MacAddress":  shared.ProjectMAC(net.ParseIP(ep.IPAddress)).String(),
					"IPv4Address": fmt.Sprintf("%s/%d", ep.IPAddress, prefix.Bits()), "IPv6Address": ep.ipv6CIDR(n)}
			}
		}
	}
	return struct {
		*projectNetwork
		Containers object
		EnableIPv4 bool
	}{n, members, true}
}

func (e *engine) networksFor(c *container) object {
	networks := object{}
	if bridge := e.implicitBridge(c); bridge != nil {
		networks[bridge.Name] = object{"NetworkID": bridge.ID, "EndpointID": endpointID(c.ID, bridge.ID)}
	}
	for _, ep := range c.endpoints() {
		if n := e.networks[ep.NetworkID]; n != nil {
			prefix, gw := n.pool()
			settings := object{"NetworkID": n.ID, "IPAddress": ep.IPAddress, "IPPrefixLen": prefix.Bits(), "Gateway": gw.String(), "Aliases": ep.Aliases, "EndpointID": endpointID(c.ID, n.ID), "MacAddress": shared.ProjectMAC(net.ParseIP(ep.IPAddress)).String()}
			if ep.IPAMConfig != nil {
				settings["IPAMConfig"] = ep.IPAMConfig
			}
			if ep.IPv6Address != "" {
				settings["GlobalIPv6Address"] = ep.IPv6Address
				settings["GlobalIPv6PrefixLen"] = n.ipv6Pool().Bits()
			}
			networks[n.Name] = settings
		}
	}
	return networks
}

type listedPort struct {
	PrivatePort int
	PublicPort  int    `json:",omitempty"`
	IP          string `json:",omitempty"`
	Type        string
}

func portSummary(c *container) []listedPort {
	ports := []listedPort{}
	if c.Status != "running" {
		return ports
	}
	published := c.publishedPorts()
	for key := range c.Spec.ExposedPorts {
		if len(published[key]) == 0 {
			number, protocol, _ := strings.Cut(key, "/")
			if private, err := strconv.Atoi(number); err == nil {
				ports = append(ports, listedPort{PrivatePort: private, Type: protocol})
			}
		}
	}
	for key, bindings := range published {
		number, protocol, _ := strings.Cut(key, "/")
		private, err := strconv.Atoi(number)
		if err != nil {
			continue
		}
		for _, binding := range bindings {
			public, _ := strconv.Atoi(binding.HostPort)
			ports = append(ports, listedPort{PrivatePort: private, PublicPort: public, IP: binding.hostAddress(), Type: protocol})
		}
	}
	return ports
}
func (c *container) mounts() []mount {
	mounts := append([]mount(nil), c.Spec.HostConfig.Mounts...)
	for _, target := range slices.Sorted(maps.Keys(c.Spec.HostConfig.Tmpfs)) {
		ro := false
		for _, opt := range strings.Split(c.Spec.HostConfig.Tmpfs[target], ",") {
			if opt == "ro" || opt == "rw" {
				ro = opt == "ro"
			}
		}
		mounts = append(mounts, mount{Type: "tmpfs", Target: target, ReadOnly: ro})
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
		m := mount{Type: kind, Source: parts[0], Target: parts[1], ReadOnly: len(parts) == 3 && slices.Contains(strings.Split(parts[2], ","), "ro")}
		if kind == "bind" {
			m.BindOptions = &bindOptions{CreateMountpoint: true}
		}
		mounts = append(mounts, m)
	}
	return mounts
}

func mountSummary(c *container) []object {
	summary := []object{}
	for _, m := range c.mounts() {
		row := object{"Type": m.Type, "Source": m.Source, "Destination": m.Target, "RW": !m.ReadOnly}
		if m.Type == "volume" {
			row["Name"] = m.Source
			if m.VolumeOptions != nil && m.VolumeOptions.Subpath != "" {
				row["Subpath"] = m.VolumeOptions.Subpath
			}
		}
		summary = append(summary, row)
	}
	return summary
}

func (e *engine) containerSummary(c *container) object {
	return object{"Id": c.ID, "Names": []string{"/" + c.Name}, "Image": c.Spec.Image, "ImageID": c.ImageID, "Created": c.Created.Unix(), "State": c.state(), "Status": c.displayStatus(), "Labels": c.Spec.Labels, "Command": strings.Join(append(append([]string{}, c.Spec.Entrypoint...), c.Spec.Cmd...), " "), "Ports": portSummary(c), "Mounts": mountSummary(c), "NetworkSettings": object{"Networks": e.networksFor(c)}}
}
