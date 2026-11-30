package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestReadReceiverConfigAllowsLegacyReadAccess(t *testing.T) {
	path := filepath.Join(t.TempDir(), "collector.json")
	content := []byte(`{"version":1}`)
	for _, mode := range []os.FileMode{0o600, 0o640, 0o644, 0o400} {
		if err := os.WriteFile(path, content, 0o600); err != nil {
			t.Fatal(err)
		}
		if err := os.Chmod(path, mode); err != nil {
			t.Fatal(err)
		}
		data, err := readReceiverConfig(path)
		if err != nil || !bytes.Equal(data, content) {
			t.Fatalf("read of config with permission %04o returned %q (%v)", mode, data, err)
		}
		if err := os.Chmod(path, 0o600); err != nil {
			t.Fatal(err)
		}
	}
}

func TestReadReceiverConfigRefusesUnsafeFiles(t *testing.T) {
	directory := t.TempDir()
	path := filepath.Join(directory, "config")
	if err := os.WriteFile(path, bytes.Repeat([]byte("a"), maxReceiverConfigBytes+1), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{"config", directory, path, filepath.Join(directory, "missing")} {
		if data, err := readReceiverConfig(bad); data != nil || !errors.Is(err, errReceiverConfigFile) {
			t.Fatalf("unsafe config path returned data or unexpected error: %v", err)
		}
	}
	if err := os.WriteFile(path, []byte("config"), 0o600); err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS != "windows" {
		for _, mode := range []os.FileMode{0o620, 0o602, 0o666} {
			if err := os.Chmod(path, mode); err != nil {
				t.Fatal(err)
			}
			if data, err := readReceiverConfig(path); data != nil || !errors.Is(err, errReceiverConfigFile) {
				t.Fatalf("config with public write permission %04o returned data or unexpected error: %v", mode, err)
			}
		}
		if err := os.Chmod(path, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	link := filepath.Join(directory, "linked-config")
	if err := os.Symlink(filepath.Base(path), link); err != nil {
		if runtime.GOOS == "windows" {
			t.Skip("creating symlinks requires an additional Windows privilege")
		}
		t.Fatal(err)
	}
	if data, err := readReceiverConfig(link); data != nil || !errors.Is(err, errReceiverConfigFile) {
		t.Fatalf("symlinked config returned data or unexpected error: %v", err)
	}
	root, err := os.OpenRoot(directory)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	leaf, err := openReceiverConfigLeaf(root, filepath.Base(link))
	if err == nil {
		leaf.Close()
		t.Fatal("anchored open followed a replacement symlink")
	}
}

func TestLoadReloadConfigRequiresUnchangedServerSettings(t *testing.T) {
	directory := t.TempDir()
	path := filepath.Join(directory, "config.json")
	before := receiverConfig{
		Version: 1, Listen: "127.0.0.1:9443", Database: filepath.Join(directory, "ledger"),
		Certificate: filepath.Join(directory, "cert.pem"), PrivateKey: filepath.Join(directory, "key.pem"),
		ExpiryCheckpoint: filepath.Join(directory, "expiry.json"),
		Installations:    []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))},
	}
	write := func(config receiverConfig) {
		t.Helper()
		data, err := json.Marshal(config)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, data, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	after := before
	after.Installations = []installationConfig{testCredential(firstInstallation, strings.Repeat("b", 64)),
		testCredential(secondInstallation, strings.Repeat("c", 64))}
	write(after)
	candidate, err := loadReloadConfig(path, before)
	if err != nil || len(candidate.Installations) != len(after.Installations) || candidate.Installations[0] != after.Installations[0] ||
		candidate.Installations[1] != after.Installations[1] {
		t.Fatalf("valid credential reload failed: %v", err)
	}

	for _, change := range []func(*receiverConfig){
		func(config *receiverConfig) { config.Listen = "127.0.0.1:9444" },
		func(config *receiverConfig) { config.Database += ".other" },
		func(config *receiverConfig) { config.Certificate += ".other" },
		func(config *receiverConfig) { config.PrivateKey += ".other" },
		func(config *receiverConfig) { config.ExpiryCheckpoint += ".other" },
		func(config *receiverConfig) { config.ExpiryCheckpoint = "" },
	} {
		changed := after
		change(&changed)
		write(changed)
		if _, err := loadReloadConfig(path, before); !errors.Is(err, errReceiverReloadSettings) {
			t.Fatalf("reload allowed a changed server setting: %v", err)
		}
	}
}

func TestDecodeReceiverConfigRejectsExplicitNullExpiryCheckpoint(t *testing.T) {
	var decoded receiverConfig
	if err := decodeReceiverConfig([]byte(`{"expiry_checkpoint":null}`), &decoded); err == nil {
		t.Fatal("explicit null expiry checkpoint was accepted")
	}
}

func TestDecodeReceiverConfigRejectsExplicitNullNextCredential(t *testing.T) {
	for _, suffix := range []string{`,"next_token_sha256": null`, `,"next_token_sha256": "next","next_token_sha256":"duplicate"`} {
		var decoded receiverConfig
		if err := decodeReceiverConfig([]byte(`{"installations":[{"id":"test","token_sha256":"current"`+suffix+`}]}`), &decoded); err == nil {
			t.Fatal("invalid credential field was accepted")
		}
	}
	for _, suffix := range []string{"", `,"next_token_sha256":"next"`} {
		var decoded receiverConfig
		if err := decodeReceiverConfig([]byte(`{"installations":[{"id":"test","token_sha256":"current"`+suffix+`}]}`), &decoded); err != nil {
			t.Fatal(err)
		}
		if (decoded.Installations[0].NextTokenSHA256 != nil) != (suffix != "") {
			t.Fatal("omitted and present credential fields were not distinguished")
		}
	}
}
