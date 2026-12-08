package main

import (
	"codeyard/runtime/shared/fsarchive"
	"os"
	"path/filepath"
	"strings"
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
			err = fsarchive.Unpack(target, f, markerErr == nil)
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
