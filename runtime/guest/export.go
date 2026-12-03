package main

import (
	"codeyard/runtime/shared/fsarchive"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"

	"codeyard/runtime/shared"
)

// The parent opens the merged overlay before the workload can stop. The child
// inherits that mount, then changes root before inspecting any image paths.
func exportWorkload(req shared.Request, dedicated bool, out *eventWriter) error {
	// The dedicated disk is visible here without the mounts attached to /workload.
	path := "/container-disk/rootfs"
	if !dedicated {
		if req.RootID != "" {
			_, err := withWorkloadLayers(req, func(layers workloadLayers) (int, error) {
				return 0, exportDirectory(filepath.Join(layers.bundle, "rootfs"), out)
			})
			return err
		}
		value, ok := execBundles.Load(req.ID)
		if !ok {
			return fmt.Errorf("container filesystem is unavailable")
		}
		path = filepath.Join(value.(workloadLayers).bundle, "rootfs")
	}
	return exportDirectory(path, out)
}

func exportDirectory(path string, out *eventWriter) error {
	root, err := os.Open(path)
	if err != nil {
		return err
	}
	defer root.Close()
	cmd := exec.Command("/codeyard-agent", "export-root")
	cmd.ExtraFiles = []*os.File{root}
	cmd.Stdout = outputStream{out, "stdout"}
	cmd.Stderr = outputStream{out, "stderr"}
	return cmd.Run()
}

func exportRoot() error {
	if err := syscall.Fchdir(3); err != nil {
		return err
	}
	if err := syscall.Chroot("."); err != nil {
		return err
	}
	syscall.Close(3)
	if err := os.Chdir("/"); err != nil {
		return err
	}
	return fsarchive.Write(".", false)
}

func serveExport(req shared.Request, dedicated bool, out *eventWriter) {
	if err := exportWorkload(req, dedicated, out); err != nil {
		out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error())})
		out.send(shared.Event{Stream: "exit", Code: 1})
		return
	}
	out.send(shared.Event{Stream: "exit"})
}
