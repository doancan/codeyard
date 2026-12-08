//go:build !linux

package main

import (
	"fmt"
	"os"
	"os/exec"
)

func runNativeWorkload(cmd *exec.Cmd, bundle, controlDir string) error {
	return fmt.Errorf("native workloads require Linux")
}

func nativeExecListener(root, id string, network bool) (string, func(), error) {
	return "", nil, fmt.Errorf("native exec requires Linux")
}

func nativeLaunchBundle(root, dir string, hostNet *os.File) (string, func(), error) {
	return "", nil, fmt.Errorf("native volumes require Linux")
}

func isolateNativeNetwork(cmd *exec.Cmd) {}

func nativeHealthCommand(args []string) error {
	return fmt.Errorf("native health checks require Linux")
}

func nativeMountNFS(target string) error { return fmt.Errorf("native NFS requires Linux") }

func nativeHostAddress() string { return "" }

func nativeIsolatedHosts(bundle, path string, entries []string) error {
	return fmt.Errorf("native hosts require Linux")
}
