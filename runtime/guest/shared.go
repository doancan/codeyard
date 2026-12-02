package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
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
	return guestListener(template, sharedPort)
}
func guestListener(template []byte, port uint32) error {
	fd, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	if err := unix.Bind(fd, &unix.SockaddrVM{CID: unix.VMADDR_CID_ANY, Port: port}); err != nil {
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
			if req.Resize != "" {
				resizeExec(req.Resize, req.Size)
				return
			}
			if req.Exec != nil {
				// The control header is bounded, stdin can continue for the life of the terminal.
				input := json.NewDecoder(io.MultiReader(dec.Buffered(), conn))
				out := &eventWriter{encoder: json.NewEncoder(conn)}
				var code int
				var err error
				if template == nil {
					cfg, _ := json.Marshal(req.Exec)
					cmd := exec.Command("/codeyard-agent", "exec-child")
					cmd.Env = []string{"CODEYARD_EXEC=" + string(cfg)}
					code, err = runExec(cmd, req.Exec, input, out)
				} else {
					code, err = execInContainer(req.ID, req.Exec, input, out)
				}
				if err != nil {
					out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error() + "\n")})
				}
				out.send(shared.Event{Stream: "exit", Code: code})
				return
			}
			if len(req.Stats) > 0 {
				_ = json.NewEncoder(conn).Encode(samples(req.Stats, template == nil))
				return
			}
			if template == nil {
				return
			}
			if req.Forward != 0 {
				forwardSharedPort(conn, req.ID, req.Forward)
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
					code, err = isolatedRun(ctx, term, template, req, out)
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

func isolatedRun(ctx context.Context, term <-chan struct{}, template []byte, req shared.Request, out *eventWriter) (int, error) {
	if len(req.Args) == 0 {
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
	upperBase := bundle
	if req.RootID != "" {
		digest, err := hex.DecodeString(req.RootID)
		if err != nil || len(digest) != 32 {
			return 125, fmt.Errorf("invalid root identifier")
		}
		upperBase = filepath.Join(bundle, "storage")
		if err := os.Mkdir(upperBase, 0700); err != nil {
			return 125, err
		}
		if err := mountDisk(filepath.Join("/root-disks", req.RootID, "ext4.disk"), upperBase); err != nil {
			return 125, err
		}
		defer unix.Unmount(upperBase, 0)
	}
	// OverlayFS takes the permissions of / from its upper directory.
	if err := os.MkdirAll(filepath.Join(upperBase, "upper"), 0755); err != nil {
		return 125, err
	}
	if err := os.MkdirAll(filepath.Join(upperBase, "work"), 0700); err != nil {
		return 125, err
	}
	if err := os.Mkdir(filepath.Join(bundle, "rootfs"), 0700); err != nil {
		return 125, err
	}
	layer, err := sharedImage(req.Image)
	if err != nil {
		return 125, err
	}
	root := filepath.Join(bundle, "rootfs")
	if err := unix.Mount("overlay", root, "overlay", 0, "lowerdir="+layer+",upperdir="+upperBase+"/upper,workdir="+upperBase+"/work"); err != nil {
		return 125, err
	}
	defer unix.Unmount(root, unix.MNT_DETACH)
	var config map[string]any
	if err := json.Unmarshal(template, &config); err != nil {
		return 125, err
	}
	for _, v := range req.Volumes {
		source, release, err := mountSharedVolume(v)
		if err != nil {
			return 125, err
		}
		defer release()
		options := []string{"bind", "nosuid", "nodev"}
		if v.ReadOnly {
			options = append(options, "ro")
		}
		config["mounts"] = append(config["mounts"].([]any), map[string]any{"type": "bind", "source": source, "destination": v.Target, "options": options})
	}
	config["root"] = map[string]any{"path": "rootfs", "readonly": false}
	proc := config["process"].(map[string]any)
	if req.User != "" {
		identity, err := imageUser(root, req.User)
		if err != nil {
			return 125, err
		}
		proc["user"] = identity
	}
	proc["args"], proc["terminal"], proc["noNewPrivileges"] = req.Args, false, true
	if len(req.Env) > 0 {
		env := []string{"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"}
		positions := map[string]int{"PATH": 0}
		for _, entry := range req.Env {
			key, _, ok := strings.Cut(entry, "=")
			if !ok || key == "" {
				return 125, fmt.Errorf("invalid environment entry")
			}
			if i, exists := positions[key]; exists {
				env[i] = entry
			} else {
				positions[key] = len(env)
				env = append(env, entry)
			}
		}
		proc["env"] = env
	}
	if req.WorkingDir != "" {
		if !filepath.IsAbs(req.WorkingDir) {
			return 125, fmt.Errorf("working directory must be absolute")
		}
		proc["cwd"] = req.WorkingDir
	}
	// Keep the OCI workload confined while allowing image entrypoints to prepare
	// writable directories and drop privileges before starting their service.
	caps := []string{"CAP_CHOWN", "CAP_DAC_OVERRIDE", "CAP_FOWNER", "CAP_FSETID", "CAP_KILL", "CAP_SETGID", "CAP_SETUID", "CAP_SETPCAP", "CAP_NET_BIND_SERVICE", "CAP_SYS_CHROOT", "CAP_SETFCAP"}
	proc["capabilities"] = map[string]any{"bounding": caps, "permitted": caps, "effective": caps}
	id := req.ID
	digest, idErr := hex.DecodeString(id)
	if idErr != nil || len(digest) != 32 {
		return 125, fmt.Errorf("invalid container ID")
	}
	config["hostname"] = id
	linux := config["linux"].(map[string]any)
	if req.Network != "" {
		ns, release, err := attachNetwork(req.ID, req.Network, req.Address, req.AdditionalNetworks)
		if err != nil {
			return 125, err
		}
		defer release()
		for _, raw := range linux["namespaces"].([]any) {
			entry := raw.(map[string]any)
			if entry["type"] == "network" {
				entry["path"] = ns
			}
		}
		fs, err := os.OpenRoot(root)
		if err != nil {
			return 125, err
		}
		err = fs.MkdirAll("etc", 0755)
		if err == nil {
			err = fs.Remove("etc/hosts")
			if os.IsNotExist(err) {
				err = nil
			}
		}
		if err == nil {
			if req.ProjectDNS {
				err = fs.Symlink("/run/codeyard-network/hosts", "etc/hosts")
			} else {
				err = fs.WriteFile("etc/hosts", []byte("127.0.0.1 localhost\n::1 localhost\n"+req.Address+" "+id[:12]+"\n"), 0644)
			}
		}
		if err == nil {
			if resolv, readErr := os.ReadFile("/resolv.conf"); readErr == nil {
				if un := fs.Remove("etc/resolv.conf"); un != nil && !os.IsNotExist(un) {
					err = un
				} else {
					err = fs.WriteFile("etc/resolv.conf", resolv, 0644)
				}
			}
		}
		fs.Close()
		if err != nil {
			return 125, err
		}
	}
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
	execBundles.Store(id, bundle)
	defer execBundles.Delete(id)
	cmd := exec.CommandContext(ctx, "/runc", "run", "--pid-file", filepath.Join(bundle, "init.pid"), "--bundle", bundle, id)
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
