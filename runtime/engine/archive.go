package main

import (
	"codeyard/runtime/shared"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"syscall"
	"time"
)

// A maintenance guest mounts the container disk without starting its entrypoint
// or changing its lifecycle state. Stopped tmpfs mounts expose the underlying
// directory. Bind mounts and volumes require their backing storage.
func (c *container) archiveRootOnly() bool {
	h := c.Spec.HostConfig
	for _, m := range h.Mounts {
		if m.Type != "tmpfs" {
			return false
		}
	}
	return len(h.Binds) == 0
}

// Caller holds e.mu. All stopped filesystem operations share the same lifecycle lease.
func (e *engine) beginOfflineArchive(c *container) (func(), error) {
	if c.archiveDone != nil || c.restarting || c.retry != nil || c.snapshotting || e.shuttingDown.Load() {
		return nil, fmt.Errorf("container lifecycle operation in progress")
	}
	c.archiveDone = make(chan struct{})
	return func() {
		e.mu.Lock()
		defer e.mu.Unlock()
		close(c.archiveDone)
		c.archiveDone = nil
	}, nil
}

type archiveOperation func(shared.Request, string) error

func (e *engine) withOfflineArchive(ctx context.Context, c *container, export bool, use archiveOperation) (int, error) {
	if c.sharedGuest() {
		return e.withOfflineSharedArchive(c, export, use)
	}
	dir, err := os.MkdirTemp("/tmp", "cy-archive-")
	if err != nil {
		return 500, err
	}
	defer os.RemoveAll(dir)
	rootVolume := e.path(c, "root-volume")
	if err := os.MkdirAll(rootVolume, 0700); err != nil {
		return 500, err
	}
	socket := filepath.Join(dir, "control.sock")
	// Legacy inbox entries must be applied in the same mount view as at startup.
	inbox := e.path(c, "inbox")
	entries, err := os.ReadDir(inbox)
	if err != nil && !os.IsNotExist(err) {
		return 500, err
	}
	var launch spec
	var files []shared.Volume
	if !export || len(entries) > 0 {
		launch, files, err = e.fileBindSpec(c)
		defer e.releaseFileBinds(c)
		if err != nil {
			return 400, err
		}
	}
	args, err := launch.HostConfig.appendMountArgs([]string{"run"})
	if err != nil {
		return 400, err
	}
	settings := map[string]any{}
	launch.HostConfig.addStorageSettings(settings, files)
	settingsJSON, err := json.Marshal(settings)
	if err != nil {
		return 500, err
	}
	cmd := exec.Command(e.runner, append(args, c.ImageID)...)
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_MANAGED=1", "CODEYARD_RUNTIME_ARCHIVE_ONLY=1",
		"CODEYARD_RUNTIME_STORE="+e.root,
		"CODEYARD_RUNTIME_OVERRIDES="+string(settingsJSON), "CODEYARD_RUNTIME_MACHINE_HOME="+c.Spec.Labels[machineLabel+".home"],
		"CODEYARD_RUNTIME_CONTROL="+socket, "CODEYARD_RUNTIME_ROOT_VOLUME="+rootVolume)
	// Only a maintenance guest reading a remote export needs an uplink.
	if !slices.ContainsFunc(launch.HostConfig.Mounts, func(m mount) bool { return m.nfs != nil }) {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_NETWORK_NONE=1")
	}
	if c.Spec.HostConfig.ReadonlyRootfs {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_READONLY_ROOT=1")
	}
	if len(files) > 0 {
		port, err := e.attachFilePort(cmd)
		if err != nil {
			return 500, err
		}
		defer port.Close()
	}
	if len(entries) > 0 {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_INBOX="+inbox)
	}
	cmd.Stderr = os.Stderr
	lifetime, err := cmd.StdinPipe()
	if err != nil {
		return 500, err
	}
	defer lifetime.Close()
	if err := cmd.Start(); err != nil {
		return 500, err
	}
	done := make(chan struct{})
	go func() { cmd.Wait(); close(done) }()
	defer func() {
		cmd.Process.Signal(syscall.SIGTERM)
		select {
		case <-done:
		case <-time.After(10 * time.Second):
			lifetime.Close()
			<-done
		}
	}()
	if err := awaitGuest(ctx, socket, done); err != nil {
		return 503, err
	}
	return 500, use(shared.Request{ID: c.ID, Export: export}, socket)
}

func (e *engine) withOfflineSharedArchive(c *container, export bool, use archiveOperation) (int, error) {
	img, err := readImage(filepath.Join(e.root, "images"), c.ImageID)
	if err != nil {
		return 500, err
	}
	e.mu.Lock()
	vm := e.guestMachine(c)
	e.mu.Unlock()
	if err := e.prepareGuestImage(c, img); err != nil {
		return 500, err
	}
	rootID, err := e.sharedRoot(c, true)
	if err != nil {
		return 500, err
	}
	req := shared.Request{ID: c.ID, Export: export, RootID: rootID, ReadonlyRootfs: c.Spec.HostConfig.ReadonlyRootfs}
	if img.Disk != "" {
		req.Image = img.ID
	}
	if !export {
		launch, files, err := e.fileBindSpec(c)
		defer e.releaseFileBinds(c)
		if err != nil {
			return 400, err
		}
		volumes, err := sharedVolumes(launch.HostConfig)
		if err != nil {
			return 400, err
		}
		release, err := e.lockVolumes(vm, volumes)
		if err != nil {
			return 409, err
		}
		defer release()
		req.Volumes = append(volumes, files...)
	}
	e.mu.Lock()
	lease, err := vm.acquire(e)
	socket := vm.socket
	e.mu.Unlock()
	if err != nil {
		return 503, err
	}
	lease.Close()
	defer vm.release()
	unregister, err := vm.registerBinds(req.Volumes)
	if err != nil {
		return 409, err
	}
	defer unregister()
	return 500, use(req, socket)
}
