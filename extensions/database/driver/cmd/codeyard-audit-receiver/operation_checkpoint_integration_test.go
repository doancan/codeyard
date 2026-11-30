package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestAuditOperationCheckpointStrictFormat(t *testing.T) {
	_, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	operation := strings.Repeat("b", digestSize)
	received := strings.Repeat("a", digestSize)
	checkpoint := auditCheckpoint{
		Version:            auditOperationCheckpointVersion,
		Heads:              []receipt{{Version: wireVersion, Installation: firstInstallation, Sequence: 1, Digest: digest}},
		ReceiptTimeDigests: []string{received},
		OperationDigests:   []string{operation},
	}
	raw, err := json.Marshal(checkpoint)
	if err != nil {
		t.Fatal(err)
	}
	got, err := readAuditCheckpoint(bytes.NewReader(raw))
	if err != nil || got.Version != auditOperationCheckpointVersion || !slices.Equal(got.Heads, checkpoint.Heads) ||
		!slices.Equal(got.ReceiptTimeDigests, checkpoint.ReceiptTimeDigests) || !slices.Equal(got.OperationDigests, checkpoint.OperationDigests) {
		t.Fatalf("strict v3 checkpoint did not round-trip: %+v (%v)", got, err)
	}
	wire := string(raw)
	operationArray := `["` + operation + `"]`
	operationField := `"operation_digests":` + operationArray
	for name, invalid := range map[string]string{
		"missing operation digest":    strings.Replace(wire, ","+operationField, "", 1),
		"missing receipt time digest": strings.Replace(wire, `,"receipt_time_digests":["`+received+`"]`, "", 1),
		"null operations":             strings.Replace(wire, operationField, `"operation_digests":null`, 1),
		"empty operations":            strings.Replace(wire, operationField, `"operation_digests":[]`, 1),
		"too many operation digests":  strings.Replace(wire, operationArray, `["`+operation+`","`+operation+`"]`, 1),
		"wrong digest size":           strings.Replace(wire, operationArray, `["short"]`, 1),
		"uppercase operation digest":  strings.Replace(wire, operationArray, strings.ToUpper(operationArray), 1),
		"duplicate operation member":  strings.Replace(wire, operationField, operationField+","+operationField, 1),
		"unknown metadata":            strings.Replace(wire, operationField, `"sql":"private",`+operationField, 1),
		"operations on v2":            strings.Replace(wire, `"version":3`, `"version":2`, 1),
		"operations on v1":            strings.Replace(strings.Replace(wire, `,"receipt_time_digests":["`+received+`"]`, "", 1), `"version":3`, `"version":1`, 1),
	} {
		t.Run(name, func(t *testing.T) {
			if _, err := readAuditCheckpoint(strings.NewReader(invalid)); !errors.Is(err, errInvalidAuditCheckpoint) {
				t.Fatalf("expected invalid checkpoint, got %v", err)
			}
		})
	}
}

