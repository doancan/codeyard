package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/go-containerregistry/pkg/v1/random"
)

func TestConcurrentBuildHistoryKeepsLatestRecords(t *testing.T) {
	root := t.TempDir()
	previous := make([]buildRecord, 100)
	for i := range previous {
		previous[i].ID = fmt.Sprint(i)
	}
	if err := atomicJSON(filepath.Join(root, "build-history.json"), previous); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 8)
	for i := range 8 {
		go func() { done <- appendBuildRecord(root, buildRecord{ID: fmt.Sprintf("new-%d", i)}) }()
	}
	for range 8 {
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
	records, err := readBuildHistory(root)
	if err != nil || len(records) != 100 {
		t.Fatalf("read %d entries: %v", len(records), err)
	}
	seen := map[string]bool{}
	for _, entry := range records[:8] {
		seen[entry.ID] = true
	}
	for i := range 8 {
		if !seen[fmt.Sprintf("new-%d", i)] {
			t.Fatal("lost concurrent build", i)
		}
	}
	if records[8].ID != "0" || records[99].ID != "91" {
		t.Fatal("incorrect history retention")
	}
}

func TestCancelledBuildContextUploadIsRecorded(t *testing.T) {
	root := t.TempDir()
	server := httptest.NewServer(&engine{root: root})
	defer server.Close()
	body, writer := io.Pipe()
	defer writer.Close()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, "POST", server.URL+"/build?t=cancelled", body)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	go func() {
		res, _ := server.Client().Do(req)
		if res != nil {
			res.Body.Close()
		}
		close(done)
	}()
	if _, err = writer.Write([]byte("partial context")); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		files, _ := filepath.Glob(filepath.Join(root, ".build-*", "input", "context.tar"))
		if len(files) > 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("build did not accept upload")
		}
		time.Sleep(5 * time.Millisecond)
	}
	cancel()
	writer.Close()
	<-done
	for {
		records, err := readBuildHistory(root)
		if err != nil {
			t.Fatal(err)
		}
		if len(records) > 0 {
			if records[0].State != "cancelled" {
				t.Fatalf("unexpected result: %+v", records[0])
			}
			return
		}
		if time.Now().After(deadline) {
			t.Fatal("cancelled build missing")
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func TestBuildLogTailAndRetention(t *testing.T) {
	root := t.TempDir()
	b := newBuildRecord("BuildKit", "Dockerfile", "")
	for range 4 {
		b.logLine(strings.Repeat("x", buildLogLimit/2))
	}
	b.logLine("#3 ERROR\n")
	if err := appendBuildRecord(root, b); err != nil {
		t.Fatal(err)
	}
	log, err := os.ReadFile(buildLogPath(root, b.ID))
	var got buildLog
	if err != nil || json.Unmarshal(log, &got) != nil || !got.Truncated || len(got.Output) != buildLogLimit || !strings.HasSuffix(got.Output, "#3 ERROR\n") {
		t.Fatal("incorrect retained tail", err)
	}
	for range 100 {
		if err := appendBuildRecord(root, newBuildRecord("Native", "Dockerfile", "")); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := os.Stat(buildLogPath(root, b.ID)); !os.IsNotExist(err) {
		t.Fatal("expired log remained", err)
	}
}

func TestBuildKitLayerOriginRequiresMatchingEvidence(t *testing.T) {
	img, err := random.Image(128, 2)
	if err != nil {
		t.Fatal(err)
	}
	cfg, err := img.ConfigFile()
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "base.json")
	first, second := cfg.RootFS.DiffIDs[0], cfg.RootFS.DiffIDs[1]
	for _, tc := range []struct {
		data string
		want int
	}{
		{fmt.Sprintf(`{"base":{"rootfs":{"type":"layers","diff_ids":[%q]}}}`, first.String()), 1},
		{fmt.Sprintf(`{"base":{"rootfs":{"type":"layers","diff_ids":[%q]}}}`, second.String()), -1},
		{fmt.Sprintf(`{"frontend":{"rootfs":{"type":"layers","diff_ids":[%q]}}}`, first.String()), -1},
		{`{"frontend":{"rootfs":{"type":"layers","diff_ids":null}}}`, 0},
		{`{"base":{}}`, -1},
		{"", -1},
	} {
		if err := os.WriteFile(path, []byte(tc.data), 0600); err != nil {
			t.Fatal(err)
		}
		var b buildRecord
		b.setOutput("output", img)
		b.readBuildKitBase(path, img)
		got := -1
		if b.BaseLayerCount != nil {
			got = *b.BaseLayerCount
		}
		if got != tc.want {
			t.Errorf("base count for %s = %d, want %d", tc.data, got, tc.want)
		}
	}
}
