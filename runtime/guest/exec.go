package main

import (
	"codeyard/runtime/ociexec"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"time"

	"codeyard/runtime/shared"
)

var preparingBundles sync.Map // container ID to a channel closed after OCI bundle preparation
var execBundles sync.Map

func execInContainer(id string, s *shared.Exec, group string, run func(*exec.Cmd) (int, error)) (int, error) {
	// Detached starts can race with image preparation and runc initialization.
	var base string
	deadline := time.Now().Add(5 * time.Second)
	for {
		if pending, ok := preparingBundles.Load(id); ok {
			<-pending.(chan struct{})
			if _, ready := execBundles.Load(id); !ready {
				return 126, fmt.Errorf("container stopped during preparation")
			}
			// Start the runc initialization deadline after cold image extraction.
			deadline = time.Now().Add(5 * time.Second)
		}
		if bundle, ok := execBundles.Load(id); ok {
			base = bundle.(workloadLayers).bundle
			if _, err := os.Stat(filepath.Join(base, "init.pid")); err == nil {
				break
			}
		} else if base != "" {
			return 126, fmt.Errorf("container has stopped")
		}
		if time.Now().After(deadline) {
			return 126, fmt.Errorf("container is not ready for exec")
		}
		time.Sleep(10 * time.Millisecond)
	}
	return ociexec.InBundle(base, s, func(process string) (int, error) {
		args := []string{"exec", "--process", process}
		if group != "" {
			args = append(args, "--cgroup", group)
		}
		return run(exec.Command("/runc", append(args, id)...))
	})
}
func runExec(cmd *exec.Cmd, s *shared.Exec, input *json.Decoder, out *eventWriter) (int, error) {
	return ociexec.Run(cmd, s, input, outputStream{out, "stdout"}, outputStream{out, "stderr"})
}
