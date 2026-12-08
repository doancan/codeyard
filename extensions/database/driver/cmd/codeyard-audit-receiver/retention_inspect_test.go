package main

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func retentionReceiptCheckpoint(t *testing.T, db *sql.DB, heads ...receipt) auditCheckpoint {
	t.Helper()
	ctx := context.Background()
	tx, err := db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	checkpoint, err := captureAuditCheckpoint(ctx, tx, heads)
	if err != nil {
		t.Fatal(err)
	}
	return checkpoint
}

func TestRetentionCutoffRequiresAPastMillisecond(t *testing.T) {
	now := time.Date(2025, 2, 28, 14, 11, 23, 123000000, time.UTC)
	got, err := retentionCutoff("2025-02-28T17:11:23.123+03:00", now)
	if err != nil || got != now {
		t.Fatalf("cutoff = %v, error = %v", got, err)
	}
	for _, value := range []string{"", "2025-02-28", "1970-01-01T00:00:00Z", "2025-02-28T14:11:23.123001Z", "2025-02-28T14:11:23.124Z"} {
		if _, err := retentionCutoff(value, now); !errors.Is(err, errAuditRetentionBefore) {
			t.Fatalf("%q accepted: %v", value, err)
		}
	}
}

func TestInspectRetentionVerifiesLiveCheckpointAndKeepsLedgerBytes(t *testing.T) {
	path, receiver := seedVerifyLedger(t)
	ctx := context.Background()
	first, err := readHead(ctx, receiver.db, firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	second, err := readHead(ctx, receiver.db, secondInstallation)
	if err != nil {
		t.Fatal(err)
	}
	checkpointPath := testLedgerPath(t, "independent.json")
	checkpoint := retentionReceiptCheckpoint(t, receiver.db, first, second)
	if err := publishCheckpointFile(checkpointPath, checkpoint); err != nil {
		t.Fatal(err)
	}
	readFile := func(name string) []byte {
		t.Helper()
		contents, err := os.ReadFile(name)
		if err != nil {
			t.Fatal(err)
		}
		return contents
	}
	ledger, wal, witness := readFile(path), readFile(path+"-wal"), readFile(checkpointPath)
	if len(wal) == 0 {
		t.Fatal("expected live WAL")
	}
	// Apply an instant after the receiver's trusted receipt times.
	cutoff := time.Now().Add(time.Second).UTC().Truncate(time.Millisecond)
	report, err := inspectAuditRetention(ctx, path, checkpointPath, cutoff)
	if err != nil {
		t.Fatal(err)
	}
	if report.EligibleInstallations != 1 || report.EligibleEvents != 2 || report.EligibleOperations != 1 ||
		len(report.Installations) != 2 ||
		report.Installations[0].Frontier == nil || *report.Installations[0].Frontier != first ||
		report.Installations[1].Frontier != nil {
		t.Fatalf("unexpected plan: %+v", report)
	}
	for name, before := range map[string][]byte{path: ledger, path + "-wal": wal, checkpointPath: witness} {
		if !bytes.Equal(readFile(name), before) {
			t.Fatalf("source changed during planning: %s", filepath.Base(name))
		}
	}

	near := filepath.Join(filepath.Dir(path), "nearby.json")
	if err := publishCheckpointFile(near, checkpoint); err != nil {
		t.Fatal(err)
	}
	if _, err := inspectAuditRetention(ctx, path, near, cutoff); !errors.Is(err, errAuditRetentionCheckpoint) {
		t.Fatalf("checkpoint inside ledger tree: %v", err)
	}
	checkpoint.Heads[0].Digest = strings.Repeat("a", digestSize)
	wrong := testLedgerPath(t, "different-history.json")
	if err := publishCheckpointFile(wrong, checkpoint); err != nil {
		t.Fatal(err)
	}
	if _, err := inspectAuditRetention(ctx, path, wrong, cutoff); !errors.Is(err, errAuditCheckpointMismatch) {
		t.Fatalf("mismatched external checkpoint: %v", err)
	}
}

func TestInspectRetentionRequiresReceiptCheckpointAndDetectsBackdatedReceipts(t *testing.T) {
	path, receiver := seedVerifyLedger(t)
	ctx := context.Background()
	head, err := readHead(ctx, receiver.db, firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	var oldest int64
	if err := receiver.db.QueryRowContext(ctx, "SELECT min(received_at_ms) FROM audit_receipt_times WHERE installation=?", firstInstallation).Scan(&oldest); err != nil {
		t.Fatal(err)
	}
	cutoff := time.UnixMilli(oldest).UTC()
	versionOne := testLedgerPath(t, "event-only.json")
	if err := publishCheckpointFile(versionOne, auditCheckpoint{Version: auditEventCheckpointVersion, Heads: []receipt{head}}); err != nil {
		t.Fatal(err)
	}
	if plan, err := inspectAuditRetention(ctx, path, versionOne, cutoff); !errors.Is(err, errAuditRetentionReceiptCheckpoint) ||
		plan.EligibleEvents != 0 || len(plan.Installations) != 0 {
		t.Fatalf("event-only checkpoint could be used for a retention plan: %+v (%v)", plan, err)
	}

	versionTwo := testLedgerPath(t, "event-and-receipt-times.json")
	checkpoint := retentionReceiptCheckpoint(t, receiver.db, head)
	if err := publishCheckpointFile(versionTwo, checkpoint); err != nil {
		t.Fatal(err)
	}
	if plan, err := inspectAuditRetention(ctx, path, versionTwo, cutoff); err != nil ||
		plan.Version != 1 || plan.EligibleEvents != 0 || len(plan.Installations) != 1 {
		t.Fatalf("unmodified v2 checkpoint at the receipt cutoff: %+v (%v)", plan, err)
	}

	// Both timestamps still satisfy the SQLite schema and have a plausible
	// age. The old event-only witness still matches the exact event chain.
	if _, err := receiver.db.ExecContext(ctx, "UPDATE audit_receipt_times SET received_at_ms=? WHERE installation=?", oldest-1, firstInstallation); err != nil {
		t.Fatal(err)
	}
	tx, err := receiver.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	if _, _, err := verifyLedgerSnapshot(ctx, tx, []receipt{head}, false); err != nil {
		t.Fatalf("the edited ledger should still satisfy event-only verification: %v", err)
	}
	unwitnessed, err := planAuditRetentionSnapshot(ctx, tx, []receipt{head}, cutoff)
	if err != nil || unwitnessed.EligibleEvents != 2 {
		t.Fatalf("test must change the timestamp-only eligibility: %+v (%v)", unwitnessed, err)
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	if plan, err := inspectAuditRetention(ctx, path, versionTwo, cutoff); !errors.Is(err, errAuditReceiptTimeMismatch) ||
		plan.EligibleEvents != 0 || len(plan.Installations) != 0 {
		t.Fatalf("backdated receipt was not rejected: %+v (%v)", plan, err)
	}
}
