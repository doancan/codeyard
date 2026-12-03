package main

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

var preparingBundles sync.Map // container ID to a channel closed after OCI bundle preparation
var execBundles sync.Map
var terminals sync.Map

func resizeExec(id string, size [2]uint16) {
	if f, ok := terminals.Load(id); ok {
		unix.IoctlSetWinsize(int(f.(*os.File).Fd()), unix.TIOCSWINSZ, &unix.Winsize{Row: size[0], Col: size[1]})
	}
}
func ptyPair() (*os.File, *os.File, error) {
	p, err := os.OpenFile("/dev/ptmx", os.O_RDWR|syscall.O_NOCTTY, 0)
	if err != nil {
		return nil, nil, err
	}
	if err := unix.IoctlSetPointerInt(int(p.Fd()), unix.TIOCSPTLCK, 0); err != nil {
		p.Close()
		return nil, nil, err
	}
	index, err := unix.IoctlGetInt(int(p.Fd()), unix.TIOCGPTN)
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
func execInContainer(id string, s *shared.Exec, group string, run func(*exec.Cmd) (int, error)) (int, error) {
	// Detached starts can race with image preparation and runc initialization.
	var base string
	deadline := time.Now().Add(5 * time.Second)
	for {
		if pending, ok := preparingBundles.Load(id); ok {
			<-pending.(chan struct{})
			if _, ready := execBundles.Load(id); !ready {
				return 126, fmt.Errorf("container stopped during preparation")
			}
			// Start the runc initialization deadline after cold image extraction.
			deadline = time.Now().Add(5 * time.Second)
		}
		if bundle, ok := execBundles.Load(id); ok {
			base = bundle.(workloadLayers).bundle
			if _, err := os.Stat(filepath.Join(base, "init.pid")); err == nil {
				break
			}
		} else if base != "" {
			return 126, fmt.Errorf("container has stopped")
		}
		if time.Now().After(deadline) {
			return 126, fmt.Errorf("container is not ready for exec")
		}
		time.Sleep(10 * time.Millisecond)
	}
	data, err := os.ReadFile(filepath.Join(base, "config.json"))
	if err != nil {
		return 126, err
	}
	var spec struct{ Process map[string]any }
	if err = json.Unmarshal(data, &spec); err != nil {
		return 126, err
	}
	proc := spec.Process
	proc["args"], proc["terminal"] = s.Cmd, s.Tty
	if len(s.Env) > 0 {
		attrs := map[string]string{}
		for _, v := range proc["env"].([]any) {
			k, val, _ := strings.Cut(v.(string), "=")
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
		user, err := imageUser(filepath.Join(base, "rootfs"), s.User)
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
	err = json.NewEncoder(f).Encode(proc)
	f.Close()
	if err != nil {
		return 126, err
	}
	args := []string{"exec", "--process", f.Name()}
	if group != "" {
		args = append(args, "--cgroup", group)
	}
	return run(exec.Command("/runc", append(args, id)...))
}
func runExec(cmd *exec.Cmd, s *shared.Exec, input *json.Decoder, out *eventWriter) (int, error) {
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
		resizeExec(s.ID, s.ConsoleSize)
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
			cmd.Stdout = outputStream{out, "stdout"}
		}
		if s.AttachStderr {
			cmd.Stderr = outputStream{out, "stderr"}
		}
	}
	if err := cmd.Start(); err != nil {
		return 126, err
	}
	if slave != nil {
		slave.Close()
		done = make(chan struct{})
		go func() { io.Copy(outputStream{out, "stdout"}, master); close(done) }()
	}
	if stdin != nil {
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
