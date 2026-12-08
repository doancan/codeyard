package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"golang.org/x/sys/unix"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

type diagnostic struct {
	Name   string `json:"name"`
	Status string `json:"status"`
	Detail string `json:"detail"`
	Action string `json:"action,omitempty"`
}

func guestFilesCheck(base string) diagnostic {
	guest := guestDirectory(base)
	files := []string{"Image", "initramfs", "shared-initramfs", "alpine.tar.gz"}
	if runtime.GOOS == "linux" {
		files = append(files, "amd64-initramfs")
		if runtime.GOARCH == "amd64" {
			files = append(files, "x86_64/Image", "x86_64/initramfs")
		}
	}
	for _, name := range files {
		path := filepath.Join(guest, name)
		info, err := os.Stat(path)
		if err != nil || !info.Mode().IsRegular() || info.Size() == 0 || unix.Access(path, unix.R_OK) != nil {
			return diagnostic{"guest", "error", "Missing, empty or unreadable guest file: " + path, "Restore the guest files from the matching runtime bundle."}
		}
	}
	return diagnostic{Name: "guest", Status: "ok", Detail: guest}
}

func engineCheck(root string) diagnostic {
	socket := filepath.Join(root, "docker.sock")
	info, err := os.Stat(socket)
	if errors.Is(err, os.ErrNotExist) {
		return diagnostic{"engine", "stopped", "No Engine socket at " + socket, "Run codeyard-runtime start."}
	}
	if err != nil {
		return diagnostic{"engine", "error", err.Error(), "Check access to the runtime store."}
	}
	if info.Mode()&os.ModeSocket == 0 {
		return diagnostic{"engine", "error", socket + " is not a Unix socket.", "Check CODEYARD_RUNTIME_STORE and its docker.sock entry."}
	}
	var version struct {
		Platform   struct{ Name string }
		ApiVersion string
	}
	err = socketJSON(socket, 2*time.Second)("GET", "/version", nil, &version)
	if err != nil {
		return diagnostic{"engine", "error", err.Error(), "Check engine.log in " + root + " and run codeyard-runtime start."}
	}
	if version.Platform.Name != "Codeyard Runtime" || version.ApiVersion == "" {
		return diagnostic{"engine", "error", "Socket did not identify a Codeyard Engine.", "Select the Codeyard store with CODEYARD_RUNTIME_STORE."}
	}
	return diagnostic{Name: "engine", Status: "ok", Detail: "Docker API " + version.ApiVersion + " at " + socket}
}

func diagnosticChecks(root string) ([]diagnostic, error) {
	exe, err := os.Executable()
	if err != nil {
		return nil, err
	}
	base := filepath.Dir(exe)
	checks := []diagnostic{guestFilesCheck(base)}
	if runtime.GOOS == "darwin" {
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		out, err := exec.CommandContext(ctx, "/usr/sbin/sysctl", "-n", "kern.hv_support").Output()
		cancel()
		hv := diagnostic{Name: "hypervisor", Status: "ok", Detail: "Apple Silicon hardware virtualization available"}
		if err != nil || runtime.GOARCH != "arm64" || strings.TrimSpace(string(out)) != "1" {
			hv = diagnostic{"hypervisor", "error", "Apple Silicon hardware virtualization unavailable.", "Use a supported Apple Silicon host with virtualization available."}
		}
		checks = append(checks, hv)
	} else {
		type dependency struct{ name, install string }
		deps := []dependency{
			{"python3", "Python 3"}, {"cpio", "GNU cpio"}, {"mke2fs", "e2fsprogs"}, {"qemu-system-aarch64", "QEMU for AArch64"},
		}
		if runtime.GOARCH == "amd64" {
			deps = append(deps, dependency{"qemu-system-x86_64", "QEMU for x86-64"})
		}
		for _, tool := range deps {
			name := tool.name
			path, err := exec.LookPath(name)
			if err != nil && name == "mke2fs" {
				for _, dir := range []string{"/usr/sbin", "/sbin"} {
					path, err = exec.LookPath(filepath.Join(dir, name))
					if err == nil {
						break
					}
				}
			}
			d := diagnostic{Name: name, Status: "ok", Detail: path}
			if err != nil {
				d = diagnostic{name, "error", "Executable unavailable: " + name, "Install " + tool.install + "."}
			}
			if strings.HasPrefix(name, "qemu-system-") && err == nil {
				accelerator := "TCG software emulation"
				native := (runtime.GOARCH == "arm64" && name == "qemu-system-aarch64") || (runtime.GOARCH == "amd64" && name == "qemu-system-x86_64")
				if native && unix.Access("/dev/kvm", unix.R_OK|unix.W_OK) == nil {
					accelerator = "KVM acceleration"
				}
				d.Detail += " (" + accelerator + ")"
			}
			checks = append(checks, d)
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	version, err := exec.CommandContext(ctx, filepath.Join(base, "codeyard-compose"), "version", "--short").Output()
	cancel()
	compose := diagnostic{Name: "compose", Status: "ok", Detail: strings.TrimSpace(string(version))}
	if err != nil || compose.Detail == "" {
		compose = diagnostic{"compose", "error", "Bundled Compose could not report its version.", "Restore codeyard-compose from the matching runtime bundle."}
	}
	return append(checks, compose, engineCheck(root)), nil
}

func doctor(root string, args []string) (int, error) {
	jsonOutput := len(args) == 1 && args[0] == "--json"
	if len(args) != 0 && !jsonOutput {
		return 0, fmt.Errorf("usage: codeyard-runtime doctor [--json]")
	}
	checks, err := diagnosticChecks(root)
	if err != nil {
		return 0, err
	}
	ready := true
	for _, d := range checks {
		if d.Status != "ok" {
			ready = false
		}
	}
	var outputErr error
	if jsonOutput {
		outputErr = json.NewEncoder(os.Stdout).Encode(struct {
			Ready  bool         `json:"ready"`
			Checks []diagnostic `json:"checks"`
		}{ready, checks})
	} else {
		for _, d := range checks {
			detail := d.Detail
			if d.Action != "" {
				detail += "  " + d.Action
			}
			if _, outputErr = fmt.Printf("%s  %s  %s\n", d.Status, d.Name, detail); outputErr != nil {
				break
			}
		}
	}
	if !ready {
		return 1, outputErr
	}
	return 0, outputErr
}
