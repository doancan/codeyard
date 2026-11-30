package main

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"os"
	"strings"
	"testing"
	"time"
)

func TestAuditLedgerCompactionAndRestoreChecks(t *testing.T) {
	ctx := context.Background()
	source, receiver := seedVerifyLedger(t)
	if _, err := receiver.db.Exec("UPDATE audit_receipt_times SET received_at_ms=1000 WHERE installation=?", firstInstallation); err != nil {
		t.Fatal(err)
	}
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(source)
	if err != nil {
		t.Fatal(err)
	}
	latest := testLedgerPath(t, "latest.json")
	if _, err := verifyOfflineLedger(source, offlineOptions{export: latest}); err != nil {
		t.Fatal(err)
	}
	cutoff := time.UnixMilli(2000)
	plan, err := inspectAuditRetention(ctx, source, latest, cutoff)
	if err != nil || plan.EligibleEvents != 2 || plan.EligibleCheckpoint == nil {
		t.Fatalf("wrong fixture plan: %+v (%v)", plan, err)
	}
	approval := testLedgerPath(t, "approved-frontier.json")
	if err := publishCheckpointFile(approval, *plan.EligibleCheckpoint); err != nil {
		t.Fatal(err)
	}
	destination := testLedgerPath(t, "compact.sqlite")
	for _, scenario := range []struct {
		checkpoint string
		cutoff     time.Time
	}{{latest, cutoff}, {approval, time.UnixMilli(1000)}} {
		if report, err := compactAuditLedger(ctx, source, destination, scenario.checkpoint, scenario.cutoff); !errors.Is(err, errAuditCompactScope) || report != (auditCompactReport{}) {
			t.Fatalf("wrong compaction scope accepted: %+v (%v)", report, err)
		}
		if _, err := os.Stat(destination); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("bad approval staged a public output: %v", err)
		}
	}
	if report, err := compactAuditLedger(ctx, source, destination, approval, cutoff); err != nil || report != (auditCompactReport{Version: 1, Events: 3, ErasedEvents: 2, Installations: 2}) {
		t.Fatalf("compaction failed: %+v (%v)", report, err)
	}
	after, err := os.ReadFile(source)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatalf("source changed during compaction: %v", err)
	}
	compacted, err := os.ReadFile(destination)
	if err != nil || !bytes.Contains(before, []byte(finishWire)) || bytes.Contains(compacted, []byte(finishWire)) {
		t.Fatalf("original expired payload found in the new file: %v", err)
	}
	if _, err := verifyOfflineLedger(destination, offlineOptions{}); !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("compacted ledger verified without an approval: %v", err)
	}
	options := offlineOptions{expiryPath: approval, checkpoints: latest}
	if counts, err := verifyOfflineLedger(destination, options); err != nil || counts.Events != 3 {
		t.Fatalf("compacted ledger did not match both proofs: %+v (%v)", counts, err)
	}
	if _, err := verifyOfflineLedger(source, options); !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("pre-expiry restore passed expiry verification: %v", err)
	}
	backup := testLedgerPath(t, "backup.sqlite")
	if counts, err := backupAuditLedger(ctx, destination, backup, latest, approval); err != nil || counts.Events != 3 {
		t.Fatalf("compacted backup failed: %+v (%v)", counts, err)
	}
	if counts, err := verifyOfflineLedger(backup, options); err != nil || counts.Events != 3 {
		t.Fatalf("compacted backup restore failed: %+v (%v)", counts, err)
	}
	tampered, err := sql.Open("sqlite3", backup)
	if err != nil {
		t.Fatal(err)
	}
	_, err = tampered.Exec("UPDATE audit_events SET operation_id=? WHERE installation=? AND sequence<=2", strings.Repeat("f", installationSize), firstInstallation)
	if err := errors.Join(err, tampered.Close()); err != nil {
		t.Fatal(err)
	}
	if _, err := verifyOfflineLedger(backup, options); !errors.Is(err, errAuditOperationMismatch) {
		t.Fatalf("tampered tombstone operation IDs went undetected: %v", err)
	}
}

