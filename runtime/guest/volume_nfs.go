package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

func mountNFS(v shared.Volume) (string, func(), error) {
	if out, err := exec.Command("/sbin/modprobe", "-a", "nfsv3", "nfsv4").CombinedOutput(); err != nil {
		return "", nil, fmt.Errorf("load NFS modules: %w: %s", err, out)
	}
	dir, err := os.MkdirTemp("/run", "nfs-")
	if err != nil {
		return "", nil, err
	}
	flags := uintptr(unix.MS_NODEV | unix.MS_NOSUID)
	if v.NFS.ReadOnly {
		flags |= unix.MS_RDONLY
	}
	if v.NFS.NoAtime {
		flags |= unix.MS_NOATIME
	}
	if err = unix.Mount(v.NFS.Device, dir, "nfs", flags, v.NFS.Options); err != nil {
		os.Remove(dir)
		return "", nil, fmt.Errorf("mount NFS export %s: %w", v.NFS.Device, err)
	}
	release := func() {
		if err := unix.Unmount(dir, unix.MNT_DETACH); err == nil {
			os.Remove(dir)
		}
	}
	selected, unpin, err := stageVolumeSubpath(dir, v.Subpath)
	if err != nil {
		release()
		return "", nil, err
	}
	return selected, func() { unpin(); release() }, nil
}

func mountDedicatedNFS() error {
	data, err := os.ReadFile(configPath)
	if err != nil {
		return err
	}
	var cfg struct{ CodeyardNFSVolumes []shared.Volume }
	if err = json.Unmarshal(data, &cfg); err != nil {
		return err
	}
	for _, v := range cfg.CodeyardNFSVolumes {
		if v.NFS == nil {
			return fmt.Errorf("missing NFS export")
		}
		src, release, err := mountNFS(v)
		if err != nil {
			return err
		}
		err = bindToWorkload(src, v.Target, v.ReadOnly)
		release()
		if err != nil {
			return err
		}
	}
	return nil
}
