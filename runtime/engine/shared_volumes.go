package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

type volumeLease struct {
	lock *os.File
	uses int
}

func sharedVolumes(c *container) ([]shared.Volume, error) {
	var result []shared.Volume
	h := c.Spec.HostConfig
	add := func(name, target string, ro bool) error {
		isBind := filepath.IsAbs(name)
		if (!isBind && !validName.MatchString(name)) || !filepath.IsAbs(target) || target == "/" || filepath.Clean(target) != target {
			return fmt.Errorf("expected a named volume and absolute container destination")
		}
		result = append(result, shared.Volume{Name: name, Target: target, ReadOnly: ro, Bind: isBind})
		return nil
	}
	for _, m := range h.Mounts {
		if (m.Type != "volume" && m.Type != "bind") || (m.Type == "bind") != filepath.IsAbs(m.Source) {
			return nil, fmt.Errorf("expected a named volume or absolute host directory")
		}
		if err := add(m.Source, m.Target, m.ReadOnly); err != nil {
			return nil, err
		}
	}
	for _, v := range h.Binds {
		parts := strings.Split(v, ":")
		if len(parts) < 2 || len(parts) > 3 || len(parts) == 3 && parts[2] != "ro" && parts[2] != "rw" {
			return nil, fmt.Errorf("invalid mount %q", v)
		}
		if err := add(parts[0], parts[1], len(parts) == 3 && parts[2] == "ro"); err != nil {
			return nil, err
		}
	}
	return result, nil
}

func (e *engine) lockVolumes(volumes []shared.Volume) (func(), error) {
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
		if v.Bind {
			continue
		}
		l := e.leases[v.Name]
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
				return nil, fmt.Errorf("volume %s is already attached", v.Name)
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
			l = &volumeLease{lock: lock}
			e.leases[v.Name] = l
		}
		l.uses++
		acquired = append(acquired, v.Name)
	}
	return func() { e.volumeMu.Lock(); defer e.volumeMu.Unlock(); releaseLocked() }, nil
}

func (e *engine) formatVolume(disk string) error {
	template := filepath.Join(e.root, "root-templates", "empty-ext4-2g-v1.disk")
	if err := unix.Clonefile(template, disk, 0); err == nil {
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
		real, err := filepath.EvalSymlinks(v.Name)
		if err != nil {
			releaseLocked()
			return nil, err
		}
		info, err := os.Stat(real)
		if err != nil || !info.IsDir() {
			releaseLocked()
			return nil, fmt.Errorf("invalid bind directory: %s", v.Name)
		}
		slot := -1
		for j, s := range m.binds {
			if s.refs > 0 && s.path == real && s.ro == v.ReadOnly {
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
			if err := atomicJSON(filepath.Join(dir, fmt.Sprint(slot)), object{"path": real, "readOnly": v.ReadOnly, "key": key}); err != nil {
				releaseLocked()
				return nil, err
			}
			*s = bindSlot{path: real, ro: v.ReadOnly, key: key}
		}
		s.refs++
		slots = append(slots, slot)
		volumes[i].Name = s.key
		volumes[i].Slot = slot
	}
	return func() { m.mu.Lock(); defer m.mu.Unlock(); releaseLocked() }, nil
}
