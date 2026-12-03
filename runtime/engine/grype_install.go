package main

import (
	"archive/tar"
	"compress/gzip"
	"crypto/sha256"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"time"
)

const grypeVersion = "0.122.1"

// SHA-256 values from Anchore's grype_0.122.1_checksums.txt release asset.
var grypeArchives = map[string]string{
	"darwin_amd64": "8063aef11b52e6da342068aa6980e92f40b28849eff990c8375a0a8e6b6dfbc5",
	"darwin_arm64": "8bbb3c01695d1e954875cf9f7403c5d3cdb652caf763867955fad520e3cd6c00",
	"linux_amd64":  "f1ba7e2917ee1395618de20a98da0aa7c0fb1788927797651047c50502a37538",
	"linux_arm64":  "819e5be3d9516432fedb7b6b56df7306c3a16607606dfc05826eefbb00e471da",
}

func scanExecutable(root string) (string, error) {
	if path, err := exec.LookPath("grype"); err == nil {
		return path, nil
	} else if !errors.Is(err, exec.ErrNotFound) {
		return "", err
	}
	platform := runtime.GOOS + "_" + runtime.GOARCH
	expected, ok := grypeArchives[platform]
	if !ok {
		return "", fmt.Errorf("install Grype on PATH for %s", platform)
	}
	dir := filepath.Join(root, "tools", "grype", grypeVersion, platform)
	dest := filepath.Join(dir, "grype")
	if info, err := os.Lstat(dest); err == nil {
		if !info.Mode().IsRegular() || info.Mode().Perm()&0100 == 0 {
			return "", fmt.Errorf("invalid cached Grype executable: %s", dest)
		}
		return dest, nil
	} else if !os.IsNotExist(err) {
		return "", err
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	stage, err := os.MkdirTemp(dir, ".install-")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(stage)
	url := fmt.Sprintf("https://github.com/anchore/grype/releases/download/v%s/grype_%s_%s.tar.gz", grypeVersion, grypeVersion, platform)
	fmt.Fprintf(os.Stderr, "Downloading Grype %s for %s\n", grypeVersion, platform)
	client := http.Client{Timeout: 5 * time.Minute}
	resp, err := client.Get(url)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("download Grype: %s", resp.Status)
	}
	if err := unpackGrype(stage, resp.Body, expected); err != nil {
		return "", err
	}
	// Concurrent first scans may publish identical, fully verified copies.
	return dest, os.Rename(filepath.Join(stage, "grype"), dest)
}

func unpackGrype(stage string, body io.Reader, expected string) error {
	archive, err := os.Create(filepath.Join(stage, "archive"))
	if err != nil {
		return err
	}
	defer archive.Close()
	hash := sha256.New()
	const maxArchive = 128 << 20
	size, err := io.Copy(io.MultiWriter(archive, hash), io.LimitReader(body, maxArchive+1))
	if err != nil {
		return err
	}
	if size > maxArchive || fmt.Sprintf("%x", hash.Sum(nil)) != expected {
		return errors.New("Grype release archive failed SHA-256 verification")
	}
	if _, err := archive.Seek(0, io.SeekStart); err != nil {
		return err
	}
	stream, err := gzip.NewReader(archive)
	if err != nil {
		return err
	}
	defer stream.Close()
	reader := tar.NewReader(stream)
	for {
		header, err := reader.Next()
		if err == io.EOF {
			return errors.New("Grype executable missing from release")
		}
		if err != nil {
			return err
		}
		if header.Name == "grype" && header.Typeflag == tar.TypeReg {
			out, err := os.OpenFile(filepath.Join(stage, "grype"), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0700)
			if err != nil {
				return err
			}
			_, err = io.Copy(out, reader)
			return errors.Join(err, out.Close())
		}
	}
}
