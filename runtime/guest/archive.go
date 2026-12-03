package main

import (
	"archive/tar"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"syscall"
)

func importInbox() error {
	dirs, err := os.ReadDir("/inbox")
	if err != nil {
		return err
	}
	fs, err := os.OpenRoot(root)
	if err != nil {
		return err
	}
	defer fs.Close()
	for _, dir := range dirs {
		if !dir.IsDir() || strings.HasPrefix(dir.Name(), ".") {
			continue
		}
		path := filepath.Join("/inbox", dir.Name())
		data, err := os.ReadFile(filepath.Join(path, "path"))
		if err != nil {
			return err
		}
		dest := strings.TrimPrefix(string(data), "/")
		if dest == "" {
			dest = "."
		}
		_, markerErr := os.Stat(filepath.Join(path, "preserve-owner"))
		if markerErr != nil && !os.IsNotExist(markerErr) {
			return markerErr
		}
		target, err := fs.OpenRoot(dest)
		if err != nil {
			return err
		}
		f, err := os.Open(filepath.Join(path, "archive.tar"))
		if err == nil {
			err = unpackArchive(target, f, markerErr == nil)
			f.Close()
		}
		target.Close()
		if err != nil {
			return err
		}
		if err := os.RemoveAll(path); err != nil {
			return err
		}
	}
	return nil
}
func unpackArchive(dest *os.Root, r io.Reader, preserveOwner bool) error {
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
