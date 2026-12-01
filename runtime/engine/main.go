package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"syscall"
	"time"

	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/v1/remote"
)

func run() error {
	support, err := os.UserConfigDir()
	if err != nil {
		return err
	}
	root := filepath.Join(support, "Codeyard", "runtime")
	if override := os.Getenv("CODEYARD_RUNTIME_STORE"); override != "" {
		if !filepath.IsAbs(override) {
			return fmt.Errorf("CODEYARD_RUNTIME_STORE must be an absolute directory")
		}
		root = override
	}
	if len(os.Args) >= 2 && (os.Args[1] == "run" || os.Args[1] == "shared-run") {
		code, err := runCLI(root, os.Args[2:], os.Args[1] == "shared-run")
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && os.Args[1] == "exec" {
		code, err := execCLI(root, os.Args[2:])
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) == 2 && os.Args[1] == "context" {
		return installContext(root)
	}
	if len(os.Args) == 2 && os.Args[1] == "start" {
		return ensureEngine(root)
	}
	if len(os.Args) == 2 && os.Args[1] == "shutdown" {
		socket := filepath.Join(root, "docker.sock")
		if _, err := os.Stat(socket); os.IsNotExist(err) {
			return nil
		}
		client := http.Client{Timeout: 5 * time.Second, Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", socket)
		}}}
		res, err := client.Post("http://localhost/codeyard/shutdown", "", nil)
		if err != nil {
			return err
		}
		defer res.Body.Close()
		if res.StatusCode != 204 {
			return fmt.Errorf("shutdown: %s", res.Status)
		}
		lock, err := os.Open(filepath.Join(root, "engine.lock"))
		if err != nil {
			return err
		}
		defer lock.Close()
		deadline := time.Now().Add(20 * time.Second)
		for time.Now().Before(deadline) {
			if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err == nil {
				return nil
			}
			time.Sleep(50 * time.Millisecond)
		}
		return fmt.Errorf("engine did not finish shutting down")
	}
	if len(os.Args) == 3 && os.Args[1] == "image" {
		record, err := pull(context.Background(), filepath.Join(root, "images"), os.Args[2], false, remote.WithAuthFromKeychain(authn.DefaultKeychain))
		if err != nil {
			return err
		}
		return json.NewEncoder(os.Stdout).Encode(record)
	}
	if len(os.Args) >= 2 && os.Args[1] == "compose" {
		return compose(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "serve" {
		return serve(root, os.Args[2:])
	}
	return fmt.Errorf("expected image IMAGE or serve [SOCKET]")
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "codeyard-runtime:", err)
		os.Exit(125)
	}
}
