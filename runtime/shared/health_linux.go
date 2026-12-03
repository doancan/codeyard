package shared

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"time"
)

type probeOutput struct{ buffer bytes.Buffer }

func (o *probeOutput) Write(p []byte) (int, error) {
	o.buffer.Write(p[:min(len(p), 4096-o.buffer.Len())])
	return len(p), nil
}

// RunHealthProbe places the launcher and its descendants in a disposable
// workload sub-cgroup so timeout and shutdown can reap the entire check.
func RunHealthProbe(ctx context.Context, parent string, probe *Probe, launch func(group string, output *os.File, run func(*exec.Cmd) (int, error)) (int, error)) ProbeResult {
	fail := func(err error) ProbeResult { return ProbeResult{ExitCode: -1, Output: err.Error()} }
	if probe.Timeout <= 0 || len(probe.Cmd) == 0 {
		return fail(fmt.Errorf("invalid health probe"))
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
	killer, err := os.OpenFile(filepath.Join(group, "cgroup.kill"), os.O_WRONLY, 0)
	if err != nil {
		return fail(err)
	}
	defer killer.Close()
	var output probeOutput
	reader, writer, err := os.Pipe()
	if err != nil {
		return fail(err)
	}
	defer reader.Close()
	defer writer.Close()
	run := func(cmd *exec.Cmd) (int, error) {
		cmd.SysProcAttr = &syscall.SysProcAttr{UseCgroupFD: true, CgroupFD: int(fd.Fd())}
		cmd.Stdout, cmd.Stderr = writer, writer
		err := cmd.Start()
		writer.Close()
		if err != nil {
			return -1, err
		}
		drained := make(chan error, 1)
		go func() { _, err := io.Copy(&output, reader); drained <- err }()
		done := make(chan error, 1)
		go func() { done <- cmd.Wait() }()
		timer := time.NewTimer(probe.Timeout)
		defer timer.Stop()
		var finished bool
		select {
		case err = <-done:
			finished = true
		case <-ctx.Done():
			err = ctx.Err()
		case <-timer.C:
			err = fmt.Errorf("health check timed out after %s", probe.Timeout)
		}
		if _, killErr := killer.Write([]byte("1")); killErr != nil {
			cmd.Process.Kill()
			reader.Close()
			err = errors.Join(err, killErr)
		}
		if !finished {
			<-done
		}
		if readErr := <-drained; readErr != nil {
			return -1, errors.Join(err, readErr)
		}
		if _, ok := err.(*exec.ExitError); ok {
			return cmd.ProcessState.ExitCode(), nil
		}
		if err != nil {
			return -1, err
		}
		return 0, nil
	}
	code, err := launch(filepath.Base(group), writer, run)
	if err != nil {
		return fail(err)
	}
	return ProbeResult{ExitCode: code, Output: output.buffer.String()}
}
