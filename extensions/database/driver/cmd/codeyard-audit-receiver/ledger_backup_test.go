package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestAuditBackupOnlineRestoresReceiptsAndContinuesChain(t *testing.T) {
	ctx := context.Background()
	path, active := seedVerifyLedger(t)
	const lastSeen int64 = 1700000000042
	if _, err := active.recordHeartbeat(ctx, firstInstallation, lastSeen); err != nil {
		t.Fatal(err)
	}
	walBefore, err := os.ReadFile(path + "-wal")
	if err != nil || len(walBefore) == 0 {
		t.Fatal("test requires committed live WAL frames")
	}
	ledgerBefore, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	checkpoint := testLedgerPath(t, "independent.json")
	start, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	anchor := receipt{Version: wireVersion, Installation: firstInstallation, Sequence: 1, Digest: digest}
	if err := publishCheckpointFile(checkpoint, auditCheckpoint{Version: wireVersion, Heads: []receipt{anchor}}); err != nil {
		t.Fatal(err)
	}
	backup := testLedgerPath(t, "verified capture #1.sqlite")
	got, err := backupLedger(ctx, path, backup, checkpoint)
	want := verificationCounts{Version: wireVersion, Installations: 2, Events: 3, Started: 2, Terminal: 1}
	if err != nil || got != want {
		t.Fatalf("backup counts %+v, err %v", got, err)
	}
	if info, err := os.Lstat(backup); err != nil || !info.Mode().IsRegular() || runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
		t.Fatal("backup is not a private regular file")
	}
	for _, suffix := range []string{"-wal", "-shm", "-journal"} {
		if _, err := os.Lstat(backup + suffix); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("unexpected backup sidecar %s", suffix)
		}
	}
	for _, item := range []struct {
		path   string
		before []byte
	}{{path, ledgerBefore}, {path + "-wal", walBefore}} {
		after, err := os.ReadFile(item.path)
		if err != nil || !bytes.Equal(after, item.before) {
			t.Fatal("source DB or WAL bytes changed during backup")
		}
	}
	if _, err := backupLedger(ctx, path, backup, checkpoint); !errors.Is(err, errAuditBackupDestination) {
		t.Fatalf("existing destination: %v", err)
	}
	if got, _, err := verifyLedgerWithCheckpoints(backup, []receipt{anchor}, false); err != nil || got != want {
		t.Fatalf("verified restored counts %+v, err %v", got, err)
	}

	token := strings.Repeat("f", 64)
	restored, err := openReceiver(backup, []installationConfig{testCredential(firstInstallation, token)})
	if err != nil {
		t.Fatal(err)
	}
	defer restored.db.Close()
	var heartbeat int64
	if err := restored.db.QueryRowContext(ctx, "SELECT last_seen_ms FROM audit_heartbeats WHERE installation=?", firstInstallation).Scan(&heartbeat); err != nil || heartbeat != lastSeen {
		t.Fatalf("restored snapshot lost committed fleet heartbeat: %d (%v)", heartbeat, err)
	}
	server := httptest.NewTLSServer(restored)
	defer server.Close()
	if retry := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK); retry != anchor {
		t.Fatalf("restored collector changed the original receipt: %+v", retry)
	}
	_, head := testMessage(t, firstInstallation, 2, digest, finishWire)
	nextEvent := strings.Replace(startWire, firstInstallation, "abcdef0123456789abcdef0123456789", 1)
	next, nextDigest := testMessage(t, firstInstallation, 3, head, nextEvent)
	if added := testRequest(t, server, http.MethodPost, eventsPath, firstInstallation, token, next, http.StatusOK); added.Sequence != 3 || added.Digest != nextDigest {
		t.Fatalf("restored collector could not advance the exact chain: %+v", added)
	}
	original, err := readHead(ctx, active.db, firstInstallation)
	if err != nil || original.Sequence != 2 || original.Digest != head {
		t.Fatalf("disposable restored receiver altered active collector: %+v (%v)", original, err)
	}
}

