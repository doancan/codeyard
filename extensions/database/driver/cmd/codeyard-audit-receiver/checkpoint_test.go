package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"strings"
	"testing"
)

func verifyLedgerWithCheckpoints(path string, expected []receipt, export bool) (verificationCounts, []receipt, error) {
	counts, latest, err := verifyLedgerFileContext(context.Background(), path, auditCheckpoint{
		Version: auditEventCheckpointVersion, Heads: expected,
	}, export)
	return counts, latest.Heads, err
}

func TestAuditCheckpointStrictFormat(t *testing.T) {
	_, digest1 := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	_, digest2 := testMessage(t, secondInstallation, 1, emptyDigest, startWire)
	heads := []receipt{
		{Version: 1, Installation: firstInstallation, Sequence: 1, Digest: digest1},
		{Version: 1, Installation: secondInstallation, Sequence: 1, Digest: digest2},
	}
	text, err := json.Marshal(auditCheckpoint{Version: 1, Heads: heads})
	if err != nil {
		t.Fatal(err)
	}
	checkpoint, err := readAuditCheckpoint(bytes.NewReader(text))
	if err != nil || checkpoint.Version != 1 || len(checkpoint.Heads) != 2 || checkpoint.Heads[0] != heads[0] || checkpoint.Heads[1] != heads[1] {
		t.Fatalf("strict checkpoint did not round-trip: %+v (%v)", checkpoint, err)
	}
	wire := string(text)
	for _, invalid := range []string{
		`{"version":1,"heads":[]}`,
		`{"version":1,"heads":null}`,
		`{"version":1}`,
		strings.Replace(wire, `"version":1`, `"version":2`, 1),
		strings.Replace(wire, `"version":1`, `"version":1,"version":1`, 1),
		strings.Replace(wire, `"sequence":1`, `"sequence":0`, 1),
		strings.Replace(wire, `"sequence":1`, `"sequence":9223372036854775808`, 1),
		strings.Replace(wire, `"sequence":1`, `"sequence":1,"sequence":1`, 1),
		strings.Replace(wire, `"sequence":1`, `"sequence":1,"endpoint_fingerprint":"private"`, 1),
		strings.Replace(wire, digest1, strings.ToUpper(digest1), 1),
		strings.Replace(wire, digest1, emptyDigest, 1),
		strings.ReplaceAll(wire, secondInstallation, firstInstallation),
		wire + " {}",
		wire + strings.Repeat(" ", maxAuditCheckpointBytes),
	} {
		if _, err := readAuditCheckpoint(strings.NewReader(invalid)); !errors.Is(err, errInvalidAuditCheckpoint) {
			t.Fatal("malformed checkpoint accepted")
		}
	}
	if validAuditCheckpointHeads([]receipt{heads[1], heads[0]}) {
		t.Fatal("accepted out-of-order installation identities")
	}
	if validAuditCheckpointHeads(make([]receipt, maxAuditCheckpointHeads+1)) {
		t.Fatal("accepted too many heads")
	}
}

func TestAuditReceiptTimeCheckpointStrictFormat(t *testing.T) {
	_, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	checkpoint := auditCheckpoint{
		Version:            auditReceiptCheckpointVersion,
		Heads:              []receipt{{Version: wireVersion, Installation: firstInstallation, Sequence: 1, Digest: digest}},
		ReceiptTimeDigests: []string{strings.Repeat("a", digestSize)},
	}
	raw, err := json.Marshal(checkpoint)
	if err != nil {
		t.Fatal(err)
	}
	actual, err := readAuditCheckpoint(bytes.NewReader(raw))
	if err != nil || actual.Version != checkpoint.Version || len(actual.ReceiptTimeDigests) != 1 || actual.ReceiptTimeDigests[0] != checkpoint.ReceiptTimeDigests[0] {
		t.Fatalf("receipt checkpoint did not round-trip: %+v (%v)", actual, err)
	}
	wire := string(raw)
	digests := `["` + checkpoint.ReceiptTimeDigests[0] + `"]`
	for _, invalid := range []string{
		strings.Replace(wire, `,"receipt_time_digests":`+digests, "", 1),
		strings.Replace(wire, `"version":2`, `"version":1`, 1),
		strings.Replace(wire, digests, `null`, 1),
		strings.Replace(wire, digests, `[]`, 1),
		strings.Replace(wire, digests, `["short"]`, 1),
		strings.Replace(wire, digests, strings.ToUpper(digests), 1),
		strings.Replace(wire, digests, `[`+digests[1:len(digests)-1]+","+digests[1:], 1),
	} {
		if _, err := readAuditCheckpoint(strings.NewReader(invalid)); !errors.Is(err, errInvalidAuditCheckpoint) {
			t.Fatalf("malformed receipt checkpoint accepted: %s", invalid)
		}
	}
}

