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
	"net/url"
	"os"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

func runSpec(args []string, shared bool) (s spec, detached bool, name string, err error) {
	s.HostConfig.AutoRemove = true
	for len(args) > 0 && strings.HasPrefix(args[0], "-") {
		flag := args[0]
		args = args[1:]
		if flag == "--" {
			break
		}
		switch flag {
		case "--dedicated":
			shared = false
			s.Labels = map[string]string{"io.codeyard.runtime": "dedicated"}
			continue
		case "--shared":
			shared = true
			continue
		case "-d", "--detach":
			detached = true
			continue
		case "--rm":
			continue
		case "-e", "-v", "-p", "--name", "--network":
		default:
			return s, false, "", fmt.Errorf("unknown run option %s", flag)
		}
		if len(args) == 0 {
			return s, false, "", fmt.Errorf("missing value for %s", flag)
		}
		value := args[0]
		args = args[1:]
		switch flag {
		case "--name":
			name = value
		case "--network":
			s.HostConfig.NetworkMode = value
		case "-e":
			key, _, ok := strings.Cut(value, "=")
			if !ok || key == "" {
				return s, false, "", fmt.Errorf("expected -e KEY=VALUE")
			}
			s.Env = append(s.Env, value)
		case "-v":
			s.HostConfig.Binds = append(s.HostConfig.Binds, value)
		case "-p":
			host, guest, _ := strings.Cut(value, ":")
			h, e1 := strconv.ParseUint(host, 10, 16)
			g, e2 := strconv.ParseUint(guest, 10, 16)
			if e1 != nil || e2 != nil || h == 0 || g == 0 {
				return s, false, "", fmt.Errorf("expected -p HOST:GUEST with ports in 1…65535")
			}
			if s.HostConfig.PortBindings == nil {
				s.HostConfig.PortBindings = map[string][]binding{}
			}
			port := fmt.Sprintf("%d/tcp", g)
			s.HostConfig.PortBindings[port] = append(s.HostConfig.PortBindings[port], binding{HostPort: strconv.FormatUint(h, 10)})
		}
	}
	if len(args) == 0 || args[0] == "" {
		return s, false, "", fmt.Errorf("expected an image name")
	}
	s.Image = args[0]
	if len(args) > 1 {
		s.Cmd = args[1:]
	}
	if shared {
		s.Labels = map[string]string{"io.codeyard.runtime": "shared"}
		if s.HostConfig.NetworkMode == "" {
			s.HostConfig.NetworkMode = "none"
		}

	}
	return s, detached, name, nil
}

// runCLI uses the same inventory and lifetime rules as the editor.
func runCLI(root string, args []string, shared bool) (int, error) {
	s, detached, name, err := runSpec(args, shared)
	if err != nil {
		return 125, err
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
	if _, err := readImage(filepath.Join(root, "images"), s.Image); os.IsNotExist(err) {
		res, err := request("POST", "/images/create?fromImage="+url.QueryEscape(s.Image), nil)
		if err != nil {
			return 125, err
		}
		res.Body.Close()
	}
	data, err := json.Marshal(s)
	if err != nil {
		return 125, err
	}
	res, err := request("POST", "/containers/create?name="+url.QueryEscape(name), bytes.NewReader(data))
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
	signals := make(chan os.Signal, 1)
	if !detached {
		signal.Notify(signals, syscall.SIGINT, syscall.SIGTERM)
		defer signal.Stop(signals)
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
	finished := make(chan struct{})
	defer close(finished)
	go func() {
		select {
		case <-signals:
			if res, err := request("POST", path+"/stop", nil); err == nil {
				res.Body.Close()
			}
		case <-finished:
		}
	}()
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
