package shared

import (
	"fmt"
	"slices"
	"strings"
)

// Linux UAPI capability numbers, in order from CAP_CHOWN (0).
var capabilityNames = []string{
	"CHOWN", "DAC_OVERRIDE", "DAC_READ_SEARCH", "FOWNER", "FSETID", "KILL", "SETGID", "SETUID",
	"SETPCAP", "LINUX_IMMUTABLE", "NET_BIND_SERVICE", "NET_BROADCAST", "NET_ADMIN", "NET_RAW",
	"IPC_LOCK", "IPC_OWNER", "SYS_MODULE", "SYS_RAWIO", "SYS_CHROOT", "SYS_PTRACE", "SYS_PACCT",
	"SYS_ADMIN", "SYS_BOOT", "SYS_NICE", "SYS_RESOURCE", "SYS_TIME", "SYS_TTY_CONFIG", "MKNOD",
	"LEASE", "AUDIT_WRITE", "AUDIT_CONTROL", "SETFCAP", "MAC_OVERRIDE", "MAC_ADMIN", "SYSLOG",
	"WAKE_ALARM", "BLOCK_SUSPEND", "AUDIT_READ", "PERFMON", "BPF", "CHECKPOINT_RESTORE",
}

func CapabilityMask(names []string) (uint64, error) {
	var mask uint64
	for _, raw := range names {
		name := strings.TrimPrefix(strings.ToUpper(raw), "CAP_")
		if name == "ALL" {
			mask = ^uint64(0)
			continue
		}
		bit := slices.Index(capabilityNames, name)
		if bit < 0 {
			return 0, fmt.Errorf("unknown Linux capability %q", raw)
		}
		mask |= uint64(1) << bit
	}
	return mask, nil
}