func TestAuditOperationCheckpointExportRemainsValidAcrossAppendAndCopies(t *testing.T) {
	ctx := context.Background()
	ledger, receiver := seedVerifyLedger(t)
	if err := receiver.db.Close(); err != nil {
		t.Fatal(err)
	}
	witnessPath := testLedgerPath(t, "witness-v3.json")
	if counts, err := verifyOfflineLedger(ledger, offlineOptions{export: witnessPath}); err != nil || counts.Events != 3 {
		t.Fatalf("initial verification and checkpoint export = %+v (%v)", counts, err)
	}
	witness, err := loadCheckpointFile(witnessPath)
	if err != nil {
		t.Fatal(err)
	}
	// Independent SHA-256 vectors for the seed fixture's two installations:
	// a completed operation and an installation with only its start.
	operations := []string{
		"59aa08a8cb727ac5a4c7e29c6b7ecd659477d8a63b96d8e508b0b560d2330aa0",
		"96725fc3959423295d41b7b90b501685397d41101807e9fe20f197b0bde1a63e",
	}
	if witness.Version != auditOperationCheckpointVersion || len(witness.Heads) != 2 ||
		len(witness.ReceiptTimeDigests) != 2 || !slices.Equal(witness.OperationDigests, operations) {
		t.Fatalf("unexpected exported checkpoint: %+v", witness)
	}

	v1Path := testLedgerPath(t, "witness-v1.json")
	if err := publishCheckpointFile(v1Path, auditCheckpoint{Version: auditEventCheckpointVersion, Heads: witness.Heads}); err != nil {
		t.Fatal(err)
	}
	v2Path := testLedgerPath(t, "witness-v2.json")
	if err := publishCheckpointFile(v2Path, auditCheckpoint{
		Version: auditReceiptCheckpointVersion, Heads: witness.Heads, ReceiptTimeDigests: witness.ReceiptTimeDigests,
	}); err != nil {
		t.Fatal(err)
	}
	live, err := openReceiver(ledger, []installationConfig{
		testCredential(firstInstallation, strings.Repeat("f", 64)), testCredential(secondInstallation, strings.Repeat("e", 64)),
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { live.db.Close() })
	head := witness.Heads[0]
	for _, original := range []string{startWire, finishWire} {
		event := strings.Replace(original, firstInstallation, strings.Repeat("1", installationSize), 1)
		wire, _ := testMessage(t, head.Installation, head.Sequence+1, head.Digest, event)
		var message envelope
		if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
			t.Fatal(err)
		}
		canonical, err := message.canonical(head.Installation)
		if err != nil {
			t.Fatal(err)
		}
		head, err = live.append(ctx, message, canonical)
		if err != nil {
			t.Fatal(err)
		}
	}

	cutoff := time.Now().Add(time.Second).UTC().Truncate(time.Millisecond)
	for _, path := range []string{v2Path, witnessPath} {
		plan, err := inspectAuditRetention(ctx, ledger, path, cutoff)
		if err != nil || plan.Version != 1 || plan.EligibleEvents != 2 || plan.EligibleOperations != 1 ||
			len(plan.Installations) != 2 || plan.Installations[0].Frontier == nil || *plan.Installations[0].Frontier != witness.Heads[0] ||
			plan.Installations[1].Frontier != nil {
			t.Fatalf("historical checkpoint plan was not confined to its completed prefix: %+v (%v)", plan, err)
		}
		candidate := plan.EligibleCheckpoint
		if candidate == nil || candidate.Version != auditOperationCheckpointVersion ||
			!slices.Equal(candidate.Heads, witness.Heads[:1]) ||
			!slices.Equal(candidate.ReceiptTimeDigests, witness.ReceiptTimeDigests[:1]) ||
			!slices.Equal(candidate.OperationDigests, witness.OperationDigests[:1]) {
			t.Fatalf("plan did not produce the exact candidate checkpoint: %+v", candidate)
		}
	}

	backup := testLedgerPath(t, "backup.sqlite")
	if got, err := backupLedger(ctx, ledger, backup, witnessPath); err != nil || got.Events != 5 {
		t.Fatalf("v3 checkpointed online backup = %+v (%v)", got, err)
	}
	vault := filepath.Dir(testLedgerPath(t, "unused"))
	report, err := rotateAuditLedgerBackups(ctx, ledger, vault, witnessPath, 2, time.Now().UTC())
	if err != nil || report.Backup == "" {
		t.Fatalf("v3 checkpointed rotation = %+v (%v)", report, err)
	}
	rotated := filepath.Join(vault, report.Backup, auditSnapshotLedger)
	if err := live.db.Close(); err != nil {
		t.Fatal(err)
	}

	for _, copied := range []string{ledger, backup, rotated} {
		for _, path := range []string{v1Path, v2Path, witnessPath} {
			if got, err := verifyOfflineLedger(copied, offlineOptions{checkpoints: path}); err != nil || got.Events != 5 {
				t.Fatalf("historical witness %s for ledger %s: %+v (%v)", filepath.Base(path), filepath.Base(copied), got, err)
			}
		}
	}
	advancedPath := testLedgerPath(t, "advanced-v3.json")
	if _, err := verifyOfflineLedger(ledger, offlineOptions{checkpoints: witnessPath, export: advancedPath}); err != nil {
		t.Fatal(err)
	}
	advanced, err := loadCheckpointFile(advancedPath)
	if err != nil || advanced.Version != auditOperationCheckpointVersion || len(advanced.Heads) != 2 || advanced.Heads[0] != head ||
		len(advanced.OperationDigests) != 2 || advanced.OperationDigests[0] == witness.OperationDigests[0] ||
		advanced.OperationDigests[1] != witness.OperationDigests[1] {
		t.Fatalf("unexpected advanced checkpoint: %+v (%v)", advanced, err)
	}

	witness.OperationDigests[0] = strings.Repeat("f", digestSize)
	altered := testLedgerPath(t, "altered-operation-digest.json")
	if err := publishCheckpointFile(altered, witness); err != nil {
		t.Fatal(err)
	}
	shouldNotPublish := testLedgerPath(t, "not-published.json")
	if got, err := verifyOfflineLedger(backup, offlineOptions{
		checkpoints: altered, export: shouldNotPublish,
	}); !errors.Is(err, errAuditOperationMismatch) || got != (verificationCounts{}) {
		t.Fatalf("altered operation digest didn't stop verification: %+v (%v)", got, err)
	}
	if _, err := os.Lstat(shouldNotPublish); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("failed verification published a checkpoint: %v", err)
	}
}
