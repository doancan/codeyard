// Package ociexec prepares and streams subprocesses in Linux OCI containers.
package ociexec

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

var terminals sync.Map

func Resize(id string, size [2]uint16) {
	if f, ok := terminals.Load(id); ok {
		raw, err := f.(*os.File).SyscallConn()
		if err == nil {
			raw.Control(func(fd uintptr) {
				unix.IoctlSetWinsize(int(fd), unix.TIOCSWINSZ, &unix.Winsize{Row: size[0], Col: size[1]})
			})
		}
	}
}

func ptyPair() (*os.File, *os.File, error) {
	fd, err := unix.Open("/dev/ptmx", unix.O_RDWR|unix.O_NOCTTY|unix.O_NONBLOCK|unix.O_CLOEXEC, 0)
	if err != nil {
		return nil, nil, err
	}
	p := os.NewFile(uintptr(fd), "/dev/ptmx")
	if err := unix.IoctlSetPointerInt(fd, unix.TIOCSPTLCK, 0); err != nil {
		p.Close()
		return nil, nil, err
	}
	index, err := unix.IoctlGetInt(fd, unix.TIOCGPTN)
	if err != nil {
		p.Close()
		return nil, nil, err
	}
	slave, err := os.OpenFile(fmt.Sprintf("/dev/pts/%d", index), os.O_RDWR|syscall.O_NOCTTY, 0)
	if err != nil {
		p.Close()
		return nil, nil, err
	}
	return p, slave, nil
}

func terminalSize(size [2]uint16) [2]uint16 {
	if size[0] == 0 || size[1] == 0 {
		return [2]uint16{24, 80}
	}
	return size
}

// InBundle derives an exec process from the container's effective OCI process.
func InBundle(base string, s *shared.Exec, run func(process string) (int, error)) (int, error) {
	data, err := os.ReadFile(filepath.Join(base, "config.json"))
	if err != nil {
		return 126, err
	}
	var spec struct{ Process map[string]any }
	if err = json.Unmarshal(data, &spec); err != nil {
		return 126, err
	}
	proc := spec.Process
	if proc == nil {
		return 126, fmt.Errorf("missing OCI process configuration")
	}
	proc["args"], proc["terminal"] = s.Cmd, s.Tty
	if s.Tty {
		size := terminalSize(s.ConsoleSize)
		proc["consoleSize"] = map[string]uint16{"height": size[0], "width": size[1]}
	}
	if len(s.Env) > 0 {
		attrs := map[string]string{}
		base, _ := proc["env"].([]any)
		for _, v := range base {
			entry, ok := v.(string)
			if !ok {
				return 126, fmt.Errorf("invalid OCI environment")
			}
			k, val, _ := strings.Cut(entry, "=")
			attrs[k] = val
		}
		for _, v := range s.Env {
			k, val, ok := strings.Cut(v, "=")
			if k == "" {
				return 126, fmt.Errorf("invalid environment")
			}
			if ok {
				attrs[k] = val
			} else {
				delete(attrs, k)
			}
		}
		values := []string{}
		for k, val := range attrs {
			values = append(values, k+"="+val)
		}
		proc["env"] = values
	}
	if s.WorkingDir != "" {
		proc["cwd"] = s.WorkingDir
	}
	if s.User != "" {
		user, err := ImageUser(filepath.Join(base, "rootfs"), s.User)
		if err != nil {
			return 126, err
		}
		proc["user"] = user
	}
	f, err := os.CreateTemp(base, "exec-")
	if err != nil {
		return 126, err
	}
	defer os.Remove(f.Name())
	err = errors.Join(json.NewEncoder(f).Encode(proc), f.Close())
	if err != nil {
		return 126, err
	}
	return run(f.Name())
}

func Run(cmd *exec.Cmd, s *shared.Exec, input *json.Decoder, stdout, stderr io.Writer) (int, error) {
	var err error
	var stdin io.WriteCloser
	var master, slave *os.File
	var done chan struct{}
	if s.Tty {
		master, slave, err = ptyPair()
		if err != nil {
			return 126, err
		}
		defer master.Close()
		defer slave.Close()
		terminals.Store(s.ID, master)
		defer terminals.Delete(s.ID)
		Resize(s.ID, terminalSize(s.ConsoleSize))
		cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true, Setctty: true}
		cmd.Stdin, cmd.Stdout, cmd.Stderr = slave, slave, slave
		stdin = master
	} else {
		if s.AttachStdin {
			stdin, err = cmd.StdinPipe()
			if err != nil {
				return 126, err
			}
		}
		if s.AttachStdout {
			cmd.Stdout = stdout
		}
		if s.AttachStderr {
			cmd.Stderr = stderr
		}
	}
	if err := cmd.Start(); err != nil {
		return 126, err
	}
	if slave != nil {
		slave.Close()
		done = make(chan struct{})
		go func() { io.Copy(stdout, master); close(done) }()
	}
	if stdin != nil && s.AttachStdin {
		go func() {
			for {
				var frame shared.Input
				if err := input.Decode(&frame); err != nil || frame.EOF {
					if s.Tty {
						stdin.Write([]byte{4})
					} else {
						stdin.Close()
					}
					return
				}
				if _, err := stdin.Write(frame.Data); err != nil {
					return
				}
			}
		}()
	}
	err = cmd.Wait()
	if done != nil {
		<-done
	}
	if cmd.ProcessState != nil && cmd.ProcessState.ExitCode() >= 0 {
		return cmd.ProcessState.ExitCode(), nil
	}
	return 126, err
}
