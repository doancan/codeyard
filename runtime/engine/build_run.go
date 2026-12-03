package main

import (
	"archive/tar"
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"strings"

	"codeyard/runtime/shared"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
)

// Keep transient images, writable container disks and build arguments out of
// the user's image and container inventories.
type nativeRunWorker struct {
	root, exe string
	client    *http.Client
}

func validateNativeRun(cmd *instructions.RunCommand) error {
	for _, flag := range cmd.FlagsUsed {
		if flag != "network" {
			return fmt.Errorf("--%s requires codeyard-runtime build", flag)
		}
	}
	if instructions.GetNetwork(cmd) == "host" {
		return fmt.Errorf("host networking requires codeyard-runtime build")
	}
	if len(cmd.CmdLine) == 0 {
		return fmt.Errorf("missing command")
	}
	return nil
}

func startNativeRunWorker(ctx context.Context) (*nativeRunWorker, error) {
	exe, err := os.Executable()
	if err != nil {
		return nil, err
	}
	// Guest sockets have a short pathname limit on both supported hosts.
	root, err := os.MkdirTemp("/tmp", "cy-build-")
	if err != nil {
		return nil, err
	}
	w := &nativeRunWorker{root: root, exe: exe, client: socketHTTP(filepath.Join(root, "docker.sock"), 0)}
	if err := w.engine("start"); err != nil {
		return nil, errors.Join(err, w.close())
	}
	if err := ctx.Err(); err != nil {
		return nil, errors.Join(err, w.close())
	}
	return w, nil
}

func (w *nativeRunWorker) engine(command string) error {
	proc := exec.Command(w.exe, command)
	proc.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+w.root)
	proc.Stderr = os.Stderr
	return proc.Run()
}

func (w *nativeRunWorker) close() error {
	w.client.CloseIdleConnections()
	if err := w.engine("shutdown"); err != nil {
		return fmt.Errorf("shut down temporary build engine in %s: %w", w.root, err)
	}
	return os.RemoveAll(w.root)
}

func (w *nativeRunWorker) layer(ctx context.Context, cmd *instructions.RunCommand, img v1.Image, cfg *v1.ConfigFile, config dockerImageConfig, env []string, tmp string, output io.Writer) (v1.Layer, error) {
	// A build step runs exactly the selected command. Image entrypoints,
	// anonymous volumes and health checks apply when the final image runs.
	step := cfg.DeepCopy()
	step.Config = v1.Config{}
	img, err := mutate.ConfigFile(img, step)
	if err != nil {
		return nil, err
	}
	dir := filepath.Join(w.root, "images")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}
	base, err := storeImage(dir, nil, img, "")
	if err != nil {
		return nil, err
	}
	s := spec{Image: base.ID, Entrypoint: commitCommand(cmd.ShellDependantCmdLine, config.Shell), Env: env, User: config.User, WorkingDir: config.WorkingDir}
	s.HostConfig.NetworkMode = instructions.GetNetwork(cmd)
	call := socketJSONContext(ctx, w.client)
	var created struct{ ID string }
	if err := call("POST", "/containers/create?platform="+base.platform(), s, &created); err != nil {
		return nil, err
	}
	container := "/containers/" + created.ID
	if err := call("POST", container+"/start", nil, nil); err != nil {
		return nil, err
	}
	var status struct{ StatusCode int }
	if err := call("POST", container+"/wait", nil, &status); err != nil {
		return nil, err
	}
	logs, err := w.get(ctx, container+"/logs?stdout=1&stderr=1")
	if err != nil {
		return nil, err
	}
	err = copyContainerLogs(logs, output, output)
	logs.Close()
	if err != nil {
		return nil, err
	}
	if status.StatusCode != 0 {
		return nil, fmt.Errorf("command exited with status %d", status.StatusCode)
	}
	var changes []shared.Change
	if err := call("GET", container+"/changes", nil, &changes); err != nil {
		return nil, err
	}
	export, err := w.get(ctx, container+"/export")
	if err != nil {
		return nil, err
	}
	defer export.Close()
	layer, err := runChangesLayer(export, changes, tmp)
	if err != nil {
		return nil, err
	}
	if err := call("DELETE", container+"?v=1", nil, nil); err != nil {
		return nil, err
	}
	return layer, nil
}

func (w *nativeRunWorker) get(ctx context.Context, route string) (io.ReadCloser, error) {
	req, err := http.NewRequestWithContext(ctx, "GET", "http://localhost"+route, nil)
	if err != nil {
		return nil, err
	}
	res, err := w.client.Do(req)
	if err != nil {
		return nil, err
	}
	if res.StatusCode != 200 {
		defer res.Body.Close()
		msg, _ := io.ReadAll(io.LimitReader(res.Body, 4096))
		return nil, fmt.Errorf("%s: %s", res.Status, msg)
	}
	return res.Body, nil
}

func runChangesLayer(export io.Reader, changes []shared.Change, tmp string) (v1.Layer, error) {
	f, err := os.CreateTemp(tmp, "run-*.tar")
	if err != nil {
		return nil, err
	}
	defer f.Close()
	tw := tar.NewWriter(f)
	wanted := make(map[string]bool)
	for _, change := range changes {
		name := strings.TrimPrefix(change.Path, "/")
		if !fs.ValidPath(name) || name == "." || strings.Contains("/"+name, "/.wh.") {
			return nil, fmt.Errorf("invalid layer path %q", name)
		}
		switch name {
		case "etc/hosts", "etc/hostname", "etc/resolv.conf":
			continue
		}
		if change.Kind == 2 {
			whiteout := path.Join(path.Dir(name), ".wh."+path.Base(name))
			if err := tw.WriteHeader(&tar.Header{Name: whiteout, Typeflag: tar.TypeReg, Mode: 0600}); err != nil {
				return nil, err
			}
		} else {
			wanted[name] = true
		}
	}
	tr := tar.NewReader(export)
	for {
		h, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, err
		}
		if !wanted[h.Name] {
			continue
		}
		if err := tw.WriteHeader(h); err != nil {
			return nil, err
		}
		if _, err := io.Copy(tw, tr); err != nil {
			return nil, err
		}
		delete(wanted, h.Name)
	}
	for name := range wanted {
		return nil, fmt.Errorf("changed path %q missing from export", name)
	}
	if _, err := io.Copy(io.Discard, export); err != nil {
		return nil, err
	}
	if err := tw.Close(); err != nil {
		return nil, err
	}
	return tarball.LayerFromFile(f.Name())
}
