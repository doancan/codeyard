package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"path"
	"strconv"
	"time"

	"codeyard/runtime/shared"
)

// A Finder handle addresses a running container by ID. Offline filesystem
// operations take a disk lease and must never be triggered by a Finder lookup.
func (e *engine) browseContainer(ctx context.Context, id string, op shared.BrowseRequest) (shared.BrowseReply, error) {
	e.mu.Lock()
	c := e.containers[id]
	if c == nil || c.Status != "running" || c.Paused || c.Backend == "native" {
		e.mu.Unlock()
		return shared.BrowseReply{}, fmt.Errorf("container filesystem is unavailable")
	}
	socket, done, dedicated := c.control, c.done, !c.sharedGuest()
	e.mu.Unlock()
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	if dedicated {
		if err := awaitGuest(ctx, socket, done); err != nil {
			return shared.BrowseReply{}, err
		}
	}
	raw, err := json.Marshal(op)
	if err != nil {
		return shared.BrowseReply{}, err
	}
	var buf bytes.Buffer
	var reply shared.BrowseReply
	if _, err = archiveStream(ctx, socket, shared.Request{ID: id}, "browse", string(raw), nil, &buf); err == nil {
		err = json.Unmarshal(buf.Bytes(), &reply)
	}
	return reply, err
}

func (e *engine) browseFiles(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	op := shared.BrowseRequest{Operation: q.Get("op"), Path: []byte(q.Get("path"))}
	var err error
	if q.Has("offset") {
		op.Offset, err = strconv.ParseInt(q.Get("offset"), 10, 64)
	}
	if err == nil && q.Has("count") {
		op.Count, err = strconv.Atoi(q.Get("count"))
	}
	if err != nil || !path.IsAbs(string(op.Path)) || path.Clean(string(op.Path)) != string(op.Path) || op.Count < 0 || op.Count > shared.MaxBrowseRead || op.Offset < 0 {
		problem(w, 400, "invalid guest path or range")
		return
	}
	switch op.Operation {
	case "stat", "list", "read", "readlink":
	default:
		problem(w, 400, "invalid filesystem operation")
		return
	}
	result, err := e.browseContainer(r.Context(), q.Get("id"), op)
	if err != nil {
		problem(w, 503, err)
		return
	}
	reply(w, 200, result)
}
