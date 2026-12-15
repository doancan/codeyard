package main

import (
	"encoding/json"
	"fmt"
	"net/http/httptest"
	"os"
	"testing"
	"time"
)

func TestStopDuringRetryBackoff(t *testing.T) {
	c := &container{ID: "retrying", Status: "exited", ExitCode: 1, retryDelay: time.Minute, changed: make(chan struct{})}
	c.Spec.HostConfig.RestartPolicy = restartPolicy{Name: "on-failure"}
	e := &engine{root: t.TempDir(), containers: map[string]*container{c.ID: c}}
	if err := os.MkdirAll(e.path(c, ""), 0700); err != nil {
		t.Fatal(err)
	}
	e.scheduleRetry(c)
	defer c.cancelRetry()
	if c.state() != "restarting" {
		t.Fatal("failed container did not enter retry backoff")
	}
	post := func(path string) int {
		w := httptest.NewRecorder()
		e.ServeHTTP(w, httptest.NewRequest("POST", path, nil))
		return w.Code
	}
	if code := post("/containers/prune"); code != 200 || e.lookup(c.ID) != c {
		t.Fatalf("prune during retry: HTTP %d, container %v", code, e.lookup(c.ID))
	}
	changed := c.changed
	waiter := waitFor(&c.notRunning)
	if code := post("/containers/retrying/stop"); code != 204 || c.retry != nil || c.state() != "exited" {
		t.Fatalf("stop during retry: HTTP %d, state %s", code, c.state())
	}
	select {
	case <-waiter.ready:
		if waiter.code != 1 {
			t.Fatalf("stop during retry returned exit code %d", waiter.code)
		}
	default:
		t.Fatal("not-running waiter did not finish after retry cancellation")
	}
	select {
	case <-changed:
	default:
		t.Fatal("waiters were not notified of cancellation")
	}
}

func TestLoadLegacyRestartState(t *testing.T) {
	e := engine{root: t.TempDir(), containers: map[string]*container{}}
	for _, tc := range []struct {
		name, status, stopField string
		manual                  bool
	}{
		{"legacy-stopped", "exited", "", true},
		{"legacy-active", "running", "", false},
		{"daemon-stopped", "exited", `,"ManuallyStopped":false`, false},
		{"user-stopped", "running", `,"ManuallyStopped":true`, true},
	} {
		if err := os.MkdirAll(e.path(&container{ID: tc.name}, ""), 0700); err != nil {
			t.Fatal(err)
		}
		path := e.path(&container{ID: tc.name}, "state.json")
		record := fmt.Sprintf(`{"ID":%q,"Status":%q%s}`, tc.name, tc.status, tc.stopField)
		if err := os.WriteFile(path, []byte(record), 0600); err != nil {
			t.Fatal(err)
		}
		if err := e.load(); err != nil {
			t.Fatal(err)
		}
		if c := e.containers[tc.name]; c.ManuallyStopped != tc.manual || c.Status != "exited" {
			t.Fatalf("%s restored to manual=%t status=%s", tc.name, c.ManuallyStopped, c.Status)
		}
	}
}

func TestWaitKeepsExitCodeAcrossManualRuns(t *testing.T) {
	c := &container{ID: "fast", Status: "running", done: make(chan struct{}), changed: make(chan struct{})}
	e := &engine{root: t.TempDir(), containers: map[string]*container{c.ID: c}}
	if err := os.MkdirAll(e.path(c, ""), 0700); err != nil {
		t.Fatal(err)
	}
	server := httptest.NewServer(e)
	defer server.Close()
	client := server.Client()
	client.Timeout = 5 * time.Second
	response, err := client.Post(server.URL+"/containers/fast/wait", "application/json", nil)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	// Both runs finish before a waiting handler can reacquire the engine lock.
	e.mu.Lock()
	e.finish(c, 7)
	c.Status, c.done = "running", make(chan struct{})
	e.finish(c, 19)
	e.mu.Unlock()
	var result struct{ StatusCode int }
	if err := json.NewDecoder(response.Body).Decode(&result); err != nil || result.StatusCode != 7 {
		t.Fatalf("wait for first run: code=%d err=%v", result.StatusCode, err)
	}
}

func TestFailedAutoRemovePersistsExit(t *testing.T) {
	c := &container{ID: "job", Status: "running", done: make(chan struct{}), changed: make(chan struct{})}
	c.Spec.HostConfig.AutoRemove = true
	e := &engine{root: t.TempDir(), containers: map[string]*container{c.ID: c}}
	if err := os.MkdirAll(e.path(c, ""), 0700); err != nil {
		t.Fatal(err)
	}
	// An active archive operation prevents removal.
	c.archiveDone = make(chan struct{})
	e.finish(c, 23)
	restored := &engine{root: e.root, containers: map[string]*container{}}
	if err := restored.load(); err != nil {
		t.Fatal(err)
	}
	if job := restored.containers[c.ID]; job == nil || job.Status != "exited" || job.ExitCode != 23 {
		t.Fatalf("unexpected restored container: %+v", job)
	}
}
