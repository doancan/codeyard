package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestFleetStatusReadsLiveWALAndOnlyConfiguredInstallations(t *testing.T) {
	never, future, retired := strings.Repeat("1", 32), strings.Repeat("2", 32), strings.Repeat("3", 32)
	token := strings.Repeat("a", 64)
	config := receiverConfig{
		Database: testLedgerPath(t, "fleet #status.sqlite"),
		Installations: []installationConfig{
			testCredential(secondInstallation, strings.Repeat("b", 64)),
			testCredential(firstInstallation, token),
			testCredential(future, strings.Repeat("c", 64)),
			testCredential(never, strings.Repeat("d", 64)),
		},
	}
	receiver, err := openReceiver(config.Database, config.Installations)
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	host := httptest.NewTLSServer(receiver)
	defer host.Close()
	body, _ := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, body, http.StatusOK)

	now := time.UnixMilli(1_800_000_000_000)
	onlineMS := now.Add(-4 * time.Minute).UnixMilli()
	staleMS := now.Add(-5 * time.Minute).UnixMilli()
	futureMS := now.Add(time.Millisecond).UnixMilli()
	for id, seen := range map[string]int64{
		firstInstallation: onlineMS, secondInstallation: staleMS, retired: onlineMS, future: futureMS,
	} {
		if _, err := receiver.db.Exec("INSERT OR REPLACE INTO audit_heartbeats (installation,last_seen_ms) VALUES (?,?)", id, seen); err != nil {
			t.Fatal(err)
		}
	}
	diskHash := func(suffix string) [32]byte {
		t.Helper()
		bytes, err := os.ReadFile(config.Database + suffix)
		if err != nil || len(bytes) == 0 {
			t.Fatalf("missing audit ledger file %q: %v", suffix, err)
		}
		return sha256.Sum256(bytes)
	}
	mainBefore, walBefore := diskHash(""), diskHash("-wal")
	report, err := readFleetStatus(config, now, 5*time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	want := fleetStatus{Version: 1, Installations: []fleetInstallationStatus{
		{Installation: firstInstallation, State: "online", Sequence: 1, LastSeenMS: &onlineMS},
		{Installation: never, State: "never_seen"},
		{Installation: future, State: "stale", LastSeenMS: &futureMS},
		{Installation: secondInstallation, State: "stale", LastSeenMS: &staleMS},
	}}
	if !reflect.DeepEqual(report, want) {
		t.Fatalf("unexpected fleet observations: %+v", report)
	}
	if mainBefore != diskHash("") || walBefore != diskHash("-wal") {
		t.Fatal("status modified the main database or write-ahead log")
	}
	encoded, err := json.Marshal(report)
	if err != nil || bytes.Contains(encoded, []byte(retired)) || bytes.Contains(encoded, []byte("token")) ||
		bytes.Contains(encoded, []byte("digest")) || bytes.Contains(encoded, []byte("operation")) {
		t.Fatalf("invalid fleet status export: %v", err)
	}
}

func TestFleetStatusReadsHistoricalSchemaWithoutMigrating(t *testing.T) {
	config := receiverConfig{
		Database:      testLedgerPath(t, "legacy.sqlite"),
		Installations: []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))},
	}
	createLedgerWithSchema(t, config.Database, ledgerSchema)
	original, err := os.ReadFile(config.Database)
	if err != nil {
		t.Fatal(err)
	}
	now := time.UnixMilli(1_800_000_000_000)
	report, err := readFleetStatus(config, now, time.Second)
	if err != nil || len(report.Installations) != 1 || report.Installations[0] != (fleetInstallationStatus{Installation: firstInstallation, State: "never_seen"}) {
		t.Fatalf("legacy status: %+v (%v)", report, err)
	}
	after, err := os.ReadFile(config.Database)
	if err != nil || !bytes.Equal(original, after) {
		t.Fatalf("historical ledger was changed: %v", err)
	}

	config.Installations = []installationConfig{}
	report, err = readFleetStatus(config, now, time.Second)
	if err != nil || report.Installations == nil || len(report.Installations) != 0 {
		t.Fatalf("empty active fleet was not preserved: %+v (%v)", report, err)
	}
}

func TestFleetStatusRefusesMissingAndInvalidLedger(t *testing.T) {
	path := testLedgerPath(t, "invalid.sqlite")
	config := receiverConfig{Database: path, Installations: []installationConfig{}}
	now := time.UnixMilli(1_800_000_000_000)
	refuses := func() {
		t.Helper()
		result, err := readFleetStatus(config, now, time.Second)
		if !errors.Is(err, errFleetStatus) || result.Version != 0 || result.Installations != nil {
			t.Fatalf("invalid ledger returned status: %+v (%v)", result, err)
		}
	}
	refuses()
	if _, err := os.Lstat(path); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("status created the missing ledger: %v", err)
	}
	createLedgerWithSchema(t, path, ledgerSchema+"; CREATE VIEW unexpected AS SELECT 1")
	refuses()
	link := filepath.Join(filepath.Dir(path), "ledger-link.sqlite")
	if err := os.Symlink(path, link); err == nil {
		config.Database = link
		refuses()
	}
}
