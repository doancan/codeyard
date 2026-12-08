package main

import (
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestRegistryAdminPreservesOtherSettingsAndRejectsStaleEdits(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "daemon.json")
	if err := os.WriteFile(path, []byte(`{"other":42}`), 0600); err != nil {
		t.Fatal(err)
	}
	put := func(body string, want int) {
		t.Helper()
		rec := httptest.NewRecorder()
		registryAdmin(root, rec, httptest.NewRequest("PUT", "/registries", strings.NewReader(body)))
		if rec.Code != want {
			t.Fatalf("got %d: %s", rec.Code, rec.Body)
		}
	}
	body := `{"previous":{},"settings":{"registry-mirrors":["https://cache.example.org"],"insecure-registries":["[::1]:5000"]}}`
	put(body, 200)
	before, err := os.ReadFile(path)
	if err != nil || !strings.Contains(string(before), `"other":42`) {
		t.Fatal("lost unrelated setting", err)
	}
	put(body, 409)
	put(`{"previous":{"registry-mirrors":["https://cache.example.org"],"insecure-registries":["[::1]:5000"]},"settings":{"registry-mirrors":["https://cache.example.org:99999"]}}`, 400)
	after, err := os.ReadFile(path)
	if err != nil || string(after) != string(before) {
		t.Fatal("failed update modified saved settings", err)
	}
}
