package main

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"
)

type retentionEvent struct {
	operation  int
	phase      int
	receivedAt int64
}

func retentionTestLedger(t *testing.T, version int) *sql.DB {
	t.Helper()
	db, err := sql.Open("sqlite3", ":memory:")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { db.Close() })
	db.SetMaxOpenConns(1)
	for _, statement := range []string{
		ledgerSchema,
		"PRAGMA main.user_version=" + fmt.Sprint(version),
	} {
		if _, err := db.Exec(statement); err != nil {
			t.Fatal(err)
		}
	}
	if version >= ledgerHeartbeatVersion {
		if _, err := db.Exec(ledgerHeartbeatSchema); err != nil {
			t.Fatal(err)
		}
	}
	if version >= ledgerReceiptTimesVersion {
		if _, err := db.Exec(ledgerReceiptTimesSchema); err != nil {
			t.Fatal(err)
		}
	}
	if version == ledgerExpiryVersion {
		if _, err := db.Exec(ledgerExpirySchema); err != nil {
			t.Fatal(err)
		}
	}
	return db
}

func appendRetentionTestEvents(t *testing.T, db *sql.DB, installation string, events []retentionEvent) []receipt {
	t.Helper()
	previous := emptyDigest
	heads := make([]receipt, 0, len(events))
	for index, event := range events {
		id := fmt.Sprintf("%032x", event.operation)
		payload := startWire
		if event.phase == 1 {
			payload = finishWire
		}
		payload = strings.Replace(payload, firstInstallation, id, 1)
		sequence := uint64(index + 1)
		_, digest := testMessage(t, installation, sequence, previous, payload)
		if _, err := db.Exec(`INSERT INTO audit_events (installation,sequence,digest,previous_digest,operation_id,phase,event)
			VALUES (?,?,?,?,?,?,?)`, installation, sequence, digest, previous, id, event.phase, []byte(payload)); err != nil {
			t.Fatal(err)
		}
		if event.receivedAt > 0 {
			if _, err := db.Exec("INSERT INTO audit_receipt_times VALUES (?,?,?)", installation, sequence, event.receivedAt); err != nil {
				t.Fatal(err)
			}
		}
		heads = append(heads, receipt{Version: wireVersion, Installation: installation, Sequence: sequence, Digest: digest})
		previous = digest
	}
	return heads
}

func verifiedRetentionPlan(t *testing.T, db *sql.DB, witnesses []receipt, cutoff time.Time) auditRetentionPlan {
	t.Helper()
	ctx := context.Background()
	tx, err := db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	if _, _, err := verifyLedgerSnapshot(ctx, tx, witnesses, false); err != nil {
		t.Fatalf("invalid test ledger: %v", err)
	}
	plan, err := planAuditRetentionSnapshot(ctx, tx, witnesses, cutoff)
	if err != nil {
		t.Fatal(err)
	}
	return plan
}

func TestAuditRetentionPlanClosesInterleavedOperationsOnlyWithinWitness(t *testing.T) {
	db := retentionTestLedger(t, ledgerReceiptTimesVersion)
	aged := int64(999)
	first := appendRetentionTestEvents(t, db, firstInstallation, []retentionEvent{
		{1, 0, aged}, {1, 1, aged},
		{2, 0, aged}, {3, 0, aged}, {3, 1, aged}, {2, 1, aged},
		{4, 0, aged}, {4, 1, aged},
	})
	second := appendRetentionTestEvents(t, db, secondInstallation, []retentionEvent{{1, 0, aged}, {1, 1, aged}})
	cutoff := time.UnixMilli(aged).Add(time.Nanosecond).In(time.FixedZone("fixture-zone", 3600))

	plan := verifiedRetentionPlan(t, db, []receipt{first[4]}, cutoff)
	if plan.Version != 1 || plan.Cutoff.Location() != time.UTC || !plan.Cutoff.Equal(cutoff) ||
		plan.EligibleInstallations != 1 || plan.EligibleEvents != 2 || plan.EligibleOperations != 1 || len(plan.Installations) != 1 {
		t.Fatalf("witnessed retention frontier = %+v", plan)
	}
	entry := plan.Installations[0]
	if entry.Witness != first[4] || entry.Frontier == nil || *entry.Frontier != first[1] ||
		entry.EligibleEvents != 2 || entry.EligibleOperations != 1 {
		t.Fatalf("split interleaved operation or crossed checkpoint: %+v", entry)
	}
	plan = verifiedRetentionPlan(t, db, []receipt{first[5], second[1]}, cutoff)
	if plan.EligibleInstallations != 2 || plan.EligibleEvents != 8 || plan.EligibleOperations != 4 || len(plan.Installations) != 2 ||
		plan.Installations[0].Frontier == nil || *plan.Installations[0].Frontier != first[5] ||
		plan.Installations[1].Frontier == nil || *plan.Installations[1].Frontier != second[1] {
		t.Fatalf("all witnessed closed prefixes = %+v", plan)
	}
	plan = verifiedRetentionPlan(t, db, []receipt{first[0]}, cutoff)
	if plan.EligibleEvents != 0 || plan.Installations[0].Frontier != nil {
		t.Fatalf("pending operation became eligible: %+v", plan)
	}
}

