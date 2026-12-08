package main

import (
	"crypto/sha256"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"syscall"
)

// Go's Linux root loader uses the first available system bundle. Only copy
// parsed public certificates into the guest, even for a mixed PEM file.
func stageBuildCABundle(input string) (string, error) {
	paths := []string{
		"/etc/ssl/certs/ca-certificates.crt", "/etc/pki/tls/certs/ca-bundle.crt",
		"/etc/ssl/ca-bundle.pem", "/etc/pki/tls/cacert.pem",
		"/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem", "/etc/ssl/cert.pem",
	}
	if path := os.Getenv("SSL_CERT_FILE"); path != "" {
		paths = []string{path}
	}
	var public []byte
	seen := make(map[[sha256.Size]byte]bool)
	appendFile := func(path string, directoryEntry bool) error {
		f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NONBLOCK, 0)
		if err != nil {
			return err
		}
		defer f.Close()
		info, err := f.Stat()
		if err != nil {
			return err
		}
		if !info.Mode().IsRegular() {
			if directoryEntry {
				return nil
			}
			return fmt.Errorf("expected a regular TLS CA bundle at %s", path)
		}
		data, err := io.ReadAll(f)
		if err != nil {
			return err
		}
		for block, rest := pem.Decode(data); block != nil; block, rest = pem.Decode(rest) {
			if block.Type != "CERTIFICATE" || len(block.Headers) != 0 {
				continue
			}
			key := sha256.Sum256(block.Bytes)
			if seen[key] {
				continue
			}
			if _, err := x509.ParseCertificate(block.Bytes); err == nil {
				public = append(public, pem.EncodeToMemory(block)...)
				seen[key] = true
			}
		}
		return nil
	}
	found := false
	for _, path := range paths {
		err := appendFile(path, false)
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			return "", err
		}
		found = true
		break
	}
	dirs := []string{"/etc/ssl/certs", "/etc/pki/tls/certs"}
	if override := os.Getenv("SSL_CERT_DIR"); override != "" {
		dirs = filepath.SplitList(override)
	}
	for _, dir := range dirs {
		if dir == "" {
			continue
		}
		entries, err := os.ReadDir(dir)
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			return "", err
		}
		for _, entry := range entries {
			if kind := entry.Type(); !kind.IsRegular() && kind != os.ModeSymlink {
				continue
			}
			if err := appendFile(filepath.Join(dir, entry.Name()), true); err != nil && !errors.Is(err, os.ErrNotExist) && !errors.Is(err, os.ErrPermission) {
				return "", err
			}
		}
	}
	if !found && len(public) == 0 {
		return "", nil
	}
	const name = "registry-roots.pem"
	if err := os.WriteFile(filepath.Join(input, name), public, 0600); err != nil {
		return "", err
	}
	return "/codeyard-input/" + name, nil
}
