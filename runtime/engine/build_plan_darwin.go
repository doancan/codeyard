package main

import (
	"fmt"
	"syscall"
	"unsafe"
)

func plannerRSS(pid int) (uint64, error) {
	// proc_info(PROC_INFO_CALL_PIDINFO, pid, PROC_PIDTASKINFO) fills
	// Darwin's 96-byte proc_taskinfo. Its second uint64 is pti_resident_size.
	var task [12]uint64
	n, _, errno := syscall.Syscall6(syscall.SYS_PROC_INFO, 2, uintptr(pid), 4, 0, uintptr(unsafe.Pointer(&task[0])), unsafe.Sizeof(task))
	if errno != 0 {
		return 0, errno
	}
	if n != unsafe.Sizeof(task) {
		return 0, fmt.Errorf("incomplete process task information")
	}
	return task[1], nil
}

func peakPlannerRSS(usage *syscall.Rusage) uint64 { return uint64(usage.Maxrss) }
