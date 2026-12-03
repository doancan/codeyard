package shared

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"syscall"
)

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

func WorkloadProcesses(dir string, columns []string) (reply ControlReply) {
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
