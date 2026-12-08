// Package fsarchive implements container file transfers. Process and Write run
// inside the target filesystem namespace, including for scratch images.
package fsarchive

import (
	"archive/tar"
	"bufio"
	"codeyard/runtime/shared"
	"encoding/json"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"syscall"
)

func Process(method, file string) error {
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
		return Write(clean, clean != "/" && !strings.HasSuffix(file, "/."))
	case "PUT", shared.ArchivePutOwned:
		dest, err := os.OpenRoot(clean)
		if err != nil {
			return err
		}
		defer dest.Close()
		return Unpack(dest, os.Stdin, method == shared.ArchivePutOwned)
	default:
		return fmt.Errorf("invalid archive operation")
	}
}

func Write(source string, includeBase bool) error {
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

func Unpack(dest *os.Root, r io.Reader, preserveOwner bool) error {
	tr := tar.NewReader(r)
	for {
		h, err := tr.Next()
		if err == io.EOF {
			return nil
		}
		if err != nil {
			return err
		}
		name := filepath.Clean(h.Name)
		if !filepath.IsLocal(name) {
			return fmt.Errorf("invalid archive path %q", name)
		}
		if name == "." {
			continue
		}
		if err := dest.MkdirAll(filepath.Dir(name), 0755); err != nil {
			return err
		}
		if preserveOwner && (h.Uid < 0 || h.Gid < 0 || uint64(h.Uid) >= 1<<32-1 || uint64(h.Gid) >= 1<<32-1) {
			return fmt.Errorf("invalid numeric ownership for %q", name)
		}
		mode := os.FileMode(h.Mode) & os.ModePerm
		switch h.Typeflag {
		case tar.TypeDir:
			err = dest.MkdirAll(name, mode)
			if err == nil && preserveOwner {
				err = dest.Lchown(name, h.Uid, h.Gid)
			}
			if err == nil {
				err = dest.Chmod(name, mode)
			}
		case tar.TypeReg, tar.TypeRegA:
			if existing, err := dest.Lstat(name); err == nil && !existing.Mode().IsRegular() {
				if existing.Mode()&os.ModeSymlink == 0 {
					return fmt.Errorf("cannot overwrite special file or directory %q", name)
				}
				if err := dest.Remove(name); err != nil {
					return err
				}
			}
			f, err := dest.OpenFile(name, os.O_CREATE|os.O_WRONLY|os.O_TRUNC|syscall.O_NONBLOCK|syscall.O_NOFOLLOW, mode)
			if err != nil {
				return err
			}
			_, err = io.Copy(f, tr)
			if err == nil && preserveOwner {
				err = f.Chown(h.Uid, h.Gid)
			}
			if err == nil {
				err = f.Chmod(mode)
			}
			closeErr := f.Close()
			if err != nil {
				return err
			}
			if closeErr != nil {
				return closeErr
			}
		case tar.TypeSymlink:
			if err := dest.Remove(name); err != nil && !os.IsNotExist(err) {
				return err
			}
			err = dest.Symlink(h.Linkname, name)
			if err == nil && preserveOwner {
				err = dest.Lchown(name, h.Uid, h.Gid)
			}
		case tar.TypeLink:
			if !filepath.IsLocal(h.Linkname) {
				return fmt.Errorf("invalid archive link")
			}
			err = dest.Link(h.Linkname, name)
		default:
			return fmt.Errorf("unsupported tar entry type %d", h.Typeflag)
		}
		if err != nil {
			return err
		}
	}
}
