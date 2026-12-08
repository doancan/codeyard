package main

import (
	"context"
	"database/sql"
	"errors"
	"strings"
	"testing"
)

func testOperationDigestHead(t *testing.T) receipt {
	t.Helper()
	_, first := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	_, second := testMessage(t, firstInstallation, 2, first, finishWire)
	return receipt{Version: wireVersion, Installation: firstInstallation, Sequence: 2, Digest: second}
}

func testComputeOperationDigest(t *testing.T, ctx context.Context, db *sql.DB, head receipt) (string, error) {
	t.Helper()
	tx, err := db.BeginTx(context.Background(), &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	return auditOperationDigest(ctx, tx, head)
}

func TestAuditOperationDigestBindsMetadataAfterPayloadIsCleared(t *testing.T) {
	ctx := context.Background()
	head := testOperationDigestHead(t)
	_, receiver := seedVerifyLedger(t)
	// Golden values were independently encoded from the format above the
	// primitive. Only the metadata is changed, the event digests stay fixed.
	for _, item := range []struct {
		change string
		want   string
	}{
		{"", "59aa08a8cb727ac5a4c7e29c6b7ecd659477d8a63b96d8e508b0b560d2330aa0"},
		{"UPDATE audit_events SET event=X''", "59aa08a8cb727ac5a4c7e29c6b7ecd659477d8a63b96d8e508b0b560d2330aa0"},
		{"UPDATE audit_events SET operation_id='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE sequence=2", "a663eaa6d4011321b56a3f5d00f37c2e4198bdaf11075338b3ec6b6373e0c54b"},
		{"UPDATE audit_events SET phase=0 WHERE sequence=2", "1b81745592baa793c45914b8ed3f847a7eba570d9bcc48d3f449ce0ea038947a"},
	} {
		if item.change != "" {
			if _, err := receiver.db.Exec(item.change); err != nil {
				t.Fatal(err)
			}
		}
		if got, err := testComputeOperationDigest(t, ctx, receiver.db, head); err != nil || got != item.want {
			t.Fatalf("operation metadata digest differed: %s (%v)", got, err)
		}
	}
}

func TestAuditOperationDigestFailsClosedOnBadMetadataOrCancellation(t *testing.T) {
	ctx := context.Background()
	head := testOperationDigestHead(t)
	for name, change := range map[string]string{
		"sequence gap":       "DELETE FROM audit_events WHERE installation=? AND sequence=1",
		"digest":             "UPDATE audit_events SET digest='not a digest' WHERE installation=? AND sequence=1",
		"operation name":     "UPDATE audit_events SET operation_id='AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA' WHERE installation=? AND sequence=1",
		"operation storage":  "UPDATE audit_events SET operation_id=CAST(operation_id AS BLOB) WHERE installation=? AND sequence=1",
		"phase out of range": "UPDATE audit_events SET phase=2 WHERE installation=? AND sequence=1",
		"phase noninteger":   "UPDATE audit_events SET phase=1.5 WHERE installation=? AND sequence=1",
	} {
		t.Run(name, func(t *testing.T) {
			_, receiver := seedVerifyLedger(t)
			if _, err := receiver.db.Exec("PRAGMA ignore_check_constraints=ON"); err != nil {
				t.Fatal(err)
			}
			if _, err := receiver.db.Exec(change, firstInstallation); err != nil {
				t.Fatal(err)
			}
			if got, err := testComputeOperationDigest(t, ctx, receiver.db, head); got != "" || !errors.Is(err, errLedgerVerification) {
				t.Fatalf("malformed prefix produced a digest: %s (%v)", got, err)
			}
		})
	}

	_, receiver := seedVerifyLedger(t)
	different := head
	different.Digest = strings.Repeat("a", digestSize)
	if got, err := testComputeOperationDigest(t, ctx, receiver.db, different); got != "" || !errors.Is(err, errLedgerVerification) {
		t.Fatalf("mismatched head produced a digest: %s (%v)", got, err)
	}
	canceled, cancel := context.WithCancel(ctx)
	cancel()
	if got, err := testComputeOperationDigest(t, canceled, receiver.db, head); got != "" || !errors.Is(err, context.Canceled) {
		t.Fatalf("canceled ledger scan produced a digest: %s (%v)", got, err)
	}
}
