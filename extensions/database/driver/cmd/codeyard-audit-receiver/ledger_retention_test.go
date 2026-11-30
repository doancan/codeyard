package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestAuditLedgerRotationRequiresEnoughBackupsUnderCurrentExpiry(t *testing.T) {
	ctx := context.Background()
	source, receiver := seedVerifyLedger(t)
	head, err := readHead(ctx, receiver.db, firstInstallation)
	if err != nil {
		t.Fatal(err)
	}
	for _, original := range []string{startWire, finishWire} {
		event := strings.Replace(original, firstInstallation, strings.Repeat("3", installationSize), 1)
		wire, _ := testMessage(t, firstInstallation, head.Sequence+1, head.Digest, event)
		var message envelope
		if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
			t.Fatal(err)
		}
		canonical, err := message.canonical(firstInstallation)
		if err != nil {
			t.Fatal(err)
		}
		head, err = receiver.append(ctx, message, canonical)
		if err != nil {
			t.Fatal(err)
		}
	}
	_, err = receiver.db.Exec("UPDATE audit_receipt_times SET received_at_ms=CASE WHEN sequence<=2 THEN 1000 ELSE 3000 END WHERE installation=?", firstInstallation)
	if err := errors.Join(err, receiver.db.Close()); err != nil {
		t.Fatal(err)
	}
	history := testLedgerPath(t, "history.json")
	if _, err := verifyOfflineLedger(source, offlineOptions{export: history}); err != nil {
		t.Fatal(err)
	}
	vault := filepath.Dir(testLedgerPath(t, "unused"))
	now := time.Unix(1700000000, 0)
	run := func(path, approval string, offset time.Duration) auditRetentionReport {
		t.Helper()
		report, err := rotateAuditLedgerBackupsWithExpiry(ctx, path, vault, history, approval, 2, now.Add(offset))
		if err != nil {
			t.Fatalf("rotation: %+v (%v)", report, err)
		}
		return report
	}
	unpruned := run(source, "", 0)
	firstCutoff, secondCutoff := time.UnixMilli(2000), time.UnixMilli(4000)
	firstPlan, err := inspectAuditRetention(ctx, source, history, firstCutoff)
	if err != nil || firstPlan.EligibleCheckpoint == nil || firstPlan.EligibleEvents != 2 {
		t.Fatalf("first expiry plan = %+v (%v)", firstPlan, err)
	}
	firstApproval := testLedgerPath(t, "first-approval.json")
	if err := publishCheckpointFile(firstApproval, *firstPlan.EligibleCheckpoint); err != nil {
		t.Fatal(err)
	}
	firstCopy := testLedgerPath(t, "first-epoch.sqlite")
	if _, err := compactAuditLedger(ctx, source, firstCopy, firstApproval, firstCutoff); err != nil {
		t.Fatal(err)
	}
	if report, err := rotateAuditLedgerBackups(ctx, firstCopy, vault, firstApproval, 2, now.Add(time.Minute)); !errors.Is(err, errAuditRotationCompacted) ||
		report.Backup != "" || len(report.Removed) != 0 {
		t.Fatalf("a history checkpoint alone must not configure compacted rotation: %+v (%v)", report, err)
	}
	if report, err := rotateAuditLedgerBackupsWithExpiry(ctx, firstCopy, filepath.Dir(firstApproval), history, firstApproval, 2, now.Add(time.Minute)); !errors.Is(err, errAuditRetentionVault) ||
		report.Backup != "" {
		t.Fatalf("expiry proof directory accepted as a vault: %+v (%v)", report, err)
	}
	first := run(firstCopy, firstApproval, time.Minute)
	if !slices.Equal(first.Kept, []string{first.Backup}) || !slices.Equal(first.Previous, []string{unpruned.Backup}) || len(first.Removed) != 0 {
		t.Fatalf("early rotation advertised or discarded the unpruned epoch: %+v", first)
	}

	secondPlan, err := inspectAuditRetentionWithExpiry(ctx, firstCopy, history, firstApproval, secondCutoff)
	if err != nil || secondPlan.EligibleCheckpoint == nil || secondPlan.EligibleEvents != 2 ||
		len(secondPlan.EligibleCheckpoint.Heads) != 1 || secondPlan.EligibleCheckpoint.Heads[0] != head {
		t.Fatalf("advanced expiry plan = %+v (%v)", secondPlan, err)
	}
	secondApproval := testLedgerPath(t, "second-approval.json")
	if err := publishCheckpointFile(secondApproval, *secondPlan.EligibleCheckpoint); err != nil {
		t.Fatal(err)
	}
	secondCopy := testLedgerPath(t, "second-epoch.sqlite")
	if _, err := compactAuditLedgerWithExpiry(ctx, firstCopy, secondCopy, secondApproval, firstApproval, secondCutoff); err != nil {
		t.Fatal(err)
	}
	second := run(secondCopy, secondApproval, 2*time.Minute)
	if !slices.Equal(second.Kept, []string{second.Backup}) ||
		!slices.Equal(second.Previous, []string{first.Backup, unpruned.Backup}) || len(second.Removed) != 0 {
		t.Fatalf("early new epoch did not preserve both earlier epochs: %+v", second)
	}
	for _, outdated := range []struct{ path, approval string }{{source, ""}, {firstCopy, firstApproval}} {
		report, err := rotateAuditLedgerBackupsWithExpiry(ctx, outdated.path, vault, history, outdated.approval, 2, now.Add(3*time.Minute))
		if !errors.Is(err, errAuditRotationExpiryRollback) || report.Backup != "" || len(report.Removed) != 0 {
			t.Fatalf("a source below the vault expiry floor published or removed a backup: %+v (%v)", report, err)
		}
	}
	entries, err := os.ReadDir(vault)
	if err != nil || len(entries) != 4 {
		t.Fatalf("a rejected source changed the vault inventory: %v (%v)", entries, err)
	}

	options := offlineOptions{checkpoints: history, expiryPath: secondApproval}
	firstSnapshot := filepath.Join(vault, first.Backup, auditSnapshotLedger)
	if _, err := verifyOfflineLedger(firstSnapshot, options); !errors.Is(err, errAuditExpiryProof) {
		t.Fatalf("first epoch accepted under current approval: %v", err)
	}
	firstOptions := offlineOptions{checkpoints: history, expiryPath: firstApproval}
	if _, err := verifyOfflineLedger(firstSnapshot, firstOptions); err != nil {
		t.Fatalf("first epoch is unavailable under its own approval: %v", err)
	}
	last := run(secondCopy, secondApproval, 3*time.Minute)
	if !slices.Equal(last.Kept, []string{last.Backup, second.Backup}) || len(last.Previous) != 0 ||
		!slices.Equal(last.Removed, []string{unpruned.Backup, first.Backup}) {
		t.Fatalf("unexpected retention after two compatible backups: %+v", last)
	}
	for _, name := range last.Kept {
		if counts, err := verifyOfflineLedger(filepath.Join(vault, name, auditSnapshotLedger), options); err != nil || counts.Events != 5 {
			t.Fatalf("retained backup failed under current approval: %+v (%v)", counts, err)
		}
	}
	for _, name := range last.Removed {
		if _, err := os.Lstat(filepath.Join(vault, name)); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("expired prior backup remains visible: %v", err)
		}
	}
}

