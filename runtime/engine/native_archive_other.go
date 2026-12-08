//go:build !linux

package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
)

func nativeOfflineArchive(method, file string) error {
	return fmt.Errorf("native filesystem access requires Linux")
}
func nativeBundleFiles(w http.ResponseWriter, r *http.Request, bundle string, preserveOwner, export bool) {
	problem(w, 501, "native filesystem access requires Linux")
}

func nativeVolumeTransfer(ctx context.Context, bundle, method, path string, in io.Reader, out io.Writer) (bool, error) {
	return false, fmt.Errorf("native filesystem access requires Linux")
}
func nativeVolumeArchive(bundle, method, path string) error {
	return fmt.Errorf("native filesystem access requires Linux")
}

func nativeBundleChanges(ctx context.Context, bundle string) (json.RawMessage, error) {
	return nil, fmt.Errorf("native filesystem access requires Linux")
}
