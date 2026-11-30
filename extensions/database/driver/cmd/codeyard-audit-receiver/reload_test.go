package main

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestCredentialReloadKeepsTheTLSLedgerAndSupportsOverlap(t *testing.T) {
	oldToken, newToken, otherToken := strings.Repeat("a", 64), strings.Repeat("b", 64), strings.Repeat("c", 64)
	oldCredential := testCredential(firstInstallation, oldToken)
	newCredential := testCredential(firstInstallation, newToken)
	otherCredential := testCredential(secondInstallation, otherToken)
	receiver, err := openReceiver(testLedgerPath(t, "audit.sqlite"), []installationConfig{oldCredential, otherCredential})
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	host := httptest.NewTLSServer(receiver)
	defer host.Close()
	start, digest1 := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	finish, digest2 := testMessage(t, firstInstallation, 2, digest1, finishWire)
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, oldToken, start, http.StatusOK)
	testRequest(t, host, http.MethodGet, headPath, firstInstallation, newToken, "", http.StatusUnauthorized)

	overlap := oldCredential
	overlap.NextTokenSHA256 = &newCredential.TokenSHA256
	if err := receiver.reloadInstallations([]installationConfig{overlap, otherCredential}); err != nil {
		t.Fatal(err)
	}
	invalidNext := "not a digest"
	for _, invalid := range [][]installationConfig{
		nil,
		{overlap, testCredential(secondInstallation, newToken)},
		{otherCredential, {ID: firstInstallation, TokenSHA256: oldCredential.TokenSHA256, NextTokenSHA256: &otherCredential.TokenSHA256}},
		{{ID: firstInstallation, TokenSHA256: oldCredential.TokenSHA256, NextTokenSHA256: &oldCredential.TokenSHA256}},
		{{ID: firstInstallation, TokenSHA256: oldCredential.TokenSHA256, NextTokenSHA256: &invalidNext}},
	} {
		if err := receiver.reloadInstallations(invalid); err == nil {
			t.Fatal("invalid reload replaced credentials")
		}
	}
	for _, token := range []string{oldToken, newToken} {
		got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, token, "", http.StatusOK)
		if got.Sequence != 1 || got.Digest != digest1 {
			t.Fatalf("overlap did not preserve the installed stream: %+v", got)
		}
	}
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, newToken, finish, http.StatusOK)
	if err := receiver.reloadInstallations([]installationConfig{newCredential, otherCredential}); err != nil {
		t.Fatal(err)
	}
	testRequest(t, host, http.MethodPost, eventsPath, firstInstallation, oldToken, finish, http.StatusUnauthorized)
	if got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, newToken, "", http.StatusOK); got.Sequence != 2 || got.Digest != digest2 {
		t.Fatalf("retiring the old token changed the durable head: %+v", got)
	}
	testRequest(t, host, http.MethodGet, headPath, secondInstallation, otherToken, "", http.StatusOK)
	if err := receiver.reloadInstallations([]installationConfig{}); err != nil {
		t.Fatal(err)
	}
	testRequest(t, host, http.MethodGet, headPath, firstInstallation, newToken, "", http.StatusUnauthorized)
	testRequest(t, host, http.MethodGet, headPath, secondInstallation, otherToken, "", http.StatusUnauthorized)
	if err := receiver.reloadInstallations([]installationConfig{newCredential}); err != nil {
		t.Fatal(err)
	}
	if got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, newToken, "", http.StatusOK); got.Sequence != 2 || got.Digest != digest2 {
		t.Fatalf("offboarding removed historical records: %+v", got)
	}
}

type stagedRequestBody struct {
	*strings.Reader
	readerEntered chan struct{}
	continueRead  <-chan struct{}
	paused        bool
}

func (body *stagedRequestBody) Read(data []byte) (int, error) {
	if !body.paused {
		body.paused = true
		close(body.readerEntered)
		<-body.continueRead
	}
	return body.Reader.Read(data)
}

