package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const firstInstallation = "0123456789abcdef0123456789abcdef"
const secondInstallation = "fedcba9876543210fedcba9876543210"
const startWire = `{"id":"0123456789abcdef0123456789abcdef","operation":"migration","outcome":"started","engine":"mysql","environment":"staging","started_at_ms":1700000000000}`
const finishWire = `{"id":"0123456789abcdef0123456789abcdef","operation":"migration","outcome":"applied","engine":"mysql","environment":"staging","started_at_ms":1700000000000,"finished_at_ms":1700000000001}`

func testCredential(id, token string) installationConfig {
	digest := sha256.Sum256([]byte(token))
	return installationConfig{ID: id, TokenSHA256: hex.EncodeToString(digest[:])}
}

func testLedgerPath(t *testing.T, name string) string {
	t.Helper()
	directory := filepath.Join(t.TempDir(), "private")
	if err := os.Mkdir(directory, 0o700); err != nil {
		t.Fatal(err)
	}
	return filepath.Join(directory, name)
}

func testMessage(t *testing.T, id string, sequence uint64, previous, event string) (string, string) {
	t.Helper()
	// Independent sender fixture: deliberately use the stated wire order and
	// build the hash bytes directly instead of using the collector's helpers.
	hashInput := append([]byte("codeyard-audit-event-v1\x00"+id), binary.BigEndian.AppendUint64(nil, sequence)...)
	hashInput = append(hashInput, previous...)
	hashInput = append(hashInput, event...)
	sum := sha256.Sum256(hashInput)
	digest := hex.EncodeToString(sum[:])
	wire, err := json.Marshal(map[string]any{
		"version": 1, "installation": id, "sequence": sequence, "previous_digest": previous, "event": json.RawMessage(event), "digest": digest,
	})
	if err != nil {
		t.Fatal(err)
	}
	return string(wire), digest
}

func testRequest(t *testing.T, host *httptest.Server, method, path, id, token, body string, status int) receipt {
	t.Helper()
	req, err := http.NewRequest(method, host.URL+path, strings.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("X-Codeyard-Installation", id)
	if method == http.MethodPost {
		req.Header.Set("Content-Type", "application/json")
	}
	response, err := host.Client().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != status {
		body, _ := io.ReadAll(io.LimitReader(response.Body, 512))
		t.Fatalf("%s %s got %d, want %d (%q)", method, path, response.StatusCode, status, body)
	}
	var got receipt
	if status == http.StatusOK {
		if err := json.NewDecoder(response.Body).Decode(&got); err != nil || got.Version != 1 || got.Installation != id {
			t.Fatalf("invalid receipt %+v (%v)", got, err)
		}
	}
	return got
}

func TestCollectorDurableTLSAndReplay(t *testing.T) {
	tokenA, tokenB := strings.Repeat("a", 64), strings.Repeat("b", 64)
	path := testLedgerPath(t, "durable #audit.sqlite")
	config := []installationConfig{testCredential(firstInstallation, tokenA), testCredential(secondInstallation, tokenB)}
	open := func() (*collector, *httptest.Server) {
		t.Helper()
		receiver, err := openReceiver(path, config)
		if err != nil {
			t.Fatal(err)
		}
		host := httptest.NewTLSServer(receiver)
		t.Cleanup(func() {
			host.Close()
			receiver.db.Close()
		})
		return receiver, host
	}
	first, host := open()
	start, digest1 := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	finish, digest2 := testMessage(t, firstInstallation, 2, digest1, finishWire)
	got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, tokenA, "", http.StatusOK)
	if got.Sequence != 0 || got.Digest != emptyDigest {
		t.Fatalf("invalid empty head: %+v", got)
	}
	testRequest(t, host, http.MethodGet, headPath, firstInstallation, tokenB, "", http.StatusUnauthorized)
	testRequest(t, host, http.MethodPost, eventsPath, secondInstallation, tokenB, start, http.StatusBadRequest)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, finish, http.StatusConflict)
	if got := testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, start, http.StatusOK); got.Sequence != 1 || got.Digest != digest1 {
		t.Fatalf("unexpected start ACK: %+v", got)
	}
	if got := testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, finish, http.StatusOK); got.Sequence != 2 || got.Digest != digest2 {
		t.Fatalf("unexpected terminal ACK: %+v", got)
	}
	// Fully stop the server and close the SQLite handle before reopening its
	// durable ledger and retrying both the last and an older delivery.
	host.Close()
	if err := first.db.Close(); err != nil {
		t.Fatal(err)
	}
	second, host := open()
	if got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, tokenA, "", http.StatusOK); got.Sequence != 2 || got.Digest != digest2 {
		t.Fatalf("receiver lost durable head: %+v", got)
	}
	if got := testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, start, http.StatusOK); got.Sequence != 1 || got.Digest != digest1 {
		t.Fatalf("retry of an older sequence did not ACK exact delivery: %+v", got)
	}
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, finish, http.StatusOK)
	modified, _ := testMessage(t, firstInstallation, 1, emptyDigest, strings.Replace(startWire, "migration", "sql_write", 1))
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, tokenA, modified, http.StatusConflict)
	other, _ := testMessage(t, secondInstallation, 1, emptyDigest, startWire)
	if got := testRequest(t, host, http.MethodPost, eventsPath, secondInstallation, tokenB, other, http.StatusOK); got.Sequence != 1 {
		t.Fatalf("the second installation did not initialize its own head: %+v", got)
	}
	var count int
	if err := second.db.QueryRow("SELECT count(*) FROM audit_events").Scan(&count); err != nil || count != 3 {
		t.Fatalf("expected exactly 3 unique durable events: %d (%v)", count, err)
	}
}

