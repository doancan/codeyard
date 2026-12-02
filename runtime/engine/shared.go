package main

import (
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"syscall"
	"time"

	"codeyard/runtime/shared"
)

// The store's engine owns this guest across all editor windows and CLI clients.
type sharedMachine struct {
	mu     sync.Mutex
	cmd    *exec.Cmd
	socket string
	idle   *time.Timer
	active int
	binds  [16]bindSlot
	closed bool
}

func (m *sharedMachine) acquire(e *engine) (net.Conn, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return nil, fmt.Errorf("engine is shutting down")
	}
	if m.idle != nil {
		m.idle.Stop()
		m.idle = nil
	}
	if m.cmd == nil {
		dir, err := os.MkdirTemp("/tmp", "cy-shared-")
		if err != nil {
			return nil, err
		}
		if err := os.Mkdir(filepath.Join(dir, "binds"), 0700); err != nil {
			os.RemoveAll(dir)
			return nil, err
		}
		m.socket = filepath.Join(dir, "guest.sock")
		cmd := exec.Command(e.runner, "shared-guest", m.socket)
		cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_MANAGED=1", "CODEYARD_RUNTIME_STORE="+e.root)
		life, err := cmd.StdinPipe()
		if err != nil {
			os.RemoveAll(dir)
			return nil, err
		}
		cmd.Stderr = os.Stderr
		if err = cmd.Start(); err != nil {
			life.Close()
			os.RemoveAll(dir)
			return nil, err
		}
		m.cmd = cmd
		go func() {
			cmd.Wait()
			life.Close()
			os.RemoveAll(dir)
			m.mu.Lock()
			defer m.mu.Unlock()
			if m.cmd == cmd {
				m.cmd = nil
			}
		}()
		deadline := time.Now().Add(10 * time.Second)
		for {
			conn, err := net.DialTimeout("unix", m.socket, 100*time.Millisecond)
			if err == nil {
				conn.SetDeadline(time.Now().Add(time.Second))
				var answer shared.Event
				err = json.NewEncoder(conn).Encode(shared.Request{Ping: true})
				if err == nil {
					err = json.NewDecoder(conn).Decode(&answer)
				}
				conn.Close()
				if err == nil && answer.Stream == "exit" && answer.Code == 0 {
					break
				}
			}
			if time.Now().After(deadline) {
				m.stopLocked()
				return nil, fmt.Errorf("shared guest failed to boot; see engine.log")
			}
			time.Sleep(30 * time.Millisecond)
		}
	}
	conn, err := net.DialTimeout("unix", m.socket, time.Second)
	if err != nil {
		if m.active == 0 {
			m.stopLocked()
		}
		return nil, err
	}
	m.active++
	return conn, nil
}

func (m *sharedMachine) stopLocked() {
	if m.cmd != nil {
		m.cmd.Process.Kill()
		m.cmd = nil
	}
}
func (m *sharedMachine) release() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.active--
	if m.active == 0 && !m.closed {
		cmd := m.cmd
		var timer *time.Timer
		timer = time.AfterFunc(time.Minute, func() {
			m.mu.Lock()
			defer m.mu.Unlock()
			if m.idle == timer && m.active == 0 && m.cmd == cmd {
				m.stopLocked()
			}
		})
		m.idle = timer
	}
}
func (m *sharedMachine) close() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.closed = true
	if m.idle != nil {
		m.idle.Stop()
	}
	m.stopLocked()
}

