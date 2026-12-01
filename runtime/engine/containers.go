package main

import (
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"codeyard/runtime/shared"
)

type binding struct {
	HostIP   string `json:"HostIp"`
	HostPort string
}
type mount struct {
	Type, Source, Target string
	ReadOnly             bool
}
type hostConfig struct {
	Init          bool
	RestartPolicy struct {
		Name              string
		MaximumRetryCount int
	}
	PortBindings                           map[string][]binding
	Binds                                  []string
	Mounts                                 []mount
	AutoRemove, Privileged, ReadonlyRootfs bool
	NetworkMode, PidMode, IpcMode          string
	CapAdd, CapDrop, Devices, SecurityOpt  []json.RawMessage
}
type spec struct {
	Healthcheck *struct{ Test []string }

	Image, User, WorkingDir, Hostname string
	Cmd, Env, Entrypoint              []string
	Labels                            map[string]string
	Tty, OpenStdin                    bool
	HostConfig                        hostConfig
	NetworkingConfig                  networking
}
type container struct {
	ID, Name, Status     string
	Backend              string `json:",omitempty"`
	Created              time.Time
	Started, Finished    time.Time
	ExitCode             int
	Spec                 spec
	ImageID              string
	NetworkID, IPAddress string
	Aliases              []string
	control              string
	lastSample           shared.Sample
	signal               func(os.Signal) error
	done                 chan struct{}
	changed              chan struct{}
}

type engine struct {
	buildMu      sync.Mutex
	shuttingDown bool
	shared       sharedMachine
	volumeMu     sync.Mutex
	leases       map[string]*volumeLease
	stop         func()
	mu           sync.Mutex
	root, runner string
	execs        map[string]*execSession
	containers   map[string]*container
	networks     map[string]*projectNetwork
}

func makeID() string { var bytes [32]byte; rand.Read(bytes[:]); return hex.EncodeToString(bytes[:]) }
func (c *container) sharedGuest() bool {
	return c.Backend == "shared" || c.Spec.Labels["io.codeyard.runtime"] == "shared"
}

func (e *engine) path(c *container, file string) string {
	return filepath.Join(e.root, "containers", c.ID, file)
}
func (e *engine) save(c *container) error { return atomicJSON(e.path(c, "state.json"), c) }
func (e *engine) lookup(key string) *container {
	if c := e.containers[key]; c != nil {
		return c
	}
	var found *container
	for _, c := range e.containers {
		if c.Name == key {
			return c
		}
		if strings.HasPrefix(c.ID, key) {
			if found != nil {
				return nil
			}
			found = c
		}
	}
	return found
}
func (e *engine) load() error {
	directory := filepath.Join(e.root, "containers")
	if err := os.MkdirAll(directory, 0700); err != nil {
		return err
	}
	entries, err := os.ReadDir(directory)
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		data, err := os.ReadFile(filepath.Join(directory, entry.Name(), "state.json"))
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return err
		}
		var c container
		if err := json.Unmarshal(data, &c); err != nil {
			return err
		}
		if c.ID != entry.Name() {
			return fmt.Errorf("invalid container record %s", entry.Name())
		}
		if c.Status == "running" {
			c.Status = "exited"
			c.ExitCode = 125
			c.Finished = time.Now().UTC()
			if err := e.save(&c); err != nil {
				return err
			}
		}
		c.done = make(chan struct{})
		c.changed = make(chan struct{})
		if c.Status == "exited" {
			close(c.done)
		}
		e.containers[c.ID] = &c
	}
	return nil
}

