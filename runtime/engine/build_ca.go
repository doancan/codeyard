package main

import (
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"os"
	"path/filepath"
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
	for _, path := range paths {
		info, err := os.Stat(path)
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			return "", err
		}
		if !info.Mode().IsRegular() {
			return "", fmt.Errorf("expected a regular TLS CA bundle at %s", path)
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return "", err
		}
		var public []byte
		for block, rest := pem.Decode(data); block != nil; block, rest = pem.Decode(rest) {
			if block.Type != "CERTIFICATE" || len(block.Headers) != 0 {
				continue
			}
			if _, err := x509.ParseCertificate(block.Bytes); err == nil {
				public = append(public, pem.EncodeToMemory(block)...)
			}
		}
		const name = "registry-roots.pem"
		if err := os.WriteFile(filepath.Join(input, name), public, 0600); err != nil {
			return "", err
		}
		return "/codeyard-input/" + name, nil
	}
	return "", nil
}
