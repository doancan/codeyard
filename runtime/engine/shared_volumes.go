package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

type volumeLease struct {
	guest *sharedMachine
	lock  *os.File
	uses  int
}

func sharedVolumes(h hostConfig) ([]shared.Volume, error) {
	var result []shared.Volume
	add := func(name, target, subpath string, ro bool) error {
		isBind := filepath.IsAbs(name)
		if (!isBind && !validName.MatchString(name)) || !filepath.IsAbs(target) || target == "/" || filepath.Clean(target) != target {
			return fmt.Errorf("expected a named volume and absolute container destination")
		}
		if isBind && runtime.GOOS == "linux" {
			info, statErr := os.Stat(name)
			if statErr != nil || !info.Mode().IsRegular() {
				if _, err := bindServerBinary(); err != nil {
					return err
				}
			}
		}
		result = append(result, shared.Volume{Name: name, Target: target, Subpath: subpath, ReadOnly: ro, Bind: isBind})
		return nil
	}
	for _, m := range h.Mounts {
		if m.Type == "tmpfs" {
			continue
		}
		if (m.Type != "volume" && m.Type != "bind") || (m.Type == "bind") != filepath.IsAbs(m.Source) {
			return nil, fmt.Errorf("expected a named volume or absolute host directory")
		}
		if err := add(m.Source, m.Target, m.subpath(), m.ReadOnly); err != nil {
			return nil, err
		}
		result[len(result)-1].NFS = m.nfs
	}
	for _, v := range h.Binds {
		parts := strings.Split(v, ":")
		if len(parts) < 2 || len(parts) > 3 || len(parts) == 3 && parts[2] != "ro" && parts[2] != "rw" {
			return nil, fmt.Errorf("invalid mount %q", v)
		}
		if err := add(parts[0], parts[1], "", len(parts) == 3 && parts[2] == "ro"); err != nil {
			return nil, err
		}
	}
	return result, nil
}

func (e *engine) lockVolumes(guest *sharedMachine, volumes []shared.Volume) (func(), error) {
	if len(volumes) == 0 {
		return func() {}, nil
	}
	e.volumeMu.Lock()
	defer e.volumeMu.Unlock()
	if e.leases == nil {
		e.leases = map[string]*volumeLease{}
	}
	var acquired []string
	releaseLocked := func() {
		for _, name := range acquired {
			lease := e.leases[name]
			lease.uses--
			if lease.uses == 0 {
				lease.lock.Close()
				delete(e.leases, name)
			}
		}
	}
	for _, v := range volumes {
		if v.Bind || v.NFS != nil {
			continue
		}
		l := e.leases[v.Name]
		if l != nil && l.guest != guest {
			releaseLocked()
			return nil, fmt.Errorf("volume %s is already attached to another VM", v.Name)
		}
		if l == nil {
			dir := filepath.Join(e.root, "volumes", v.Name)
			if err := os.MkdirAll(dir, 0700); err != nil {
				releaseLocked()
				return nil, err
			}
			lock, err := os.OpenFile(filepath.Join(dir, ".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
			if err != nil {
				releaseLocked()
				return nil, err
			}
			if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
				lock.Close()
				releaseLocked()
				return nil, fmt.Errorf("volume %s is already attached: %w", v.Name, err)
			}
			disk := filepath.Join(dir, "ext4.disk")
			if _, err = os.Stat(disk); os.IsNotExist(err) {
				err = e.formatVolume(disk)
			}
			if err != nil {
				lock.Close()
				releaseLocked()
				return nil, err
			}
			l = &volumeLease{lock: lock, guest: guest}
			e.leases[v.Name] = l
		}
		l.uses++
		acquired = append(acquired, v.Name)
	}
	return func() { e.volumeMu.Lock(); defer e.volumeMu.Unlock(); releaseLocked() }, nil
}

func (e *engine) formatVolume(disk string) error {
	template := filepath.Join(e.root, "root-templates", "empty-ext4-2g-v1.disk")
	if err := cloneVolume(template, disk); err == nil {
		return nil
	} else if err == unix.ENOENT {
		cmd := exec.Command(e.runner, "clone-empty-disk", e.root, disk)
		cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+e.root)
		if out, err := cmd.CombinedOutput(); err == nil {
			return nil
		} else if cmd.ProcessState == nil || cmd.ProcessState.ExitCode() != 2 {
			return fmt.Errorf("create empty disk: %w: %s", err, out)
		}
	} else if err != unix.ENOTSUP && err != unix.EXDEV {
		return err
	}
	tmp, err := os.MkdirTemp(e.root, ".format-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	cmd := exec.Command(e.runner, "prepare-root-template", tmp)
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+e.root)
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("format volume: %w: %s", err, out)
	}
	return os.Rename(filepath.Join(tmp, "ext4.disk"), disk)
}

// Share only directories explicitly attached to a running container. The
// private guest socket directory is unique to this VM's lifetime.
type bindSlot struct {
	path, key string
	ro        bool
	refs      int
}

