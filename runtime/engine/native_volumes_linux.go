package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"

	"codeyard/runtime/shared"
	oci "github.com/opencontainers/runtime-spec/specs-go"
	"golang.org/x/sys/unix"
)

// The supervisor keeps both the disk locks and the mount namespace alive until
// runc exits. The persistent bundle never contains a transient mount source.
func nativeLaunchBundle(root, dir string) (string, func(), error) {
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
			if err := unix.Unmount(path, 0); err != nil {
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
	writable := map[string]bool{}
	for _, m := range c.mounts() {
		if m.Type == "volume" && !m.ReadOnly {
			writable[m.Source] = true
		}
	}
	e := &engine{root: root}
	for _, m := range c.mounts() {
		if m.Type == "tmpfs" {
			continue
		}
		v, err := e.readVolume(m.Source)
		if err != nil {
			return "", nil, err
		}
		if len(v.Options) != 0 {
			return "", nil, fmt.Errorf("native backend requires plain local volumes")
		}
		source, found := sources[m.Source]
		if !found {
			diskDir := filepath.Join(root, "volumes", m.Source)
			lock, err := os.OpenFile(filepath.Join(diskDir, ".lock"), os.O_RDWR|syscall.O_NOFOLLOW, 0)
			if err != nil {
				return "", nil, err
			}
			locks = append(locks, lock)
			if err := unix.Flock(int(lock.Fd()), unix.LOCK_EX|unix.LOCK_NB); err != nil {
				return "", nil, fmt.Errorf("attach native volume %s: %w", m.Source, err)
			}
			target, err := os.MkdirTemp(stage, "disk-")
			if err != nil {
				return "", nil, err
			}
			options := "loop,nodev,nosuid"
			if !writable[m.Source] {
				options += ",ro"
			}
			cmd := exec.Command("mount", "-t", "ext4", "-o", options, "--", filepath.Join(diskDir, "ext4.disk"), target)
			if output, err := cmd.CombinedOutput(); err != nil {
				os.Remove(target)
				return "", nil, fmt.Errorf("mount native volume %s: %w: %s", m.Source, err, strings.TrimSpace(string(output)))
			}
			mounts = append(mounts, target)
			source, err = shared.VolumeDataDirectory(target, !writable[m.Source])
			if err != nil {
				return "", nil, err
			}
			sources[m.Source] = source
		}
		attachment := filepath.Join(stage, fmt.Sprintf("attachment-%d", len(mounts)))
		if err := pinNativeVolume(source, m.subpath(), attachment); err != nil {
			return "", nil, err
		}
		mounts = append(mounts, attachment)
		opts := []string{"bind", "nodev", "nosuid"}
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
func pinNativeVolume(source, subpath, attachment string) error {
	rootFD, err := unix.Open(source, unix.O_PATH|unix.O_DIRECTORY|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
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
		err = unix.Mount(fmt.Sprintf("/proc/self/fd/%d", fd), attachment, "", unix.MS_BIND, "")
	}
	if err != nil {
		os.Remove(attachment)
		return err
	}

	return nil
}