func TestAuditLedgerRepeatedCompactionKeepsOmittedEarlierFrontier(t *testing.T) {
	ctx := context.Background()
	source, receiver := seedVerifyLedger(t)
	_, startDigest := testMessage(t, secondInstallation, 1, emptyDigest, startWire)
	wire, _ := testMessage(t, secondInstallation, 2, startDigest, finishWire)
	var message envelope
	if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
		t.Fatal(err)
	}
	payload, err := message.canonical(secondInstallation)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := receiver.append(ctx, message, payload); err != nil {
		t.Fatal(err)
	}
	_, err = receiver.db.Exec("UPDATE audit_receipt_times SET received_at_ms=CASE WHEN installation=? THEN 1000 ELSE 3000 END", firstInstallation)
	if err := errors.Join(err, receiver.db.Close()); err != nil {
		t.Fatal(err)
	}
	history := testLedgerPath(t, "history.json")
	if _, err := verifyOfflineLedger(source, offlineOptions{export: history}); err != nil {
		t.Fatal(err)
	}
	firstCutoff, secondCutoff := time.UnixMilli(2000), time.UnixMilli(4000)
	plan, err := inspectAuditRetention(ctx, source, history, firstCutoff)
	if err != nil || plan.EligibleCheckpoint == nil || plan.EligibleEvents != 2 {
		t.Fatalf("first plan: %+v (%v)", plan, err)
	}
	firstApproval := testLedgerPath(t, "first.json")
	if err := publishCheckpointFile(firstApproval, *plan.EligibleCheckpoint); err != nil {
		t.Fatal(err)
	}
	firstCopy := testLedgerPath(t, "first.sqlite")
	if _, err := compactAuditLedger(ctx, source, firstCopy, firstApproval, firstCutoff); err != nil {
		t.Fatal(err)
	}
	otherWitness, err := loadCheckpointFile(history)
	if err != nil {
		t.Fatal(err)
	}
	otherWitness.Heads = otherWitness.Heads[1:]
	otherWitness.ReceiptTimeDigests = otherWitness.ReceiptTimeDigests[1:]
	otherWitness.OperationDigests = otherWitness.OperationDigests[1:]
	otherPath := testLedgerPath(t, "other-only.json")
	if err := publishCheckpointFile(otherPath, otherWitness); err != nil {
		t.Fatal(err)
	}
	plan, err = inspectAuditRetentionWithExpiry(ctx, firstCopy, otherPath, firstApproval, secondCutoff)
	if err != nil || plan.EligibleCheckpoint == nil || plan.EligibleEvents != 2 || len(plan.EligibleCheckpoint.Heads) != 2 {
		t.Fatalf("second plan did not preserve earlier boundary: %+v (%v)", plan, err)
	}
	secondApproval := testLedgerPath(t, "second.json")
	if err := publishCheckpointFile(secondApproval, *plan.EligibleCheckpoint); err != nil {
		t.Fatal(err)
	}
	secondCopy := testLedgerPath(t, "second.sqlite")
	if _, err := compactAuditLedgerWithExpiry(ctx, firstCopy, secondCopy, otherPath, firstApproval, secondCutoff); !errors.Is(err, errAuditCompactScope) {
		t.Fatalf("compaction accepted omission of an existing boundary: %v", err)
	}
	report, err := compactAuditLedgerWithExpiry(ctx, firstCopy, secondCopy, secondApproval, firstApproval, secondCutoff)
	if err != nil || report.ErasedEvents != 2 || report.Events != 4 {
		t.Fatalf("second compaction failed: %+v (%v)", report, err)
	}
	options := offlineOptions{expiryPath: secondApproval, checkpoints: history}
	if _, err := verifyOfflineLedger(firstCopy, options); !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("older compacted restore passed newer approval: %v", err)
	}
	if _, err := verifyOfflineLedger(secondCopy, options); err != nil {
		t.Fatal(err)
	}
	noChange, err := inspectAuditRetentionWithExpiry(ctx, secondCopy, history, secondApproval, secondCutoff)
	if err != nil || noChange.EligibleEvents != 0 || noChange.EligibleCheckpoint != nil {
		t.Fatalf("repeat without new expiry: %+v (%v)", noChange, err)
	}
}
