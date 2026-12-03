package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"syscall"
)

// The desktop helper owns the per-store menu lock and can outlive an explicit stop.
func startMenu(exe, root, socket string, stopped bool) func() {
	contents := filepath.Dir(filepath.Dir(exe))
	helper := filepath.Join(contents, "Helpers", "Codeyard Runtime.app", "Contents", "MacOS", "codeyard-runtime-menu")
	args := []string{socket, filepath.Dir(contents)}
	if runtime.GOOS == "linux" {
		if os.Getenv("DISPLAY") == "" && os.Getenv("WAYLAND_DISPLAY") == "" {
			return func() {}
		}
		helper = filepath.Join(filepath.Dir(exe), "codeyard-runtime-menu")
		args = []string{socket}
	}
	if _, err := os.Stat(helper); err != nil {
		return func() {}
	}
	cmd := exec.Command(helper, args...)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+root, "CODEYARD_MENU_HELD="+strconv.FormatBool(stopped))
	// An offline menu can outlive a foreground CLI or login job. Its diagnostics
	// must not keep that caller's stderr pipe open.
	log, err := os.OpenFile(filepath.Join(root, "engine.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if err == nil {
		defer log.Close()
		cmd.Stderr = log
	}
	life, err := cmd.StdinPipe()
	if err == nil {
		err = cmd.Start()
	}
	if err != nil {
		if life != nil {
			life.Close()
		}
		fmt.Fprintln(os.Stderr, "runtime menu:", err)
		return func() {}
	}
	go cmd.Wait()
	return func() { life.Close() }
}
