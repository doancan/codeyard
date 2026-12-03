package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"syscall"
)

// Only the server holding engine.lock owns a status item. Headless and
// unpackaged builds can serve their socket without a GUI companion.
func startMenu(exe, root, socket string) func() {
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
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+root)
	cmd.Stderr = os.Stderr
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
