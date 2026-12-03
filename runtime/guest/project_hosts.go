package main

import (
	"bytes"
	"codeyard/runtime/shared"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"syscall"
	"time"
)

const projectHostsDir = "/codeyard-project-names"

type projectHosts struct {
	source       *os.Root
	dir, gateway string
	previous     os.FileInfo
	keepNAT      bool
	extraHosts   []string
}

// A shared directory can briefly return ENOENT or ESTALE after a host-side
// rename. Publish complete snapshots on the guest filesystem so the resolver
// can keep using the previous generation throughout that interval.
func (h *projectHosts) refresh() error {
	info, err := h.source.Stat("hosts")
	if err != nil {
		return err
	}
	if h.previous != nil && os.SameFile(h.previous, info) && h.previous.Size() == info.Size() && h.previous.ModTime().Equal(info.ModTime()) {
		return nil
	}
	contents, err := h.source.ReadFile("hosts")
	if err != nil {
		return err
	}
	if !bytes.HasPrefix(contents, []byte("127.0.0.1 localhost\n")) {
		return fmt.Errorf("incomplete project hosts file")
	}
	if h.gateway != "" && (h.keepNAT || bytes.Count(contents, []byte("\n")) > 2) {
		row := []byte(h.gateway + " host.docker.internal\n")
		i := bytes.Index(contents, []byte(" host.docker.internal\n"))
		if i == -1 {
			contents = append(contents, row...)
		} else {
			start := bytes.LastIndexByte(contents[:i], '\n') + 1
			if bytes.ContainsRune(contents[start:i], ':') {
				// Keep the existing IPv4 gateway first on dual-stack bridges.
				contents = slices.Insert(contents, start, row...)
			}
		}
	}
	extra, err := shared.ExtraHostRows(h.extraHosts, h.gateway)
	if err != nil {
		return err
	}
	contents = append([]byte(extra), contents...)
	next := filepath.Join(h.dir, ".staging", "hosts")
	if err = os.WriteFile(next, contents, 0644); err != nil {
		return err
	}
	if h.keepNAT {
		if err = appendImageHosts(next); err != nil {
			return err
		}
	}
	if err = os.Rename(next, filepath.Join(h.dir, "hosts")); err != nil {
		return err
	}
	h.previous = info
	return nil
}

func appendImageHosts(next string) error {
	image, err := os.Open("/codeyard-image-hosts")
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	defer image.Close()
	info, err := image.Stat()
	if err != nil {
		return err
	}
	dst, err := os.OpenFile(next, os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		return err
	}
	if _, err = io.Copy(dst, image); err == nil {
		stat := info.Sys().(*syscall.Stat_t)
		err = dst.Chown(int(stat.Uid), int(stat.Gid))
	}
	if err == nil {
		err = dst.Chmod(info.Mode().Perm())
	}
	return errors.Join(err, dst.Close())
}

func (h *projectHosts) initialize() error {
	if err := os.Mkdir(h.dir, 0755); err != nil {
		return err
	}
	// Prepare new generations privately until the image ownership and mode are in place.
	if err := os.Mkdir(filepath.Join(h.dir, ".staging"), 0700); err != nil {
		return err
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		err := h.refresh()
		if err == nil {
			return nil
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("initial project hosts: %w", err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func (h *projectHosts) watch(ctx context.Context) {
	tick := time.NewTicker(200 * time.Millisecond)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
			_ = h.refresh()
		}
	}
}

func dedicatedProjectGateway() string {
	gateway, err := os.ReadFile("/codeyard-project-gateway")
	if err == nil {
		return string(gateway)
	}
	return hostGateway()
}

func watchProjectHosts() error {
	// fd 3 retains the original shared mount after the guest copy covers it.
	source, err := os.OpenRoot("/proc/self/fd/3")
	if err != nil {
		return err
	}
	defer source.Close()
	extra, err := dedicatedExtraHosts()
	if err != nil {
		return err
	}
	h := projectHosts{extraHosts: extra, source: source, dir: projectHostsDir, gateway: dedicatedProjectGateway(), keepNAT: defaultNAT()}

	h.watch(context.Background())
	return nil
}

func setupProjectHosts() error {
	workload, err := os.OpenRoot(root)
	if err != nil {
		return err
	}
	defer workload.Close()
	dir, err := workload.Open("run/codeyard-net")
	if err != nil {
		return err
	}
	defer dir.Close()
	target := fmt.Sprintf("/proc/self/fd/%d", dir.Fd())
	source, err := os.OpenRoot(target)
	if err != nil {
		return err
	}
	defer source.Close()
	extra, err := dedicatedExtraHosts()
	if err != nil {
		return err
	}
	h := projectHosts{extraHosts: extra, source: source, dir: projectHostsDir, gateway: dedicatedProjectGateway(), keepNAT: defaultNAT()}

	if err = h.initialize(); err != nil {
		return err
	}
	if err = syscall.Mount(projectHostsDir, target, "", syscall.MS_BIND, ""); err != nil {
		return err
	}
	// Reopen the new top mount for remounting through a workload-rooted path.
	mounted, err := workload.Open("run/codeyard-net")
	if err != nil {
		return err
	}
	defer mounted.Close()
	if err = syscall.Mount("", fmt.Sprintf("/proc/self/fd/%d", mounted.Fd()), "", syscall.MS_BIND|syscall.MS_REMOUNT|syscall.MS_RDONLY|syscall.MS_NODEV|syscall.MS_NOSUID|syscall.MS_NOEXEC, ""); err != nil {
		return err
	}
	if !h.keepNAT {
		if err = workload.Remove("etc/hosts"); err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
		if err = workload.Symlink("/run/codeyard-net/hosts", "etc/hosts"); err != nil {
			return err
		}
	}
	watcher := exec.Command("/codeyard-agent", "watch-project-hosts")
	watcher.ExtraFiles = []*os.File{dir}
	watcher.Stderr = os.Stderr
	if err = watcher.Start(); err != nil {
		return err
	}
	return watcher.Process.Release()
}

func sharedProjectHosts(ctx context.Context, source, bundle, gateway string, extra []string) (string, func(), error) {
	root, err := os.OpenRoot(source)
	if err != nil {
		return "", nil, err
	}
	h := projectHosts{extraHosts: extra, source: root, dir: filepath.Join(bundle, "project-hosts"), gateway: gateway}
	if err = h.initialize(); err != nil {
		root.Close()
		return "", nil, err
	}
	ctx, cancel := context.WithCancel(ctx)
	done := make(chan struct{})
	go func() { defer close(done); defer root.Close(); h.watch(ctx) }()
	return h.dir, func() { cancel(); <-done }, nil
}
