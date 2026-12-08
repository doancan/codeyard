package main

import (
	"codeyard/runtime/ociexec"
	"codeyard/runtime/shared"
	"encoding/hex"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// Control only an active OCI bundle. Process listings come from that cgroup.
func lifecycle(id string, op *shared.Control) (reply shared.ControlReply) {
	raw, err := hex.DecodeString(id)
	if err != nil || len(raw) != 32 {
		reply.Error = "invalid container ID"
		return
	}
	bundle, ok := execBundles.Load(id)
	if !ok {
		reply.Error = "container has no active workload"
		return
	}
	dir := filepath.Join("/sys/fs/cgroup", id)
	switch op.Action {
	case "resize":
		if err := ociexec.ResizeTerminal(bundle.(workloadLayers).bundle, op.Size); err != nil {
			reply.Error = err.Error()
		}
	case "connect", "disconnect":
		if err := changeNetwork(id, op); err != nil {
			reply.Error = err.Error()
		}
	case "signal":
		if op.Signal < 1 || op.Signal > 64 {
			reply.Error = "invalid Linux signal"
			return
		}
		out, err := exec.Command("/runc", "kill", id, strconv.Itoa(op.Signal)).CombinedOutput()
		if err != nil {
			reply.Error = fmt.Sprintf("%v: %s", err, strings.TrimSpace(string(out)))
		}
	case "pause", "resume":
		out, err := exec.Command("/runc", op.Action, id).CombinedOutput()
		if err != nil {
			reply.Error = fmt.Sprintf("%v: %s", err, strings.TrimSpace(string(out)))
		}
	case "resources":
		return setWorkloadLimits(dir, op)
	case "memory":
		return setMemoryLimit(dir, op.Memory)
	case "changes":
		changes, err := bundle.(workloadLayers).changes()
		if err != nil {
			reply.Error = err.Error()
		} else {
			reply.Changes = changes
		}
	case "listeners":
		return shared.WorkloadListeners(dir)
	case "top":
		return shared.WorkloadProcesses(dir, op.Columns)
	default:
		reply.Error = "unsupported workload operation"
	}
	return
}

// Restore earlier cgroup writes if a later resource in the same update fails.
func setWorkloadLimits(dir string, op *shared.Control) (reply shared.ControlReply) {
	type setting struct {
		file, value string
		previous    []byte
	}
	var changes []setting
	if op.CPUWeight > 0 {
		changes = append(changes, setting{file: "cpu.weight", value: strconv.FormatInt(op.CPUWeight, 10)})
	}
	if op.CPUQuota > 0 {
		changes = append(changes, setting{file: "cpu.max", value: fmt.Sprintf("%d 100000", op.CPUQuota)})
	}
	if op.PidsLimit != nil {
		value := "max"
		if *op.PidsLimit > 0 {
			value = strconv.FormatInt(*op.PidsLimit, 10)
		}
		changes = append(changes, setting{file: "pids.max", value: value})
	}
	if op.Memory != 0 {
		if op.Memory < 6<<20 {
			reply.Error = "memory limit must be at least 6 MiB"
			return
		}
		changes = append(changes, setting{file: "memory.max", value: strconv.FormatInt(op.Memory, 10)})
	}
	for i := range changes {
		change := &changes[i]
		path := filepath.Join(dir, change.file)
		previous, err := os.ReadFile(path)
		if err == nil {
			change.previous = previous
			err = os.WriteFile(path, []byte(change.value), 0600)
		}
		if err != nil {
			reply.Error = err.Error()
			for j := i - 1; j >= 0; j-- {
				prior := changes[j]
				if restoreErr := os.WriteFile(filepath.Join(dir, prior.file), prior.previous, 0600); restoreErr != nil {
					reply.Error += "; rollback: " + restoreErr.Error()
				}
			}
			return
		}
	}
	return
}

func setMemoryLimit(dir string, limit int64) (reply shared.ControlReply) {
	if limit < 6<<20 {
		reply.Error = "memory limit must be at least 6 MiB"
		return
	}
	if err := os.WriteFile(filepath.Join(dir, "memory.max"), []byte(strconv.FormatInt(limit, 10)), 0600); err != nil {
		reply.Error = err.Error()
	}
	return
}

// Wait for the kernel to finish freezing every task before acknowledging pause.
func dedicatedLifecycle(op *shared.Control) (reply shared.ControlReply) {
	const dir = "/sys/fs/cgroup/codeyard-workload"
	switch op.Action {
	case "resize":
		if err := ociexec.ResizeTerminal("/", op.Size); err != nil {
			reply.Error = err.Error()
		}
	case "connect", "disconnect":
		if err := changeDedicatedPort(op); err != nil {
			reply.Error = err.Error()
		}
	case "signal":
		if op.Signal < 1 || op.Signal > 64 {
			reply.Error = "invalid Linux signal"
			return
		}
		data, err := os.ReadFile("/codeyard-main.pid")
		if err != nil {
			reply.Error = err.Error()
			return
		}
		pid, err := strconv.Atoi(string(data))
		if err != nil || pid < 1 {
			reply.Error = "invalid main workload PID"
			return
		}
		if err := syscall.Kill(pid, syscall.Signal(op.Signal)); err != nil {
			reply.Error = err.Error()
		}
	case "kill":
		// PID 1 waits for the main workload and syncs disks before reporting exit.
		if _, err := os.Stat("/codeyard-main.pid"); err != nil {
			reply.Error = "workload has not started"
			return
		}
		path := filepath.Join(dir, "cgroup.kill")
		if _, err := os.Stat("/codeyard-machine-kill"); err == nil {
			path = "/codeyard-machine-kill"
		}
		file, err := os.OpenFile(path, os.O_WRONLY|syscall.O_NONBLOCK, 0)
		if err == nil {
			_, err = file.WriteString("1\n")
			file.Close()
		}
		if err != nil {
			reply.Error = err.Error()
		}
	case "resources":
		return setWorkloadLimits(dir, op)
	case "memory":
		return setMemoryLimit(dir, op.Memory)
	case "listeners":
		if _, err := os.Stat("/codeyard-systemd-control"); err == nil {
			return shared.WorkloadListeners(dir)
		}
		return shared.WorkloadListeners(filepath.Join(dir, "processes"))
	case "top":
		if _, err := os.Stat("/codeyard-systemd-control"); err == nil {
			return shared.WorkloadProcesses(dir, op.Columns)
		}
		return shared.WorkloadProcesses(filepath.Join(dir, "processes"), op.Columns)
	case "pause", "resume":
		state := "0"
		if op.Action == "pause" {
			state = "1"
		}
		path := filepath.Join(dir, "cgroup.freeze")
		if err := os.WriteFile(path, []byte(state), 0600); err != nil {
			reply.Error = err.Error()
			return
		}
		deadline := time.Now().Add(2 * time.Second)
		for {
			data, err := os.ReadFile(filepath.Join(dir, "cgroup.events"))
			if err != nil {
				reply.Error = err.Error()
				break
			}
			if strings.Contains("\n"+string(data), "\nfrozen "+state+"\n") {
				return
			}
			if time.Now().After(deadline) {
				reply.Error = "workload freezer timed out"
				break
			}
			time.Sleep(10 * time.Millisecond)
		}
		previous := "0"
		if state == "0" {
			previous = "1"
		}
		if err := os.WriteFile(path, []byte(previous), 0600); err != nil {
			reply.Error += ": restoring freezer: " + err.Error()
		}
	default:
		reply.Error = "unsupported dedicated workload operation"
	}
	return
}
