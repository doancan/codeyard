package main

import (
	"bufio"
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
	"strings"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	"golang.org/x/term"
)

func execCLI(root string, args []string) (int, error) {
	spec := shared.Exec{AttachStdout: true, AttachStderr: true}
	for len(args) > 0 && strings.HasPrefix(args[0], "-") {
		flag := args[0]
		args = args[1:]
		if flag == "--" {
			break
		}
		switch flag {
		case "-i", "--interactive":
			spec.AttachStdin = true
		case "-t", "--tty":
			spec.Tty = true
		case "-it", "-ti":
			spec.Tty, spec.AttachStdin = true, true
		case "-w", "--workdir", "-u", "--user", "-e", "--env":
			if len(args) == 0 {
				return 125, fmt.Errorf("missing value for %s", flag)
			}
			switch flag {
			case "-w", "--workdir":
				spec.WorkingDir = args[0]
			case "-u", "--user":
				spec.User = args[0]
			default:
				spec.Env = append(spec.Env, args[0])
			}
			args = args[1:]
		default:
			return 125, fmt.Errorf("unknown exec option %s", flag)
		}
	}
	if len(args) < 2 {
		return 125, fmt.Errorf("usage: codeyard-runtime exec [-it] CONTAINER COMMAND [ARG ...]")
	}
	target := args[0]
	spec.Cmd = args[1:]
	socket := filepath.Join(root, "docker.sock")
	client := http.Client{Timeout: 10 * time.Second, Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", socket)
	}}}
	request := func(method, path string, value any, out any) error {
		data, err := json.Marshal(value)
		if err != nil {
			return err
		}
		req, err := http.NewRequest(method, "http://localhost"+path, bytes.NewReader(data))
		if err != nil {
			return err
		}
		req.Header.Set("Content-Type", "application/json")
		res, err := client.Do(req)
		if err != nil {
			return err
		}
		defer res.Body.Close()
		if res.StatusCode/100 != 2 {
			var e struct{ Message string }
			json.NewDecoder(res.Body).Decode(&e)
			return fmt.Errorf("%s: %s", res.Status, e.Message)
		}
		if out != nil {
			return json.NewDecoder(res.Body).Decode(out)
		}
		return nil
	}
	fd := int(os.Stdin.Fd())
	size := func() [2]uint16 {
		w, h, err := term.GetSize(fd)
		if err != nil {
			return [2]uint16{24, 80}
		}
		return [2]uint16{uint16(h), uint16(w)}
	}
	if spec.Tty {
		spec.ConsoleSize = size()
	}
	var created struct{ Id string }
	if err := request("POST", "/containers/"+url.PathEscape(target)+"/exec", spec, &created); err != nil {
		return 125, err
	}
	path := "/exec/" + created.Id
	conn, err := net.DialTimeout("unix", socket, 5*time.Second)
	if err != nil {
		return 125, err
	}
	defer conn.Close()
	config, _ := json.Marshal(object{"Tty": spec.Tty, "ConsoleSize": spec.ConsoleSize})
	req, err := http.NewRequest("POST", "http://localhost"+path+"/start", bytes.NewReader(config))
	if err != nil {
		return 125, err
	}
	req.Header.Set("Connection", "Upgrade")
	req.Header.Set("Upgrade", "tcp")
	req.Header.Set("Content-Type", "application/json")
	if err := req.Write(conn); err != nil {
		return 125, err
	}
	reader := bufio.NewReader(conn)
	res, err := http.ReadResponse(reader, req)
	if err != nil {
		return 125, err
	}
	if res.StatusCode != 101 {
		res.Body.Close()
		return 125, fmt.Errorf("exec start: %s", res.Status)
	}
	if spec.Tty && term.IsTerminal(fd) {
		saved, err := term.MakeRaw(fd)
		if err != nil {
			return 125, err
		}
		defer term.Restore(fd, saved)
		resized := make(chan os.Signal, 1)
		signal.Notify(resized, syscall.SIGWINCH)
		defer signal.Stop(resized)
		done := make(chan struct{})
		defer close(done)
		go func() {
			for {
				select {
				case <-done:
					return
				case <-resized:
					s := size()
					request("POST", fmt.Sprintf("%s/resize?h=%d&w=%d", path, s[0], s[1]), nil, nil)
				}
			}
		}()
	}
	if spec.AttachStdin {
		go func() { io.Copy(conn, os.Stdin); conn.(*net.UnixConn).CloseWrite() }()
	}
	if spec.Tty {
		_, err = io.Copy(os.Stdout, reader)
	} else {
		for {
			var header [8]byte
			_, err = io.ReadFull(reader, header[:])
			if err == io.EOF {
				err = nil
				break
			}
			if err != nil {
				break
			}
			out := os.Stdout
			if header[0] == 2 {
				out = os.Stderr
			}
			_, err = io.CopyN(out, reader, int64(binary.BigEndian.Uint32(header[4:])))
			if err != nil {
				break
			}
		}
	}
	if err != nil {
		return 125, err
	}
	var status struct{ ExitCode int }
	err = request("GET", path+"/json", nil, &status)
	return status.ExitCode, err
}
