package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"

	"codeyard/runtime/shared"
)

func healthProbe(id string, probe *shared.Probe, dedicated bool) shared.ProbeResult {
	fail := func(err error) shared.ProbeResult { return shared.ProbeResult{ExitCode: -1, Output: err.Error()} }
	parent := "/sys/fs/cgroup/codeyard-workload"
	if !dedicated {
		if _, ok := execBundles.Load(id); !ok {
			return fail(fmt.Errorf("workload unavailable"))
		}
		parent = filepath.Join("/sys/fs/cgroup", id)
	}
	return shared.RunHealthProbe(context.Background(), parent, probe, func(group string, _ *os.File, run func(*exec.Cmd) (int, error)) (int, error) {
		s := shared.Exec{Cmd: probe.Cmd}
		if dedicated {
			data, _ := json.Marshal(s)
			cmd := exec.Command("/codeyard-agent", "exec-child")
			cmd.Env = []string{"CODEYARD_EXEC=" + string(data), "CODEYARD_PROBE_GROUP=" + group}
			return run(cmd)
		}
		return execInContainer(id, &s, group, run)
	})
}