func (m *sharedMachine) registerBinds(volumes []shared.Volume) (func(), error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	dir := filepath.Join(filepath.Dir(m.socket), "binds")
	// Aliases of one directory in this workload must see one filesystem cache.
	// Each OCI mount retains its own access mode. Export read-only when all its
	// aliases are read-only.
	paths := make([]string, len(volumes))
	writable := map[string]bool{}
	for i, v := range volumes {
		if !v.Bind {
			continue
		}
		real, err := filepath.EvalSymlinks(v.Name)
		if err != nil {
			return nil, err
		}
		info, err := os.Stat(real)
		if err != nil || !info.IsDir() {
			return nil, fmt.Errorf("invalid bind directory: %s", v.Name)
		}
		paths[i] = real
		if !v.ReadOnly {
			writable[real] = true
		}
	}
	var slots []int
	releaseLocked := func() {
		for _, i := range slots {
			s := &m.binds[i]
			s.refs--
			if s.refs == 0 {
				os.Remove(filepath.Join(dir, fmt.Sprint(i)))
				*s = bindSlot{}
			}
		}
	}
	for i, v := range volumes {
		if !v.Bind {
			continue
		}
		real := paths[i]
		readOnly := !writable[real]
		slot := -1
		for j, s := range m.binds {
			if s.refs > 0 && s.path == real && s.ro == readOnly {
				slot = j
				break
			}
			if s.refs == 0 && slot < 0 {
				slot = j
			}
		}
		if slot < 0 {
			releaseLocked()
			return nil, fmt.Errorf("all shared guest bind devices are in use")
		}
		s := &m.binds[slot]
		if s.refs == 0 {
			key := makeID()
			if err := atomicJSON(filepath.Join(dir, fmt.Sprint(slot)), object{"path": real, "readOnly": readOnly, "key": key}); err != nil {
				releaseLocked()
				return nil, err
			}
			*s = bindSlot{path: real, ro: readOnly, key: key}
		}
		s.refs++
		slots = append(slots, slot)
		volumes[i].Name = s.key
		volumes[i].Slot = slot
	}
	return func() { m.mu.Lock(); defer m.mu.Unlock(); releaseLocked() }, nil
}

// Use the shared Linux guest to prepare ext4 before starting either backend.
// A subsequent dedicated read-only attachment can keep the block device read-only.
func (e *engine) prepareVolume(m mount, image string) error {
	// A read-only container mount can be populated before attachment. The
	// local driver's own read-only flag still applies during preparation.
	source := m
	source.ReadOnly = false
	resolved, err := e.resolveVolumeMount(source)
	if err != nil {
		return err
	}
	v := shared.Volume{Name: m.Source, Target: m.Target, NoCopy: m.VolumeOptions != nil && m.VolumeOptions.NoCopy}
	if resolved.nfs != nil {
		return nil
	}
	if resolved.Type == "bind" {
		if resolved.ReadOnly || v.NoCopy {
			return nil
		}
		return e.seedHostDirectory(resolved.Source, m.Target, image)
	}
	release, err := e.lockVolumes(&e.shared, []shared.Volume{v})
	if err != nil {
		return err
	}
	defer release()
	return e.seedGuestVolume(v, image)
}

func (e *engine) seedGuestVolume(v shared.Volume, image string) error {
	conn, err := e.shared.acquire(e)
	if err != nil {
		return err
	}
	defer e.shared.release()
	defer conn.Close()
	if v.Bind {
		volumes := []shared.Volume{v}
		release, err := e.shared.registerBinds(volumes)
		if err != nil {
			return err
		}
		defer release()
		v = volumes[0]
	}
	if err = json.NewEncoder(conn).Encode(shared.Request{SeedVolume: &v, Image: image}); err != nil {
		return err
	}
	var result shared.Event
	if err = json.NewDecoder(conn).Decode(&result); err != nil {
		return err
	}
	if result.Stream != "volume-ready" {
		return fmt.Errorf("guest failed to prepare volume at %s: %s", v.Target, result.Data)
	}
	return nil
}

// A mounted volume is already initialized. As with concurrent shared-guest
// attachments, do not seed an active native filesystem from a second kernel.
func (e *engine) prepareContainerVolume(c *container, m mount, image string) error {
	if c.Backend == "native" {
		for _, peer := range e.containers {
			if peer.Backend == "native" && peer.Status == "running" {
				for _, active := range peer.mounts() {
					if active.Type == "volume" && active.Source == m.Source {
						return nil
					}
				}
			}
		}
	}
	return e.prepareVolume(m, image)
}

func (e *engine) prepareVolumes(c *container, img imageRecord) error {
	var image string
	if img.Disk != "" {
		image = img.ID
	}
	for _, m := range c.mounts() {
		if m.Type == "volume" {
			err := e.prepareContainerVolume(c, m, image)
			if errors.Is(err, syscall.EWOULDBLOCK) {
				// Another kernel owns the disk. Retry when this container starts.
				c.PendingVolumeMounts = append(c.PendingVolumeMounts, m)
			} else if err != nil {
				return err
			}
		}
	}
	return nil
}

// Caller holds the engine lock. A volume can become available after creation.
func (e *engine) preparePendingVolumes(c *container) error {
	if len(c.PendingVolumeMounts) == 0 {
		return nil
	}
	img, err := readImage(filepath.Join(e.root, "images"), c.ImageID)
	if err != nil {
		return err
	}
	image := ""
	if img.Disk != "" {
		image = img.ID
	}
	for _, m := range c.PendingVolumeMounts {
		if err := e.prepareContainerVolume(c, m, image); err != nil {
			return err
		}
	}
	c.PendingVolumeMounts = nil
	return nil
}
