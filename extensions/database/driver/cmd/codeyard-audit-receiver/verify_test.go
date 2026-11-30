package main

import (
	"bytes"
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func seedVerifyLedger(t *testing.T) (string, *collector) {
	t.Helper()
	path := testLedgerPath(t, "ledger #verify.sqlite")
	token := strings.Repeat("f", 64)
	receiver, err := openReceiver(path, []installationConfig{
		testCredential(firstInstallation, token), testCredential(secondInstallation, strings.Repeat("e", 64)),
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { receiver.db.Close() })
	appendEvent := func(installation string, sequence uint64, previous, event string) string {
		t.Helper()
		wire, digest := testMessage(t, installation, sequence, previous, event)
		var message envelope
		if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
			t.Fatal(err)
		}
		canonical, err := message.canonical(installation)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := receiver.append(context.Background(), message, canonical); err != nil {
			t.Fatal(err)
		}
		return digest
	}
	first := appendEvent(firstInstallation, 1, emptyDigest, startWire)
	appendEvent(firstInstallation, 2, first, finishWire)
	appendEvent(secondInstallation, 1, emptyDigest, startWire)
	return path, receiver
}

func TestVerifyLedgerOfflineDoesNotChangeArtifacts(t *testing.T) {
	path, receiver := seedVerifyLedger(t)
	if wal, err := os.Stat(path + "-wal"); err != nil || wal.Size() == 0 {
		t.Fatalf("test must have a nonempty WAL: %v", err)
	}
	beforeWAL, err := os.ReadFile(path + "-wal")
	if err != nil {
		t.Fatal(err)
	}
	if actual, err := verifyLedger(path); !errors.Is(err, errLedgerWAL) || actual != (verificationCounts{}) {
		t.Fatalf("uncheckpointed WAL verified: %+v (%v)", actual, err)
	}
	if after, err := os.ReadFile(path + "-wal"); err != nil || !bytes.Equal(after, beforeWAL) {
		t.Fatalf("verifier changed the WAL: %v", err)
	}
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	want := verificationCounts{Version: 1, Installations: 2, Events: 3, Started: 2, Terminal: 1}
	if actual, err := verifyLedger(path); err != nil || actual != want {
		t.Fatalf("offline ledger counts = %+v, want %+v (%v)", actual, want, err)
	}
	after, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(after, before) {
		t.Fatalf("verifier changed the ledger: %v", err)
	}
	afterInfo, err := os.Stat(path)
	if err != nil || !sameLedgerFile(info, afterInfo) {
		t.Fatalf("verifier replaced the ledger: %v", err)
	}
	files, err := os.ReadDir(filepath.Dir(path))
	if err != nil || len(files) != 1 || files[0].Name() != filepath.Base(path) {
		t.Fatalf("verifier created SQLite sidecars: %v (%v)", files, err)
	}
	missing := path + ".missing"
	if _, err := verifyLedger(missing); err == nil {
		t.Fatal("missing ledger passed verification")
	}
	if _, err := os.Lstat(missing); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("verifier created a missing ledger: %v", err)
	}
}

func TestVerifyLedgerRejectsHistoricalTampering(t *testing.T) {
	tests := map[string]func(*testing.T, *collector){
		"reformatted valid event": func(t *testing.T, db *collector) {
			t.Helper()
			if _, err := db.db.Exec("UPDATE audit_events SET event=? WHERE installation=? AND sequence=1", []byte(startWire+" "), firstInstallation); err != nil {
				t.Fatal(err)
			}
		},
		"missing historical start": func(t *testing.T, db *collector) {
			t.Helper()
			if _, err := db.db.Exec("DELETE FROM audit_events WHERE installation=? AND sequence=1", firstInstallation); err != nil {
				t.Fatal(err)
			}
		},
		"inconsistent terminal with valid chain": func(t *testing.T, db *collector) {
			t.Helper()
			event := strings.Replace(finishWire, "staging", "production", 1)
			var previous string
			if err := db.db.QueryRow("SELECT digest FROM audit_events WHERE installation=? AND sequence=1", firstInstallation).Scan(&previous); err != nil {
				t.Fatal(err)
			}
			_, digest := testMessage(t, firstInstallation, 2, previous, event)
			if _, err := db.db.Exec("UPDATE audit_events SET event=?, digest=? WHERE installation=? AND sequence=2", []byte(event), digest, firstInstallation); err != nil {
				t.Fatal(err)
			}
		},
	}
	for name, edit := range tests {
		t.Run(name, func(t *testing.T) {
			path, receiver := seedVerifyLedger(t)
			edit(t, receiver)
			if err := receiver.db.Close(); err != nil {
				t.Fatal(err)
			}
			if actual, err := verifyLedger(path); !errors.Is(err, errLedgerVerification) || actual != (verificationCounts{}) {
				t.Fatalf("modified ledger verified: %+v (%v)", actual, err)
			}
		})
	}
	t.Run("not a database", func(t *testing.T) {
		path := testLedgerPath(t, "corrupt.sqlite")
		if err := os.WriteFile(path, []byte("damaged SQLite ledger"), 0o600); err != nil {
			t.Fatal(err)
		}
		if _, err := verifyLedger(path); !errors.Is(err, errLedgerVerification) {
			t.Fatalf("corrupted SQLite ledger verified: %v", err)
		}
	})
}
