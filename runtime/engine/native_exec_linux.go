package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http/httputil"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"codeyard/runtime/ociexec"
	"codeyard/runtime/shared"
	oci "github.com/opencontainers/runtime-spec/specs-go"
	"golang.org/x/sys/unix"
)

// Use the same OCI terminal and console size that runc reads from the bundle.
func runNativeWorkload(cmd *exec.Cmd, bundle, controlDir string) error {
	data, err := os.ReadFile(filepath.Join(bundle, "config.json"))
	if err != nil {
		return err
	}
	var spec oci.Spec
	if err := json.Unmarshal(data, &spec); err != nil {
		return err
	}
	if spec.Process == nil {
		return fmt.Errorf("native OCI bundle has no process")
	}
	if !spec.Process.Terminal {
		return cmd.Run()
	}
	var size [2]uint16
	if box := spec.Process.ConsoleSize; box != nil {
		size = [2]uint16{uint16(box.Height), uint16(box.Width)}
	}
	return ociexec.RunTerminal(cmd, controlDir, size)
}

// Each run gets its own socket. A delayed request from a stopped container
// cannot attach to the next process started with the same container ID.
func nativeExecListener(root, id string, network bool) (string, func(), error) {
	dir := os.Getenv("CODEYARD_NATIVE_CONTROL_DIR")
	if dir == "" {
		return "", nil, fmt.Errorf("missing native control directory")
	}
	socket := filepath.Join(dir, "exec.sock")
	listener, err := net.Listen("unix", socket)
	if err != nil {
		os.Remove(dir)
		return "", nil, err
	}
	var links *nativeLinks
	release := func() {}
	if network {
		links = &nativeLinks{}
		release, err = links.start()
		if err != nil {
			listener.Close()
			return "", nil, err
		}
	}
	ctx, cancel := context.WithCancel(context.Background())
	var active sync.WaitGroup
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			active.Add(1)
			go func() {
				defer active.Done()
				serveNativeExec(ctx, conn, root, id, links)
			}()
		}
	}()
	return socket, func() {
		cancel()
		listener.Close()
		<-done
		active.Wait()
		release()
		os.Remove(dir)
	}, nil
}

type nativeExecStream struct {
	mu      *sync.Mutex
	encoder *json.Encoder
	name    string
}

func (s nativeExecStream) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.encoder.Encode(shared.Event{Stream: s.name, Data: p}); err != nil {
		return 0, err
	}
	return len(p), nil
}

func serveNativeExec(ctx context.Context, conn net.Conn, root, id string, links *nativeLinks) {
	defer conn.Close()
	stop := context.AfterFunc(ctx, func() { conn.Close() })
	defer stop()
	var req shared.Request
	header := json.NewDecoder(io.LimitReader(conn, 4<<20))
	if err := header.Decode(&req); err != nil {
		return
	}
	enc := json.NewEncoder(conn)
	var mu sync.Mutex
	stdout := nativeExecStream{&mu, enc, "stdout"}
	stderr := nativeExecStream{&mu, enc, "stderr"}
	body := io.MultiReader(header.Buffered(), conn)
	switch {
	case req.ID == id && req.Control != nil && req.Control.Action == "resize":
		var reply shared.ControlReply
		if err := ociexec.ResizeTerminal(filepath.Dir(conn.LocalAddr().String()), req.Control.Size); err != nil {
			reply.Error = err.Error()
		}
		enc.Encode(reply)
	case req.ID == id && req.Control != nil && req.Control.Action == "top":
		dir, err := nativeWorkloadGroup(filepath.Join(root, "containers", id), id)
		if err != nil {
			enc.Encode(shared.ControlReply{Error: err.Error()})
			return
		}
		enc.Encode(shared.WorkloadProcesses(dir, req.Control.Columns))
	case len(req.Stats) == 1 && req.Stats[0] == id:
		result := map[string]shared.Sample{}
		dir, err := nativeWorkloadGroup(filepath.Join(root, "containers", id), id)
		if err == nil {
			if sample, err := shared.WorkloadSample(dir); err == nil {
				result[id] = sample
			}
		}
		enc.Encode(result)
	case links != nil && req.ID == id && req.Control != nil:
		var reply shared.ControlReply
		if err := links.change(req.Control.Action, req.Control.Attachment); err != nil {
			reply.Error = err.Error()
		}
		enc.Encode(reply)
	case links != nil && req.ID == id && req.Forward != 0:
		address, lifetime := links.primaryAddress()
		if address == "" {
			return
		}
		ctx, cancelForward := context.WithCancel(ctx)
		defer cancelForward()
		stopForward := context.AfterFunc(lifetime, cancelForward)
		defer stopForward()
		network := "tcp4"
		if req.UDP {
			network = "udp4"
		}
		peer, err := (&net.Dialer{Timeout: 2 * time.Second}).DialContext(ctx, network, net.JoinHostPort(address, strconv.Itoa(int(req.Forward))))
		if err != nil {
			return
		}
		defer peer.Close()
		cancel := context.AfterFunc(ctx, func() { peer.Close() })
		defer cancel()
		if _, err := conn.Write([]byte{1}); err != nil {
			return
		}
		if req.UDP {
			shared.RelayDatagrams(peer, conn, conn)
			return
		}
		go func() { io.Copy(peer, conn); peer.(*net.TCPConn).CloseWrite() }()
		io.Copy(conn, peer)
	case req.ID == id && req.Probe != nil:
		enc.Encode(nativeHealthProbe(ctx, root, id, req.Probe))
	case req.Ping:
		enc.Encode(shared.Event{Stream: "exit"})
	case req.Resize != "":
		ociexec.Resize(req.Resize, req.Size)
	case req.ID == id && req.Archive != nil:
		op := req.Archive
		code, err := nativeArchive(ctx, root, id, *op, body, stdout, stderr)
		if err != nil {
			fmt.Fprintln(stderr, err)
		}
		enc.Encode(shared.Event{Stream: "exit", Code: code})
	case req.ID == id && req.Exec != nil && !req.Exec.Privileged && len(req.Exec.Cmd) > 0:
		s := req.Exec
		input := json.NewDecoder(body)
		code, err := ociexec.InBundle(filepath.Join(root, "containers", id, "native-bundle"), s, func(process string) (int, error) {
			cmd := nativeRuncContext(ctx, root, "exec", "--process", process, id)
			return ociexec.Run(cmd, s, input, stdout, stderr)
		})
		if err != nil {
			fmt.Fprintln(stderr, err)
		}
		enc.Encode(shared.Event{Stream: "exit", Code: code})
	}
}

