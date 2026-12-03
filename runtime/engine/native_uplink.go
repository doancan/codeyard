package main

import (
	"fmt"
	"io"
	"os"
	"os/exec"

	"time"
)

// The engine lock serializes attach, detach and process exit for this run.
type nativeUplink struct {
	namespace *os.File
	workload  io.Closer
	stop      func()
}

func (u *nativeUplink) enable() error {
	if u.stop != nil {
		return nil
	}
	var err error
	u.stop, err = startNativeUplink(u.namespace, u.workload)
	return err
}
func (u *nativeUplink) disable() {
	if u.stop != nil {
		u.stop()
		u.stop = nil
	}
}
func (u *nativeUplink) close() {
	u.disable()
	u.namespace.Close()
}

// slirp runs in the engine namespace and configures a TAP in the supervisor
// namespace. Its exit pipe also closes if the engine disappears.
func startNativeUplink(namespace *os.File, workload io.Closer) (func(), error) {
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
	cmd := exec.Command("slirp4netns", "--configure", "--enable-sandbox", "--enable-seccomp", "--disable-host-loopback", "--cidr="+qemuProjectNAT.String(), "--ready-fd=3", "--exit-fd=4", "--netns-type=path", "/proc/self/fd/5", "cyuplink")
	cmd.ExtraFiles = []*os.File{notify, exit, namespace}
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
	stopping := make(chan struct{})
	done := make(chan struct{})
	go func() {
		cmd.Wait()
		select {
		case <-stopping:
		default:
			workload.Close()
		}
		close(done)
	}()
	return func() {
		close(stopping)
		owner.Close()
		<-done
	}, nil
}

type nativeErrorOutput []byte

func (b *nativeErrorOutput) Write(p []byte) (int, error) {
	*b = append(*b, p[:min(len(p), 8192-len(*b))]...)
	return len(p), nil
}
