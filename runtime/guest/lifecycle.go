package main

import (
	"codeyard/runtime/shared"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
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
	case "top":
		return listWorkloadProcesses(dir, op.Columns)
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

// Pin the proc directory and check membership before reading process details.
func workloadProcessRow(pid, group string, columns []string) ([]string, error) {
	proc, err := os.OpenRoot(filepath.Join("/proc", pid))
	if err != nil {
		return nil, err
	}
	defer proc.Close()
	membership, err := proc.ReadFile("cgroup")
	if err != nil {
		return nil, err
	}
	if !strings.Contains("\n"+string(membership), "\n0::"+strings.TrimPrefix(group, "/sys/fs/cgroup")+"\n") {
		return nil, os.ErrNotExist
	}
	comm, err := proc.ReadFile("comm")
	if err != nil {
		return nil, err
	}
	values := map[string]string{"pid": pid, "comm": strings.TrimSuffix(string(comm), "\n")}
	if len(columns) == 0 {
		return []string{pid, values["comm"]}, nil
	}
	status, err := proc.ReadFile("status")
	if err != nil {
		return nil, err
	}
	for line := range strings.SplitSeq(string(status), "\n") {
		key, rest, _ := strings.Cut(line, ":")
		fields := strings.Fields(rest)
		switch key {
		case "State", "PPid":
			if len(fields) > 0 {
				values[strings.ToLower(key)] = fields[0]
			}
		case "Uid", "Gid":
			if len(fields) > 1 {
				values[strings.ToLower(key)] = fields[1]
			}
		}
	}
	row := make([]string, len(columns))
	for i, name := range columns {
		if name == "args" && values[name] == "" {
			args, err := proc.ReadFile("cmdline")
			if err != nil {
				return nil, err
			}
			values[name] = strings.ReplaceAll(strings.TrimSuffix(string(args), "\x00"), "\x00", " ")
			if values[name] == "" {
				values[name] = "[" + values["comm"] + "]"
			}
		}
		row[i] = values[name]
	}
	return row, nil
}

func listWorkloadProcesses(dir string, columns []string) (reply shared.ControlReply) {
	read := func(path string) error {
		data, err := os.ReadFile(filepath.Join(path, "cgroup.procs"))
		if os.IsNotExist(err) {
			return nil
		}
		if err != nil {
			return err
		}
		for _, pid := range strings.Fields(string(data)) {
			row, err := workloadProcessRow(pid, path, columns)
			if err == nil {
				reply.Processes = append(reply.Processes, row)
			} else if !os.IsNotExist(err) && !errors.Is(err, syscall.ESRCH) {
				return err
			}

		}
		return nil
	}
	err := filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if os.IsNotExist(err) {
			return nil
		}
		if err != nil || !entry.IsDir() {
			return err
		}
		return read(path)
	})
	if err != nil {
		reply.Error = err.Error()
		return
	}
	return
}

// Wait for the kernel to finish freezing every task before acknowledging pause.
func dedicatedLifecycle(op *shared.Control) (reply shared.ControlReply) {
	const dir = "/sys/fs/cgroup/codeyard-workload"
	switch op.Action {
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
	case "top":
		if _, err := os.Stat("/codeyard-systemd-control"); err == nil {
			return listWorkloadProcesses(dir, op.Columns)
		}
		return listWorkloadProcesses(filepath.Join(dir, "processes"), op.Columns)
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
