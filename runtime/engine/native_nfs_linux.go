package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"syscall"
)

// Keep the supervisor in the workload network. Only the mount subprocess
// joins the engine network, retaining the supervisor's private mount namespace.
func attachNativeNFS(target string, options map[string]string, hostNet *os.File) error {
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	data, err := json.Marshal(options)
	if err != nil {
		return err
	}
	cmd := exec.Command(exe, "native-mount-nfs", target)
	if hostNet != nil {
		cmd = exec.Command("nsenter", "--net=/proc/self/fd/3", "--", exe, "native-mount-nfs", target)
		cmd.ExtraFiles = []*os.File{hostNet}
	}
	cmd.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGKILL}
	cmd.Stdin = bytes.NewReader(data)
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("attach NFS export: %w: %s", err, out)
	}
	return nil
}

func nativeMountNFS(target string) error {
	var options map[string]string
	if err := json.NewDecoder(os.Stdin).Decode(&options); err != nil {
		return err
	}
	export, err := parseNFSVolume(options, true)
	if err != nil {
		return err
	}
	return export.Mount(target)
}
