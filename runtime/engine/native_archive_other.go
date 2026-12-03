//go:build !linux

package main

import (
	"fmt"
	"net/http"
)

func nativeOfflineArchive(method, file string) error {
	return fmt.Errorf("native filesystem access requires Linux")
}
func (e *engine) nativeStoppedFiles(w http.ResponseWriter, r *http.Request, c *container, preserveOwner bool) {
	problem(w, 501, "native filesystem access requires Linux")
}