// Execute the trusted helper by descriptor inside the live container's mount
// namespace. Its image needs neither tar nor a shell.
func nativeArchive(ctx context.Context, root, id string, op shared.Archive, body io.Reader, stdout, stderr io.Writer) (int, error) {
	helper, err := os.Open("/proc/self/exe")
	if err != nil {
		return 1, err
	}
	defer helper.Close()
	cmd := nativeRuncContext(ctx, root, "exec", "--cwd", "/", "--user", "0:0", "--preserve-fds", "1", id, "/proc/self/fd/3", "native-archive-path", op.Method, op.Path)
	cmd.ExtraFiles = []*os.File{helper}
	cmd.Stdout, cmd.Stderr = stdout, stderr
	if op.Method == "PUT" || op.Method == shared.ArchivePutOwned {
		cmd.Stdin = httputil.NewChunkedReader(body)
	}
	if err := cmd.Run(); err != nil {
		var exited *exec.ExitError
		if errors.As(err, &exited) && exited.ExitCode() == 44 {
			return 44, nil
		}
		return 1, err
	}
	return 0, nil
}

// Read the init process's cgroup as seen by the supervisor, including any
// delegation prefix supplied by its host. Only operate under the workload.
func nativeWorkloadGroup(dir, id string) (string, error) {
	pid, err := nativePID(dir)
	if err != nil {
		return "", err
	}
	data, err := os.ReadFile(fmt.Sprintf("/proc/%d/cgroup", pid))
	if err != nil {
		return "", err
	}
	for _, line := range strings.Split(string(data), "\n") {
		path, ok := strings.CutPrefix(line, "0::/")
		if !ok || !filepath.IsLocal(path) || filepath.Base(path) != id {
			continue
		}
		return filepath.Join("/sys/fs/cgroup", path), nil
	}
	return "", fmt.Errorf("native workload requires a delegated cgroup v2")
}

func nativeHealthProbe(ctx context.Context, root, id string, probe *shared.Probe) shared.ProbeResult {
	dir := filepath.Join(root, "containers", id)
	fail := func(err error) shared.ProbeResult { return shared.ProbeResult{ExitCode: -1, Output: err.Error()} }
	group, err := nativeWorkloadGroup(dir, id)
	if err != nil {
		return fail(err)
	}
	return shared.RunHealthProbe(ctx, group, probe, func(group string, output *os.File, run func(*exec.Cmd) (int, error)) (int, error) {
		helper, err := os.Open("/proc/self/exe")
		if err != nil {
			return -1, err
		}
		defer helper.Close()
		args := append([]string{"/proc/self/fd/3", "native-health-command"}, probe.Cmd...)
		return ociexec.InBundle(filepath.Join(dir, "native-bundle"), &shared.Exec{Cmd: args}, func(process string) (int, error) {
			cmd := nativeRunc(root, "exec", "--preserve-fds", "2", "--cgroup", group, "--process", process, id)
			cmd.ExtraFiles = []*os.File{helper, output}
			return run(cmd)
		})
	})
}

// Give the check its output descriptor directly. Background children can
// then hold stdout without keeping runc's internal stdio relay alive.
func nativeHealthCommand(args []string) error {
	syscall.CloseOnExec(3)
	for _, fd := range []int{1, 2} {
		if err := unix.Dup3(4, fd, 0); err != nil {
			return err
		}
	}
	unix.Close(4)
	path, err := exec.LookPath(args[0])
	if err != nil {
		return err
	}
	return syscall.Exec(path, args, os.Environ())
}
