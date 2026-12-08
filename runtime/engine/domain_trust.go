package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"
)

// Load only the public certificate. Trust management must work with the engine
// stopped and must never create a key or copy one to an OS trust directory.
func domainCertificate(root, zone string, installing bool) (*x509.Certificate, error) {
	directory, name := "https-ca", "Codeyard Local Runtime CA"
	switch zone {
	case aliasZone:
		directory, name = aliasCADir, "Codeyard Local Domain CA"
	case "localhost":
	default:
		return nil, fmt.Errorf("unsupported runtime CA zone %q", zone)
	}
	file, err := os.OpenFile(filepath.Join(root, directory, "ca.pem"), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return nil, fmt.Errorf("read the runtime CA (enable local HTTPS first): %w", err)
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	const maxPEM = 64 << 10
	if !info.Mode().IsRegular() || info.Size() > maxPEM {
		return nil, errors.New("expected a regular runtime CA certificate file under 64 KiB")
	}
	data, err := io.ReadAll(io.LimitReader(file, maxPEM+1))
	if err != nil {
		return nil, err
	}
	if len(data) > maxPEM {
		return nil, errors.New("runtime CA certificate exceeds 64 KiB")
	}
	block, rest := pem.Decode(data)
	if block == nil || block.Type != "CERTIFICATE" || len(bytes.TrimSpace(rest)) != 0 {
		return nil, errors.New("expected one public runtime CA certificate")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return nil, err
	}
	if !cert.IsCA || cert.Subject.CommonName != name || cert.CheckSignatureFrom(cert) != nil {
		return nil, errors.New("invalid Codeyard runtime CA")
	}
	if installing {
		if !cert.MaxPathLenZero || !cert.PermittedDNSDomainsCritical || !slices.Equal(cert.PermittedDNSDomains, []string{zone}) {
			return nil, fmt.Errorf("the runtime CA must be constrained to %s", zone)
		}
		now := time.Now()
		if now.Before(cert.NotBefore) || !now.Before(cert.NotAfter) {
			return nil, errors.New("the runtime CA is outside its validity period")
		}
	}
	return cert, nil
}

// Pass the validated DER snapshot, even if the runtime store is replaced while
// the user is interacting with the macOS authorization prompt.
func changeMacDomainTrust(cert *x509.Certificate, install bool) error {
	args := []string{"remove-trusted-cert"}
	if install {
		keychain, err := exec.Command("/usr/bin/security", "default-keychain", "-d", "user").Output()
		if err != nil {
			return fmt.Errorf("find default user keychain: %w", err)
		}
		path := strings.Trim(strings.TrimSpace(string(keychain)), "\"")
		if !filepath.IsAbs(path) {
			return errors.New("no default macOS user keychain found")
		}
		args = []string{"add-trusted-cert", "-r", "trustRoot", "-p", "ssl", "-k", path}
	}
	dir, err := os.MkdirTemp("", "codeyard-ca-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(dir)
	path := filepath.Join(dir, "ca.der")
	if err := os.WriteFile(path, cert.Raw, 0600); err != nil {
		return err
	}
	out, err := exec.Command("/usr/bin/security", append(args, path)...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("change user TLS trust: %w: %s", err, bytes.TrimSpace(out))
	}
	return nil
}

type linuxTrustStore struct {
	directory, updater string
	args               []string
}

func systemTrustStore() (linuxTrustStore, error) {
	for _, s := range []linuxTrustStore{
		{"/etc/pki/ca-trust/source/anchors", "/usr/sbin/update-ca-trust", []string{"extract"}},
		{"/usr/local/share/ca-certificates", "/usr/sbin/update-ca-certificates", nil},
	} {
		if info, err := os.Stat(s.directory); err == nil && info.IsDir() {
			if file, err := os.Stat(s.updater); err == nil && file.Mode().IsRegular() && file.Mode().Perm()&0111 != 0 {
				return s, nil
			}
		}
	}
	return linuxTrustStore{}, errors.New("no supported system CA store found (install ca-certificates)")
}

func (s linuxTrustStore) refresh() error {
	out, err := exec.Command(s.updater, s.args...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("%s: %w: %s", s.updater, err, bytes.TrimSpace(out))
	}
	return nil
}

func (s linuxTrustStore) change(cert *x509.Certificate, install bool) error {
	dir, err := os.Open(s.directory)
	if err != nil {
		return err
	}
	defer dir.Close()
	if err = syscall.Flock(int(dir.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	path := filepath.Join(s.directory, fmt.Sprintf("codeyard-%x.crt", sha256.Sum256(cert.Raw)))
	data := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cert.Raw})
	prior, err := os.ReadFile(path)
	exists := err == nil
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	if exists && !bytes.Equal(prior, data) {
		return fmt.Errorf("unexpected certificate at %s", path)
	}
	changed := exists != install
	if changed {
		if install {
			err = writeDomainAnchor(path, data)
		} else {
			err = os.Remove(path)
		}
		if err != nil {
			return err
		}
	}
	if err = s.refresh(); err != nil && changed {
		var undo error
		if install {
			undo = os.Remove(path)
		} else {
			undo = writeDomainAnchor(path, data)
		}
		if undo == nil {
			undo = s.refresh()
		}
		return errors.Join(err, undo)
	}
	return err
}

func writeDomainAnchor(path string, data []byte) error {
	f, err := os.CreateTemp(filepath.Dir(path), ".codeyard-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.Write(data); err == nil {
		err = f.Chmod(0644)
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(f.Name(), path)
}
