package main

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"net/url"
	"os"
	"strings"
	"testing"
)

func createLedgerWithSchema(t *testing.T, path, schema string) {
	t.Helper()
	file, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	if schema == "" {
		return
	}
	db, err := sql.Open("sqlite3", ledgerURI(path, url.Values{"mode": {"rw"}}))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(schema); err != nil {
		t.Fatal(err)
	}
}

func TestLedgerSchemaAcceptsHistoricalCollectorDDL(t *testing.T) {
	path := testLedgerPath(t, "historical.sqlite")
	// The v1 writer included IF NOT EXISTS and a semicolon. SQLite stores
	// the same schema as present-day fresh ledgers and SQLite backup copies.
	historical := strings.Replace(ledgerSchema, "CREATE TABLE ", "CREATE TABLE IF NOT EXISTS ", 1) + ";"
	createLedgerWithSchema(t, path, historical)
	credentials := []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))}
	receiver, err := openReceiver(path, credentials)
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	if err := verifyLedgerSchema(context.Background(), receiver.db); err != nil {
		t.Fatal(err)
	}
	var mode string
	if err := receiver.db.QueryRow("PRAGMA main.journal_mode").Scan(&mode); err != nil || mode != "wal" {
		t.Fatalf("ledger did not use WAL: %q (%v)", mode, err)
	}
}

func TestReceiverRefusesNoncanonicalLedgerWithoutInitializingIt(t *testing.T) {
	credentials := []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))}
	for _, item := range []struct{ name, ddl string }{
		{"empty existing file", ""},
		{"unrelated table", "CREATE TABLE unrelated (id INTEGER);"},
		{"altered table", strings.Replace(ledgerSchema, "installation TEXT", "installation TEXT COLLATE NOCASE", 1)},
		{"additional column", ledgerSchema + "; ALTER TABLE audit_events ADD COLUMN extra TEXT;"},
		{"additional view", ledgerSchema + "; CREATE VIEW audit_view AS SELECT sequence FROM audit_events;"},
		{"additional index", ledgerSchema + "; CREATE INDEX explicit_index ON audit_events(sequence);"},
		{"additional trigger", ledgerSchema + "; CREATE TRIGGER audit_insert AFTER INSERT ON audit_events BEGIN SELECT 1; END;"},
		{"v3 missing receipt table", ledgerSchema + ";" + ledgerHeartbeatSchema + "; PRAGMA main.user_version=3"},
		{"v2 unexpected receipt table", ledgerSchema + ";" + ledgerHeartbeatSchema + ";" + ledgerReceiptTimesSchema + "; PRAGMA main.user_version=2"},
		{"v3 modified receipt table", ledgerSchema + ";" + ledgerHeartbeatSchema + ";" +
			strings.Replace(ledgerReceiptTimesSchema, "received_at_ms INTEGER", "received_at_ms TEXT", 1) + "; PRAGMA main.user_version=3"},
	} {
		t.Run(item.name, func(t *testing.T) {
			path := testLedgerPath(t, "invalid.sqlite")
			createLedgerWithSchema(t, path, item.ddl)
			before, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			receiver, err := openReceiver(path, credentials)
			if receiver != nil {
				receiver.db.Close()
				t.Fatal("unexpectedly opened a noncanonical ledger")
			}
			if !errors.Is(err, errLedgerSchema) {
				t.Fatalf("expected a canonical-schema refusal, got %v", err)
			}
			after, err := os.ReadFile(path)
			if err != nil || !bytes.Equal(before, after) {
				t.Fatalf("receiver changed the refused ledger: %v", err)
			}
			for _, suffix := range []string{"-wal", "-journal"} {
				if _, err := os.Stat(path + suffix); !errors.Is(err, os.ErrNotExist) {
					t.Fatalf("receiver left %s after refusal (%v)", suffix, err)
				}
			}
		})
	}
}