func TestCredentialReloadDoesNotWaitForBodyAndRevalidatesBeforeWrite(t *testing.T) {
	oldToken, newToken, otherToken := strings.Repeat("d", 64), strings.Repeat("e", 64), strings.Repeat("f", 64)
	for _, rotateTarget := range []bool{true, false} {
		name, expectedStatus := "other installation unchanged", http.StatusOK
		if rotateTarget {
			name, expectedStatus = "target credential revoked", http.StatusUnauthorized
		}
		t.Run(name, func(t *testing.T) {
			oldCredential := testCredential(firstInstallation, oldToken)
			otherCredential := testCredential(secondInstallation, otherToken)
			receiver, err := openReceiver(testLedgerPath(t, "audit.sqlite"), []installationConfig{oldCredential, otherCredential})
			if err != nil {
				t.Fatal(err)
			}
			defer receiver.db.Close()
			replacement := []installationConfig{oldCredential, testCredential(secondInstallation, newToken)}
			if rotateTarget {
				replacement = []installationConfig{testCredential(firstInstallation, newToken), otherCredential}
			}
			wire, _ := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
			resume := make(chan struct{})
			body := &stagedRequestBody{Reader: strings.NewReader(wire), readerEntered: make(chan struct{}), continueRead: resume}
			request := httptest.NewRequest(http.MethodPost, "https://audit.invalid"+eventsPath, body)
			request.Header.Set("Authorization", "Bearer "+oldToken)
			request.Header.Set(installationField, firstInstallation)
			request.Header.Set("Content-Type", "application/json")
			reply := httptest.NewRecorder()
			finished := make(chan struct{})
			go func() {
				defer close(finished)
				receiver.ServeHTTP(reply, request)
			}()
			t.Cleanup(func() {
				select {
				case <-resume:
				default:
					close(resume)
				}
				<-finished
			})
			select {
			case <-body.readerEntered:
			case <-time.After(2 * time.Second):
				t.Fatal("request did not reach its body")
			}
			reloaded := make(chan error, 1)
			go func() { reloaded <- receiver.reloadInstallations(replacement) }()
			select {
			case err := <-reloaded:
				if err != nil {
					t.Fatal(err)
				}
			case <-time.After(2 * time.Second):
				t.Fatal("slow request body delayed credential replacement")
			}
			close(resume)
			<-finished
			if reply.Code != expectedStatus {
				t.Fatalf("request returned %d, want %d", reply.Code, expectedStatus)
			}
			var rows int
			if err := receiver.db.QueryRow("SELECT count(*) FROM audit_events").Scan(&rows); err != nil ||
				rotateTarget && rows != 0 || !rotateTarget && rows != 1 {
				t.Fatalf("unexpected durable rows after reload: %d (%v)", rows, err)
			}
		})
	}
}

func TestCredentialReloadWaitsForAlreadyDispatchedWrite(t *testing.T) {
	oldToken, newToken := strings.Repeat("a", 64), strings.Repeat("b", 64)
	receiver, err := openReceiver(testLedgerPath(t, "audit.sqlite"), []installationConfig{testCredential(firstInstallation, oldToken)})
	if err != nil {
		t.Fatal(err)
	}
	defer receiver.db.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	guard, err := receiver.db.Conn(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer guard.Close()
	wire, digest := testMessage(t, firstInstallation, 1, emptyDigest, startWire)
	request := httptest.NewRequest(http.MethodPost, "https://audit.invalid"+eventsPath, strings.NewReader(wire)).WithContext(ctx)
	request.Header.Set("Authorization", "Bearer "+oldToken)
	request.Header.Set(installationField, firstInstallation)
	request.Header.Set("Content-Type", "application/json")
	reply := httptest.NewRecorder()
	finished := make(chan struct{})
	waitCount := receiver.db.Stats().WaitCount
	go func() {
		defer close(finished)
		receiver.ServeHTTP(reply, request)
	}()
	for receiver.db.Stats().WaitCount == waitCount {
		select {
		case <-ctx.Done():
			t.Fatal("authorized write did not reach the SQLite connection wait")
		case <-time.After(time.Millisecond):
		}
	}
	reloading := make(chan struct{})
	reloaded := make(chan error, 1)
	go func() {
		close(reloading)
		reloaded <- receiver.reloadInstallations([]installationConfig{testCredential(firstInstallation, newToken)})
	}()
	<-reloading
	select {
	case <-reloaded:
		t.Fatal("reload returned while the old credential's write was still in SQLite")
	case <-time.After(30 * time.Millisecond):
	}
	if err := guard.Close(); err != nil {
		t.Fatal(err)
	}
	if err := <-reloaded; err != nil {
		t.Fatal(err)
	}
	<-finished
	if reply.Code != http.StatusOK {
		t.Fatalf("write dispatched before reload returned %d", reply.Code)
	}
	host := httptest.NewTLSServer(receiver)
	defer host.Close()
	testRequest(t, host, http.MethodGet, headPath, firstInstallation, oldToken, "", http.StatusUnauthorized)
	if got := testRequest(t, host, http.MethodGet, headPath, firstInstallation, newToken, "", http.StatusOK); got.Sequence != 1 || got.Digest != digest {
		t.Fatalf("reload did not preserve the in-flight durable write: %+v", got)
	}
}
