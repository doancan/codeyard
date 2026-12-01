package main

import (
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"time"
)

// Compose uses the same local Engine API as an external Docker client.
func ensureEngine(root string) error {
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	socket := filepath.Join(root, "docker.sock")
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	ready := func() bool {
		conn, err := net.DialTimeout("unix", socket, 150*time.Millisecond)
		if err != nil {
			return false
		}
		conn.Close()
		return true
	}
	if !ready() {
		// Concurrent editors may see a cold store at the same time.
		starter, err := os.OpenFile(filepath.Join(root, "start.lock"), os.O_CREATE|os.O_RDWR, 0600)
		if err != nil {
			return err
		}
		defer starter.Close()
		if err = syscall.Flock(int(starter.Fd()), syscall.LOCK_EX); err != nil {
			return err
		}
		if ready() {
			return nil
		}
		log, err := os.OpenFile(filepath.Join(root, "engine.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
		if err != nil {
			return err
		}
		server := exec.Command(exe, "serve")
		server.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
		server.Stdout, server.Stderr = log, log
		err = server.Start()
		log.Close()
		if err != nil {
			return err
		}
		server.Process.Release()
		deadline := time.Now().Add(5 * time.Second)
		for !ready() {
			if time.Now().After(deadline) {
				return fmt.Errorf("engine startup failed; see %s", filepath.Join(root, "engine.log"))
			}
			time.Sleep(50 * time.Millisecond)
		}
	}
	return nil
}
func compose(root string, args []string) error {
	if err := ensureEngine(root); err != nil {
		return err
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	socket := filepath.Join(root, "docker.sock")
	plugin := filepath.Join(filepath.Dir(exe), "codeyard-compose")
	os.Unsetenv("DOCKER_CONTEXT")
	os.Unsetenv("DOCKER_TLS_VERIFY")
	os.Setenv("DOCKER_HOST", "unix://"+socket)
	return syscall.Exec(plugin, append([]string{plugin}, args...), os.Environ())
}