func auditRotationFixture(t *testing.T) (ledger, vault, checkpoint string, source *collector) {
	t.Helper()
	ledger, source = seedVerifyLedger(t)
	vault = filepath.Dir(testLedgerPath(t, "unused"))
	checkpoint = testLedgerPath(t, "independent.json")
	_, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	anchor := receipt{Version: wireVersion, Installation: firstInstallation, Sequence: 1, Digest: digest}
	if err := publishCheckpointFile(checkpoint, auditCheckpoint{Version: wireVersion, Heads: []receipt{anchor}}); err != nil {
		t.Fatal(err)
	}
	return ledger, vault, checkpoint, source
}

func TestAuditLedgerRotationKeepsFreshAndLastVerified(t *testing.T) {
	ledger, vault, checkpoint, source := auditRotationFixture(t)
	now := time.Unix(1700000000, 0)
	var reports []auditRetentionReport
	for i := range 4 {
		report, err := rotateAuditLedgerBackups(context.Background(), ledger, vault, checkpoint, 2, now.Add(time.Duration(i)*time.Minute))
		if err != nil || report.Version != 1 || report.Backup == "" || len(report.Kept) != min(i+1, 2) || len(report.Removed) != max(0, min(i-1, 1)) {
			t.Fatalf("rotation %d: %+v (%v)", i, report, err)
		}
		if report.Kept[0] != report.Backup {
			t.Fatal("rotation did not protect the newly verified backup")
		}
		if i >= 1 && report.Kept[1] != reports[i-1].Backup {
			t.Fatal("rotation did not protect the last verified backup")
		}
		if i >= 2 {
			if report.Removed[0] != reports[i-2].Backup {
				t.Fatal("rotation did not remove the expected expired backup")
			}
			if _, err := os.Lstat(filepath.Join(vault, report.Removed[0])); !errors.Is(err, os.ErrNotExist) {
				t.Fatal("expired snapshot remained available")
			}
		}
		reports = append(reports, report)
	}
	for _, name := range reports[len(reports)-1].Kept {
		keep := filepath.Join(vault, name, auditSnapshotLedger)
		if counts, err := verifyLedger(keep); err != nil || counts.Events != 3 {
			t.Fatalf("retained snapshot is unusable: %+v (%v)", counts, err)
		}
	}
	if head, err := readHead(context.Background(), source.db, firstInstallation); err != nil || head.Sequence != 2 {
		t.Fatalf("rotation changed live history: %+v (%v)", head, err)
	}
}

