package main

import (
	"errors"
	"fmt"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"
)

// Compose uses the same local Engine API as an external Docker client.
func ensureEngine(root string) error {
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	if readyEngine(root) {
		return nil
	}
	starter, err := lockEngineStart(root)
	if err != nil {
		return err
	}
	defer starter.Close()
	return startEngineLocked(root)
}

func readyEngine(root string) bool {
	client := socketHTTP(filepath.Join(root, "docker.sock"), time.Second)
	defer client.CloseIdleConnections()
	res, err := client.Head("http://localhost/_ping")
	if err != nil {
		return false
	}
	res.Body.Close()
	return res.StatusCode == http.StatusOK
}

func startEngineLocked(root string) error {
	stopped, err := engineStopped(root)
	if err != nil {
		return err
	}
	if stopped {
		return fmt.Errorf("engine is stopped; run codeyard-runtime engine start")
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	ready := func() bool { return readyEngine(root) }
	// The old listener can disappear while its guests are still saving state.
	if err := waitForEngineOwner(root, ready); err != nil {
		return err
	}
	if ready() {
		return nil
	}
	log, err := os.OpenFile(filepath.Join(root, "engine.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	server := exec.Command(exe, "serve")
	server.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	server.Stdout, server.Stderr = log, log
	err = server.Start()
	log.Close()
	if err != nil {
		return err
	}
	server.Process.Release()
	deadline := time.Now().Add(5 * time.Second)
	for !ready() {
		if time.Now().After(deadline) {
			return fmt.Errorf("engine startup failed; see %s", filepath.Join(root, "engine.log"))
		}
		time.Sleep(50 * time.Millisecond)
	}
	return nil
}

// Serialize a CLI shutdown with launches until the old store owner has finished.
func lockEngineStart(root string) (*os.File, error) {
	file, err := os.OpenFile(filepath.Join(root, "start.lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX); err != nil {
		file.Close()
		return nil, err
	}
	return file, nil
}

// A foreground server (for example a login item) may become ready while we wait.
func waitForEngineOwner(root string, ready func() bool) error {
	lock, err := os.Open(filepath.Join(root, "engine.lock"))
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	defer lock.Close()
	deadline := time.Now().Add(20 * time.Second)
	for {
		err := syscall.Flock(int(lock.Fd()), syscall.LOCK_SH|syscall.LOCK_NB)
		if err == nil || ready != nil && ready() {
			return nil
		}
		if !errors.Is(err, syscall.EWOULDBLOCK) {
			return err
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("timed out waiting for the current engine to release its store")
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func runBundledClient(root, name string, args []string) error {
	if err := ensureEngine(root); err != nil {
		return err
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	plugin := filepath.Join(filepath.Dir(exe), name)
	return syscall.Exec(plugin, append([]string{plugin}, args...), localDockerEnv(root))
}

func localDockerEnv(root string) []string {
	var env []string
	for _, entry := range os.Environ() {
		key, _, _ := strings.Cut(entry, "=")
		switch key {
		case "DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_TLS_VERIFY", "DOCKER_TLS", "DOCKER_CERT_PATH":
			continue
		}
		env = append(env, entry)
	}
	return append(env, "DOCKER_HOST=unix://"+filepath.Join(root, "docker.sock"))
}

func localDockerCommand(root string, args []string) error {
	cli, err := dockerCLI()
	if err != nil {
		return err
	}
	if err = ensureEngine(root); err != nil {
		return err
	}
	if check := engineCheck(root); check.Status != "ok" {
		return fmt.Errorf("cannot use selected runtime: %s", check.Detail)
	}
	host := "unix://" + filepath.Join(root, "docker.sock")
	env := localDockerEnv(root)
	if args[0] == "build" {
		// The Docker client packages the context and posts it to our /build
		// endpoint. That endpoint runs BuildKit inside the managed VM.
		env = slices.DeleteFunc(env, func(entry string) bool { return strings.HasPrefix(entry, "DOCKER_BUILDKIT=") })
		env = append(env, "DOCKER_BUILDKIT=0")
	}
	return syscall.Exec(cli, append([]string{cli, "--host", host}, args...), env)
}

func dockerCLI() (string, error) {
	exe, err := os.Executable()
	if err != nil {
		return "", err
	}
	if cli, err := exec.LookPath(filepath.Join(filepath.Dir(exe), "docker")); err == nil {
		return cli, nil
	}
	if cli, err := exec.LookPath("docker"); err == nil {
		return cli, nil
	}
	const bundled = "/Applications/Docker.app/Contents/Resources/bin/docker"
	if _, err := os.Stat(bundled); err == nil {
		return bundled, nil
	}
	return "", fmt.Errorf("install the Docker CLI")
}

// Register the socket without changing which engine the user's CLI selects by default.
func installContext(root string) error {
	cli, err := dockerCLI()
	if err != nil {
		return err
	}
	if err := ensureEngine(root); err != nil {
		return err
	}
	endpoint := "unix://" + filepath.Join(root, "docker.sock")
	cmd := exec.Command(cli, "context", "create", "codeyard", "--description", "Codeyard Runtime", "--docker", "host="+endpoint)
	if output, err := cmd.CombinedOutput(); err != nil {
		current, inspectErr := exec.Command(cli, "context", "inspect", "codeyard", "--format", "{{.Endpoints.docker.Host}}").Output()
		if inspectErr != nil {
			return fmt.Errorf("create Docker context: %s: %w", strings.TrimSpace(string(output)), err)
		}
		if strings.TrimSpace(string(current)) != endpoint {
			return fmt.Errorf("existing codeyard Docker context points to %s", strings.TrimSpace(string(current)))
		}
	}
	if err := configureDockerPlugins(false); err != nil {
		return err
	}
	fmt.Println("docker --context codeyard")
	return nil
}