func TestOperationCheckpointMaximumFleetFitsReadLimit(t *testing.T) {
	checkpoint := auditCheckpoint{Version: auditOperationCheckpointVersion}
	for i := 0; i < maxAuditCheckpointHeads; i++ {
		checkpoint.Heads = append(checkpoint.Heads, receipt{
			Version: wireVersion, Installation: fmt.Sprintf("%032x", i), Sequence: math.MaxInt64, Digest: strings.Repeat("a", digestSize),
		})
		checkpoint.ReceiptTimeDigests = append(checkpoint.ReceiptTimeDigests, strings.Repeat("b", digestSize))
		checkpoint.OperationDigests = append(checkpoint.OperationDigests, strings.Repeat("c", digestSize))
	}
	var encoded bytes.Buffer
	if err := json.NewEncoder(&encoded).Encode(checkpoint); err != nil {
		t.Fatal(err)
	}
	got, err := readAuditCheckpoint(&encoded)
	if err != nil || len(got.Heads) != maxAuditCheckpointHeads {
		t.Fatalf("maximum size export could not be read: %v", err)
	}
}

func TestAuditCheckpointHistoricalPrefix(t *testing.T) {
	path, receiver := seedVerifyLedger(t)
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	_, digest1 := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	_, digest2 := testMessage(t, firstInstallation, 2, digest1, finishWire)
	_, otherDigest := testMessage(t, secondInstallation, 1, emptyDigest, startWire)
	historical := []receipt{{Version: 1, Installation: firstInstallation, Sequence: 1, Digest: digest1}}
	got, heads, err := verifyLedgerWithCheckpoints(path, historical, true)
	if err != nil || got.Events != 3 || got.Installations != 2 {
		t.Fatalf("historical prefix rejected after legitimate later delivery: %+v (%v)", got, err)
	}
	wantHeads := [2]receipt{
		{Version: 1, Installation: firstInstallation, Sequence: 2, Digest: digest2},
		{Version: 1, Installation: secondInstallation, Sequence: 1, Digest: otherDigest},
	}
	if len(heads) != 2 || heads[0] != wantHeads[0] || heads[1] != wantHeads[1] {
		t.Fatalf("verified heads mismatch: %+v", heads)
	}
	if got, _, err := verifyLedgerWithCheckpoints(path, heads, false); err != nil || got.Events != 3 {
		t.Fatalf("latest checkpoint did not verify: %+v (%v)", got, err)
	}
	if got, _, err := verifyLedgerWithCheckpoints(path, heads[1:], false); err != nil || got.Events != 3 {
		t.Fatalf("additional installation earlier than checkpoint did not verify: %+v (%v)", got, err)
	}
}