func TestAuditLedgerRotationKeepsBackupsWhenReceiptTimeHistoryDiverges(t *testing.T) {
	ledger, vault, checkpoint, source := auditRotationFixture(t)
	ctx := context.Background()
	now := time.Unix(1700000000, 0)
	for i := range 2 {
		if _, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now.Add(time.Duration(i)*time.Minute)); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := source.db.Exec("UPDATE audit_receipt_times SET received_at_ms=received_at_ms+1 WHERE installation=? AND sequence=2", firstInstallation); err != nil {
		t.Fatal(err)
	}
	report, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now.Add(2*time.Minute))
	if !errors.Is(err, errAuditRetentionCandidate) || report.Backup == "" || len(report.Removed) != 0 {
		t.Fatalf("divergent receipt time history should preserve every backup: %+v (%v)", report, err)
	}
	entries, err := os.ReadDir(vault)
	if err != nil || len(entries) != 4 {
		t.Fatalf("expected three snapshots and the lock: %v (%v)", entries, err)
	}
}

func TestAuditLedgerRotationRejectsDivergentSnapshotWithoutPruning(t *testing.T) {
	ledger, vault, checkpoint, source := auditRotationFixture(t)
	otherPath, other := seedVerifyLedger(t)
	ctx := context.Background()
	_, prev := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	_, prev = testMessage(t, firstInstallation, 2, prev, finishWire)
	for _, fixture := range []struct {
		receiver *collector
		marker   string
	}{{source, "a"}, {other, "b"}} {
		wire, _ := testMessage(t, firstInstallation, 3, prev, strings.Replace(startWire, firstInstallation, strings.Repeat(fixture.marker, 32), 1))
		var message envelope
		if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
			t.Fatal(err)
		}
		event, err := message.canonical(firstInstallation)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := fixture.receiver.append(ctx, message, event); err != nil {
			t.Fatal(err)
		}
	}
	now := time.Unix(1700000000, 0)
	older, err := rotateAuditLedgerBackups(ctx, otherPath, vault, checkpoint, 2, now)
	if err != nil {
		t.Fatal(err)
	}
	olderCopy, err := rotateAuditLedgerBackups(ctx, otherPath, vault, checkpoint, 2, now.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	rejected, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now.Add(2*time.Minute))
	if !errors.Is(err, errAuditRetentionCandidate) || rejected.Backup == "" || len(rejected.Removed) != 0 {
		t.Fatalf("divergent history should preserve every backup and report the new copy: %+v (%v)", rejected, err)
	}
	for _, name := range []string{older.Backup, olderCopy.Backup, rejected.Backup} {
		if actual, err := verifyLedger(filepath.Join(vault, name, auditSnapshotLedger)); err != nil || actual.Events != 4 {
			t.Fatal("divergence caused a valid snapshot to disappear")
		}
	}
}

func TestAuditLedgerRotationGuardsVaultLockAndUnknownFiles(t *testing.T) {
	ledger, vault, checkpoint, _ := auditRotationFixture(t)
	ctx := context.Background()
	now := time.Unix(1700000000, 0)
	root, err := openAuditRetentionVault(ledger, vault, checkpoint)
	if err != nil {
		t.Fatal(err)
	}
	lock, err := openAuditVaultLock(root)
	if err != nil {
		root.Close()
		t.Fatal(err)
	}
	if _, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now); !errors.Is(err, errAuditRetentionBusy) {
		t.Fatalf("concurrent retention lease was ignored: %v", err)
	}
	lock.Close()
	root.Close()
	if _, err := rotateAuditLedgerBackups(ctx, ledger, filepath.Dir(ledger), checkpoint, 2, now); !errors.Is(err, errAuditRetentionVault) {
		t.Fatalf("live source directory accepted as vault: %v", err)
	}
	if _, err := rotateAuditLedgerBackups(ctx, ledger, filepath.Dir(checkpoint), checkpoint, 2, now); !errors.Is(err, errAuditRetentionVault) {
		t.Fatalf("checkpoint directory accepted as vault: %v", err)
	}
	if _, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 1, now); !errors.Is(err, errAuditRetentionLimits) {
		t.Fatalf("single-copy retention accepted: %v", err)
	}
	ctxCancelled, cancel := context.WithCancel(ctx)
	cancel()
	if _, err := rotateAuditLedgerBackups(ctxCancelled, ledger, vault, checkpoint, 2, now); !errors.Is(err, context.Canceled) {
		t.Fatalf("cancelled rotation: %v", err)
	}
	unmanaged := filepath.Join(vault, "external.sqlite")
	if err := os.WriteFile(unmanaged, []byte("must not be touched"), 0o600); err != nil {
		t.Fatal(err)
	}
	if report, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now); !errors.Is(err, errAuditRetentionCandidate) || report.Backup != "" {
		t.Fatalf("unknown vault file should fail preflight: %+v (%v)", report, err)
	}
	if contents, err := os.ReadFile(unmanaged); err != nil || string(contents) != "must not be touched" {
		t.Fatal("retention altered a foreign file")
	}
}

