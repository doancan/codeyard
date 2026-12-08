package main

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestGrypeDigestMismatchDoesNotExtractExecutable(t *testing.T) {
	var archive bytes.Buffer
	compressed := gzip.NewWriter(&archive)
	writer := tar.NewWriter(compressed)
	data := []byte("test executable")
	if err := writer.WriteHeader(&tar.Header{Name: "grype", Typeflag: tar.TypeReg, Size: int64(len(data))}); err != nil {
		t.Fatal(err)
	}
	if _, err := writer.Write(data); err != nil {
		t.Fatal(err)
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	if err := compressed.Close(); err != nil {
		t.Fatal(err)
	}
	stage := t.TempDir()
	err := unpackGrype(stage, &archive, strings.Repeat("0", 64))
	if err == nil || !strings.Contains(err.Error(), "SHA-256") {
		t.Fatalf("expected checksum failure, got %v", err)
	}
	if _, err := os.Stat(filepath.Join(stage, "grype")); !os.IsNotExist(err) {
		t.Fatalf("unexpected executable after checksum failure: %v", err)
	}
}
