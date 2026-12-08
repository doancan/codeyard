package main

import (
	"net/http/httptest"
	"strings"
	"testing"
)

func TestConfirmedShutdownUsesTheRunningIDs(t *testing.T) {
	stopped := false
	e := engine{stop: func() { stopped = true }, containers: map[string]*container{
		"b": {ID: "b", Status: "running"}, "a": {ID: "a", Status: "running"}, "c": {ID: "c", Status: "exited"},
	}}
	for _, tc := range []struct {
		body   string
		status int
	}{
		{`["a","c"]`, 409}, {`[]`, 409}, {`["b","a"]`, 204},
	} {
		response := httptest.NewRecorder()
		e.ServeHTTP(response, httptest.NewRequest("POST", "/codeyard/shutdown?confirm=1", strings.NewReader(tc.body)))
		if response.Code != tc.status || stopped != (tc.status == 204) || e.shuttingDown.Load() != stopped {
			t.Fatalf("snapshot %s: status %d, stopped %t", tc.body, response.Code, stopped)
		}
		ping := httptest.NewRecorder()
		e.ServeHTTP(ping, httptest.NewRequest("HEAD", "/_ping", nil))
		if (ping.Code == 200) == stopped {
			t.Fatalf("shutdown %d: ping returned %d", tc.status, ping.Code)
		}
	}
}