func TestCollectorStrictInputAndCorrelation(t *testing.T) {
	token := strings.Repeat("c", 64)
	receiver, err := openReceiver(testLedgerPath(t, "audit.sqlite"), []installationConfig{testCredential(firstInstallation, token)})
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	host := httptest.NewTLSServer(receiver)
	defer host.Close()
	start, digest1 := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	withTerminalWithoutStart, _ := testMessage(t, firstInstallation, 1, emptyDigest, finishWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, withTerminalWithoutStart, http.StatusConflict)
	for _, invalid := range []string{
		strings.Replace(start, `"version":1`, `"version":1,"version":1`, 1),
		strings.Replace(start, `"operation":"migration"`, `"operation":"migration","operation":"migration"`, 1),
		strings.Replace(start, `"operation":"migration"`, `"operation":"migration","sql":"unexpected"`, 1),
		strings.Replace(start, `"operation"`, `"Operation"`, 1),
		strings.Replace(start, digest1, strings.Repeat("e", 64), 1),
		strings.Replace(start, `"outcome":"started"`, `"outcome":"started","finished_at_ms":null`, 1),
		strings.Replace(start, `"sequence":1`, `"sequence":9223372036854775808`, 1),
		start + "{}",
		start + strings.Repeat(" ", maxEnvelopeBytes),
	} {
		testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, invalid, http.StatusBadRequest)
	}
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK)
	for _, event := range []string{
		startWire,
		strings.Replace(finishWire, "migration", "sql_write", 1),
		strings.Replace(finishWire, "staging", "development", 1),
		strings.Replace(finishWire, "1700000000000", "1700000000001", 1),
	} {
		conflicting, _ := testMessage(t, firstInstallation, 2, digest1, event)
		testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, conflicting, http.StatusConflict)
	}
	wrongPrevious, _ := testMessage(t, firstInstallation, 2, emptyDigest, finishWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, wrongPrevious, http.StatusConflict)
	finish, digest2 := testMessage(t, firstInstallation, 2, digest1, finishWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, finish, http.StatusOK)
	repeated, _ := testMessage(t, firstInstallation, 3, digest2, finishWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, repeated, http.StatusConflict)
	if got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, token, "", http.StatusOK); got.Sequence != 2 || got.Digest != digest2 {
		t.Fatalf("conflicting records changed the accepted chain: %+v", got)
	}
	plain := httptest.NewServer(receiver)
	defer plain.Close()
	testRequest(t, plain, http.MethodGet, headPath, firstInstallation, token, "", http.StatusBadRequest)
}

func TestCollectorAcceptsSQLServerRowEditEvents(t *testing.T) {
	token := strings.Repeat("c", 64)
	receiver, err := openReceiver(testLedgerPath(t, "audit.sqlite"), []installationConfig{testCredential(firstInstallation, token)})
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	host := httptest.NewTLSServer(receiver)
	defer host.Close()

	sqlServerStart := strings.Replace(startWire, `"engine":"mysql"`, `"engine":"sqlserver"`, 1)
	unsupported, _ := testMessage(t, firstInstallation, 1, emptyDigest, sqlServerStart)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, unsupported, http.StatusBadRequest)

	start, startDigest := testMessage(t, firstInstallation, 1, emptyDigest, strings.Replace(sqlServerStart, `"migration"`, `"row_edit"`, 1))
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, start, http.StatusOK)

	sqlServerFinish := strings.NewReplacer(`"engine":"mysql"`, `"engine":"sqlserver"`, `"migration"`, `"row_edit"`).Replace(finishWire)
	finish, finishDigest := testMessage(t, firstInstallation, 2, startDigest, sqlServerFinish)
	if got := testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, token, finish, http.StatusOK); got.Sequence != 2 || got.Digest != finishDigest {
		t.Fatalf("unexpected row-edit receipt: %+v", got)
	}
}

func TestReceiverConfigurationRejectsDuplicateInstallationsAndCredentials(t *testing.T) {
	id, token := firstInstallation, strings.Repeat("d", 64)
	for _, credentials := range [][]installationConfig{
		nil,
		{testCredential(id, token), testCredential(id, strings.Repeat("e", 64))},
		{testCredential(id, token), testCredential(secondInstallation, token)},
	} {
		if receiver, err := openReceiver(testLedgerPath(t, "audit.sqlite"), credentials); err == nil {
			receiver.db.Close()
			t.Fatal("opened a collector with invalid install configuration")
		}
	}
	var config receiverConfig
	if err := decodeStrictJSON(bytes.NewBufferString(`{"version":1,"version":1}`), &config); err == nil {
		t.Fatal("accepted duplicate configuration field")
	}
}
