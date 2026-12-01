package main

import (
	"encoding/hex"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

func samples(ids []string, dedicated bool) map[string]shared.Sample {
	result := map[string]shared.Sample{}
	var boot unix.Timespec
	if unix.ClockGettime(unix.CLOCK_BOOTTIME, &boot) != nil {
		return result
	}
	for _, id := range ids {
		digest, err := hex.DecodeString(id)
		if err != nil || len(digest) != 32 {
			continue
		}
		dir := filepath.Join("/sys/fs/cgroup", id)
		if dedicated {
			dir = "/sys/fs/cgroup/codeyard-workload"
		}
		value := func(name string) (uint64, error) {
			data, err := os.ReadFile(filepath.Join(dir, name))
			if err != nil {
				return 0, err
			}
			return strconv.ParseUint(strings.TrimSpace(string(data)), 10, 64)
		}
		memory, err := value("memory.current")
		if err != nil {
			continue
		}
		limit, err := value("memory.max")
		if err != nil {
			if !dedicated {
				continue
			}
			var info unix.Sysinfo_t
			if unix.Sysinfo(&info) != nil {
				continue
			}
			limit = info.Totalram * uint64(info.Unit)
		}
		pids, err := value("pids.current")
		if err != nil {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, "cpu.stat"))
		if err != nil {
			continue
		}
		for _, line := range strings.Split(string(data), "\n") {
			raw, ok := strings.CutPrefix(line, "usage_usec ")
			if !ok {
				continue
			}
			micros, err := strconv.ParseUint(raw, 10, 64)
			if err == nil {
				result[id] = shared.Sample{CPU: micros * 1000, System: uint64(boot.Nano()), Memory: memory, Limit: limit, Pids: pids, Time: time.Now().UnixNano()}
			}
			break
		}
	}
	return result
}
