package main

import (
	"context"
	"database/sql"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

func TestLedgerReceiptTimeUsesCollectorClockAndReplayKeepsOriginalTime(t *testing.T) {
	const oldReceipt = 1234
	path := testLedgerPath(t, "receipt-times.sqlite")
	token := strings.Repeat("a", 64)
	receiver, err := openReceiver(path, []installationConfig{testCredential(firstInstallation, token)})
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	server := httptest.NewTLSServer(receiver)
	defer server.Close()
	start, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)

	before := time.Now().UnixMilli()
	original := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK)
	after := time.Now().UnixMilli()
	receivedAt := func() int64 {
		var timestamp int64
		if err := receiver.db.QueryRow("SELECT received_at_ms FROM audit_receipt_times WHERE installation=? AND sequence=1", firstInstallation).Scan(&timestamp); err != nil {
			t.Fatal(err)
		}
		return timestamp
	}
	if millis := receivedAt(); millis < before || millis > after || millis == 1700000000000 {
		t.Fatalf("receipt time is outside the collector's measured window: %d", millis)
	}
	if _, err := receiver.db.Exec("UPDATE audit_receipt_times SET received_at_ms=? WHERE installation=? AND sequence=1", oldReceipt, firstInstallation); err != nil {
		t.Fatal(err)
	}
	if replay := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK); replay != original || receivedAt() != oldReceipt {
		t.Fatal("an exact retransmission replaced the original receipt or timestamp")
	}
	conflict, _ := testMessage(t, firstInstallation, 1, emptyDigest, strings.Replace(startWire, "migration", "row_edit", 1))
	testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, conflict, http.StatusConflict)
	finish, _ := testMessage(t, firstInstallation, 2, digest, finishWire)
	testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, finish, http.StatusOK)
	var events, recorded int
	if err := receiver.db.QueryRow("SELECT (SELECT count(*) FROM audit_events),(SELECT count(*) FROM audit_receipt_times)").Scan(&events, &recorded); err != nil ||
		events != 2 || recorded != 2 || receivedAt() != oldReceipt {
		t.Fatalf("phase timestamps changed across append or conflict: events=%d recorded=%d err=%v", events, recorded, err)
	}
}

func TestLedgerReceiptTimesMigrationKeepsUnknownHistoryAndHeartbeat(t *testing.T) {
	credentials := []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))}
	for name, schema := range map[string]string{
		"version 0": ledgerSchema,
		"version 2": ledgerSchema + ";" + ledgerHeartbeatSchema + "; PRAGMA main.user_version=2",
	} {
		t.Run(name, func(t *testing.T) {
			ctx := context.Background()
			path := testLedgerPath(t, "legacy-receipts.sqlite")
			createLedgerWithSchema(t, path, schema)
			db, err := sql.Open("sqlite3", ledgerURI(path, url.Values{"mode": {"rw"}}))
			if err != nil {
				t.Fatal(err)
			}
			const heartbeat = 1690000000000
			_, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
			_, err = db.Exec(`INSERT INTO audit_events (installation,sequence,digest,previous_digest,operation_id,phase,event)
				VALUES (?,1,?,?,?,0,?)`, firstInstallation, digest, emptyDigest, firstInstallation, []byte(startWire))
			if err != nil {
				db.Close()
				t.Fatal(err)
			}
			if name == "version 2" {
				if _, err := db.Exec("INSERT INTO audit_heartbeats (installation,last_seen_ms) VALUES (?,?)", firstInstallation, heartbeat); err != nil {
					db.Close()
					t.Fatal(err)
				}
			}
			if err := db.Close(); err != nil {
				t.Fatal(err)
			}
			if counts, err := verifyLedger(path); err != nil || counts.Events != 1 {
				t.Fatalf("offline verification rejected canonical legacy event: %+v (%v)", counts, err)
			}
			checkStatus := func(hasHeartbeat bool) {
				t.Helper()
				status, err := readFleetStatus(receiverConfig{Database: path, Installations: credentials}, time.UnixMilli(heartbeat+1), time.Minute)
				if err != nil || len(status.Installations) != 1 || status.Installations[0].Sequence != 1 {
					t.Fatalf("fleet status lost the installation's head: %+v (%v)", status, err)
				}
				record := status.Installations[0]
				if hasHeartbeat && (record.LastSeenMS == nil || *record.LastSeenMS != heartbeat || record.State != "online") ||
					!hasHeartbeat && (record.LastSeenMS != nil || record.State != "never_seen") {
					t.Fatalf("incorrect historical heartbeat after version check: %+v", record)
				}
			}
			checkStatus(name == "version 2")

			receiver, err := openReceiver(path, credentials)
			if err != nil {
				t.Fatal(err)
			}
			defer receiver.db.Close()
			version, err := verifyLedgerSchemaVersion(ctx, receiver.db)
			if err != nil || version != ledgerReceiptTimesVersion {
				t.Fatalf("expected v3 receiver schema, got %d (%v)", version, err)
			}
			checkStatus(name == "version 2")
			start, _ := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
			finish, _ := testMessage(t, firstInstallation, 2, digest, finishWire)
			server := httptest.NewTLSServer(receiver)
			defer server.Close()
			token := strings.Repeat("a", 64)
			testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK)
			testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, finish, http.StatusOK)
			var first, second bool
			err = receiver.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM audit_receipt_times WHERE sequence=1),
				EXISTS(SELECT 1 FROM audit_receipt_times WHERE sequence=2 AND received_at_ms>0)`).Scan(&first, &second)
			if err != nil || first || !second {
				t.Fatalf("legacy retry backfilled time or new event had no receipt: %t/%t (%v)", first, second, err)
			}
		})
	}
}

func TestLedgerReceiptTimesAtomicAndCanonical(t *testing.T) {
	ctx := context.Background()
	credentials := []installationConfig{testCredential(firstInstallation, strings.Repeat("a", 64))}
	path := testLedgerPath(t, "invalid-receipts.sqlite")
	receiver, err := openReceiver(path, credentials)
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	if _, err := receiver.db.Exec("INSERT INTO audit_receipt_times VALUES (?,1,123)", firstInstallation); err != nil {
		t.Fatal(err)
	}
	wire, _ := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	var message envelope
	if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
		t.Fatal(err)
	}
	canonical, err := message.canonical(firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := receiver.append(ctx, message, canonical); err == nil {
		t.Fatal("a receipt write conflict unexpectedly accepted the event")
	}
	if head, err := readHead(ctx, receiver.db, firstInstallation); err != nil || head.Sequence != 0 {
		t.Fatalf("a receipt write conflict did not roll back the new event: %+v (%v)", head, err)
	}
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := verifyLedger(path); !errors.Is(err, errLedgerVerification) {
		t.Fatalf("offline verifier accepted an orphan receipt: %v", err)
	}
	if other, err := openReceiver(path, credentials); !errors.Is(err, errLedgerSchema) || other != nil {
		t.Fatalf("serving accepted an orphan receipt: %v", err)
	}
	for _, value := range []any{1.5, "not an integer"} {
		path, receiver := seedVerifyLedger(t)
		if _, err := receiver.db.Exec("UPDATE audit_receipt_times SET received_at_ms=? WHERE installation=? AND sequence=1", value, firstInstallation); err != nil {
			t.Fatal(err)
		}
		if err := receiver.db.Close(); err != nil {
			t.Fatal(err)
		}
		if _, err := verifyLedger(path); !errors.Is(err, errLedgerVerification) {
			t.Fatalf("offline verifier accepted malformed receipt time of type %T: %v", value, err)
		}
	}
}