func TestAuditRetentionPlanStopsBeforeUnknownOrBoundaryReceipt(t *testing.T) {
	for _, fixture := range []struct {
		name       string
		receivedAt int64
	}{
		{"missing", 0},
		{"equal to cutoff", 1000},
		{"after cutoff", 1001},
	} {
		t.Run(fixture.name, func(t *testing.T) {
			db := retentionTestLedger(t, ledgerReceiptTimesVersion)
			heads := appendRetentionTestEvents(t, db, firstInstallation, []retentionEvent{
				{1, 0, 998}, {1, 1, 998},
				{2, 0, 999}, {2, 1, fixture.receivedAt},
				{3, 0, 999}, {3, 1, 999},
			})
			plan := verifiedRetentionPlan(t, db, []receipt{heads[5]}, time.UnixMilli(1000))
			if len(plan.Installations) != 1 || plan.EligibleEvents != 2 ||
				plan.Installations[0].Frontier == nil || *plan.Installations[0].Frontier != heads[1] {
				t.Fatalf("retention stepped over an unavailable or ineligible receipt time: %+v", plan)
			}
		})
	}
}

func TestAuditRetentionPlanLegacyLedgersRemainIneligible(t *testing.T) {
	for _, version := range []int{0, ledgerHeartbeatVersion} {
		t.Run(fmt.Sprint(version), func(t *testing.T) {
			db := retentionTestLedger(t, version)
			heads := appendRetentionTestEvents(t, db, firstInstallation, []retentionEvent{{1, 0, 0}, {1, 1, 0}})
			plan := verifiedRetentionPlan(t, db, []receipt{heads[1]}, time.Now())
			if plan.EligibleInstallations != 0 || plan.EligibleEvents != 0 || plan.EligibleOperations != 0 ||
				len(plan.Installations) != 1 || plan.Installations[0].Witness != heads[1] || plan.Installations[0].Frontier != nil {
				t.Fatalf("legacy ledger inferred an age from its client event time: %+v", plan)
			}
		})
	}
}

