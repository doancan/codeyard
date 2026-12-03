package main

import (
	"codeyard/runtime/shared"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http/httputil"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
)

// runc enters the workload namespaces before starting the trusted helper.
// Keeping the executable on an inherited descriptor also works with scratch images.
func serveArchive(req shared.Request, dedicated bool, in io.Reader, conn io.Writer) {
	out := &eventWriter{encoder: json.NewEncoder(conn)}
	op, id := req.Archive, req.ID
	if !dedicated && req.RootID != "" {
		code, err := withWorkloadLayers(req, func(layers workloadLayers) (int, error) {
			cmd := exec.Command("/codeyard-agent", "offline-archive", op.Method, op.Path)
			cmd.Dir = filepath.Join(layers.bundle, "rootfs")
			for i, v := range req.Volumes {
				source, release, err := mountSharedVolume(v)
				if err != nil {
					return 1, err
				}
				defer release()
				req.Volumes[i].Name = source
			}
			if len(req.Volumes) > 0 || req.ReadonlyRootfs {
				setup, err := json.Marshal(archiveMounts{req.Volumes, req.ReadonlyRootfs})
				if err != nil {
					return 1, err
				}
				cmd.Env = append(os.Environ(), "CODEYARD_ARCHIVE_MOUNTS="+string(setup))
				cmd.SysProcAttr = &syscall.SysProcAttr{Cloneflags: syscall.CLONE_NEWNS}
			}
			return runArchive(cmd, op.Method, in, out)
		})
		if err != nil {
			out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error())})
		}
		out.send(shared.Event{Stream: "exit", Code: code})
		return
	}
	var cmd *exec.Cmd
	if dedicated {
		cmd = exec.Command("/codeyard-agent", "dedicated-archive", op.Method, op.Path)
	} else {
		if _, ok := execBundles.Load(id); !ok {
			out.send(shared.Event{Stream: "exit", Code: 1})
			return
		}
		agent, err := os.Open("/codeyard-agent")
		if err != nil {
			out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error())})
			out.send(shared.Event{Stream: "exit", Code: 1})
			return
		}
		defer agent.Close()
		cmd = exec.Command("/runc", "exec", "--cwd", "/", "--user", "0:0", "--preserve-fds", "1", id, "/proc/self/fd/3", "archive-path", op.Method, op.Path)
		cmd.ExtraFiles = []*os.File{agent}
	}
	code, err := runArchive(cmd, op.Method, in, out)
	if err != nil {
		out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error())})
	}
	out.send(shared.Event{Stream: "exit", Code: code})
}

func runArchive(cmd *exec.Cmd, method string, in io.Reader, out *eventWriter) (int, error) {
	cmd.Stdout = outputStream{out, "stdout"}
	cmd.Stderr = outputStream{out, "stderr"}
	if method == "PUT" || method == shared.ArchivePutOwned {
		cmd.Stdin = httputil.NewChunkedReader(in)
	}
	err := cmd.Run()
	code := 0
	if err != nil {
		code = 1
		var exit *exec.ExitError
		if errors.As(err, &exit) && exit.ExitCode() == 44 {
			code = 44
		}
	}
	return code, err
}

func archivePath(method, file string) error {
	if !filepath.IsAbs(file) {
		return fmt.Errorf("absolute path required")
	}
	clean := filepath.Clean(file)
	switch method {
	case "HEAD":
		info, err := os.Lstat(clean)
		if err != nil {
			if os.IsNotExist(err) {
				os.Exit(44)
			}
			return err
		}
		link := ""
		if info.Mode()&os.ModeSymlink != 0 {
			link, err = os.Readlink(clean)
			if err != nil {
				return err
			}
		}
		return json.NewEncoder(os.Stdout).Encode(map[string]any{"name": info.Name(), "mode": info.Mode(), "size": info.Size(), "mtime": info.ModTime(), "linkTarget": link})
	case "GET":
		return writeArchive(clean, clean != "/" && !strings.HasSuffix(file, "/."))
	case "PUT", shared.ArchivePutOwned:
		dest, err := os.OpenRoot(clean)
		if err != nil {
			return err
		}
		defer dest.Close()
		return unpackArchive(dest, os.Stdin, method == shared.ArchivePutOwned)
	default:
		return fmt.Errorf("invalid archive operation")
	}
}

type archiveMounts struct {
	Volumes      []shared.Volume
	ReadOnlyRoot bool
}

// The helper inherits its own mount namespace and starts in the mounted overlay.
// Make its mounts private before attaching storage, then chroot before extracting files.
func prepareArchiveMounts() error {
	raw := os.Getenv("CODEYARD_ARCHIVE_MOUNTS")
	if raw == "" {
		return nil
	}
	var mounts archiveMounts
	if err := json.Unmarshal([]byte(raw), &mounts); err != nil {
		return err
	}
	if err := syscall.Mount("", "/", "", syscall.MS_REC|syscall.MS_PRIVATE, ""); err != nil {
		return err
	}
	sort.SliceStable(mounts.Volumes, func(i, j int) bool {
		return len(mounts.Volumes[i].Target) < len(mounts.Volumes[j].Target)
	})
	for _, v := range mounts.Volumes {
		if err := bindIntoRoot(".", v.Name, v.Target, v.ReadOnly); err != nil {
			return err
		}
	}
	if mounts.ReadOnlyRoot {
		return syscall.Mount("", ".", "", syscall.MS_REMOUNT|syscall.MS_BIND|syscall.MS_RDONLY, "")
	}
	return nil
}
