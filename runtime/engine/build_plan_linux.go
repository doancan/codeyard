package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"syscall"
)

func plannerRSS(pid int) (uint64, error) {
	stat, err := os.ReadFile(fmt.Sprintf("/proc/%d/statm", pid))
	if err != nil {
		return 0, err
	}
	fields := strings.Fields(string(stat))
	if len(fields) < 2 {
		return 0, fmt.Errorf("invalid process memory statistics")
	}
	pages, err := strconv.ParseUint(fields[1], 10, 64)
	return pages * uint64(os.Getpagesize()), err
}

func peakPlannerRSS(usage *syscall.Rusage) uint64 { return uint64(usage.Maxrss) * 1024 }
