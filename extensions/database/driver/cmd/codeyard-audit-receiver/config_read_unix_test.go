//go:build !windows

package main

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/unix"
)

func TestServingReceiverConfigRequiresAnOwnerProtectedDirectory(t *testing.T) {
	directory := t.TempDir()
	path := filepath.Join(directory, "config")
	payload := []byte(`{"version":1}`)
	if err := os.WriteFile(path, payload, 0o644); err != nil {
		t.Fatal(err)
	}
	for _, mode := range []os.FileMode{0o770, 0o777} {
		if err := os.Chmod(directory, mode); err != nil {
			t.Fatal(err)
		}
		if data, err := readReceiverConfig(path); err != nil || !bytes.Equal(data, payload) {
			t.Fatalf("offline verification lost access in directory mode %04o: %v", mode, err)
		}
		if data, err := readServingReceiverConfig(path); data != nil || !errors.Is(err, errReceiverConfigFile) {
			t.Fatalf("live serving allowed a writable directory (%04o): %v", mode, err)
		}
	}
	for _, mode := range []os.FileMode{0o700, 0o755} {
		if err := os.Chmod(directory, mode); err != nil {
			t.Fatal(err)
		}
		if data, err := readServingReceiverConfig(path); err != nil || !bytes.Equal(data, payload) {
			t.Fatalf("live serving refused a protected directory (%04o): %v", mode, err)
		}
	}
}

func TestReceiverConfigFIFOIsRefusedAndAnchoredOpenDoesNotBlock(t *testing.T) {
	directory := t.TempDir()
	path := filepath.Join(directory, "config")
	if err := unix.Mkfifo(path, 0o600); err != nil {
		t.Fatal(err)
	}
	if data, err := readReceiverConfig(path); data != nil || !errors.Is(err, errReceiverConfigFile) {
		t.Fatalf("FIFO config returned data or unexpected error: %v", err)
	}
	root, err := os.OpenRoot(directory)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	// Directly exercise the anchored open after a regular file precheck
	// would have raced with the replacement. No writer opens this pipe.
	pipe, err := openReceiverConfigLeaf(root, filepath.Base(path))
	if err != nil {
		t.Fatal(err)
	}
	defer pipe.Close()
	info, err := pipe.Stat()
	if err != nil || validReceiverConfigFile(info) {
		t.Fatalf("FIFO was recognized as a valid config file: %v", err)
	}
}
