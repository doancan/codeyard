package main

import (
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strconv"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

// Every native namespace mounts the same loop device and ext4 superblock.
// The disk's shared lease excludes VM kernels. This separate, short-lived
// lock serializes device assignment and initial data directory creation.
func mountNativeVolume(dir, target string) (string, error) {
	record, err := os.OpenFile(filepath.Join(dir, ".native-loop"), os.O_RDWR|os.O_CREATE|unix.O_NOFOLLOW, 0600)
	if err != nil {
		return "", err
	}
	defer record.Close()
	if err := unix.Flock(int(record.Fd()), unix.LOCK_EX); err != nil {
		return "", err
	}
	disk, err := os.OpenFile(filepath.Join(dir, "ext4.disk"), os.O_RDWR|unix.O_NOFOLLOW, 0)
	if err != nil {
		return "", err
	}
	defer disk.Close()
	device, err := nativeVolumeLoop(record, disk)
	if err != nil {
		return "", err
	}
	defer device.Close()
	if err := unix.Mount(device.Name(), target, "ext4", unix.MS_NODEV|unix.MS_NOSUID, ""); err != nil {
		return "", err
	}
	source, err := shared.VolumeDataDirectory(target, false)
	if err != nil {
		_ = unix.Unmount(target, 0)
	}
	return source, err
}

func nativeVolumeLoop(record, disk *os.File) (*os.File, error) {
	var backing unix.Stat_t
	if err := unix.Fstat(int(disk.Fd()), &backing); err != nil {
		return nil, err
	}
	buf, err := io.ReadAll(io.LimitReader(record, 32))
	if err != nil {
		return nil, err
	}
	if len(buf) > 0 {
		n, err := strconv.ParseUint(string(buf), 10, 31)
		if err != nil {
			return nil, fmt.Errorf("invalid native loop device record: %w", err)
		}
		device, err := os.Open(fmt.Sprintf("/dev/loop%d", n))
		if err == nil {
			info, statusErr := unix.IoctlLoopGetStatus64(int(device.Fd()))
			if statusErr == nil && info.Device == uint64(backing.Dev) && info.Inode == backing.Ino {
				if info.Offset != 0 || info.Sizelimit != 0 || info.Flags&unix.LO_FLAGS_AUTOCLEAR == 0 {
					device.Close()
					return nil, fmt.Errorf("unexpected configuration for volume loop device %d", n)
				}
				return device, nil
			}
			device.Close()
			if statusErr != nil && !errors.Is(statusErr, unix.ENXIO) {
				return nil, statusErr
			}
		} else if !os.IsNotExist(err) && !errors.Is(err, unix.ENXIO) {
			return nil, err
		}
	}
	control, err := os.OpenFile("/dev/loop-control", os.O_RDWR, 0)
	if err != nil {
		return nil, err
	}
	defer control.Close()
	for attempt := 0; attempt < 32; attempt++ {
		n, err := unix.IoctlRetInt(int(control.Fd()), unix.LOOP_CTL_GET_FREE)
		if err != nil {
			return nil, err
		}
		device, err := os.OpenFile(fmt.Sprintf("/dev/loop%d", n), os.O_RDWR, 0)
		if err != nil {
			return nil, err
		}
		// Record before configuring. If the supervisor dies during setup, the
		// next holder can recognize either the active device or a stale number.
		value := fmt.Sprintf("%010d", n)
		if _, err = record.WriteAt([]byte(value), 0); err != nil {
			device.Close()
			return nil, err
		}
		cfg := unix.LoopConfig{Fd: uint32(disk.Fd()), Info: unix.LoopInfo64{Flags: unix.LO_FLAGS_AUTOCLEAR}}
		err = unix.IoctlLoopConfigure(int(device.Fd()), &cfg)
		if err == nil {
			return device, nil
		}
		device.Close()
		if !errors.Is(err, unix.EBUSY) {
			return nil, err
		}
	}
	return nil, fmt.Errorf("could not reserve a free loop device")
}
