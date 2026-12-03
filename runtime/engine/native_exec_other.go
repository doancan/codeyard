//go:build !linux

package main

import (
	"fmt"
	"os/exec"
)

func nativeExecListener(root, id string, network bool) (string, func(), error) {
	return "", nil, fmt.Errorf("native exec requires Linux")
}

func nativeLaunchBundle(root, dir string) (string, func(), error) {
	return "", nil, fmt.Errorf("native volumes require Linux")
}

func isolateNativeNetwork(cmd *exec.Cmd) {}

func nativeHealthCommand(args []string) error {
	return fmt.Errorf("native health checks require Linux")
}
