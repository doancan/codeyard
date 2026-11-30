package main

import (
	"context"
	"database/sql"
	"errors"
	"net/url"
	"strings"
	"testing"
)

const testLedgerExpiryDDL = ledgerSchema + ";" + ledgerHeartbeatSchema + ";" + ledgerReceiptTimesSchema + ";" + ledgerExpirySchema + "; PRAGMA main.user_version=4"

func openExpirySchemaFixture(t *testing.T, ddl string) *sql.DB {
	t.Helper()
	path := testLedgerPath(t, "expiry-schema.sqlite")
	createLedgerWithSchema(t, path, ddl)
	db, err := sql.Open("sqlite3", ledgerURI(path, url.Values{"mode": {"rw"}}))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { db.Close() })
	return db
}

func TestLedgerExpirySchemaAcceptsOnlyCanonicalObjects(t *testing.T) {
	ctx := context.Background()
	for _, ddl := range []string{
		ledgerSchema + ";" + ledgerHeartbeatSchema + ";" + ledgerReceiptTimesSchema + "; PRAGMA main.user_version=4",
		strings.Replace(testLedgerExpiryDDL, "installation TEXT NOT NULL PRIMARY KEY,\n  sequence", "installation TEXT COLLATE NOCASE NOT NULL PRIMARY KEY,\n  sequence", 1),
		testLedgerExpiryDDL + "; CREATE VIEW extra_audit_object AS SELECT 1",
	} {
		db := openExpirySchemaFixture(t, ddl)
		if _, err := verifyLedgerSchemaVersion(ctx, db); !errors.Is(err, errLedgerSchema) {
			t.Fatalf("unexpected schema accepted: %v", err)
		}
	}
}

func TestLedgerExpirySchemaReadsCanonicalFrontiersAndChecksReceipts(t *testing.T) {
	ctx := context.Background()
	db := openExpirySchemaFixture(t, testLedgerExpiryDDL)
	if version, err := verifyLedgerSchemaVersion(ctx, db); err != nil || version != ledgerExpiryVersion {
		t.Fatalf("expected v4 schema version: %d (%v)", version, err)
	}
	if err := verifyLedgerSchema(ctx, db); !errors.Is(err, errLedgerSchema) {
		t.Fatalf("v4 ledger without frontiers was accepted: %v", err)
	}
	if _, err := db.Exec("INSERT INTO audit_expiry_frontiers VALUES (?,4),(?,2)", firstInstallation, secondInstallation); err != nil {
		t.Fatal(err)
	}
	frontiers, err := readAuditExpiryFrontiers(ctx, db)
	if err != nil || len(frontiers) != 2 || frontiers[firstInstallation] != 4 || frontiers[secondInstallation] != 2 {
		t.Fatalf("unexpected exact frontiers: %v (%v)", frontiers, err)
	}
	if err := verifyLedgerSchema(ctx, db); err != nil {
		t.Fatalf("canonical v4 structural metadata was refused: %v", err)
	}
	if _, err := db.Exec("INSERT INTO audit_receipt_times VALUES(?,1,1730000000000)", firstInstallation); err != nil {
		t.Fatal(err)
	}
	if err := verifyLedgerSchema(ctx, db); !errors.Is(err, errLedgerSchema) {
		t.Fatalf("v4 ledger bypassed orphan receipt checks: %v", err)
	}
}

func TestLedgerExpiryFrontiersRefuseMalformedOrUnboundedRows(t *testing.T) {
	ctx := context.Background()
	for label, row := range map[string][2]any{
		"incorrect case":    {strings.Repeat("A", installationSize), 1},
		"wrong length":      {strings.Repeat("a", installationSize-1), 1},
		"blob installation": {[]byte(firstInstallation), 1},
		"noninteger":        {firstInstallation, 1.5},
		"overflow storage":  {firstInstallation, "9223372036854775808"},
	} {
		t.Run(label, func(t *testing.T) {
			db := openExpirySchemaFixture(t, testLedgerExpiryDDL)
			if _, err := db.Exec("INSERT INTO audit_expiry_frontiers VALUES (?,?)", row[0], row[1]); err != nil {
				t.Fatal(err)
			}
			if got, err := readAuditExpiryFrontiers(ctx, db); got != nil || !errors.Is(err, errLedgerSchema) {
				t.Fatalf("malformed frontier yielded %v (%v)", got, err)
			}
		})
	}
	db := openExpirySchemaFixture(t, testLedgerExpiryDDL)
	if _, err := db.Exec(`WITH RECURSIVE ids(n) AS (
		VALUES (1) UNION ALL SELECT n+1 FROM ids WHERE n<?)
		INSERT INTO audit_expiry_frontiers SELECT printf('%032x', n),1 FROM ids`, maxAuditCheckpointHeads+1); err != nil {
		t.Fatal(err)
	}
	if got, err := readAuditExpiryFrontiers(ctx, db); got != nil || !errors.Is(err, errLedgerSchema) {
		t.Fatalf("oversized frontier set yielded %d rows (%v)", len(got), err)
	}
}
