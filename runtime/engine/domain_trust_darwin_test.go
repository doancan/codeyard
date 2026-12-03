package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"
)

// Exercise Security.framework's SSL policy against real runtime certificates.
// External trust settings keep this test independent of the login keychain.
func TestMacLocalTLSPolicy(t *testing.T) {
	dir := t.TempDir()
	ca, err := openLocalCA(dir)
	if err != nil {
		t.Fatal(err)
	}
	leaf, err := ca.issue("web.localhost", time.Now())
	if err != nil {
		t.Fatal(err)
	}
	caPath := filepath.Join(dir, "root.der")
	leafPath := filepath.Join(dir, "leaf.der")
	for path, der := range map[string][]byte{caPath: ca.cert.Raw, leafPath: leaf.Leaf.Raw} {
		if err := os.WriteFile(path, der, 0600); err != nil {
			t.Fatal(err)
		}
	}
	settings := filepath.Join(dir, "trust.plist")
	check := func(wantSuccess bool, args ...string) {
		t.Helper()
		out, err := exec.Command("/usr/bin/security", args...).CombinedOutput()
		if (err == nil) != wantSuccess {
			t.Fatalf("security %v: %v: %s", args, err, out)
		}
	}
	check(true, "add-trusted-cert", "-r", "trustRoot", "-p", "ssl", "-o", settings, caPath)
	check(false, "verify-cert", "-L", "-p", "ssl", "-n", "web.localhost", "-c", leafPath)
	check(true, "verify-cert", "-L", "-p", "ssl", "-n", "web.localhost", "-c", leafPath, "-r", caPath)
	check(false, "verify-cert", "-L", "-p", "ssl", "-n", "other.localhost", "-c", leafPath, "-r", caPath)
}
