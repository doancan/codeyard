package main

import (
	"codeyard/runtime/shared"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"syscall"
	"time"
)

var mountsMu sync.Mutex
var volumeRefs = map[string]int{}

func mountSharedVolume(v shared.Volume) (string, func(), error) {
	if v.Bind {
		if len(v.Name) != 64 || filepath.Base(v.Name) != v.Name {
			return "", nil, fmt.Errorf("invalid bind identifier")
		}
		path := filepath.Join("/binds", fmt.Sprint(v.Slot), v.Name)
		deadline := time.Now().Add(5 * time.Second)
		for {
			info, err := os.Stat(path)
			if err == nil && info.IsDir() {
				return path, func() {}, nil
			}
			if time.Now().After(deadline) {
				return "", nil, fmt.Errorf("host bind did not become available")
			}
			time.Sleep(20 * time.Millisecond)
		}
	}
	mountsMu.Lock()
	defer mountsMu.Unlock()
	name := v.Name
	if name == "" || name == "." || name == ".." || filepath.Base(name) != name {
		return "", nil, fmt.Errorf("invalid volume name")
	}
	dir := filepath.Join("/run/volumes", name)
	freshMount := volumeRefs[name] == 0
	if freshMount {
		if err := os.MkdirAll(dir, 0700); err != nil {
			return "", nil, err
		}
		if err := mountDisk(filepath.Join("/volume-disks", name, "ext4.disk"), dir); err != nil {
			return "", nil, err
		}
	}
	keep := false
	defer func() {
		if freshMount && !keep {
			_ = syscall.Unmount(dir, 0)
		}
	}()
	data := filepath.Join(dir, "data")
	if info, err := os.Lstat(data); os.IsNotExist(err) {
		entries, err := os.ReadDir(dir)
		if err != nil {
			return "", nil, err
		}
		if len(entries) == 0 || len(entries) == 1 && entries[0].Name() == "lost+found" {
			if err := os.Mkdir(data, 0755); err != nil {
				return "", nil, err
			}
		} else {
			data = dir
		}
	} else if err != nil {
		return "", nil, err
	} else if !info.IsDir() {
		return "", nil, fmt.Errorf("invalid volume data directory")
	}
	keep = true
	volumeRefs[name]++
	return data, func() {
		mountsMu.Lock()
		defer mountsMu.Unlock()
		volumeRefs[name]--
		if volumeRefs[name] == 0 {
			if err := syscall.Unmount(dir, 0); err != nil {
				fmt.Fprintln(os.Stderr, "unmount volume", name, err)
			}
			delete(volumeRefs, name)
		}
	}, nil
}

func mountDisk(path, dir string) error {
	cmd := exec.Command("/bin/busybox", "mount", "-t", "ext4", "-o", "loop,nodev,nosuid", path, dir)
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("mount volume: %w: %s", err, out)
	}
	return nil
}
