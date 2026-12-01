package main

import (
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"time"
)

func (e *engine) queueArchive(c *container, r *http.Request) error {
	dest := r.URL.Query().Get("path")
	if !filepath.IsAbs(dest) {
		return fmt.Errorf("specify an absolute container destination")
	}
	inbox := e.path(c, "inbox")
	if err := os.MkdirAll(inbox, 0700); err != nil {
		return err
	}
	tmp, err := os.MkdirTemp(inbox, ".incoming-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	if err := os.WriteFile(filepath.Join(tmp, "path"), []byte(filepath.Clean(dest)), 0600); err != nil {
		return err
	}
	f, err := os.Create(filepath.Join(tmp, "archive.tar"))
	if err != nil {
		return err
	}
	_, err = io.Copy(f, r.Body)
	closeErr := f.Close()
	if err == nil {
		err = closeErr
	}
	if err != nil {
		return err
	}
	return os.Rename(tmp, filepath.Join(inbox, fmt.Sprintf("%020d-%s", time.Now().UnixNano(), makeID())))
}
