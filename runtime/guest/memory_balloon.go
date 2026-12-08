package main

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// The macOS shared VM starts at 1 GiB. Lend 256 MiB to the host only
// after sustained headroom. Leave hysteresis wider than the balloon itself.
func sharedMemoryBalloon() {
	// sysfs prints negotiated feature bits with bit zero first. Only lend
	// memory when the guest can also deflate on OOM between samples.
	devices, _ := filepath.Glob("/sys/bus/virtio/drivers/virtio_balloon/virtio*/features")
	if len(devices) != 1 {
		return
	}
	features, err := os.ReadFile(devices[0])
	if err != nil || len(features) < 3 || features[2] != '1' {
		return
	}
	port, err := os.OpenFile("/dev/hvc1", os.O_WRONLY, 0)
	if err != nil {
		return
	}
	defer port.Close()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	lent := false
	high := 0
	for range ticker.C {
		data, err := os.ReadFile("/proc/meminfo")
		var available uint64
		if err == nil {
			for _, line := range strings.Split(string(data), "\n") {
				if raw, ok := strings.CutPrefix(line, "MemAvailable:"); ok {
					fields := strings.Fields(raw)
					if len(fields) == 2 && fields[1] == "kB" {
						available, _ = strconv.ParseUint(fields[0], 10, 64)
					}
					break
				}
			}
		}
		if available > 640*1024 && !lent {
			high++
		} else {
			high = 0
		}
		if !lent && high >= 10 {
			if _, err := port.Write([]byte{1}); err != nil {
				return
			}
			lent = true
		} else if lent && available < 320*1024 {
			if _, err := port.Write([]byte{2}); err != nil {
				return
			}
			lent = false
		}
	}
}
