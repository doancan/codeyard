package main

import (
	"crypto/sha256"
	"crypto/x509"
	"fmt"
	"os"
	"path/filepath"
	"testing"
)

func TestDomainAnchorRollback(t *testing.T) {
	dir := t.TempDir()
	store := linuxTrustStore{directory: dir, updater: "/usr/bin/false"}
	cert := &x509.Certificate{Raw: []byte("test certificate")}
	path := filepath.Join(dir, fmt.Sprintf("codeyard-%x.crt", sha256.Sum256(cert.Raw)))
	if err := store.change(cert, true); err == nil {
		t.Fatal("install succeeded despite updater failure")
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("failed installation left anchor: %v", err)
	}
	store.updater = "/usr/bin/true"
	if err := store.change(cert, true); err != nil {
		t.Fatal(err)
	}
	store.updater = "/usr/bin/false"
	if err := store.change(cert, false); err == nil {
		t.Fatal("removal succeeded despite updater failure")
	}
	store.updater = "/usr/bin/true"
	if _, err := os.Stat(path); err != nil {
		t.Fatal("failed removal did not restore anchor", err)
	}
	if err := store.change(cert, false); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("unrelated"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := store.change(cert, false); err == nil {
		t.Fatal("removed unrelated anchor")
	}
	if data, err := os.ReadFile(path); err != nil || string(data) != "unrelated" {
		t.Fatalf("foreign anchor changed: %q, %v", data, err)
	}
}
