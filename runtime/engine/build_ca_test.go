package main

import (
	"bytes"
	"encoding/pem"
	"os"
	"path/filepath"
	"testing"
)

func TestBuildCABundleStagesOnlyPublicCertificates(t *testing.T) {
	ca, err := openLocalCA(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	root := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: ca.cert.Raw})
	data := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: []byte("private test data")})
	data = append(data, pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: []byte("invalid")})...)
	data = append(data, root...)
	bundle := filepath.Join(t.TempDir(), "mixed.pem")
	if err := os.WriteFile(bundle, data, 0600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("SSL_CERT_FILE", bundle)
	input := t.TempDir()
	path, err := stageBuildCABundle(input)
	if err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile(filepath.Join(input, filepath.Base(path)))
	if err != nil || !bytes.Equal(got, root) {
		t.Fatalf("unexpected guest CA bundle (size %d, err %v)", len(got), err)
	}
}