func (s *spec) buildxWorker() bool {
	ref, err := imageRef(s.Image)
	return err == nil && s.HostConfig.Privileged && strings.HasPrefix(ref, "index.docker.io/moby/buildkit:")
}
func (s *spec) arguments() ([]string, error) {
	h := s.HostConfig
	builder := s.buildxWorker()
	if (h.Init && !builder) || (h.RestartPolicy.Name != "" && h.RestartPolicy.Name != "no" && !(builder && h.RestartPolicy.Name == "unless-stopped")) || h.RestartPolicy.MaximumRetryCount != 0 {
		return nil, fmt.Errorf("unsupported init or restart policy")
	}
	if s.Tty || s.OpenStdin || h.Privileged && !builder || h.ReadonlyRootfs || len(h.CapAdd)+len(h.CapDrop)+len(h.Devices)+len(h.SecurityOpt) > 0 || h.PidMode != "" || h.IpcMode != "" && h.IpcMode != "private" {
		return nil, fmt.Errorf("unsupported container isolation, device or interactive option")
	}
	if s.Healthcheck != nil && len(s.Healthcheck.Test) > 0 && s.Healthcheck.Test[0] != "NONE" {
		return nil, fmt.Errorf("health checks are unsupported")
	}
	args := []string{"run"}
	var ports []string
	for key, bindings := range h.PortBindings {
		port, proto, _ := strings.Cut(key, "/")
		if proto != "tcp" {
			return nil, fmt.Errorf("only TCP publishing is supported")
		}
		for _, b := range bindings {
			if b.HostIP != "" && b.HostIP != "127.0.0.1" {
				return nil, fmt.Errorf("published ports bind to 127.0.0.1")
			}
			if b.HostPort == "" {
				return nil, fmt.Errorf("specify a host port")
			}
			ports = append(ports, b.HostPort+":"+port)
		}
	}
	sort.Strings(ports)
	for _, port := range ports {
		args = append(args, "-p", port)
	}
	for _, value := range h.Binds {
		args = append(args, "-v", value)
	}
	for _, m := range h.Mounts {
		if m.Type != "volume" && m.Type != "bind" {
			return nil, fmt.Errorf("unsupported mount type %q", m.Type)
		}
		value := m.Source + ":" + m.Target
		if m.ReadOnly {
			value += ":ro"
		}
		args = append(args, "-v", value)
	}
	for _, value := range s.Env {
		args = append(args, "-e", value)
	}
	return args, nil
}

// A Docker log consists of complete framed stdout/stderr records. Both pipes
// share a writer lock, so a reader can always resume at a frame boundary.
type logWriter struct {
	stream byte
	file   *os.File
	lock   *sync.Mutex
	notify func()
}

func (w logWriter) Write(p []byte) (int, error) {
	w.lock.Lock()
	defer w.lock.Unlock()
	frame := make([]byte, 8+len(p))
	frame[0] = w.stream
	binary.BigEndian.PutUint32(frame[4:8], uint32(len(p)))
	copy(frame[8:], p)
	if _, err := w.file.Write(frame); err != nil {
		return 0, err
	}
	w.notify()
	return len(p), nil
}

