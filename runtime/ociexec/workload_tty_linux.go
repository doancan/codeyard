package ociexec

import (
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
"time"

	"golang.org/x/sys/unix"
)

// RunTerminal gives the command a controlling terminal. The control server can
// resize it through the slave path recorded outside the workload's rootfs.
func RunTerminal(cmd *exec.Cmd, dir string, size [2]uint16) error {
	master, slave, err := ptyPair()
	if err != nil {
		return err
	}
	defer master.Close()
	defer slave.Close()
	size = terminalSize(size)
	if err := unix.IoctlSetWinsize(int(slave.Fd()), unix.TIOCSWINSZ, &unix.Winsize{Row: size[0], Col: size[1]}); err != nil {
		return err
	}
	marker := filepath.Join(dir, "console.tty")
	if err := os.WriteFile(marker, []byte(slave.Name()), 0600); err != nil {
		return err
	}
	defer os.Remove(marker)
	input, output := cmd.Stdin, cmd.Stdout
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true, Setctty: true}
	cmd.Stdin, cmd.Stdout, cmd.Stderr = slave, slave, slave
	if err := cmd.Start(); err != nil {
		return err
	}
	slave.Close()
	if input != nil {
		go func() {
			if _, err := io.Copy(master, input); err == nil {
				master.Write([]byte{4})
			}
		}()
	}
	drained := make(chan struct{})
	go func() { io.Copy(output, master); close(drained) }()
	err = cmd.Wait()
	// A background descendant can keep the slave open after the main process
	// exits. Drain queued output without waiting indefinitely for that descendant.
	master.SetReadDeadline(time.Now().Add(2 * time.Second))
	<-drained
	return err
}

func ResizeTerminal(dir string, size [2]uint16) error {
	path, err := os.ReadFile(filepath.Join(dir, "console.tty"))
	if err != nil {
		return err
	}
	if filepath.Dir(string(path)) != "/dev/pts" {
		return fmt.Errorf("invalid terminal path")
	}
	f, err := os.OpenFile(string(path), os.O_RDONLY|syscall.O_NOCTTY, 0)
	if err != nil {
		return err
	}
	defer f.Close()
	return unix.IoctlSetWinsize(int(f.Fd()), unix.TIOCSWINSZ, &unix.Winsize{Row: size[0], Col: size[1]})
}
