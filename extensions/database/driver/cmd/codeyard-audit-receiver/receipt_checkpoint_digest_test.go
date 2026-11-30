package main

import (
	"context"
	"database/sql"
	"errors"
	"net/url"
	"strings"
	"testing"
)

func fixtureReceiptTimeHead(t *testing.T) receipt {
	t.Helper()
	_, first := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	_, second := testMessage(t, firstInstallation, 2, first, finishWire)
	return receipt{Version: wireVersion, Installation: firstInstallation, Sequence: 2, Digest: second}
}

func computeFixtureReceiptTimeDigest(t *testing.T, ctx context.Context, db *sql.DB, head receipt) (string, error) {
	t.Helper()
	tx, err := db.BeginTx(context.Background(), &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	return auditReceiptTimeDigest(ctx, tx, head)
}

func TestReceiptTimeDigestGoldenRollingVectors(t *testing.T) {
	ctx := context.Background()
	head := fixtureReceiptTimeHead(t)
	_, collector := seedVerifyLedger(t)
	_, err := collector.db.Exec("DELETE FROM audit_receipt_times WHERE installation=? AND sequence=1", firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	// Golden outputs were derived independently from the fixed byte encoding.
	for _, entry := range []struct {
		millis int64
		want   string
	}{
		{1701234567890, "9ac0885df2109040e39fc5e4ec6aefc6a2c87afa5f21b9f19003d66892a5867e"},
		{1701234567891, "a844fb297cd16018b5e5d3d72650793202b32ceba540e0f3c243e05a352dfd92"},
	} {
		if _, err := collector.db.Exec("UPDATE audit_receipt_times SET received_at_ms=? WHERE installation=? AND sequence=2", entry.millis, firstInstallation); err != nil {
			t.Fatal(err)
		}
		if got, err := computeFixtureReceiptTimeDigest(t, ctx, collector.db, head); err != nil || got != entry.want {
			t.Fatalf("receipt-time golden vector differed: %s (%v)", got, err)
		}
	}
	newer, _ := testMessage(t, firstInstallation, 3, head.Digest, strings.Replace(startWire, firstInstallation, strings.Repeat("a", 32), 1))
	var message envelope
	if err := decodeStrictJSON(strings.NewReader(newer), &message); err != nil {
		t.Fatal(err)
	}
	canonical, err := message.canonical(firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := collector.append(ctx, message, canonical); err != nil {
		t.Fatal(err)
	}
	if got, err := computeFixtureReceiptTimeDigest(t, ctx, collector.db, head); err != nil ||
		got != "a844fb297cd16018b5e5d3d72650793202b32ceba540e0f3c243e05a352dfd92" {
		t.Fatalf("newer events changed an existing checkpoint's exact prefix: %s (%v)", got, err)
	}
}

func TestReceiptTimeDigestLegacyUnknownMatchesV3Unknown(t *testing.T) {
	head := fixtureReceiptTimeHead(t)
	ctx := context.Background()
	const unknown = "a978e575eb53c14d4486d02f40170e142706c4171de96645f19af790824c9ea0"
	_, first := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	for name, schema := range map[string]string{
		"v0": ledgerSchema,
		"v2": ledgerSchema + ";" + ledgerHeartbeatSchema + "; PRAGMA main.user_version=2",
		"v3": ledgerSchema + ";" + ledgerHeartbeatSchema + ";" + ledgerReceiptTimesSchema + "; PRAGMA main.user_version=3",
	} {
		t.Run(name, func(t *testing.T) {
			path := testLedgerPath(t, "ledger.sqlite")
			createLedgerWithSchema(t, path, schema)
			db, err := sql.Open("sqlite3", ledgerURI(path, url.Values{"mode": {"rw"}}))
			if err != nil {
				t.Fatal(err)
			}
			defer db.Close()
			stmt := `INSERT INTO audit_events (installation,sequence,digest,previous_digest,operation_id,phase,event) VALUES (?,?,?,?,?,?,?)`
			if _, err := db.Exec(stmt, firstInstallation, 1, first, emptyDigest, firstInstallation, 0, []byte(startWire)); err != nil {
				t.Fatal(err)
			}
			if _, err := db.Exec(stmt, firstInstallation, 2, head.Digest, first, firstInstallation, 1, []byte(finishWire)); err != nil {
				t.Fatal(err)
			}
			if got, err := computeFixtureReceiptTimeDigest(t, ctx, db, head); err != nil || got != unknown {
				t.Fatalf("schema version changed encoding of unknown times: %s (%v)", got, err)
			}
		})
	}
}

func TestReceiptTimeDigestFailsClosedOnBadPrefixOrCancellation(t *testing.T) {
	ctx := context.Background()
	head := fixtureReceiptTimeHead(t)
	for name, statement := range map[string]string{
		"sequence gap":      "DELETE FROM audit_events WHERE installation=? AND sequence=1",
		"event digest":      "UPDATE audit_events SET digest='not a digest' WHERE installation=? AND sequence=1",
		"malformed receipt": "UPDATE audit_receipt_times SET received_at_ms=1.5 WHERE installation=? AND sequence=1",
	} {
		t.Run(name, func(t *testing.T) {
			_, collector := seedVerifyLedger(t)
			if _, err := collector.db.Exec(statement, firstInstallation); err != nil {
				t.Fatal(err)
			}
			if got, err := computeFixtureReceiptTimeDigest(t, ctx, collector.db, head); got != "" || !errors.Is(err, errLedgerVerification) {
				t.Fatalf("invalid prefix yielded a digest: %s (%v)", got, err)
			}
		})
	}
	_, collector := seedVerifyLedger(t)
	wrongHead := head
	wrongHead.Digest = strings.Repeat("a", 64)
	if got, err := computeFixtureReceiptTimeDigest(t, ctx, collector.db, wrongHead); got != "" || !errors.Is(err, errLedgerVerification) {
		t.Fatalf("unmatched head yielded a digest: %s (%v)", got, err)
	}
	cancelled, cancel := context.WithCancel(ctx)
	cancel()
	if got, err := computeFixtureReceiptTimeDigest(t, cancelled, collector.db, head); got != "" || !errors.Is(err, context.Canceled) {
		t.Fatalf("cancelled work yielded a digest: %s (%v)", got, err)
	}
}
