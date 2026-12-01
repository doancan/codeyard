package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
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
	file, err := os.OpenFile(e.path(c, "log"), os.O_WRONLY|os.O_CREATE|os.O_APPEND, 0600)
	if err != nil {
		return err
	}
	conn, err := e.shared.acquire(e)
	if err != nil {
		file.Close()
		return err
	}
	cleanup := func() { conn.Close(); file.Close(); e.shared.release() }
	c.Status = "running"
	c.Started = time.Now().UTC()
	if err = e.save(c); err != nil {
		c.Status = "created"
		cleanup()
		return err
	}
	args := c.Spec.Cmd
	if len(args) == 0 {
		args = []string{"/bin/sh"}
	}
	enc := json.NewEncoder(conn)
	if err = enc.Encode(shared.Request{Args: args}); err != nil {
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
		defer cleanup()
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
		e.mu.Lock()
		defer e.mu.Unlock()
		e.finish(c, code)
	}()
	return nil
}

// sharedCLI uses the same inventory and lifetime rules as any other API client.
func sharedCLI(root string, args []string) (int, error) {
	detached := len(args) > 0 && args[0] == "-d"
	if detached {
		args = args[1:]
	}
	if len(args) < 2 || args[0] != "alpine" && args[0] != "alpine:3.22.8" {
		return 125, fmt.Errorf("usage: shared-run [-d] alpine COMMAND [ARG ...]")
	}
	if err := ensureEngine(root); err != nil {
		return 125, err
	}
	client := http.Client{Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", filepath.Join(root, "docker.sock"))
	}}}
	request := func(method, path string, body io.Reader) (*http.Response, error) {
		req, err := http.NewRequest(method, "http://localhost"+path, body)
		if err != nil {
			return nil, err
		}
		req.Header.Set("Content-Type", "application/json")
		res, err := client.Do(req)
		if err != nil {
			return nil, err
		}
		if res.StatusCode/100 != 2 {
			defer res.Body.Close()
			msg, _ := io.ReadAll(io.LimitReader(res.Body, 4096))
			return nil, fmt.Errorf("%s %s: %s", method, path, msg)
		}
		return res, nil
	}
	data, err := json.Marshal(spec{Image: args[0], Cmd: args[1:], Labels: map[string]string{"io.codeyard.runtime": "shared"}, HostConfig: hostConfig{AutoRemove: true, NetworkMode: "none"}})
	if err != nil {
		return 125, err
	}
	res, err := request("POST", "/containers/create", bytes.NewReader(data))
	if err != nil {
		return 125, err
	}
	var created struct{ ID string }
	err = json.NewDecoder(res.Body).Decode(&created)
	res.Body.Close()
	if err != nil {
		return 125, err
	}
	path := "/containers/" + created.ID
	started := false
	defer func() {
		if !started {
			if res, err := request("DELETE", path, nil); err == nil {
				res.Body.Close()
			}
		}
	}()
	var wait, logs *http.Response
	if !detached {
		wait, err = request("POST", path+"/wait", nil)
		if err != nil {
			return 125, err
		}
		defer wait.Body.Close()
		logs, err = request("GET", path+"/logs?follow=1&stdout=1&stderr=1", nil)
		if err != nil {
			return 125, err
		}
		defer logs.Body.Close()
	}
	res, err = request("POST", path+"/start", nil)
	if err != nil {
		return 125, err
	}
	res.Body.Close()
	started = true
	if detached {
		fmt.Println(created.ID)
		return 0, nil
	}
	for {
		var header [8]byte
		_, err := io.ReadFull(logs.Body, header[:])
		if err == io.EOF {
			break
		}
		if err != nil {
			return 125, err
		}
		out := os.Stdout
		if header[0] == 2 {
			out = os.Stderr
		}
		if _, err := io.CopyN(out, logs.Body, int64(binary.BigEndian.Uint32(header[4:]))); err != nil {
			return 125, err
		}
	}
	var status struct{ StatusCode int }
	err = json.NewDecoder(wait.Body).Decode(&status)
	return status.StatusCode, err
}
