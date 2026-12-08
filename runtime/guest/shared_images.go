package main

import (
	"encoding/hex"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
)

var unpackMu sync.Mutex

// Extract each verified host image once per VM. The tar process sees a private
// chroot with read-only Alpine tools and the new rootfs as its only writable data.
func sharedImage(id string) (string, error) {
	if id == "" {
		return "/layers/alpine", nil
	}
	hexID, ok := strings.CutPrefix(id, "sha256:")
	if !ok || len(hexID) != 64 {
		return "", fmt.Errorf("invalid image digest")
	}
	if _, err := hex.DecodeString(hexID); err != nil {
		return "", err
	}
	dest := filepath.Join("/layers/cache", hexID)
	unpackMu.Lock()
	defer unpackMu.Unlock()
	if info, err := os.Stat(dest); err == nil && info.IsDir() {
		return dest, nil
	}
	archive, err := os.Open(filepath.Join("/images", hexID+".tar.gz.disk"))
	if err != nil {
		return "", err
	}
	defer archive.Close()
	staging, err := os.MkdirTemp("/layers/cache", ".unpack-")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(staging)
	for _, dir := range []string{"bin", "lib", "rootfs"} {
		path := filepath.Join(staging, dir)
		if err := os.Mkdir(path, 0755); err != nil {
			return "", err
		}
		if dir == "rootfs" {
			continue
		}
		if err := syscall.Mount(filepath.Join("/layers/alpine", dir), path, "", syscall.MS_BIND, ""); err != nil {
			return "", err
		}
		defer syscall.Unmount(path, syscall.MNT_DETACH)
		if err := syscall.Mount("", path, "", syscall.MS_BIND|syscall.MS_REMOUNT|syscall.MS_RDONLY|syscall.MS_NODEV|syscall.MS_NOSUID, ""); err != nil {
			return "", err
		}
	}
	cmd := exec.Command("/bin/busybox", "tar", "-xzpf", "-", "-C", "/rootfs")
	cmd.SysProcAttr = &syscall.SysProcAttr{Chroot: staging}
	cmd.Dir = "/"
	cmd.Env = []string{"PATH=/bin"}
	cmd.Stdin = archive
	if out, err := cmd.CombinedOutput(); err != nil {
		return "", fmt.Errorf("unpack image: %w: %s", err, out)
	}
	if err := os.Rename(filepath.Join(staging, "rootfs"), dest); err != nil {
		return "", err
	}
	return dest, nil
}
