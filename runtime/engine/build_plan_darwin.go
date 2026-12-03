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

//go:cgo_import_dynamic planner_sandbox_init sandbox_init "/usr/lib/libSystem.B.dylib"

var sandboxInitAddress uintptr

//go:linkname plannerLibcall syscall.syscall
func plannerLibcall(fn, a1, a2, a3 uintptr) (uintptr, uintptr, syscall.Errno)

var plannerProfile = []byte("(version 1)(deny default)\x00")

func confineNativePlanner() error {
	result, _, errno := plannerLibcall(sandboxInitAddress, uintptr(unsafe.Pointer(&plannerProfile[0])), 0, 0)
	if result != 0 {
		return fmt.Errorf("enter planner sandbox: %w", errno)
	}
	return nil
}
