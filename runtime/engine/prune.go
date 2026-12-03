package main

import (
	"fmt"
	"net/http"
	"net/url"
	"sort"
	"strconv"
	"strings"
	"time"
)

type pruneFilters struct {
	labels, excluded []string
	until            time.Time
	hasUntil         bool
}

func (f pruneFilters) matches(created time.Time, labels map[string]string) bool {
	return (!f.hasUntil || !created.After(f.until)) && matchesLabels(labels, f.labels) && (len(f.excluded) == 0 || !matchesLabels(labels, f.excluded))
}
func pruneTime(value string, now time.Time) (time.Time, error) {
	if duration, err := time.ParseDuration(value); err == nil && value != "0" {
		if duration < 0 {
			return time.Time{}, fmt.Errorf("until duration must be nonnegative")
		}
		return now.Add(-duration), nil
	}
	sec, frac, decimal := strings.Cut(value, ".")
	if seconds, err := strconv.ParseInt(sec, 10, 64); err == nil {
		if decimal && (frac == "" || len(frac) > 9 || strings.Trim(frac, "0123456789") != "") {
			return time.Time{}, fmt.Errorf("invalid Unix timestamp")
		}
		ns, _ := strconv.ParseInt(frac+strings.Repeat("0", 9-len(frac)), 10, 64)
		if strings.HasPrefix(sec, "-") {
			ns = -ns
		}
		return time.Unix(seconds, ns), nil
	}
	for _, layout := range []string{time.RFC3339Nano, "2006-01-02T15:04:05", "2006-01-02T15:04", "2006-01-02"} {
		if t, err := time.ParseInLocation(layout, value, now.Location()); err == nil {
			return t, nil
		}
	}
	return time.Time{}, fmt.Errorf("invalid until filter %q", value)
}

func matchesLabels(labels map[string]string, filters []string) bool {
	for _, filter := range filters {
		key, value, exact := strings.Cut(filter, "=")
		actual, ok := labels[key]
		if !ok || exact && actual != value {
			return false
		}
	}
	return true
}

func pruneQuery(r *http.Request) (map[string][]string, error) {
	q, err := url.ParseQuery(r.URL.RawQuery)
	if err != nil || len(q["filters"]) > 1 || len(q) > 0 && (len(q) != 1 || q.Get("filters") == "") {
		return nil, fmt.Errorf("invalid prune query")
	}
	return parseFilters(q.Get("filters"))
}
func readPruneFilters(r *http.Request) (pruneFilters, error) {
	filters, err := pruneQuery(r)
	if err != nil {
		return pruneFilters{}, err
	}
	return parsePruneFilters(filters)
}

func parsePruneFilters(filters map[string][]string) (pruneFilters, error) {
	var err error
	var until time.Time
	for key, values := range filters {
		if len(values) == 0 {
			return pruneFilters{}, fmt.Errorf("empty prune filter")
		}
		switch key {
		case "until":
			if len(values) != 1 {
				return pruneFilters{}, fmt.Errorf("specify one until filter")
			}
			until, err = pruneTime(values[0], time.Now())
			if err != nil {
				return pruneFilters{}, err
			}
		case "label", "label!":
			for _, v := range values {
				k, _, _ := strings.Cut(v, "=")
				if k == "" {
					return pruneFilters{}, fmt.Errorf("label key is required")
				}
			}
		default:
			return pruneFilters{}, fmt.Errorf("unsupported prune filter %q", key)
		}
	}
	return pruneFilters{labels: filters["label"], excluded: filters["label!"], until: until, hasUntil: len(filters["until"]) != 0}, nil
}

func (e *engine) pruneContainers(w http.ResponseWriter, r *http.Request) {
	filters, err := readPruneFilters(r)
	if err != nil {
		problem(w, 400, err)
		return
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	deleted := []string{}
	var reclaimed int64
	for _, c := range e.containers {
		if r.Context().Err() != nil {
			return
		}
		// A stopped machine or local cluster still owns its persistent guest disk.
		if c.Spec.Labels[machineLabel] != "" && c.Spec.Labels["io.codeyard.runtime"] == "dedicated" ||
			c.Spec.Labels[clusterLabel] == "1" && c.Spec.Image == clusterImage {
			continue
		}
		if (c.Status != "created" && c.Status != "exited") || c.retry != nil || c.restarting || c.snapshotting || c.archiveDone != nil || !filters.matches(c.Created, c.Spec.Labels) {
			continue
		}
		size := e.containerDiskBytes(c.ID, e.guestRoot(c))
		if err := e.remove(c, false); err != nil {
			problem(w, 500, err)
			return
		}
		if size != nil {
			reclaimed += *size
		}
		deleted = append(deleted, c.ID)
	}
	sort.Strings(deleted)
	reply(w, 200, object{"ContainersDeleted": deleted, "SpaceReclaimed": reclaimed})
}
