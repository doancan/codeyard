package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"time"
)

const stoppedFile = "engine-stopped.json"
const resumeFile = "engine-resume.json"

func engineStopped(root string) (bool, error) {
	_, err := os.Stat(filepath.Join(root, stoppedFile))
	if os.IsNotExist(err) {
		return false, nil
	}
	return err == nil, err
}

// The stop marker also carries the IDs held for restart. Renaming it makes the
// same snapshot available to the next server across interrupted CLI starts.
func enginePower(root string, args []string) error {
	if len(args) != 1 || args[0] != "start" && args[0] != "stop" && args[0] != "restart" {
		return fmt.Errorf("usage: engine start | stop | restart | status [--json]")
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	lock, err := lockEngineStart(root)
	if err != nil {
		return err
	}
	defer lock.Close()
	if args[0] != "start" {
		if err := shutdownLocked(root, true); err != nil {
			return err
		}
		if args[0] == "stop" {
			return nil
		}
	}
	if err := os.Rename(filepath.Join(root, stoppedFile), filepath.Join(root, resumeFile)); err != nil && !os.IsNotExist(err) {
		return err
	}
	if err := startEngineLocked(root); err != nil {
		return err
	}
	return socketJSON(filepath.Join(root, "docker.sock"), guestBootTimeout(2*time.Minute))("POST", "/codeyard/engine-wake", nil, nil)
}

// Install the stop latch before checking the socket so a concurrent login
// launch cannot slip in while the store has no owner.
func latchEngineStop(root string) error {
	stopped, err := engineStopped(root)
	if err != nil || stopped {
		return err
	}
	if err := os.Rename(filepath.Join(root, resumeFile), filepath.Join(root, stoppedFile)); err == nil || !os.IsNotExist(err) {
		return err
	}
	// Without a live snapshot, the next explicit start uses normal restart policies.
	return atomicJSON(filepath.Join(root, stoppedFile), nil)
}

func shutdownLocked(root string, hold bool) error {
	if hold {
		if err := latchEngineStop(root); err != nil {
			return err
		}
	}
	socket := filepath.Join(root, "docker.sock")
	path := "/codeyard/shutdown"
	if hold {
		path += "?hold=1"
	}
	post := func() error { return socketJSON(socket, 5*time.Second)("POST", path, nil, nil) }
	if err := post(); err != nil {
		if !errors.Is(err, os.ErrNotExist) && !errors.Is(err, syscall.ECONNREFUSED) {
			return err
		}
		// A foreground launch may already own the store but not yet serve its socket.
		ready := func() bool { return readyEngine(root) }
		if err := waitForEngineOwner(root, ready); err != nil {
			return err
		}
		if !ready() {
			return nil
		}
		if err := post(); err != nil {
			return err
		}
	}
	return waitForEngineOwner(root, nil)
}

func (e *engine) wakeSharedVM() error {
	e.mu.Lock()
	defer e.mu.Unlock()
	if e.shuttingDown.Load() {
		return fmt.Errorf("engine is shutting down")
	}
	conn, err := e.shared.acquire(e)
	if err != nil {
		return err
	}
	conn.Close()
	e.shared.release()
	return nil
}

func (e *engine) holdRestarts() error {
	held := make(map[string]bool)
	for _, c := range e.containers {
		policy := c.Spec.HostConfig.RestartPolicy.Name
		if (c.Status == "running" || c.retry != nil) && (policy == "always" || policy == "unless-stopped" && !c.ManuallyStopped) {
			held[c.ID] = true
		}
	}
	return atomicJSON(filepath.Join(e.root, stoppedFile), held)
}

func (e *engine) resumePolicies() error {
	path := filepath.Join(e.root, resumeFile)
	data, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		e.restorePolicies(nil)
		return nil
	}
	if err != nil {
		return err
	}
	var held map[string]bool
	if err := json.Unmarshal(data, &held); err != nil {
		return fmt.Errorf("read engine restart list: %w", err)
	}
	if err := os.Remove(path); err != nil {
		return err
	}
	e.restorePolicies(held)
	return nil
}