func TestAuditCheckpointRejectsInternallyConsistentRollbackAndFork(t *testing.T) {
	for _, name := range []string{"truncate", "missing installation", "rewritten fork"} {
		t.Run(name, func(t *testing.T) {
			path, receiver := seedVerifyLedger(t)
			_, oldDigest1 := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
			_, oldDigest2 := testMessage(t, firstInstallation, 2, oldDigest1, finishWire)
			_, otherDigest := testMessage(t, secondInstallation, 1, emptyDigest, startWire)
			expected := []receipt{
				{Version: 1, Installation: firstInstallation, Sequence: 2, Digest: oldDigest2},
				{Version: 1, Installation: secondInstallation, Sequence: 1, Digest: otherDigest},
			}
			switch name {
			case "truncate":
				// Drop associated receipt metadata so this fixture represents
				// an internally consistent rollback, caught by the anchor.
				for _, table := range []string{"audit_receipt_times", "audit_events"} {
					if _, err := receiver.db.Exec("DELETE FROM "+table+" WHERE installation=? AND sequence=2", firstInstallation); err != nil {
						t.Fatal(err)
					}
				}
			case "missing installation":
				for _, table := range []string{"audit_receipt_times", "audit_events"} {
					if _, err := receiver.db.Exec("DELETE FROM "+table+" WHERE installation=?", secondInstallation); err != nil {
						t.Fatal(err)
					}
				}
			case "rewritten fork":
				// Change operation metadata on both linked rows and recalculate
				// every affected digest. Structure alone is deliberately valid.
				forkStart := strings.Replace(startWire, "migration", "sql_write", 1)
				forkFinish := strings.Replace(finishWire, "migration", "sql_write", 1)
				_, forkDigest1 := testMessage(t, firstInstallation, 1, emptyDigest, forkStart)
				_, forkDigest2 := testMessage(t, firstInstallation, 2, forkDigest1, forkFinish)
				if _, err := receiver.db.Exec("UPDATE audit_events SET event=?, digest=? WHERE installation=? AND sequence=1", []byte(forkStart), forkDigest1, firstInstallation); err != nil {
					t.Fatal(err)
				}
				if _, err := receiver.db.Exec("UPDATE audit_events SET event=?, previous_digest=?, digest=? WHERE installation=? AND sequence=2", []byte(forkFinish), forkDigest1, forkDigest2, firstInstallation); err != nil {
					t.Fatal(err)
				}
			}
			if err := receiver.db.Close(); err != nil {
				t.Fatal(err)
			}
			if _, err := verifyLedger(path); err != nil {
				t.Fatalf("baseline ledger must be structurally valid: %v", err)
			}
			counts, heads, err := verifyLedgerWithCheckpoints(path, expected, true)
			if !errors.Is(err, errAuditCheckpointMismatch) || counts != (verificationCounts{}) || heads != nil {
				t.Fatalf("changed ledger not refused without partial output: %+v, %+v (%v)", counts, heads, err)
			}
		})
	}
}

func TestCheckpointComparisonCanReadLedgerWithMoreInstallationsThanCanBeExported(t *testing.T) {
	path, receiver := seedVerifyLedger(t)
	tx, err := receiver.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	for index := 1; index <= maxAuditCheckpointHeads; index++ {
		id := fmt.Sprintf("%032x", index)
		_, digest := testMessage(t, id, 1, emptyDigest, startWire)
		if _, err := tx.Exec(`
			INSERT INTO audit_events(installation,sequence,digest,previous_digest,operation_id,phase,event)
			SELECT ?, 1, ?, previous_digest, operation_id, phase, event
			FROM audit_events WHERE installation=? AND sequence=1`,
			id, digest, firstInstallation,
		); err != nil {
			t.Fatal(err)
		}
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	_, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	expected := []receipt{{Version: wireVersion, Installation: firstInstallation, Sequence: 1, Digest: digest}}
	counts, _, err := verifyLedgerWithCheckpoints(path, expected, false)
	if err != nil || counts.Installations != maxAuditCheckpointHeads+2 {
		t.Fatalf("large ledger failed prefix comparison: %+v (%v)", counts, err)
	}
	if _, _, err := verifyLedgerWithCheckpoints(path, expected, true); !errors.Is(err, errAuditCheckpointLimit) {
		t.Fatalf("oversized checkpoint export should fail: %v", err)
	}
}
