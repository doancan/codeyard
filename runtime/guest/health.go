package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"time"

	"codeyard/runtime/shared"
)

type probeOutput struct{ buffer bytes.Buffer }

func (o *probeOutput) Write(p []byte) (int, error) {
	o.buffer.Write(p[:min(len(p), 4096-o.buffer.Len())])
	return len(p), nil
}
func healthProbe(id string, probe *shared.Probe, dedicated bool) shared.ProbeResult {
	fail := func(err error) shared.ProbeResult { return shared.ProbeResult{ExitCode: -1, Output: err.Error()} }
	if probe.Timeout <= 0 || len(probe.Cmd) == 0 {
		return fail(fmt.Errorf("invalid health probe"))
	}
	parent := "/sys/fs/cgroup/codeyard-workload"
	if !dedicated {
		if _, ok := execBundles.Load(id); !ok {
			return fail(fmt.Errorf("workload unavailable"))
		}
		parent = filepath.Join("/sys/fs/cgroup", id)
	}
	group, err := os.MkdirTemp(parent, "probe-")
	if err != nil {
		return fail(err)
	}
	defer os.Remove(group)
	fd, err := os.Open(group)
	if err != nil {
		return fail(err)
	}
	defer fd.Close()
	kill := func() { _ = os.WriteFile(filepath.Join(group, "cgroup.kill"), []byte("1"), 0600) }
	defer kill()
	var output probeOutput
	run := func(cmd *exec.Cmd) (int, error) {
		// Put the launcher and its descendants in the probe cgroup from birth.
		cmd.SysProcAttr = &syscall.SysProcAttr{UseCgroupFD: true, CgroupFD: int(fd.Fd())}
		cmd.Stdout = &output
		cmd.Stderr = cmd.Stdout
		if err := cmd.Start(); err != nil {
			return -1, err
		}
		done := make(chan error, 1)
		go func() { done <- cmd.Wait() }()
		timer := time.NewTimer(probe.Timeout)
		defer timer.Stop()
		select {
		case err := <-done:
			if _, ok := err.(*exec.ExitError); ok {
				return cmd.ProcessState.ExitCode(), nil
			}
			return 0, err
		case <-timer.C:
			if err := os.WriteFile(filepath.Join(group, "cgroup.kill"), []byte("1"), 0600); err != nil {
				return -1, err
			}
			<-done
			return -1, fmt.Errorf("health check timed out after %s", probe.Timeout)
		}
	}
	s := shared.Exec{Cmd: probe.Cmd}
	var code int
	if dedicated {
		data, _ := json.Marshal(s)
		cmd := exec.Command("/codeyard-agent", "exec-child")
		cmd.Env = []string{"CODEYARD_EXEC=" + string(data), "CODEYARD_PROBE_GROUP=" + filepath.Base(group)}
		code, err = run(cmd)
	} else {
		code, err = execInContainer(id, &s, filepath.Base(group), run)
	}
	if err != nil {
		return fail(err)
	}
	return shared.ProbeResult{ExitCode: code, Output: output.buffer.String()}
}