func TestAuditLedgerRotationRefusesHardlinkedCandidatesAndMissingCheckpoint(t *testing.T) {
	ledger, vault, checkpoint, _ := auditRotationFixture(t)
	now := time.Unix(1700000000, 0)
	ctx := context.Background()
	first, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now)
	if err != nil {
		t.Fatal(err)
	}
	if report, err := rotateAuditLedgerBackups(ctx, ledger, vault, filepath.Join(filepath.Dir(checkpoint), "absent.json"), 2, now); !errors.Is(err, errAuditRetentionVault) || report.Backup != "" {
		t.Fatalf("rotation without an independent checkpoint: %+v (%v)", report, err)
	}
	original := filepath.Join(vault, first.Backup, auditSnapshotLedger)
	alias := testLedgerPath(t, "foreign hardlink.sqlite")
	if err := os.Link(original, alias); err != nil {
		t.Fatal(err)
	}
	if report, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now.Add(time.Minute)); !errors.Is(err, errAuditRetentionCandidate) ||
		report.Backup == "" || len(report.Removed) != 0 {
		t.Fatalf("aliased candidate should remain untouched: %+v (%v)", report, err)
	}
	hardlink, err := os.Lstat(alias)
	if err != nil {
		t.Fatal(err)
	}
	info, err := os.Lstat(original)
	if err != nil || !os.SameFile(hardlink, info) {
		t.Fatal("rotation altered the aliased backup")
	}
}

func TestAuditLedgerRotationPreservesLastKnownGoodOnCheckpointOrReceiptFailure(t *testing.T) {
	ledger, vault, checkpoint, _ := auditRotationFixture(t)
	ctx := context.Background()
	now := time.Unix(1700000000, 0)
	old, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now)
	if err != nil {
		t.Fatal(err)
	}
	last, err := rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	laterCheckpoint := testLedgerPath(t, "independent-later.json")
	ahead := receipt{Version: wireVersion, Installation: firstInstallation, Sequence: 3, Digest: strings.Repeat("f", 64)}
	if err := publishCheckpointFile(laterCheckpoint, auditCheckpoint{Version: wireVersion, Heads: []receipt{ahead}}); err != nil {
		t.Fatal(err)
	}
	blocked, err := rotateAuditLedgerBackups(ctx, ledger, vault, laterCheckpoint, 2, now.Add(2*time.Minute))
	if !errors.Is(err, errAuditCheckpointMismatch) || blocked.Backup != "" || len(blocked.Removed) != 0 {
		t.Fatalf("rolled back live history must not publish or prune: %+v (%v)", blocked, err)
	}

	receiptPath := filepath.Join(vault, old.Backup, auditSnapshotReceipt)
	modified := `{"version":1,"name":"` + old.Backup + `","sha256":"` + strings.Repeat("f", 64) + `"}`
	if err := os.WriteFile(receiptPath, []byte(modified), 0o600); err != nil {
		t.Fatal(err)
	}
	blocked, err = rotateAuditLedgerBackups(ctx, ledger, vault, checkpoint, 2, now.Add(3*time.Minute))
	if !errors.Is(err, errAuditRetentionCandidate) || blocked.Backup == "" || len(blocked.Removed) != 0 {
		t.Fatalf("changed receipt must stop pruning: %+v (%v)", blocked, err)
	}
	for _, name := range []string{old.Backup, last.Backup, blocked.Backup} {
		if actual, err := verifyLedger(filepath.Join(vault, name, auditSnapshotLedger)); err != nil || actual.Events != 3 {
			t.Fatal("a verified backup was lost on refusal")
		}
	}
}
