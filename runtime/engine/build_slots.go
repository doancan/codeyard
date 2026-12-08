package main

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"syscall"
	"time"
)

func nativeBuildCapacity(cpus int, override string) int {
	if n, err := strconv.Atoi(override); err == nil && n > 0 {
		return n
	}
	return min(8, max(2, cpus))
}

type nativeBuildSlot struct {
	group, slot *os.File
}

func (s nativeBuildSlot) close() {
	s.slot.Close()
	s.group.Close()
}

func waitForBuildSlot(ctx context.Context) error {
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-time.After(50 * time.Millisecond):
		return nil
	}
}

// The first builder in an idle store sets the group's capacity. All active
// and waiting processes hold a shared lock so overlapping CLI invocations
// observe the same capacity even when their environments differ.
func joinBuildGroup(ctx context.Context, group *os.File, capacity int) (int, error) {
	var data [8]byte
	fd := int(group.Fd())
	for ctx.Err() == nil {
		err := syscall.Flock(fd, syscall.LOCK_EX|syscall.LOCK_NB)
		if err == nil {
			binary.LittleEndian.PutUint64(data[:], uint64(capacity))
			if _, err = group.WriteAt(data[:], 0); err != nil {
				return 0, err
			}
		} else if !errors.Is(err, syscall.EWOULDBLOCK) {
			return 0, err
		}
		// An exclusive-to-shared conversion may release the lock briefly.
		// Read the winning capacity only after acquiring the shared lock.
		err = syscall.Flock(fd, syscall.LOCK_SH|syscall.LOCK_NB)
		if err == nil {
			if _, err = group.ReadAt(data[:], 0); err == nil {
				n := binary.LittleEndian.Uint64(data[:])
				if n > 0 && n <= uint64(^uint(0)>>1) {
					return int(n), nil
				}
				return 0, fmt.Errorf("invalid native build capacity %d", n)
			}
			if !errors.Is(err, io.EOF) {
				return 0, err
			}
			// A first writer can exit before publishing its capacity.
			if err = syscall.Flock(fd, syscall.LOCK_UN); err != nil {
				return 0, err
			}
		} else if !errors.Is(err, syscall.EWOULDBLOCK) {
			return 0, err
		}
		if err := waitForBuildSlot(ctx); err != nil {
			return 0, err
		}
	}
	return 0, ctx.Err()
}

// Keep lock files linked across builds: unlinking a still-open inode could
// let two processes acquire the same logical slot on different files.
func tryNativeBuildSlot(ctx context.Context, dir string, capacity int) (*os.File, error) {
	for i := 0; i < capacity; i++ {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		slot, err := os.OpenFile(filepath.Join(dir, strconv.Itoa(i)+".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
		if err != nil {
			return nil, err
		}
		err = syscall.Flock(int(slot.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
		if err == nil {
			return slot, nil
		}
		slot.Close()
		if !errors.Is(err, syscall.EWOULDBLOCK) {
			return nil, err
		}
	}
	return nil, nil
}

func takeNativeBuildSlot(ctx context.Context, root string, waiting func(int)) (nativeBuildSlot, error) {
	dir := filepath.Join(root, "native-builds")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nativeBuildSlot{}, err
	}
	flags := os.O_CREATE | os.O_RDWR | syscall.O_NOFOLLOW
	group, err := os.OpenFile(filepath.Join(dir, "capacity.lock"), flags, 0600)
	if err != nil {
		return nativeBuildSlot{}, err
	}
	cpus := min(runtime.NumCPU(), runtime.GOMAXPROCS(0))
	capacity, err := joinBuildGroup(ctx, group, nativeBuildCapacity(cpus, os.Getenv("CODEYARD_RUNTIME_NATIVE_BUILDS")))
	for err == nil {
		var slot *os.File
		slot, err = tryNativeBuildSlot(ctx, dir, capacity)
		if err != nil {
			break
		}
		if slot != nil {
			return nativeBuildSlot{group, slot}, nil
		}
		if waiting != nil {
			waiting(capacity)
			waiting = nil
		}
		err = waitForBuildSlot(ctx)
	}
	group.Close()
	return nativeBuildSlot{}, err
}
