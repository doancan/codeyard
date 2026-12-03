package main

import (
	"bytes"
	"encoding/json"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func TestVolumeImportPublishesOneDisk(t *testing.T) {
	e := &engine{root: t.TempDir()}
	results := make(chan int, 2)
	for _, value := range []string{"first", "second"} {
		imp := volumeImport{Name: "destination", Token: makeID(), Labels: map[string]string{"content": value}}
		stage := filepath.Join(e.root, ".volume-import-"+imp.Token, "data")
		if err := os.MkdirAll(stage, 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(stage, "ext4.disk"), []byte(value), 0600); err != nil {
			t.Fatal(err)
		}
		body, err := json.Marshal(imp)
		if err != nil {
			t.Fatal(err)
		}
		go func() {
			response := httptest.NewRecorder()
			e.publishImportedVolume(response, httptest.NewRequest("POST", "/codeyard/import-volume", bytes.NewReader(body)))
			results <- response.Code
		}()
	}
	first, second := <-results, <-results
	if !((first == 201 && second == 409) || (first == 409 && second == 201)) {
		t.Fatalf("concurrent publication returned %d, %d", first, second)
	}
	v, err := e.readVolume("destination")
	if err != nil {
		t.Fatal(err)
	}
	content, err := os.ReadFile(filepath.Join(v.Mountpoint, "ext4.disk"))
	if err != nil || string(content) != v.Labels["content"] {
		t.Fatalf("published disk %q, labels %v, error %v", content, v.Labels, err)
	}
}
