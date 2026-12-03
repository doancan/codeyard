package main

import (
	"codeyard/runtime/shared"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"time"
)

func (m *sharedMachine) samples(ids []string) (map[string]shared.Sample, error) {
	if len(ids) == 0 {
		return nil, nil
	}
	m.mu.Lock()
	socket := m.socket
	running := m.cmd != nil
	m.mu.Unlock()
	if !running {
		return nil, fmt.Errorf("guest is offline")
	}
	return socketSamples(socket, ids)
}
func socketSamples(socket string, ids []string) (map[string]shared.Sample, error) {
	conn, err := net.DialTimeout("unix", socket, time.Second)
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	if err := json.NewEncoder(conn).Encode(shared.Request{Stats: ids}); err != nil {
		return nil, err
	}
	var result map[string]shared.Sample
	err = json.NewDecoder(conn).Decode(&result)
	return result, err
}
func (e *engine) containerStats(w http.ResponseWriter, r *http.Request, id, name, control string) {
	q := r.URL.Query()
	stream := q.Get("stream") != "0" && q.Get("stream") != "false"
	one := q.Get("one-shot") == "true" || q.Get("one-shot") == "1"
	w.Header().Set("Content-Type", "application/json")
	var prev shared.Sample
	enc := json.NewEncoder(w)
	wrote := false
	deadline := time.Now().Add(10 * time.Second)
	for {
		var stats map[string]shared.Sample
		var err error
		if control == "" {
			stats, err = e.shared.samples([]string{id})
		} else {
			stats, err = socketSamples(control, []string{id})
		}
		sample, ok := stats[id]
		if err != nil || !ok {
			if wrote {
				return
			}
			// The management port can accept exec before the workload's
			// cgroup counters become available during a cold boot.
			if time.Now().After(deadline) {
				problem(w, 409, "container stats unavailable")
				return
			}
			select {
			case <-r.Context().Done():
				return
			case <-time.After(100 * time.Millisecond):
				continue
			}
		}
		cpu := func(s shared.Sample) object {
			return object{"cpu_usage": object{"total_usage": s.CPU}, "system_cpu_usage": s.System, "online_cpus": max(1, s.OnlineCPUs)}
		}
		if one || prev.Time != 0 || stream {
			result := object{"id": id, "name": "/" + name, "read": time.Unix(0, sample.Time).UTC(), "cpu_stats": cpu(sample), "precpu_stats": cpu(prev), "memory_stats": object{"usage": sample.Memory, "limit": sample.Limit}, "pids_stats": object{"current": sample.Pids}}
			if err := enc.Encode(result); err != nil {
				return
			}
			wrote = true
			w.(http.Flusher).Flush()
			if !stream {
				return
			}
		}
		prev = sample
		select {
		case <-r.Context().Done():
			return
		case <-time.After(time.Second):
		}
	}
}
