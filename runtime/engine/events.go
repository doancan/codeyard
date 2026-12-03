package main

import (
	"encoding/json"
	"fmt"
	"maps"
	"net/http"
	"strconv"
	"strings"
	"time"
)

type eventActor struct {
	ID         string
	Attributes map[string]string
}
type engineEvent struct {
	Type, Action string
	Actor        eventActor
	Scope        string `json:"scope"`
	Time         int64  `json:"time"`
	TimeNano     int64  `json:"timeNano"`
	Status       string `json:"status"`
	ID           string `json:"id"`
	From         string `json:"from"`
}

type eventJournal struct {
	history [256]engineEvent
	count   uint64
	changed chan struct{}
}

// The engine lock orders event publication with the corresponding state change.
func (e *engine) emit(c *container, action string, extra ...map[string]string) {
	attrs := maps.Clone(c.Spec.Labels)
	if attrs == nil {
		attrs = map[string]string{}
	}
	attrs["name"], attrs["image"] = c.Name, c.Spec.Image
	if action == "die" {
		attrs["exitCode"] = strconv.Itoa(c.ExitCode)
	}
	for _, m := range extra {
		maps.Copy(attrs, m)
	}
	e.recordEvent("container", action, c.ID, attrs)
}

func (e *engine) recordEvent(kind, action, id string, attrs map[string]string) {
	now := time.Now()
	j := &e.events
	j.history[j.count%uint64(len(j.history))] = engineEvent{
		Type: kind, Action: action, Actor: eventActor{id, attrs}, Scope: "local",
		Time: now.Unix(), TimeNano: now.UnixNano(), Status: action, ID: id, From: attrs["image"]}
	j.count++
	if j.changed != nil {
		close(j.changed)
		j.changed = nil
	}
}

// Image operations also run outside the container lifecycle lock.
func (e *engine) imageEvent(r imageRecord, action, reference string) {
	attrs := maps.Clone(r.Config.Labels)
	if attrs == nil {
		attrs = map[string]string{}
	}
	attrs["name"] = reference
	e.mu.Lock()
	defer e.mu.Unlock()
	e.recordEvent("image", action, r.ID, attrs)
}

func matchesImage(reference, query string) bool {
	short := func(s string) string {
		return strings.TrimPrefix(strings.TrimPrefix(s, "index.docker.io/"), "library/")
	}
	image := short(reference)
	base, _, _ := strings.Cut(image, "@")
	if i := strings.LastIndex(base, ":"); i > strings.LastIndex(base, "/") {
		base = base[:i]
	}
	return short(query) == image || short(query) == base
}

func eventTime(value string) (time.Time, error) {
	if value == "" {
		return time.Time{}, nil
	}
	if stamp, err := time.Parse(time.RFC3339Nano, value); err == nil {
		return stamp, nil
	}
	seconds, fraction, _ := strings.Cut(value, ".")
	sec, err := strconv.ParseInt(seconds, 10, 64)
	if err != nil || len(fraction) > 9 || strings.Trim(fraction, "0123456789") != "" {
		return time.Time{}, fmt.Errorf("invalid event timestamp %q", value)
	}
	ns, _ := strconv.ParseInt(fraction+strings.Repeat("0", 9-len(fraction)), 10, 64)
	return time.Unix(sec, ns), nil
}

func (ev engineEvent) matches(filters map[string][]string) bool {
	for key, values := range filters {
		found := false
		for _, v := range values {
			switch key {
			case "type":
				found = ev.Type == v
			case "scope":
				found = ev.Scope == v
			case "event":
				action, _, _ := strings.Cut(ev.Action, ": ")
				found = ev.Action == v || action == v
			case "container", "volume", "network":
				found = ev.Type == key && (strings.HasPrefix(ev.Actor.ID, v) || strings.HasPrefix(ev.Actor.Attributes["name"], v))
			case "image":
				switch ev.Type {
				case "image":
					found = ev.ID == v || matchesImage(ev.Actor.Attributes["name"], v)
				case "container":
					found = matchesImage(ev.From, v)
				}
			case "label":
				k, want, eq := strings.Cut(v, "=")
				actual, exists := ev.Actor.Attributes[k]
				if !exists || eq && actual != want {
					return false
				}
				found = true
				continue
			}
			if found {
				break
			}
		}
		if !found {
			return false
		}
	}
	return true
}

func (e *engine) streamEvents(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	filters, err := parseFilters(q.Get("filters"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	since, err := eventTime(q.Get("since"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	until, err := eventTime(q.Get("until"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	j := &e.events
	e.mu.Lock()
	cursor := j.count
	if !since.IsZero() || !until.IsZero() {
		cursor -= min(cursor, uint64(len(j.history)))
	}
	e.mu.Unlock()
	w.Header().Set("Content-Type", "application/json")
	flush := http.NewResponseController(w)
	if flush.Flush() != nil {
		return
	}
	enc := json.NewEncoder(w)
	var expiry <-chan time.Time
	if !until.IsZero() {
		t := time.NewTimer(time.Until(until))
		defer t.Stop()
		expiry = t.C
	}
	for {
		e.mu.Lock()
		// End a lagging stream if its cursor has fallen outside retained history.
		if j.count-cursor > uint64(len(j.history)) {
			e.mu.Unlock()
			return
		}
		expired := !until.IsZero() && !time.Now().Before(until)
		batch := make([]engineEvent, 0, j.count-cursor)
		for ; cursor < j.count; cursor++ {
			batch = append(batch, j.history[cursor%uint64(len(j.history))])
		}
		if j.changed == nil {
			j.changed = make(chan struct{})
		}
		changed := j.changed
		e.mu.Unlock()
		for _, ev := range batch {
			ts := time.Unix(0, ev.TimeNano)
			if !until.IsZero() && ts.After(until) {
				return
			}
			if !ts.Before(since) && ev.matches(filters) {
				if enc.Encode(ev) != nil || flush.Flush() != nil {
					return
				}
			}
		}
		if expired {
			return
		}
		select {
		case <-r.Context().Done():
			return
		case <-expiry:
		case <-changed:
		}
	}
}
