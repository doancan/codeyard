package main

import (
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
)

func validPeerGroup(id string) bool {
	b, err := hex.DecodeString(id)
	return err == nil && len(b) == 32
}

func (e *engine) guestData(c *container) string {
	if c.PeerGroup == "" {
		return e.root
	}
	return filepath.Join(e.root, "peer-groups", c.PeerGroup)
}

func (e *engine) guestRoot(c *container) string {
	return filepath.Join(e.guestData(c), "shared-roots", c.ID)
}

// Caller holds the engine lock. Every member keeps its own workload lifetime.
func (e *engine) guestMachine(c *container) *sharedMachine {
	if c.PeerGroup == "" {
		return &e.shared
	}
	if e.groups == nil {
		e.groups = map[string]*sharedMachine{}
	}
	m := e.groups[c.PeerGroup]
	if m == nil {
		m = &sharedMachine{dataDir: e.guestData(c)}
		e.groups[c.PeerGroup] = m
	}
	return m
}

func (e *engine) closeGuests() {
	e.mu.Lock()
	defer e.mu.Unlock()
	e.shared.close()
	for _, m := range e.groups {
		m.close()
	}
}

func (e *engine) removeEmptyGroup(c *container) error {
	if c.PeerGroup == "" {
		return nil
	}
	for _, other := range e.containers {
		if other.PeerGroup == c.PeerGroup {
			return nil
		}
	}
	if m := e.groups[c.PeerGroup]; m != nil {
		m.close()
		delete(e.groups, c.PeerGroup)
	}
	return os.RemoveAll(e.guestData(c))
}

// A group guest sees only the immutable images its members have requested.
func (e *engine) prepareGuestImage(c *container, img imageRecord) error {
	if c.PeerGroup == "" {
		return nil
	}
	dir := filepath.Join(e.guestData(c), "images")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	if img.Disk == "" {
		return nil
	}
	target := filepath.Join(dir, filepath.Base(img.Disk))
	err := os.Link(img.Disk, target)
	if os.IsExist(err) {
		old, err := os.Lstat(target)
		if err != nil {
			return err
		}
		src, err := os.Stat(img.Disk)
		if err != nil {
			return err
		}
		if !os.SameFile(old, src) {
			return fmt.Errorf("conflicting image in peer VM")
		}
		return nil
	}
	return err
}

func (e *engine) groupCompatible(c *container) error {
	if c.Spec.buildxWorker() || c.Spec.Labels[machineLabel] != "" || c.Spec.Labels[clusterLabel] == "1" {
		return fmt.Errorf("a dedicated peer VM requires application containers")
	}
	for _, m := range c.mounts() {
		if m.Type == "volume" {
			resolved, err := e.resolveVolumeMount(m)
			if err != nil {
				return err
			}
			if resolved.Type == "volume" && resolved.nfs == nil {
				return fmt.Errorf("local ext4 volumes cannot yet be attached to a dedicated peer VM")
			}
		}
	}
	_, err := sharedVolumes(c.Spec.HostConfig)
	return err
}

func (e *engine) assignDedicatedPeer(c, peer *container) error {
	if err := e.groupCompatible(c); err != nil {
		return err
	}
	if peer.PeerGroup != "" {
		c.PeerGroup = peer.PeerGroup
		return nil
	}
	if err := e.groupCompatible(peer); err != nil {
		return err
	}
	if peer.Status != "created" || peer.archiveDone != nil {
		return fmt.Errorf("declare the sidecar before starting its dedicated network owner")
	}
	for _, path := range []string{"root-volume", "inbox"} {
		_, err := os.Lstat(e.path(peer, path))
		if err == nil {
			return fmt.Errorf("dedicated network owner already has a standalone filesystem")
		}
		if !os.IsNotExist(err) {
			return err
		}
	}
	c.PeerGroup = peer.ID
	return nil
}

// The member's record is published first. Recovery can repeat this step if
// the engine exits between publishing the member and saving the owner.
func (e *engine) activatePeerOwner(c *container) error {
	if c.PeerGroup == "" || c.PeerGroup == c.ID {
		return nil
	}
	owner := e.containers[c.PeerGroup]
	if owner == nil || owner.PeerGroup == c.PeerGroup {
		return nil
	}
	if owner.Backend != "dedicated" || owner.Status != "created" {
		return fmt.Errorf("invalid dedicated peer owner")
	}
	old := owner.endpoints()
	nat := owner.DefaultNAT
	if nat && owner.NetworkID == "" && owner.Spec.HostConfig.NetworkMode != "host" {
		ep, err := e.allocateEndpoint("bridge", nil)
		if err != nil {
			return err
		}
		owner.setEndpoints([]endpoint{ep})
		owner.DefaultNAT = false
	}
	owner.PeerGroup = owner.ID
	if err := e.save(owner); err != nil {
		owner.PeerGroup = ""
		owner.setEndpoints(old)
		owner.DefaultNAT = nat
		return err
	}
	return nil
}