func applyRetentionTestExpiry(t *testing.T, db *sql.DB, floors []receipt) auditCheckpoint {
	t.Helper()
	ctx := context.Background()
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	expiry, err := captureAuditCheckpoint(ctx, tx, floors)
	if err != nil {
		t.Fatal(err)
	}
	for _, floor := range floors {
		if _, err := tx.Exec("INSERT INTO audit_expiry_frontiers VALUES (?,?)", floor.Installation, floor.Sequence); err != nil {
			t.Fatal(err)
		}
		if _, err := tx.Exec("UPDATE audit_events SET event=X'' WHERE installation=? AND sequence<=?", floor.Installation, floor.Sequence); err != nil {
			t.Fatal(err)
		}
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	return expiry
}

func verifiedRetentionPlanWithExpiry(t *testing.T, db *sql.DB, witnesses []receipt, expiry auditCheckpoint, cutoff time.Time) auditRetentionPlan {
	t.Helper()
	ctx := context.Background()
	tx, err := db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	checkpoint := auditCheckpoint{Version: auditEventCheckpointVersion, Heads: witnesses}
	if _, _, err := verifyAuditLedgerWithProofs(ctx, tx, checkpoint, expiry, false); err != nil {
		t.Fatalf("invalid compacted test ledger: %v", err)
	}
	plan, err := planAuditRetentionSnapshotWithExpiry(ctx, tx, witnesses, expiry, cutoff)
	if err != nil {
		t.Fatal(err)
	}
	return plan
}

func TestAuditRetentionPlanKeepsCumulativeFrontiersAndCountsOnlyNewlyEligibleSuffix(t *testing.T) {
	const older = 999
	const tooRecent = 2000
	const thirdInstallation = "ffffffffffffffffffffffffffffffff"
	db := retentionTestLedger(t, ledgerExpiryVersion)
	first := appendRetentionTestEvents(t, db, firstInstallation, []retentionEvent{
		{1, 0, tooRecent}, {1, 1, tooRecent},
		{2, 0, older}, {3, 0, older}, {3, 1, older}, {2, 1, older},
		{4, 0, older}, {4, 1, 1000},
	})
	second := appendRetentionTestEvents(t, db, secondInstallation, []retentionEvent{{1, 0, tooRecent}, {1, 1, tooRecent}})
	third := appendRetentionTestEvents(t, db, thirdInstallation, []retentionEvent{{1, 0, older}, {1, 1, older}})
	expiry := applyRetentionTestExpiry(t, db, []receipt{first[1], second[1]})
	cutoff := time.UnixMilli(1000)

	plan := verifiedRetentionPlanWithExpiry(t, db, []receipt{first[7], third[1]}, expiry, cutoff)
	if plan.EligibleInstallations != 2 || plan.EligibleEvents != 6 || plan.EligibleOperations != 3 || len(plan.Installations) != 2 {
		t.Fatalf("old floors were counted or wrongly stopped the suffix: %+v", plan)
	}
	entry := plan.Installations[0]
	if entry.Frontier == nil || *entry.Frontier != first[5] || entry.EligibleEvents != 4 || entry.EligibleOperations != 2 {
		t.Fatalf("closed interleaved suffix or exclusive cutoff not honored: %+v", entry)
	}
	if got := auditRetentionFrontiers(plan); !slices.Equal(got, []receipt{first[5], second[1], third[1]}) {
		t.Fatalf("cumulative approval lost an omitted frontier or sort order: %+v", got)
	}

	// Here the witness ends with an open pair in the eligible suffix. The
	// cutoff may also precede all timestamps, including the old approval.
	for _, c := range []struct {
		witness receipt
		cutoff  time.Time
	}{
		{first[4], cutoff},
		{first[7], time.UnixMilli(998)},
		{first[0], cutoff},
		{first[1], cutoff},
	} {
		plan := verifiedRetentionPlanWithExpiry(t, db, []receipt{c.witness}, expiry, c.cutoff)
		if plan.EligibleInstallations != 0 || plan.EligibleEvents != 0 || plan.EligibleOperations != 0 || plan.Installations[0].Frontier != nil ||
			!slices.Equal(auditRetentionFrontiers(plan), expiry.Heads) {
			t.Fatalf("no-op planning revoked or re-eligible-counted prior approval: %+v", plan)
		}
	}
}

func TestAuditRetentionPlanRequiresV4ExpiryOnlyForV4(t *testing.T) {
	ctx := context.Background()
	db := retentionTestLedger(t, ledgerExpiryVersion)
	tx, err := db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	if _, err := planAuditRetentionSnapshot(ctx, tx, nil, time.Now()); !errors.Is(err, errInvalidAuditCheckpoint) {
		t.Fatalf("v4 planning without expiry proof: %v", err)
	}
	legacy := retentionTestLedger(t, ledgerReceiptTimesVersion)
	legacyTx, err := legacy.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		t.Fatal(err)
	}
	defer legacyTx.Rollback()
	if _, err := planAuditRetentionSnapshotWithExpiry(ctx, legacyTx, nil, auditCheckpoint{Version: auditOperationCheckpointVersion}, time.Now()); !errors.Is(err, errInvalidAuditCheckpoint) {
		t.Fatalf("v3 planning with expiry proof: %v", err)
	}
}
