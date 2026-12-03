package main

import (
	"archive/tar"
	"bufio"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"

	"codeyard/runtime/shared"
)

// The parent opens the merged overlay before the workload can stop. The child
// inherits that mount, then changes root before inspecting any image paths.
func exportWorkload(req shared.Request, dedicated bool, out *eventWriter) error {
	// The dedicated disk is visible here without the mounts attached to /workload.
	path := "/container-disk/rootfs"
	if !dedicated {
		if req.RootID != "" {
			_, err := withWorkloadLayers(req, func(layers workloadLayers) (int, error) {
				return 0, exportDirectory(filepath.Join(layers.bundle, "rootfs"), out)
			})
			return err
		}
		value, ok := execBundles.Load(req.ID)
		if !ok {
			return fmt.Errorf("container filesystem is unavailable")
		}
		path = filepath.Join(value.(workloadLayers).bundle, "rootfs")
	}
	return exportDirectory(path, out)
}

func exportDirectory(path string, out *eventWriter) error {
	root, err := os.Open(path)
	if err != nil {
		return err
	}
	defer root.Close()
	cmd := exec.Command("/codeyard-agent", "export-root")
	cmd.ExtraFiles = []*os.File{root}
	cmd.Stdout = outputStream{out, "stdout"}
	cmd.Stderr = outputStream{out, "stderr"}
	return cmd.Run()
}

func exportRoot() error {
	if err := syscall.Fchdir(3); err != nil {
		return err
	}
	if err := syscall.Chroot("."); err != nil {
		return err
	}
	syscall.Close(3)
	if err := os.Chdir("/"); err != nil {
		return err
	}
	return writeArchive(".", false)
}

func writeArchive(source string, includeBase bool) error {
	buf := bufio.NewWriterSize(os.Stdout, 64<<10)
	archive := tar.NewWriter(buf)
	links := map[[2]uint64]string{}
	err := filepath.WalkDir(source, func(name string, entry fs.DirEntry, err error) error {
		if err != nil || (name == source && !includeBase) {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		if info.Mode()&os.ModeSocket != 0 {
			return nil
		}
		var link string
		if info.Mode()&os.ModeSymlink != 0 {
			link, err = os.Readlink(name)
			if err != nil {
				return err
			}
		}
		header, err := tar.FileInfoHeader(info, link)
		if err != nil {
			return err
		}
		relative, err := filepath.Rel(source, name)
		if err != nil {
			return err
		}
		header.Name = relative
		if includeBase {
			header.Name = filepath.Join(filepath.Base(source), relative)
		}
		if stat, ok := info.Sys().(*syscall.Stat_t); ok && info.Mode().IsRegular() && stat.Nlink > 1 {
			key := [2]uint64{uint64(stat.Dev), stat.Ino}
			if existing, ok := links[key]; ok {
				header.Typeflag = tar.TypeLink
				header.Linkname = existing
				header.Size = 0
			} else {
				links[key] = header.Name
			}
		}
		if err := archive.WriteHeader(header); err != nil {
			return err
		}
		if !info.Mode().IsRegular() || header.Typeflag == tar.TypeLink {
			return nil
		}
		f, err := os.OpenFile(name, os.O_RDONLY|syscall.O_NONBLOCK|syscall.O_NOFOLLOW, 0)
		if err != nil {
			return err
		}
		defer f.Close()
		current, err := f.Stat()
		if err != nil {
			return err
		}
		if !os.SameFile(info, current) {
			return fmt.Errorf("file changed during export: %s", name)
		}
		_, err = io.CopyN(archive, f, header.Size)
		return err
	})
	if err != nil {
		return err
	}
	if err := archive.Close(); err != nil {
		return err
	}
	return buf.Flush()
}

func serveExport(req shared.Request, dedicated bool, out *eventWriter) {
	if err := exportWorkload(req, dedicated, out); err != nil {
		out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error())})
		out.send(shared.Event{Stream: "exit", Code: 1})
		return
	}
	out.send(shared.Event{Stream: "exit"})
}
