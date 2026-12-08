package shared

import (
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"golang.org/x/sys/unix"
)

// WorkloadSample reads cgroup v2 counters and the effective memory ceiling.
func WorkloadSample(dir string) (Sample, error) {
	var s Sample
	read := func(dir, name string) (string, error) {
		b, err := os.ReadFile(filepath.Join(dir, name))
		return strings.TrimSpace(string(b)), err
	}
	for name, dest := range map[string]*uint64{"memory.current": &s.Memory, "pids.current": &s.Pids} {
		raw, err := read(dir, name)
		if err != nil {
			return s, err
		}
		*dest, err = strconv.ParseUint(raw, 10, 64)
		if err != nil {
			return s, err
		}
	}
	var info unix.Sysinfo_t
	if err := unix.Sysinfo(&info); err != nil {
		return s, err
	}
	s.Limit = uint64(info.Totalram) * uint64(info.Unit)
	for group := dir; group != "/"; group = filepath.Dir(group) {
		raw, err := read(group, "memory.max")
		if group == "/sys/fs/cgroup" && os.IsNotExist(err) {
			break
		}
		if err != nil {
			return s, err
		}
		if raw != "max" {
			limit, err := strconv.ParseUint(raw, 10, 64)
			if err != nil {
				return s, err
			}
			s.Limit = min(s.Limit, limit)
		}
		if group == "/sys/fs/cgroup" {
			break
		}
	}
	cpu, err := read(dir, "cpu.stat")
	if err != nil {
		return s, err
	}
	usage := false
	for line := range strings.SplitSeq(cpu, "\n") {
		if raw, ok := strings.CutPrefix(line, "usage_usec "); ok {
			us, err := strconv.ParseUint(raw, 10, 64)
			if err != nil {
				return s, err
			}
			s.CPU = us * 1000
			usage = true
			break
		}
	}
	if !usage {
		return s, fmt.Errorf("missing cgroup CPU usage")
	}
	data, err := os.ReadFile("/proc/stat")
	if err != nil {
		return s, err
	}
	for line := range strings.SplitSeq(string(data), "\n") {
		fields := strings.Fields(line)
		if len(fields) == 0 || !strings.HasPrefix(fields[0], "cpu") {
			break
		}
		if fields[0] != "cpu" {
			s.OnlineCPUs++
			continue
		}
		// Linux exports USER_HZ ticks. Guest and guest_nice are included in user and nice.
		for _, raw := range fields[1:min(len(fields), 9)] {
			ticks, err := strconv.ParseUint(raw, 10, 64)
			if err != nil {
				return s, err
			}
			s.System += ticks * 10_000_000
		}
	}
	if s.OnlineCPUs == 0 {
		return s, fmt.Errorf("missing system CPU counters")
	}
	s.Time = time.Now().UnixNano()
	return s, nil
}
