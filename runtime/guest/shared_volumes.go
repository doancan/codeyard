package main

import (
	"codeyard/runtime/shared"
	"fmt"
	"golang.org/x/sys/unix"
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
	if v.NFS != nil {
		return mountNFS(v)
	}
	if v.BindFile {
		return mountFileExport(v, false)
	}
	if v.Bind {
		base, release, err := mountSharedBind(v)
		if err != nil {
			return "", nil, err
		}
		path, releasePath, err := stageVolumeSubpath(base, v.Subpath)
		if err != nil {
			release()
			return "", nil, err
		}
		return path, func() { releasePath(); release() }, nil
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
		if v.DiskBind {
			defer func() {
				if volumeRefs[name] == 0 {
					_ = os.Remove(dir)
				}
			}()
		}
		if err := os.MkdirAll(dir, 0700); err != nil {
			return "", nil, err
		}
		source := filepath.Join("/volume-disks", name)
		if v.DiskBind {
			if bindSession != nil {
				return "", nil, fmt.Errorf("disk bind requires a VirtioFS device")
			}
			path, _, err := mountSharedBind(v)
			if err != nil {
				return "", nil, err
			}
			source = path
		}
		if err := mountDisk(filepath.Join(source, "ext4.disk"), dir); err != nil {
			return "", nil, err
		}
	}
	keep := false
	defer func() {
		if freshMount && !keep {
			_ = syscall.Unmount(dir, 0)
		}
	}()
	data, err := shared.VolumeDataDirectory(dir, false)
	if err != nil {
		return "", nil, err
	}
	data, releasePath, err := stageVolumeSubpath(data, v.Subpath)
	if err != nil {
		return "", nil, err
	}
	keep = true
	volumeRefs[name]++
	return data, func() {
		releasePath()
		mountsMu.Lock()
		defer mountsMu.Unlock()
		volumeRefs[name]--
		if volumeRefs[name] == 0 {
			if err := syscall.Unmount(dir, 0); err != nil {
				fmt.Fprintln(os.Stderr, "unmount volume", name, err)
			} else if v.DiskBind {
				_ = os.Remove(dir)
			}
			delete(volumeRefs, name)
		}
	}, nil
}

func mountSharedBind(v shared.Volume) (string, func(), error) {
	if len(v.Name) != 64 || filepath.Base(v.Name) != v.Name {
		return "", nil, fmt.Errorf("invalid bind identifier")
	}
	if bindSession != nil {
		return mountSerialBind(v)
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

func mountDisk(path, dir string) error {
	cmd := exec.Command("/bin/busybox", "mount", "-t", "ext4", "-o", "loop,nodev,nosuid", path, dir)
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("mount volume: %w: %s", err, out)
	}
	return nil
}

// Pin the selected inode before handing its path to runc. A concurrent rename
// inside the volume cannot redirect this mount after validation.
func stageVolumeSubpath(volume, subpath string) (string, func(), error) {
	if subpath == "" {
		return volume, func() {}, nil
	}
	if !filepath.IsLocal(subpath) || filepath.Clean(subpath) != subpath {
		return "", nil, fmt.Errorf("invalid volume subpath %q", subpath)
	}
	rootFD, err := unix.Open(volume, unix.O_PATH|unix.O_DIRECTORY|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
	if err != nil {
		return "", nil, err
	}
	defer unix.Close(rootFD)
	fd, err := unix.Openat2(rootFD, subpath, &unix.OpenHow{Flags: unix.O_PATH | unix.O_CLOEXEC, Resolve: unix.RESOLVE_BENEATH | unix.RESOLVE_NO_MAGICLINKS})
	if err != nil {
		return "", nil, fmt.Errorf("open volume subpath %q: %w", subpath, err)
	}
	file := os.NewFile(uintptr(fd), subpath)
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return "", nil, err
	}
	if !info.IsDir() && !info.Mode().IsRegular() {
		return "", nil, fmt.Errorf("invalid volume subpath type at %s", subpath)
	}
	dir, err := os.MkdirTemp("/run", "volume-subpath-")
	if err != nil {
		return "", nil, err
	}
	path := filepath.Join(dir, "entry")
	if info.IsDir() {
		err = os.Mkdir(path, 0700)
	} else {
		var f *os.File
		f, err = os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
		if err == nil {
			err = f.Close()
		}
	}
	if err == nil {
		err = unix.Mount(fmt.Sprintf("/proc/self/fd/%d", fd), path, "", unix.MS_BIND, "")
	}
	if err != nil {
		os.Remove(path)
		os.Remove(dir)
		return "", nil, err
	}
	return path, func() {
		if err := unix.Unmount(path, unix.MNT_DETACH); err != nil {
			fmt.Fprintln(os.Stderr, err)
			return
		}
		os.Remove(path)
		os.Remove(dir)
	}, nil
}
