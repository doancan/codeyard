package main

import (
	"fmt"
	"maps"
	"slices"
	"strings"
)

// Resolve at create time so rename, removal and engine restart preserve the mounts.
func (e *engine) inheritMounts(c *container) error {
	inherited := map[string]mount{}
	anonymous := map[string]bool{}
	for _, raw := range c.Spec.HostConfig.VolumesFrom {
		name, mode, explicit := strings.Cut(raw, ":")
		if explicit && mode != "ro" && mode != "rw" {
			return fmt.Errorf("invalid volumes-from mode %q", mode)
		}
		source := e.lookup(strings.TrimPrefix(name, "/"))
		if source == nil {
			return fmt.Errorf("No such container: %s", name)
		}
		for _, m := range source.mounts() {
			if m.Type != "bind" && m.Type != "volume" {
				continue
			}
			m.ReadOnly = m.ReadOnly || mode == "ro"
			if m.Type == "volume" {
				m.VolumeOptions = &volumeOptions{NoCopy: true, Subpath: m.subpath()}
				anonymous[m.Target] = source.AnonymousVolumes[m.Source]
			}
			inherited[m.Target] = m
		}
	}
	for _, m := range c.mounts() {
		delete(inherited, m.Target)
	}
	c.InheritedMounts = map[string]bool{}
	for _, target := range slices.Sorted(maps.Keys(inherited)) {
		m := inherited[target]
		c.InheritedMounts[target] = true
		c.Spec.HostConfig.Mounts = append(c.Spec.HostConfig.Mounts, m)
		if m.Type == "volume" && anonymous[target] {
			if c.AnonymousVolumes == nil {
				c.AnonymousVolumes = map[string]bool{}
			}
			c.AnonymousVolumes[m.Source] = true
		}
	}
	return nil
}
