package main

import (
	"cmp"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"

	oci "github.com/opencontainers/runtime-spec/specs-go"
	"golang.org/x/sys/unix"
)

// The supervisor keeps both the disk locks and the mount namespace alive until
// runc exits. The persistent bundle never contains a transient mount source.
func nativeLaunchBundle(root, dir string, hostNet *os.File) (string, func(), error) {
	var c container
	state, err := os.ReadFile(filepath.Join(dir, "state.json"))
	if err != nil {
		return "", nil, err
	}
	if err := json.Unmarshal(state, &c); err != nil {
		return "", nil, err
	}
	base := filepath.Join(dir, "native-bundle")
	if c.archiveRootOnly() {
		return base, func() {}, nil
	}
	raw, err := os.ReadFile(filepath.Join(base, "config.json"))
	if err != nil {
		return "", nil, err
	}
	var spec oci.Spec
	if err := json.Unmarshal(raw, &spec); err != nil {
		return "", nil, err
	}
	stage, err := os.MkdirTemp(dir, ".native-volumes-")
	if err != nil {
		return "", nil, err
	}
	var locks []*os.File
	var mounts []string
	release := func() {
		for i := len(mounts) - 1; i >= 0; i-- {
			path := mounts[i]
			if err := unix.Unmount(path, unix.MNT_DETACH); err != nil {
				fmt.Fprintln(os.Stderr, "unmount native volume:", err)
			}
			os.Remove(path)
		}
		for _, f := range locks {
			f.Close()
		}
		os.Remove(filepath.Join(stage, "config.json"))
		os.Remove(stage)
	}
	ok := false
	defer func() {
		if !ok {
			release()
		}
	}()
	sources := map[string]string{}
	e := &engine{root: root}
	// Attach parent paths first so nested container mounts survive both a
	// live startup and reconstruction for an offline file operation.
	requested := c.mounts()
	slices.SortStableFunc(requested, func(a, b mount) int { return cmp.Compare(strings.Count(a.Target, "/"), strings.Count(b.Target, "/")) })
	for _, m := range requested {
		if m.Type == "tmpfs" {
			continue
		}
		var driver volume
		if m.Type == "volume" {
			driver, err = e.readVolume(m.Source)
			if err != nil {
				return "", nil, err
			}
			m, err = resolveDriverMount(m, driver, false)
			if err != nil {
				return "", nil, err
			}
		}
		source := m.Source
		recursive := m.Type == "bind" && (m.BindOptions == nil || !m.BindOptions.NonRecursive)
		if m.Type == "bind" {
			if m.BindOptions != nil && m.BindOptions.CreateMountpoint {
				if _, err := os.Stat(source); os.IsNotExist(err) {
					if err := os.MkdirAll(source, 0755); err != nil {
						return "", nil, err
					}
				}
			}
		} else if existing, found := sources[m.Source]; found {
			source = existing
		} else {
			target, err := os.MkdirTemp(stage, "volume-")
			if err != nil {
				return "", nil, err
			}
			if m.nfs != nil {
				source = target
				err = attachNativeNFS(target, driver.Options, hostNet)
			} else {
				diskDir := filepath.Join(root, "volumes", m.Source)
				var lock *os.File
				lock, err = os.OpenFile(filepath.Join(diskDir, ".lock"), os.O_RDWR|syscall.O_NOFOLLOW, 0)
				if err == nil {
					locks = append(locks, lock)
					err = unix.Flock(int(lock.Fd()), unix.LOCK_SH|unix.LOCK_NB)
				}
				if err == nil {
					source, err = mountNativeVolume(diskDir, target)
				}
			}
			if err != nil {
				os.Remove(target)
				return "", nil, fmt.Errorf("mount native volume %s: %w", m.Source, err)
			}
			mounts = append(mounts, target)
			sources[m.Source] = source
		}
		attachment := filepath.Join(stage, fmt.Sprintf("attachment-%d", len(mounts)))
		if err := pinNativeVolume(source, m.subpath(), attachment, recursive, m.ReadOnly); err != nil {
			return "", nil, err
		}
		mounts = append(mounts, attachment)
		bind := "bind"
		if recursive {
			bind = "rbind"
		}
		opts := []string{bind, "nodev", "nosuid", "rprivate"}
		if m.ReadOnly {
			opts = append(opts, "ro")
		}
		spec.Mounts = append(spec.Mounts, oci.Mount{Type: "bind", Source: attachment, Destination: m.Target, Options: opts})
	}
	spec.Root.Path = filepath.Join(base, "rootfs")
	if err := atomicJSON(filepath.Join(stage, "config.json"), spec); err != nil {
		return "", nil, err
	}
	ok = true
	return stage, release, nil
}

// Bind the verified inode so a rename inside the disk cannot redirect runc.
func pinNativeVolume(source, subpath, attachment string, recursive, readOnly bool) error {
	rootFD, err := unix.Openat2(unix.AT_FDCWD, source, &unix.OpenHow{Flags: unix.O_PATH | unix.O_CLOEXEC, Resolve: unix.RESOLVE_NO_MAGICLINKS})
	if err != nil {
		return err
	}
	fd := rootFD
	if subpath != "" {
		fd, err = unix.Openat2(rootFD, subpath, &unix.OpenHow{Flags: unix.O_PATH | unix.O_CLOEXEC, Resolve: unix.RESOLVE_BENEATH | unix.RESOLVE_NO_MAGICLINKS})
		unix.Close(rootFD)
		if err != nil {
			return err
		}
	}
	pin := os.NewFile(uintptr(fd), source)
	defer pin.Close()
	info, err := pin.Stat()
	if err != nil {
		return err
	}

	if info.IsDir() {
		err = os.Mkdir(attachment, 0700)
	} else if info.Mode().IsRegular() {
		err = os.WriteFile(attachment, nil, 0600)
	} else {
		err = fmt.Errorf("volume mount source must be a directory or regular file")
	}
	if err == nil {
		err = attachNativeTree(fd, attachment, recursive, readOnly)
	}
	if err != nil {
		os.Remove(attachment)
		return err
	}

	return nil
}

func attachNativeTree(fd int, target string, recursive, readOnly bool) error {
	flags := uint(unix.AT_EMPTY_PATH)
	if recursive {
		flags |= unix.AT_RECURSIVE
	}
	tree, err := unix.OpenTree(fd, "", flags|unix.OPEN_TREE_CLONE|unix.OPEN_TREE_CLOEXEC)
	if err != nil {
		return err
	}
	defer unix.Close(tree)
	attrs := uint64(unix.MOUNT_ATTR_NODEV | unix.MOUNT_ATTR_NOSUID)
	if readOnly {
		attrs |= unix.MOUNT_ATTR_RDONLY
	}
	if err := unix.MountSetattr(tree, "", flags, &unix.MountAttr{Attr_set: attrs, Propagation: unix.MS_PRIVATE}); err != nil {
		return err
	}
	return unix.MoveMount(tree, "", unix.AT_FDCWD, target, unix.MOVE_MOUNT_F_EMPTY_PATH)
}
