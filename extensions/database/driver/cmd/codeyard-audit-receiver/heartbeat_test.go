package main

import (
	"bytes"
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"
)

func TestAuthenticatedHeartbeatPersistsWithoutMovingTheAuditHead(t *testing.T) {
	tokenA, tokenB := strings.Repeat("a", 64), strings.Repeat("b", 64)
	credentials := []installationConfig{testCredential(firstInstallation, tokenA), testCredential(secondInstallation, tokenB)}
	path := testLedgerPath(t, "heartbeat.sqlite")
	receiver, err := openReceiver(path, credentials)
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	host := httptest.NewTLSServer(receiver)
	defer host.Close()
	testRequest(t, host, http.MethodGet, heartbeatPath, firstInstallation, tokenA, "", http.StatusMethodNotAllowed)
	testRequest(t, host, http.MethodPost, heartbeatPath, firstInstallation, tokenB, "", http.StatusUnauthorized)
	testRequest(t, host, http.MethodPost, heartbeatPath, firstInstallation, tokenA, `{"last_seen_ms":1000}`, http.StatusBadRequest)
	var count int
	if err := receiver.db.QueryRow("SELECT count(*) FROM audit_heartbeats").Scan(&count); err != nil || count != 0 {
		t.Fatalf("invalid heartbeats changed state: %d (%v)", count, err)
	}
	start := time.Now().UnixMilli()
	head := testRequest(t, host, http.MethodPost, heartbeatPath, firstInstallation, tokenA, "", http.StatusOK)
	if head.Sequence != 0 || head.Digest != emptyDigest {
		t.Fatalf("first heartbeat changed the empty head: %+v", head)
	}
	var firstSeen int64
	if err := receiver.db.QueryRow("SELECT last_seen_ms FROM audit_heartbeats WHERE installation=?", firstInstallation).Scan(&firstSeen); err != nil ||
		firstSeen < start || firstSeen > time.Now().UnixMilli() {
		t.Fatalf("heartbeat timestamp was not observed by the server: %d (%v)", firstSeen, err)
	}
	if _, err := receiver.recordHeartbeat(context.Background(), firstInstallation, firstSeen-1); err != nil {
		t.Fatal(err)
	}
	var retained int64
	if err := receiver.db.QueryRow("SELECT last_seen_ms FROM audit_heartbeats WHERE installation=?", firstInstallation).Scan(&retained); err != nil || retained != firstSeen {
		t.Fatalf("heartbeat moved backward: %d (%v)", retained, err)
	}
	open, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, open, http.StatusOK)
	head = testRequest(t, host, http.MethodPost, heartbeatPath, firstInstallation, tokenA, "", http.StatusOK)
	if head.Sequence != 1 || head.Digest != digest {
		t.Fatalf("second heartbeat changed the existing head: %+v", head)
	}
	if err := receiver.db.QueryRow("SELECT count(*) FROM audit_events").Scan(&count); err != nil || count != 1 {
		t.Fatalf("heartbeat appended audit events: %d (%v)", count, err)
	}
	if err := receiver.reloadInstallations(credentials[1:]); err != nil {
		t.Fatal(err)
	}
	testRequest(t, host, http.MethodPost, heartbeatPath, firstInstallation, tokenA, "", http.StatusUnauthorized)
	testRequest(t, host, http.MethodPost, heartbeatPath, secondInstallation, tokenB, "", http.StatusOK)
	host.Close()
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	reopened, err := openReceiver(path, credentials)
	if err != nil {
		t.Fatal(err)
	}
	defer reopened.db.Close()
	if err := reopened.db.QueryRow("SELECT count(*) FROM audit_heartbeats WHERE last_seen_ms >= ?", firstSeen).Scan(&count); err != nil || count != 2 {
		t.Fatalf("receiver lost per-installation heartbeat state across restart: %d (%v)", count, err)
	}
}

func TestServingUpgradesCanonicalLegacyLedgerAndOfflineVerificationNeverDoes(t *testing.T) {
	path := testLedgerPath(t, "legacy.sqlite")
	createLedgerWithSchema(t, path, ledgerSchema)
	before, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if counts, err := verifyLedger(path); err != nil || counts.Events != 0 {
		t.Fatalf("offline verifier could not read a legacy ledger: %+v (%v)", counts, err)
	}
	if after, err := os.ReadFile(path); err != nil || !bytes.Equal(before, after) {
		t.Fatalf("offline verification updated the legacy ledger: %v", err)
	}
	credentials := []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))}
	receiver, err := openReceiver(path, credentials)
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	version, err := verifyLedgerSchemaVersion(context.Background(), receiver.db)
	if err != nil || version != ledgerReceiptTimesVersion {
		t.Fatalf("serving failed to stamp the atomic additive upgrade: %d (%v)", version, err)
	}
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	if counts, err := verifyLedger(path); err != nil || counts.Events != 0 {
		t.Fatalf("offline verifier could not read the upgraded ledger: %+v (%v)", counts, err)
	}
	removed := testLedgerPath(t, "missing_heartbeat_table.sqlite")
	createLedgerWithSchema(t, removed, ledgerSchema+"; PRAGMA user_version=2")
	if _, err := openReceiver(removed, credentials); !errors.Is(err, errLedgerSchema) {
		t.Fatalf("a v2 ledger missing the heartbeat table was silently repaired: %v", err)
	}
	if _, err := verifyLedger(removed); !errors.Is(err, errLedgerVerification) {
		t.Fatalf("offline verifier accepted a v2 ledger missing its heartbeat table: %v", err)
	}
}
