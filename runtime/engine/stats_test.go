package main

import (
	"encoding/json"
	"net"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"

	"codeyard/runtime/shared"
)

func TestStatsWaitsForSecondSampleBeforeResponding(t *testing.T) {
	dir, err := os.MkdirTemp("", "cy-stats-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	path := filepath.Join(dir, "s")
	listener, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		for _, timestamp := range []int64{1, 0, 2} {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			var req shared.Request
			samples := map[string]shared.Sample{}
			if json.NewDecoder(conn).Decode(&req) == nil && len(req.Stats) == 1 && timestamp > 0 {
				samples[req.Stats[0]] = shared.Sample{Time: timestamp, CPU: uint64(timestamp)}
			}
			json.NewEncoder(conn).Encode(samples)
			conn.Close()
		}
	}()
	defer func() { listener.Close(); <-done }()
	response := httptest.NewRecorder()
	(&engine{}).containerStats(response, httptest.NewRequest("GET", "/stats?stream=false", nil), "container", "workload", path)
	var result struct {
		CPU struct {
			Usage struct {
				Total int `json:"total_usage"`
			} `json:"cpu_usage"`
		} `json:"cpu_stats"`
	}
	if err := json.NewDecoder(response.Body).Decode(&result); err != nil || result.CPU.Usage.Total != 2 {
		t.Fatalf("expected second CPU sample, got %+v, err=%v", result, err)
	}
}
