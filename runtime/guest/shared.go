package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"time"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

const sharedPort = 131071

func sharedGuest() error {
	if err := os.MkdirAll("/run/oci", 0700); err != nil {
		return err
	}
	spec := exec.Command("/runc", "spec", "--bundle", "/run/oci")
	if output, err := spec.CombinedOutput(); err != nil {
		return fmt.Errorf("OCI spec: %w: %s", err, output)
	}
	template, err := os.ReadFile("/run/oci/config.json")
	if err != nil {
		return err
	}
	fd, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	if err := unix.Bind(fd, &unix.SockaddrVM{CID: unix.VMADDR_CID_ANY, Port: sharedPort}); err != nil {
		return err
	}
	if err := unix.Listen(fd, 32); err != nil {
		return err
	}
	slots := make(chan struct{}, 16)
	for {
		client, peer, err := unix.Accept4(fd, unix.SOCK_CLOEXEC)
		if err == unix.EINTR {
			continue
		}
		if err != nil {
			return err
		}
		addr, ok := peer.(*unix.SockaddrVM)
		if !ok || addr.CID != unix.VMADDR_CID_HOST {
			unix.Close(client)
			continue
		}
		go func() {
			conn := os.NewFile(uintptr(client), "guest-client")
			defer conn.Close()
			var req shared.Request
			dec := json.NewDecoder(io.LimitReader(conn, 4<<20))
			if err := dec.Decode(&req); err != nil {
				return
			}
			out := &eventWriter{encoder: json.NewEncoder(conn)}
			code := 0
			if !req.Ping {
				select {
				case slots <- struct{}{}:
					defer func() { <-slots }()
					ctx, cancel := context.WithCancel(context.Background())
					defer cancel()
					term := make(chan struct{}, 1)
					go func() {
						for {
							var signal shared.Signal
							if err := dec.Decode(&signal); err != nil || signal.Kill {
								cancel()
								return
							}
							select {
							case term <- struct{}{}:
							default:
							}
						}
					}()
					var err error
					code, err = isolatedRun(ctx, term, template, req.Args, out)
					if err != nil {
						out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error() + "\n")})
						code = 125
					}
				default:
					out.send(shared.Event{Stream: "stderr", Data: []byte("shared guest is busy\n")})
					code = 125
				}
			}
			out.send(shared.Event{Stream: "exit", Code: code})
			unix.Shutdown(client, unix.SHUT_RDWR)
		}()
	}
}

type eventWriter struct {
	mu      sync.Mutex
	encoder *json.Encoder
}

func (w *eventWriter) send(e shared.Event) error {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.encoder.Encode(e)
}

type outputStream struct {
	out  *eventWriter
	name string
}

func (s outputStream) Write(b []byte) (int, error) {
	if err := s.out.send(shared.Event{Stream: s.name, Data: b}); err != nil {
		return 0, err
	}
	return len(b), nil
}

func isolatedRun(ctx context.Context, term <-chan struct{}, template []byte, args []string, out *eventWriter) (int, error) {
	if len(args) == 0 {
		return 125, fmt.Errorf("missing command")
	}
	bundle, err := os.MkdirTemp("/run", "job-")
	if err != nil {
		return 125, err
	}
	defer os.RemoveAll(bundle)
	if err := unix.Mount("tmpfs", bundle, "tmpfs", unix.MS_NOSUID|unix.MS_NODEV, "size=64m,mode=0700"); err != nil {
		return 125, err
	}
	defer unix.Unmount(bundle, unix.MNT_DETACH)
	for _, sub := range []string{"upper", "work", "rootfs"} {
		if err := os.Mkdir(filepath.Join(bundle, sub), 0700); err != nil {
			return 125, err
		}
	}
	root := filepath.Join(bundle, "rootfs")
	if err := unix.Mount("overlay", root, "overlay", 0, "lowerdir=/layers/alpine,upperdir="+bundle+"/upper,workdir="+bundle+"/work"); err != nil {
		return 125, err
	}
	defer unix.Unmount(root, unix.MNT_DETACH)
	var config map[string]any
	if err := json.Unmarshal(template, &config); err != nil {
		return 125, err
	}
	config["root"] = map[string]any{"path": "rootfs", "readonly": false}
	proc := config["process"].(map[string]any)
	proc["args"], proc["terminal"], proc["noNewPrivileges"] = args, false, true
	proc["capabilities"] = map[string]any{}
	id := filepath.Base(bundle)
	config["hostname"] = id
	linux := config["linux"].(map[string]any)
	linux["cgroupsPath"] = "/" + id
	resources := linux["resources"].(map[string]any)
	resources["memory"] = map[string]any{"limit": 128 << 20}
	resources["pids"] = map[string]any{"limit": 128}
	data, err := json.Marshal(config)
	if err != nil {
		return 125, err
	}
	if err = os.WriteFile(filepath.Join(bundle, "config.json"), data, 0600); err != nil {
		return 125, err
	}
	cmd := exec.CommandContext(ctx, "/runc", "run", "--bundle", bundle, id)
	cmd.Stdout = outputStream{out, "stdout"}
	cmd.Stderr = outputStream{out, "stderr"}
	// Kill the OCI workload before releasing its writable layer on disconnect.
	cmd.Cancel = func() error {
		cleanup, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		exec.CommandContext(cleanup, "/runc", "kill", id, "KILL").Run()
		return cmd.Process.Kill()
	}
	cmd.WaitDelay = 2 * time.Second
	life, done := context.WithCancel(ctx)
	defer done()
	go func() {
		select {
		case <-life.Done():
			return
		case <-term:
		}
		deadline := time.Now().Add(10 * time.Second)
		for life.Err() == nil && time.Now().Before(deadline) {
			if exec.CommandContext(life, "/runc", "kill", id, "TERM").Run() == nil {
				break
			}
			time.Sleep(10 * time.Millisecond)
		}
		timer := time.NewTimer(time.Until(deadline))
		defer timer.Stop()
		select {
		case <-life.Done():
		case <-timer.C:
			exec.CommandContext(life, "/runc", "kill", id, "KILL").Run()
		}
	}()
	err = cmd.Run()
	if err != nil {
		cleanup, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		del := exec.CommandContext(cleanup, "/runc", "delete", "--force", id)

		del.Run()
		if cmd.ProcessState != nil && cmd.ProcessState.ExitCode() >= 0 {
			return cmd.ProcessState.ExitCode(), nil
		}
		return 125, err
	}
	return 0, nil
}
