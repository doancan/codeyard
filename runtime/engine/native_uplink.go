package main

import (
	"fmt"
	"io"
	"os"
	"os/exec"
	"strconv"
	"time"
)

// slirp runs in the engine namespace and configures a TAP in the supervisor
// namespace. Its exit pipe also closes if the engine disappears.
func startNativeUplink(pid int, workload io.WriteCloser) (func(), error) {
	ready, notify, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	defer ready.Close()
	defer notify.Close()
	exit, owner, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	defer exit.Close()
	cmd := exec.Command("slirp4netns", "--configure", "--enable-sandbox", "--enable-seccomp", "--disable-host-loopback", "--cidr="+qemuProjectNAT.String(), "--ready-fd=3", "--exit-fd=4", strconv.Itoa(pid), "cyuplink")
	cmd.ExtraFiles = []*os.File{notify, exit}
	var message nativeErrorOutput
	cmd.Stderr = &message
	if err := cmd.Start(); err != nil {
		owner.Close()
		return nil, fmt.Errorf("start native network uplink: %w", err)
	}
	notify.Close()
	ready.SetReadDeadline(time.Now().Add(10 * time.Second))
	var ack [1]byte
	if _, err := io.ReadFull(ready, ack[:]); err != nil {
		owner.Close()
		cmd.Process.Kill()
		cmd.Wait()
		return nil, fmt.Errorf("configure native network uplink: %w: %s", err, message)
	}
	if _, err := workload.Write([]byte{1}); err != nil {
		owner.Close()
		cmd.Process.Kill()
		cmd.Wait()
		return nil, err
	}
	done := make(chan struct{})
	go func() { cmd.Wait(); workload.Close(); close(done) }()
	return func() { owner.Close(); <-done }, nil
}

type nativeErrorOutput []byte

func (b *nativeErrorOutput) Write(p []byte) (int, error) {
	*b = append(*b, p[:min(len(p), 8192-len(*b))]...)
	return len(p), nil
}