func (e *engine) startShared(c *container) error {
	img, err := readImage(filepath.Join(e.root, "images"), c.ImageID)
	if err != nil {
		return err
	}
	user := c.Spec.User
	if user == "" {
		user = img.Config.User
	}
	args := c.Spec.Cmd
	if len(args) == 0 && len(c.Spec.Entrypoint) == 0 {
		args = img.Config.Cmd
	}
	entrypoint := c.Spec.Entrypoint
	if entrypoint == nil {
		entrypoint = img.Config.Entrypoint
	}
	wd := c.Spec.WorkingDir
	if wd == "" {
		wd = img.Config.WorkingDir
	}
	req := shared.Request{ID: c.ID, User: user, Args: append(append([]string{}, entrypoint...), args...), Env: append(append([]string{}, img.Config.Env...), c.Spec.Env...), WorkingDir: wd}
	if img.Disk != "" {
		req.Image = img.ID
	}
	if !c.Spec.HostConfig.AutoRemove {
		req.RootID = c.ID
		dir := filepath.Join(e.root, "shared-roots", c.ID)
		if err := os.MkdirAll(dir, 0700); err != nil {
			return err
		}
		disk := filepath.Join(dir, "ext4.disk")
		if _, err := os.Stat(disk); os.IsNotExist(err) {
			if err := e.formatVolume(disk); err != nil {
				return err
			}
		} else if err != nil {
			return err
		}
	}
	file, err := os.OpenFile(e.path(c, "log"), os.O_WRONLY|os.O_CREATE|os.O_APPEND, 0600)
	if err != nil {
		return err
	}
	volumes, err := sharedVolumes(c)
	if err != nil {
		file.Close()
		return err
	}
	if c.NetworkID != "" {
		req.Network, req.Address = c.NetworkID, c.IPAddress
		dns := filepath.Join(e.root, "networks", c.NetworkID, "dns")
		for _, ep := range c.AdditionalNetworks {
			req.AdditionalNetworks = append(req.AdditionalNetworks, shared.Attachment{Network: ep.NetworkID, Address: ep.IPAddress})
			dns = e.path(c, "dns")
		}
		if n := e.networks[c.NetworkID]; n != nil && (n.Name != "bridge" || len(c.AdditionalNetworks) > 0) {
			req.ProjectDNS = true
			volumes = append(volumes, shared.Volume{Bind: true, Name: dns, Target: "/run/codeyard-network", ReadOnly: true})
		}
	}
	release, err := e.lockVolumes(volumes)
	if err != nil {
		file.Close()
		return err
	}
	req.Volumes = volumes
	conn, err := e.shared.acquire(e)
	if err != nil {
		file.Close()
		release()
		return err
	}
	unregister, err := e.shared.registerBinds(req.Volumes)
	if err != nil {
		conn.Close()
		file.Close()
		e.shared.release()
		release()
		return err
	}
	closePorts, err := e.shared.listenPorts(c)
	if err != nil {
		conn.Close()
		file.Close()
		unregister()
		e.shared.release()
		release()
		return err
	}
	cleanup := func() {
		closePorts()
		conn.Close()
		file.Close()
		unregister()
		e.shared.release()
		release()
	}
	if c.Status == "exited" {
		c.done = make(chan struct{})
	}
	c.Finished = time.Time{}
	c.Status = "running"
	c.Started = time.Now().UTC()
	if err = e.save(c); err != nil {
		c.Status = "created"
		cleanup()
		return err
	}
	enc := json.NewEncoder(conn)
	if err = enc.Encode(req); err != nil {
		cleanup()
		e.finish(c, 125)
		return err
	}
	c.signal = func(sig os.Signal) error {
		conn.SetWriteDeadline(time.Now().Add(time.Second))
		defer conn.SetWriteDeadline(time.Time{})
		return enc.Encode(shared.Signal{Kill: sig == syscall.SIGKILL})
	}
	go func() {
		dec := json.NewDecoder(conn)
		var lock sync.Mutex
		notify := func() { e.mu.Lock(); defer e.mu.Unlock(); close(c.changed); c.changed = make(chan struct{}) }
		code := 125
		for {
			var event shared.Event
			if err := dec.Decode(&event); err != nil {
				break
			}
			if event.Stream == "exit" {
				code = event.Code
				break
			}
			stream := byte(1)
			if event.Stream == "stderr" {
				stream = 2
			}
			if _, err := (logWriter{stream, file, &lock, notify}).Write(event.Data); err != nil {
				break
			}
		}
		cleanup()
		e.mu.Lock()
		defer e.mu.Unlock()
		e.finish(c, code)
	}()
	return nil
}
