package main

import (
	"codeyard/runtime/shared"
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"time"
)

// Caller holds e.mu. A stopped root uses the same lifecycle lease as an export.
func (e *engine) containerChanges(w http.ResponseWriter, r *http.Request, c *container) {
	if !c.supportsWorkloadControls() {
		e.mu.Unlock()
		problem(w, 409, "workload changes unavailable")
		return
	}
	if c.Backend == "native" {
		var done <-chan struct{}
		bundle := e.path(c, "native-bundle")
		if c.Status == "running" {
			done = c.done
			e.mu.Unlock()
		} else {
			release, err := e.beginOfflineArchive(c)
			e.mu.Unlock()
			if err != nil {
				problem(w, 409, err)
				return
			}
			defer release()
			bundle, err = e.nativeBundle(c)
			if err != nil {
				problem(w, 500, err)
				return
			}
		}
		changes, err := nativeBundleChanges(r.Context(), bundle)
		select {
		case <-done:
			problem(w, 409, "container stopped during diff")
			return
		default:
		}
		if err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 200, changes)
		return
	}
	var result shared.ControlReply
	query := func(req shared.Request, socket string) error {
		req.Export = false
		req.Control = &shared.Control{Action: "changes"}
		conn, err := (&net.Dialer{Timeout: 2 * time.Second}).DialContext(r.Context(), "unix", socket)
		if err != nil {
			return err
		}
		defer conn.Close()
		stop := context.AfterFunc(r.Context(), func() { conn.Close() })
		defer stop()
		if err = json.NewEncoder(conn).Encode(req); err != nil {
			return err
		}
		if err = json.NewDecoder(conn).Decode(&result); err != nil {
			return err
		}
		if result.Error != "" {
			return errors.New(result.Error)
		}
		return nil
	}
	if c.Status == "running" {
		id, socket, done, dedicated := c.ID, e.workloadSocket(c), c.done, !c.sharedGuest()
		e.mu.Unlock()
		if dedicated {
			if err := awaitGuest(r.Context(), socket, done); err != nil {
				problem(w, 503, err)
				return
			}
		}
		if err := query(shared.Request{ID: id}, socket); err != nil {
			problem(w, 500, err)
			return
		}
		select {
		case <-done:
			problem(w, 409, "container stopped during diff")
			return
		default:
		}
	} else {
		release, err := e.beginOfflineArchive(c)
		e.mu.Unlock()
		if err != nil {
			problem(w, 409, err)
			return
		}
		defer release()
		status, err := e.withOfflineArchive(r.Context(), c, true, query)
		if err != nil {
			problem(w, status, err)
			return
		}
	}
	reply(w, 200, result.Changes)
}