func (e *engine) start(c *container) error {
	if e.shuttingDown {
		return fmt.Errorf("runtime is shutting down")
	}
	args, err := c.Spec.arguments()
	if err != nil {
		return err
	}
	if c.sharedGuest() {
		return e.startShared(c)
	}
	args = append(args, c.ImageID)
	args = append(args, c.Spec.Cmd...)
	rootVolume := e.path(c, "root-volume")
	if err := os.MkdirAll(rootVolume, 0700); err != nil {
		return err
	}
	cmd := exec.Command(e.runner, args...)
	// If the server exits abruptly the pipe reaches EOF and the VM owner exits.
	life, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	defer func() {
		if cmd.Process == nil {
			life.Close()
		}
	}()
	controlDir, err := os.MkdirTemp("/tmp", "cy-guest-")
	if err != nil {
		return err
	}
	defer func() {
		if cmd.Process == nil {
			os.RemoveAll(controlDir)
		}
	}()
	c.control = filepath.Join(controlDir, "control.sock")
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_MANAGED=1", "CODEYARD_RUNTIME_CONTROL="+c.control)
	inbox := e.path(c, "inbox")
	if _, err := os.Stat(inbox); err == nil {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_INBOX="+inbox)
	}
	if c.Spec.buildxWorker() {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_BUILDER=1")
	}
	overrides, err := json.Marshal(map[string]any{"Entrypoint": c.Spec.Entrypoint, "User": c.Spec.User, "WorkingDir": c.Spec.WorkingDir})
	if err != nil {
		return err
	}
	cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_OVERRIDES="+string(overrides), "CODEYARD_RUNTIME_STORE="+e.root, "CODEYARD_RUNTIME_ROOT_VOLUME="+rootVolume)
	if c.Spec.HostConfig.NetworkMode == "none" {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_NETWORK_NONE=1")
	}
	var disconnect func()
	if c.NetworkID != "" {
		disconnect, err = e.wire(c, cmd)
		if err != nil {
			life.Close()
			return err
		}
		defer cmd.ExtraFiles[0].Close()
	}
	file, err := os.OpenFile(e.path(c, "log"), os.O_WRONLY|os.O_CREATE|os.O_APPEND, 0600)
	if err != nil {
		if disconnect != nil {
			disconnect()
		}
		return err
	}
	var lock sync.Mutex
	notify := func() { e.mu.Lock(); defer e.mu.Unlock(); close(c.changed); c.changed = make(chan struct{}) }
	cmd.Stdout = logWriter{1, file, &lock, notify}
	cmd.Stderr = logWriter{2, file, &lock, notify}
	if c.Status == "exited" {
		c.done = make(chan struct{})
	}
	c.Status = "running"
	c.Started = time.Now().UTC()
	c.Finished = time.Time{}
	if err = e.save(c); err == nil {
		err = cmd.Start()
	}
	if err != nil {
		if disconnect != nil {
			disconnect()
		}
		file.Close()
		life.Close()
		c.Status = "exited"
		c.ExitCode = 125
		c.signal = nil
		close(c.done)
		_ = e.save(c)
		return err
	}
	c.signal = cmd.Process.Signal
	go func() {
		err := cmd.Wait()
		os.RemoveAll(controlDir)
		life.Close()
		file.Close()
		e.mu.Lock()
		defer e.mu.Unlock()
		if disconnect != nil {
			disconnect()
		}
		code := 0
		if err != nil {
			code = cmd.ProcessState.ExitCode()
			if code < 0 {
				code = 137
			}
		}
		e.finish(c, code)
	}()
	return nil
}

// Caller holds the engine lock through the exit notification and auto-removal.
func (e *engine) finish(c *container, code int) {
	c.signal = nil
	c.Status = "exited"
	c.Finished = time.Now().UTC()
	c.ExitCode = code
	if err := e.save(c); err != nil {
		fmt.Fprintln(os.Stderr, err)
	}
	close(c.done)
	close(c.changed)
	c.changed = make(chan struct{})
	if c.Spec.HostConfig.AutoRemove {
		if err := e.remove(c); err != nil {
			fmt.Fprintln(os.Stderr, err)
		}
	}
}

func (e *engine) stream(c *container, w io.Writer, follow bool, stop <-chan struct{}) error {
	file, err := os.Open(e.path(c, "log"))
	if err != nil {
		return err
	}
	defer file.Close()
	for {
		e.mu.Lock()
		changed, ended := c.changed, c.Status == "exited"
		e.mu.Unlock()
		if _, err := io.Copy(w, file); err != nil {
			return err
		}
		if f, ok := w.(interface{ Flush() }); ok {
			f.Flush()
		}
		if !follow || ended {
			return nil
		}
		select {
		case <-changed:
		case <-stop:
			return nil
		}
	}
}

func (e *engine) remove(c *container) error {
	if c.sharedGuest() && !c.Spec.HostConfig.AutoRemove {
		if err := os.RemoveAll(filepath.Join(e.root, "shared-roots", c.ID)); err != nil {
			return err
		}
	}
	if err := os.RemoveAll(e.path(c, "")); err != nil {
		return err
	}
	delete(e.containers, c.ID)
	for id, s := range e.execs {
		if s.container == c.ID {
			delete(e.execs, id)
		}
	}
	if c.Status == "created" {
		c.Status = "exited"
		c.ExitCode = 125
		close(c.done)
		close(c.changed)
		c.changed = make(chan struct{})
	}
	if n := e.networks[c.NetworkID]; n != nil {
		return e.writeHosts(n)
	}
	return nil
}
