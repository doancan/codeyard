//go:build linux

package main

import (
	"bytes"
	"fmt"
	"log"
	"os"

	"golang.org/x/sys/unix"
)

func check() error {
	rw, err := os.OpenFile("/settings/config", os.O_RDWR, 0)
	if err != nil {
		return err
	}
	defer rw.Close()
	ro, err := os.Open("/view/config")
	if err != nil {
		return err
	}
	defer ro.Close()

	prot := unix.PROT_READ | unix.PROT_WRITE
	length := len("changed\n")
	if mapping, err := unix.Mmap(int(ro.Fd()), 0, length, prot, unix.MAP_SHARED); err != unix.EACCES {
		if err == nil {
			unix.Munmap(mapping)
		}
		return fmt.Errorf("writable shared mapping on read-only descriptor returned %v", err)
	}
	private, err := unix.Mmap(int(ro.Fd()), 0, length, prot, unix.MAP_PRIVATE)
	if err != nil {
		return err
	}
	copy(private, "private\n")
	if err := unix.Munmap(private); err != nil {
		return err
	}
	shared, err := unix.Mmap(int(rw.Fd()), 0, length, prot, unix.MAP_SHARED)
	if err != nil {
		return err
	}
	defer unix.Munmap(shared)
	if !bytes.Equal(shared, []byte("changed\n")) {
		return fmt.Errorf("unexpected initial shared mapping %q", shared)
	}
	copy(shared, "updated\n")
	return unix.Msync(shared, unix.MS_SYNC)
}

func main() {
	if err := check(); err != nil {
		log.Fatal(err)
	}
}
