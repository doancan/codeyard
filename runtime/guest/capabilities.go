package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"

	"golang.org/x/sys/unix"
)

func dropBoundingSet(mask uint64) error {
	data, err := os.ReadFile("/proc/sys/kernel/cap_last_cap")
	if err != nil {
		return err
	}
	last, err := strconv.ParseUint(strings.TrimSpace(string(data)), 10, 32)
	if err != nil {
		return err
	}
	for bit := uint64(0); bit <= last; bit++ {
		if mask == ^uint64(0) || mask&(uint64(1)<<bit) != 0 {
			if err := unix.Prctl(unix.PR_CAPBSET_DROP, uintptr(bit), 0, 0, 0); err != nil {
				return fmt.Errorf("drop bounding capability %d: %w", bit, err)
			}
		}
	}
	return nil
}

// Complete chroot and identity setup before relinquishing their capabilities.
func dropProcessCapabilities(mask uint64) error {
	header := unix.CapUserHeader{Version: unix.LINUX_CAPABILITY_VERSION_3}
	var words [2]unix.CapUserData
	if err := unix.Capget(&header, &words[0]); err != nil {
		return err
	}
	for i := range words {
		bits := uint32(mask >> (32 * i))
		words[i].Effective &^= bits
		words[i].Permitted &^= bits
		words[i].Inheritable &^= bits
	}
	return unix.Capset(&header, &words[0])
}
