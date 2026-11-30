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
)

func TestReceiverCompactedLedgerRequiresExactApprovedExpiry(t *testing.T) {
	ctx := context.Background()
	ledger, source := seedVerifyLedger(t)
	token := strings.Repeat("f", 64)
	credentials := []installationConfig{testCredential(firstInstallation, token)}
	head, err := readHead(ctx, source.db, firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	proof := retentionReceiptCheckpoint(t, source.db, head)
	if receiver, err := openReceiverWithExpiry(ledger, credentials, proof); receiver != nil || !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("unpruned ledger accepted with expiry approval: %v", err)
	}
	missing := testLedgerPath(t, "missing.sqlite")
	if receiver, err := openReceiverWithExpiry(missing, credentials, proof); receiver != nil || err == nil {
		t.Fatalf("missing ledger accepted with expiry approval: %v", err)
	}
	if _, err := os.Lstat(missing); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("expiry startup created a new ledger: %v", err)
	}

	// Form the exact v4 schema and payload state of an expired closed pair
	// using the same live fixture from which the independent proof was taken.
	tx, err := source.db.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, ledgerExpirySchema+"; PRAGMA main.user_version=4"); err != nil {
		t.Fatal(err)
	}
	if _, err := tx.ExecContext(ctx, "INSERT INTO audit_expiry_frontiers VALUES (?,?)", firstInstallation, head.Sequence); err != nil {
		t.Fatal(err)
	}
	if _, err := tx.ExecContext(ctx, "UPDATE audit_events SET event=X'' WHERE installation=? AND sequence<=?", firstInstallation, head.Sequence); err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	if err := source.db.Close(); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(ledger)
	if err != nil {
		t.Fatal(err)
	}
	if receiver, err := openReceiver(ledger, credentials); receiver != nil || !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("compacted ledger accepted without expiry approval: %v", err)
	}
	wrongFrontier := proof
	wrongFrontier.Heads = append([]receipt(nil), proof.Heads...)
	wrongFrontier.Heads[0].Sequence--
	if receiver, err := openReceiverWithExpiry(ledger, credentials, wrongFrontier); receiver != nil || !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("compacted ledger accepted a different frontier: %v", err)
	}
	wrong := proof
	wrong.OperationDigests = []string{strings.Repeat("a", digestSize)}
	if receiver, err := openReceiverWithExpiry(ledger, credentials, wrong); receiver != nil || !errors.Is(err, errAuditOperationMismatch) {
		t.Fatalf("compacted ledger accepted mismatched operation proof: %v", err)
	}
	after, err := os.ReadFile(ledger)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatalf("refused startup changed the compacted ledger: %v", err)
	}

	receiver, err := openReceiverWithExpiry(ledger, credentials, proof)
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	server := httptest.NewTLSServer(receiver)
	defer server.Close()
	start, firstDigest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	finish, _ := testMessage(t, firstInstallation, 2, firstDigest, finishWire)
	if got := testRequest(t, server, http.MethodGet, headPath, firstInstallation, token, "", http.StatusOK); got != head {
		t.Fatalf("compacted collector head = %+v, want %+v", got, head)
	}
	if got := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK); got.Digest != firstDigest || got.Sequence != 1 {
		t.Fatalf("exact retry at pruned start returned %+v", got)
	}
	if got := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, finish, http.StatusOK); got != head {
		t.Fatalf("exact retry at pruned terminal returned %+v", got)
	}
	conflicting, _ := testMessage(t, firstInstallation, 3, head.Digest, finishWire)
	testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, conflicting, http.StatusConflict)
	conflicting, _ = testMessage(t, firstInstallation, 3, head.Digest, startWire)
	testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, conflicting, http.StatusConflict)

	nextID := strings.Repeat("7", installationSize)
	nextStart, nextDigest := testMessage(t, firstInstallation, 3, head.Digest, strings.Replace(startWire, firstInstallation, nextID, 1))
	nextFinish, lastDigest := testMessage(t, firstInstallation, 4, nextDigest, strings.Replace(finishWire, firstInstallation, nextID, 1))
	testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, nextStart, http.StatusOK)
	if got := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, nextFinish, http.StatusOK); got.Sequence != 4 || got.Digest != lastDigest {
		t.Fatalf("new operation did not extend compacted ledger: %+v", got)
	}
}
