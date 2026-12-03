package main

import (
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
)

var errVolumeBusy = errors.New("volume is in use")

func (e *engine) volumeInUse(name string) bool {
	for _, c := range e.containers {
		for _, m := range c.mounts() {
			if m.Type == "volume" && m.Source == name {
				return true
			}
		}
	}
	return false
}

// The engine lock protects container references. The disk lock also covers CLI workloads.
func (e *engine) removeVolume(v volume) (int64, error) {
	if e.volumeInUse(v.Name) {
		return 0, errVolumeBusy
	}
	dir := filepath.Join(e.root, "volumes", v.Name)
	lock, err := os.OpenFile(filepath.Join(dir, ".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return 0, err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		if errors.Is(err, syscall.EWOULDBLOCK) {
			return 0, errVolumeBusy
		}
		return 0, err
	}
	var bytes int64
	if size := allocatedBytes(filepath.Join(dir, "ext4.disk")); size != nil {
		bytes = *size
	}
	if err = os.RemoveAll(dir); err != nil {
		return 0, err
	}
	if err = os.Remove(filepath.Join(e.root, "volume-records", v.Name+".json")); err != nil && !os.IsNotExist(err) {
		return 0, err
	}
	e.volumeEvent(v, "destroy", nil)
	return bytes, nil
}

func (e *engine) pruneVolumes(w http.ResponseWriter, r *http.Request) {
	filters, err := pruneQuery(r)
	if err != nil {
		problem(w, 400, err)
		return
	}
	all := false
	for k, vs := range filters {
		switch k {
		case "all":
			if len(vs) != 1 {
				problem(w, 400, "expected one all filter")
				return
			}
			all, err = strconv.ParseBool(vs[0])
			if err != nil {
				problem(w, 400, err)
				return
			}
		case "label", "label!":
			if len(vs) == 0 {
				problem(w, 400, "empty label filter")
				return
			}
			for _, v := range vs {
				key, _, _ := strings.Cut(v, "=")
				if key == "" {
					problem(w, 400, "empty label key")
					return
				}
			}
		default:
			problem(w, 400, fmt.Errorf("unsupported volume prune filter %q", k))
			return
		}
	}
	volumes, err := e.localVolumes()
	if err != nil {
		problem(w, 500, err)
		return
	}
	deleted := []string{}
	var reclaimed int64
	for _, v := range volumes {
		if (!v.Anonymous && !all) || !matchesLabels(v.Labels, filters["label"]) || len(filters["label!"]) != 0 && matchesLabels(v.Labels, filters["label!"]) {
			continue
		}
		if r.Context().Err() != nil {
			return
		}
		size, err := e.removeVolume(v)
		if errors.Is(err, errVolumeBusy) {
			continue
		}
		if err != nil {
			problem(w, 500, err)
			return
		}
		reclaimed += size
		deleted = append(deleted, v.Name)
	}
	reply(w, 200, object{"VolumesDeleted": deleted, "SpaceReclaimed": reclaimed})
}

func (e *engine) localVolumes() ([]volume, error) {
	entries, err := os.ReadDir(filepath.Join(e.root, "volumes"))
	if err != nil && !os.IsNotExist(err) {
		return nil, err
	}
	volumes := []volume{}
	for _, entry := range entries {
		if !entry.IsDir() || !validName.MatchString(entry.Name()) {
			continue
		}
		v, err := e.readVolume(entry.Name())
		if err != nil && !os.IsNotExist(err) {
			return nil, err
		}
		volumes = append(volumes, v)
	}
	return volumes, nil
}

func (c *container) assignAnonymousVolumes() error {
	// The short -v syntax encodes nocopy alongside the access mode.
	binds := c.Spec.HostConfig.Binds[:0]
	for _, b := range c.Spec.HostConfig.Binds {
		parts := strings.Split(b, ":")
		if len(parts) != 3 || !slices.Contains(strings.Split(parts[2], ","), "nocopy") {
			binds = append(binds, b)
			continue
		}
		if !validName.MatchString(parts[0]) {
			return fmt.Errorf("nocopy requires a named volume")
		}
		m := mount{Source: parts[0], Target: parts[1], Type: "volume", VolumeOptions: &volumeOptions{NoCopy: true}}
		for _, flag := range strings.Split(parts[2], ",") {
			switch flag {
			case "ro":
				m.ReadOnly = true
			case "rw", "nocopy":
			default:
				return fmt.Errorf("unsupported volume mode %q", flag)
			}
		}
		c.Spec.HostConfig.Mounts = append(c.Spec.HostConfig.Mounts, m)
	}
	c.Spec.HostConfig.Binds = binds
	targets := map[string]bool{}
	for _, m := range c.mounts() {
		targets[m.Target] = true
	}
	for path := range c.Spec.Volumes {
		if !filepath.IsAbs(path) || filepath.Clean(path) != path || path == "/" {
			return fmt.Errorf("invalid volume destination %q", path)
		}
		if !targets[path] {
			c.Spec.HostConfig.Mounts = append(c.Spec.HostConfig.Mounts, mount{Type: "volume", Target: path})
		}
	}
	for i := range c.Spec.HostConfig.Mounts {
		m := &c.Spec.HostConfig.Mounts[i]
		if m.Type == "volume" && m.Source == "" {
			if !filepath.IsAbs(m.Target) || filepath.Clean(m.Target) != m.Target || m.Target == "/" {
				return fmt.Errorf("invalid volume destination %q", m.Target)
			}
			m.Source = makeID()
			if c.AnonymousVolumes == nil {
				c.AnonymousVolumes = map[string]bool{}
			}
			c.AnonymousVolumes[m.Source] = true
		}
	}
	return nil
}

func (e *engine) removeAnonymousVolumes(c *container) error {
	for name := range c.AnonymousVolumes {
		v, err := e.readVolume(name)
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return err
		}
		if !v.Anonymous {
			continue
		}
		if _, err = e.removeVolume(v); err != nil && !errors.Is(err, errVolumeBusy) {
			return err
		}
	}
	return nil
}
