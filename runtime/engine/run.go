package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"math/big"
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

// Docker expands a bare environment key in the client. An unset key remains
// bare in the API request so the runtime removes the inherited value.
func cliEnvironment(value string) (string, error) {
	key, _, assigned := strings.Cut(value, "=")
	if key == "" {
		return "", fmt.Errorf("expected -e KEY or KEY=VALUE")
	}
	if !assigned {
		if inherited, ok := os.LookupEnv(key); ok {
			return key + "=" + inherited, nil
		}
	}
	return value, nil
}

func runSpec(args []string, shared bool) (s spec, detached bool, name string, err error) {
	s.HostConfig.AutoRemove = true
	s.pullPolicy = "missing"
	for len(args) > 0 && strings.HasPrefix(args[0], "-") {
		flag := args[0]
		args = args[1:]
		if flag == "--" {
			break
		}
		switch flag {
		case "--read-only":
			s.HostConfig.ReadonlyRootfs = true
			continue
		case "--native":
			shared = false
			s.Labels = map[string]string{"io.codeyard.runtime": "native"}
			continue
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
		case "-P", "--publish-all":
			s.HostConfig.PublishAllPorts = true
			continue
		case "--rm":
			continue
		}
		flag, value, inline := strings.Cut(flag, "=")
		switch flag {
		case "--entrypoint", "-u", "--user", "-w", "--workdir", "-h", "--hostname", "-e", "--env", "-v", "--volume", "-p", "--publish", "--name", "--network", "-m", "--memory", "--add-host", "--platform", "--cpus", "-c", "--cpu-shares", "--security-opt", "--cap-drop", "--tmpfs", "--pull":
		default:
			return s, false, "", fmt.Errorf("unknown run option %s", flag)
		}
		if !inline {
			if len(args) == 0 {
				return s, false, "", fmt.Errorf("missing value for %s", flag)
			}
			value, args = args[0], args[1:]
		}
		switch flag {
		case "--pull":
			switch value {
			case "always", "missing", "never":
				s.pullPolicy = value
			default:
				return s, false, "", fmt.Errorf("invalid pull policy %q (expected always, missing or never)", value)
			}
		case "--add-host":
			if err := validateExtraHost(value); err != nil {
				return s, false, "", err
			}
			s.HostConfig.ExtraHosts = append(s.HostConfig.ExtraHosts, value)
		case "--entrypoint":
			s.Entrypoint = []string{value}
		case "-u", "--user":
			s.User = value
		case "-w", "--workdir":
			s.WorkingDir = value
		case "-h", "--hostname":
			s.Hostname = value
		case "--tmpfs":
			target, opts, _ := strings.Cut(value, ":")
			if s.HostConfig.Tmpfs == nil {
				s.HostConfig.Tmpfs = map[string]string{}
			}
			if _, ok := s.HostConfig.Tmpfs[target]; ok {
				return s, false, "", fmt.Errorf("duplicate tmpfs mount %s", target)
			}
			s.HostConfig.Tmpfs[target] = opts
		case "--cap-drop":
			s.HostConfig.CapDrop = append(s.HostConfig.CapDrop, value)
		case "--security-opt":
			s.HostConfig.SecurityOpt = append(s.HostConfig.SecurityOpt, value)
		case "-c", "--cpu-shares":
			s.HostConfig.CPUShares, err = strconv.ParseInt(value, 10, 64)
			if err != nil {
				return s, false, "", fmt.Errorf("invalid CPU shares %q", value)
			}
			if err = validateCPUShares(s.HostConfig.CPUShares); err != nil {
				return s, false, "", err
			}
		case "--cpus":
			quantity, ok := new(big.Rat).SetString(value)
			if !ok || strings.Trim(value, "0123456789.") != "" {
				return s, false, "", fmt.Errorf("invalid CPU limit %q", value)
			}
			quantity.Mul(quantity, big.NewRat(1_000_000_000, 1))
			if !quantity.IsInt() || !quantity.Num().IsInt64() {
				return s, false, "", fmt.Errorf("invalid CPU limit %q", value)
			}
			s.HostConfig.NanoCPUs = quantity.Num().Int64()
			if err := validateNanoCPUs(s.HostConfig.NanoCPUs); err != nil {
				return s, false, "", err
			}
		case "--platform":
			s.platform, err = normalPlatform(value)
			if err != nil {
				return s, false, "", err
			}
		case "-m", "--memory":
			multiplier := int64(1)
			for _, unit := range []struct {
				suffix string
				bytes  int64
			}{{"k", 1 << 10}, {"m", 1 << 20}, {"g", 1 << 30}} {
				if strings.HasSuffix(strings.ToLower(value), unit.suffix) {
					value = value[:len(value)-1]
					multiplier = unit.bytes
					break
				}
			}
			n, err := strconv.ParseInt(value, 10, 64)
			if err != nil || n < 0 || n > math.MaxInt64/multiplier {
				return s, false, "", fmt.Errorf("invalid memory limit")
			}
			s.HostConfig.Memory = n * multiplier
		case "--name":
			name = value
		case "--network":
			s.HostConfig.NetworkMode = value
		case "-e", "--env":
			value, err = cliEnvironment(value)
			if err != nil {
				return s, false, "", err
			}
			s.Env = append(s.Env, value)
		case "-v", "--volume":
			s.HostConfig.Binds = append(s.HostConfig.Binds, value)
		case "-p", "--publish":
			host, guest, explicit := strings.Cut(value, ":")
			if !explicit {
				guest, host = host, ""
			}
			guest, proto, hasProto := strings.Cut(guest, "/")
			if !hasProto {
				proto = "tcp"
			}
			if proto != "udp" && proto != "tcp" {
				return s, false, "", fmt.Errorf("expected TCP or UDP")
			}
			if host == "" {
				host = "0"
			}
			h, e1 := strconv.ParseUint(host, 10, 16)
			g, e2 := strconv.ParseUint(guest, 10, 16)
			if e1 != nil || e2 != nil || g == 0 {
				return s, false, "", fmt.Errorf("expected -p [HOST:]GUEST with a valid port")
			}
			if s.HostConfig.PortBindings == nil {
				s.HostConfig.PortBindings = map[string][]binding{}
			}
			port := fmt.Sprintf("%d/%s", g, proto)
			s.HostConfig.PortBindings[port] = append(s.HostConfig.PortBindings[port], binding{HostPort: strconv.FormatUint(h, 10)})
		}
	}
	if len(args) == 0 || args[0] == "" {
		return s, false, "", fmt.Errorf("expected an image name")
	}
	if platform := os.Getenv("DOCKER_DEFAULT_PLATFORM"); s.platform == "" && platform != "" {
		s.platform, err = normalPlatform(platform)
		if err != nil {
			return s, false, "", err
		}
	}
	s.Image = args[0]
	if len(args) > 1 {
		s.Cmd = args[1:]
	}
	if s.Labels["io.codeyard.runtime"] == "native" && s.HostConfig.NetworkMode == "" {
		s.HostConfig.NetworkMode = "none"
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
			return res, fmt.Errorf("%s %s: %s", method, path, msg)
		}
		return res, nil
	}
	pull := func() error {
		res, err := request("POST", "/images/create?fromImage="+url.QueryEscape(s.Image)+"&platform="+url.QueryEscape(s.platform), nil)
		if err != nil {
			return err
		}
		return res.Body.Close()
	}
	if s.pullPolicy == "always" {
		if err := pull(); err != nil {
			return 125, err
		}
	}
	data, err := json.Marshal(s)
	if err != nil {
		return 125, err
	}
	create := func() (*http.Response, error) {
		return request("POST", "/containers/create?name="+url.QueryEscape(name)+"&platform="+url.QueryEscape(s.platform), bytes.NewReader(data))
	}
	res, err := create()
	if err != nil && res != nil && res.StatusCode == http.StatusNotFound && s.pullPolicy == "missing" {
		if err := pull(); err != nil {
			return 125, err
		}
		res, err = create()
	}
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
		wait, err = request("POST", path+"/wait?condition=next-exit", nil)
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
	if err := copyContainerLogs(logs.Body, os.Stdout, os.Stderr); err != nil {
		return 125, err
	}
	var status struct{ StatusCode int }
	err = json.NewDecoder(wait.Body).Decode(&status)
	return status.StatusCode, err
}

func copyContainerLogs(logs io.Reader, stdout, stderr io.Writer) error {
	for {
		var header [8]byte
		_, err := io.ReadFull(logs, header[:])
		if err == io.EOF {
			return nil
		}
		if err != nil {
			return err
		}
		out := stdout
		if header[0] == 2 {
			out = stderr
		}
		if _, err := io.CopyN(out, logs, int64(binary.BigEndian.Uint32(header[4:]))); err != nil {
			return err
		}
	}
}
