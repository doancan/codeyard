package main

import (
	"fmt"
	"slices"
	"strings"
)

type bridgeLink struct {
	TargetID   string
	TargetName string
	Alias      string
}

func (e *engine) defaultBridgeIP(c *container) string {
	for _, ep := range c.endpoints() {
		if n := e.networks[ep.NetworkID]; n != nil && n.Name == "bridge" {
			return ep.IPAddress
		}
	}
	return ""
}

func (e *engine) assignBridgeLinks(c *container) error {
	for _, raw := range c.Spec.HostConfig.Links {
		name, alias, explicit := strings.Cut(raw, ":")
		target := e.lookup(strings.TrimPrefix(name, "/"))
		if target == nil {
			return fmt.Errorf("link target %q does not exist", name)
		}
		if e.defaultBridgeIP(c) == "" || e.defaultBridgeIP(target) == "" {
			return fmt.Errorf("links require both containers on the default bridge")
		}
		if explicit {
			alias = strings.TrimPrefix(alias, "/"+c.Name+"/")
		} else {
			alias = target.Name
		}
		if !validName.MatchString(alias) {
			return fmt.Errorf("invalid link alias %q", alias)
		}
		c.BridgeLinks = append(c.BridgeLinks, bridgeLink{TargetID: target.ID, TargetName: target.Name, Alias: alias})
	}
	c.Spec.HostConfig.Links = nil
	return nil
}

func (e *engine) inspectBridgeLinks(c *container) []string {
	var links []string
	for _, link := range c.BridgeLinks {
		name := link.TargetName
		if target := e.containers[link.TargetID]; target != nil {
			name = target.Name
		}
		links = append(links, "/"+name+":/"+c.Name+"/"+link.Alias)
	}
	return links
}

func (e *engine) bridgeLinkRows(c *container) []string {
	var rows []string
	for _, link := range c.BridgeLinks {
		target := e.containers[link.TargetID]
		if target == nil || target.Status != "running" {
			continue
		}
		if ip := e.defaultBridgeIP(target); ip != "" {
			rows = append(rows, strings.Join([]string{ip, link.Alias, target.Spec.Hostname, target.Name}, " "))
		}
	}
	return rows
}

func (e *engine) checkBridgeLinks(c *container) error {
	for _, link := range c.BridgeLinks {
		target := e.containers[link.TargetID]
		if target == nil || target.Status != "running" {
			return fmt.Errorf("link target for %q is not running", link.Alias)
		}
		if e.defaultBridgeIP(target) == "" || e.defaultBridgeIP(c) == "" {
			return fmt.Errorf("link %q requires both containers on the default bridge", link.Alias)
		}
	}
	return nil
}

// Preserve inspect's last known source name when a renamed source is deleted.
func (e *engine) rememberRemovedLinkTarget(target *container) error {
	for _, peer := range e.containers {
		var updated []bridgeLink
		for i, link := range peer.BridgeLinks {
			if link.TargetID == target.ID && link.TargetName != target.Name {
				if updated == nil {
					updated = slices.Clone(peer.BridgeLinks)
				}
				updated[i].TargetName = target.Name
			}
		}
		if updated != nil {
			previous := peer.BridgeLinks
			peer.BridgeLinks = updated
			if err := e.save(peer); err != nil {
				peer.BridgeLinks = previous
				return err
			}
		}
	}
	return nil
}
