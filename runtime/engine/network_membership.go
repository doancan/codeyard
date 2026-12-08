package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"

	"codeyard/runtime/shared"
)

func (c *container) setEndpoints(points []endpoint) {
	c.NetworkID, c.IPAddress, c.IPv6Address, c.Aliases, c.AdditionalNetworks = "", "", "", nil, nil
	c.RequestedAddresses, c.MacAddress = nil, ""
	if len(points) != 0 {
		c.RequestedAddresses, c.MacAddress = points[0].IPAMConfig, points[0].MacAddress
		c.NetworkID, c.IPAddress, c.IPv6Address, c.Aliases = points[0].NetworkID, points[0].IPAddress, points[0].IPv6Address, points[0].Aliases
		c.AdditionalNetworks = points[1:]
	}
}

func (e *engine) needsEgress(c *container, points []endpoint) bool {
	return c.DefaultNAT || slices.ContainsFunc(points, func(p endpoint) bool { return !e.networks[p.NetworkID].Internal })
}

// Caller holds the engine lock across address allocation and the guest operation.
func (e *engine) changeMembership(w http.ResponseWriter, r *http.Request, name, action string) {
	n := e.requestNetwork(w, name)
	if n == nil {
		return
	}
	var req struct {
		Container      string
		EndpointConfig *endpoint
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Container == "" {
		problem(w, 400, "container is required")
		return
	}
	c := e.lookup(req.Container)
	if c == nil {
		problem(w, 404, "container not found")
		return
	}
	if c.Spec.HostConfig.NetworkMode == "host" || c.joinsNetwork() || c.Spec.HostConfig.NetworkMode == "none" || !c.supportsWorkloadControls() {
		problem(w, 409, "this workload does not support project network changes")
		return
	}
	if !c.sharedGuest() && (c.Status == "running" && c.trunk == nil || n.Name == "bridge") {
		problem(w, 409, "live dedicated changes require a VM provisioned for project networks")
		return
	}
	// A detached start can return while the guest is still preparing its network
	// namespace. Let other engine requests proceed during cold image extraction.
	if run := c.prepared; c.Status == "running" && run != nil {
		e.mu.Unlock()
		select {
		case <-run.ready:
		case <-r.Context().Done():
			e.mu.Lock()
			return
		}
		e.mu.Lock()
		if run.code != 0 || e.containers[c.ID] != c || c.Status != "running" || c.prepared != run || e.networks[n.ID] != n {
			problem(w, 409, "container or network changed during startup")
			return
		}
	}
	wasDetached := c.NetworkDetached
	before := c.endpoints()
	index := slices.IndexFunc(before, func(p endpoint) bool { return p.NetworkID == n.ID })
	after := slices.Clone(before)
	var ep endpoint
	if action == "connect" {
		if index >= 0 {
			problem(w, 409, "container already connected")
			return
		}

		for _, current := range before {
			if n.overlaps(e.networks[current.NetworkID]) {
				problem(w, 400, "project networks have overlapping subnets")
				return
			}
		}
		var err error
		ep, err = e.allocateEndpoint(n.ID, req.EndpointConfig)
		if err != nil {
			problem(w, 400, err)
			return
		}
		after = append(after, ep)
	} else {
		if index < 0 {
			problem(w, 404, "container is not connected to this network")
			return
		}
		ep = before[index]
		after = slices.Delete(after, index, index+1)
	}
	persist := func(points []endpoint, detached bool) error {
		c.NetworkDetached = detached
		c.setEndpoints(points)
		if err := e.save(c); err != nil {
			return err
		}
		if err := e.writeHosts(n); err != nil {
			return err
		}
		return e.writeContainerHosts(c)
	}
	if !e.needsEgress(c, after) {
		c.closeBridgeLoopback()
	}
	err := persist(after, len(after) == 0 && !c.DefaultNAT)
	if err == nil && c.Status == "running" {
		prefix, gw := n.pool()
		var tag uint16
		if c.trunk != nil {
			if action == "connect" {
				tag, err = c.trunk.reserve()
			} else {
				tag = c.trunk.tag(n)
			}
		} else if c.sharedGuest() && action == "connect" {
			tag, err = e.guestMachine(c).projectTag(n)
		}
		if err == nil {
			egress := e.needsEgress(c, after)
			op := shared.Control{NoEgress: !egress, Action: action, Last: len(after) == 0 && !c.DefaultNAT, Attachment: &shared.Attachment{MacAddress: ep.MacAddress, OmitBridgeIPv4: n.omitBridgeIPv4(), IsolatePeers: n.isolatePeers(), MTU: n.mtu(), Internal: n.Internal, Tag: tag,
				IPv6CIDR: ep.ipv6CIDR(n), Network: n.ID, Address: ep.IPAddress, Prefix: prefix.Bits(), Gateway: gw.String(),
			}}
			_, err = e.controlWorkload(c, op)
			if err == nil && c.uplink != nil && egress != e.needsEgress(c, before) {
				if egress {
					err = c.uplink.enable()
					if err != nil {
						op.Action = "disconnect"
						op.NoEgress = true
						op.Last = len(before) == 0
						_, undoErr := e.controlWorkload(c, op)
						err = errors.Join(err, undoErr)
					}
				} else {
					c.uplink.disable()
				}
			}
		}
		if err == nil && c.trunk != nil {
			if action == "connect" {
				c.trunk.attach(n, tag)
			} else {
				c.trunk.detach(n)
			}
		}
	}
	if err != nil {
		if rollback := persist(before, wasDetached); rollback != nil {
			err = errors.Join(err, fmt.Errorf("restore membership: %w", rollback))
		} else if c.Status == "running" {
			e.syncBridgeLoopback(c)
		}
		problem(w, 500, err)
		return
	}
	if c.Status == "running" {
		e.syncBridgeLoopback(c)
		e.networkEvent(n, action, c.ID)
	}
	reply(w, 200, object{})
}