func TestAuditBackupRefusesCorruptRollbackOrUnsafeDestination(t *testing.T) {
	path, active := seedVerifyLedger(t)
	ctx := context.Background()
	checkpoint := testLedgerPath(t, "ahead.json")
	ahead := receipt{Version: wireVersion, Installation: firstInstallation, Sequence: 3, Digest: strings.Repeat("1", 64)}
	if err := publishCheckpointFile(checkpoint, auditCheckpoint{Version: wireVersion, Heads: []receipt{ahead}}); err != nil {
		t.Fatal(err)
	}
	destination := testLedgerPath(t, "no partial artifact.sqlite")
	if _, err := backupLedger(ctx, path, destination, checkpoint); !errors.Is(err, errAuditCheckpointMismatch) {
		t.Fatalf("backup of rolled back ledger: %v", err)
	}
	assertNoAuditBackupArtifacts(t, destination)
	cancelled, cancel := context.WithCancel(ctx)
	cancel()
	if _, err := backupLedger(cancelled, path, destination, ""); !errors.Is(err, context.Canceled) {
		t.Fatalf("cancelled backup: %v", err)
	}
	assertNoAuditBackupArtifacts(t, destination)
	if _, err := active.db.ExecContext(ctx, "UPDATE audit_events SET digest=? WHERE installation=? AND sequence=1", strings.Repeat("1", 64), firstInstallation); err != nil {
		t.Fatal(err)
	}
	if _, err := backupLedger(ctx, path, destination, ""); !errors.Is(err, errLedgerVerification) {
		t.Fatalf("altered source was not rejected: %v", err)
	}
	assertNoAuditBackupArtifacts(t, destination)
	if err := active.db.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := backupLedger(ctx, path, path+"-wal", ""); !errors.Is(err, errAuditBackupDestination) {
		t.Fatalf("destination colliding with absent source sidecar: %v", err)
	}
	if err := os.Symlink(path, destination); err == nil {
		if _, err := backupLedger(ctx, path, destination, ""); !errors.Is(err, errAuditBackupDestination) {
			t.Fatalf("backup followed destination symlink: %v", err)
		}
	} else if runtime.GOOS != "windows" {
		t.Fatal(err)
	}
}

func TestAuditBackupConcurrentCommitsAndStoppedSource(t *testing.T) {
	ctx := context.Background()
	path, active := seedVerifyLedger(t)
	done := make(chan error, 1)
	_, previous := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	_, previous = testMessage(t, firstInstallation, 2, previous, finishWire)
	messages := make([]envelope, 0, 64)
	canonical := make([][]byte, 0, 64)
	for i := range 64 {
		wire, next := testMessage(t, firstInstallation, uint64(i+3), previous,
			strings.Replace(startWire, firstInstallation, fmt.Sprintf("%032x", i+100), 1))
		var message envelope
		if err := decodeStrictJSON(strings.NewReader(wire), &message); err != nil {
			t.Fatal(err)
		}
		event, err := message.canonical(firstInstallation)
		if err != nil {
			t.Fatal(err)
		}
		messages = append(messages, message)
		canonical = append(canonical, event)
		previous = next
	}
	go func() {
		for i, message := range messages {
			if _, err := active.append(ctx, message, canonical[i]); err != nil {
				done <- err
				return
			}
		}
		done <- nil
	}()
	destination := testLedgerPath(t, "concurrent.sqlite")
	counts, err := backupLedger(ctx, path, destination, "")
	if commitErr := <-done; commitErr != nil {
		t.Fatal(commitErr)
	}
	if err != nil || counts.Events < 3 || counts.Events > 67 {
		t.Fatalf("concurrent copy was not a valid prefix: %+v (%v)", counts, err)
	}
	if actual, err := verifyLedger(destination); err != nil || actual != counts {
		t.Fatalf("published copy differs from the verified receipt: %+v (%v)", actual, err)
	}
	if err := active.db.Close(); err != nil {
		t.Fatal(err)
	}
	stopped := testLedgerPath(t, "stopped.sqlite")
	if final, err := backupLedger(ctx, path, stopped, ""); err != nil || final.Events != 67 || final.Started != 66 || final.Terminal != 1 {
		t.Fatalf("stopped copy lost committed events: %+v (%v)", final, err)
	}
}

func assertNoAuditBackupArtifacts(t *testing.T, destination string) {
	t.Helper()
	entries, err := os.ReadDir(filepath.Dir(destination))
	if err != nil || len(entries) != 0 {
		t.Fatalf("backup failure left artifacts: %v %v", entries, err)
	}
}
