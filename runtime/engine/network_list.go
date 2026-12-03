package main

import (
	"net/http"
	"regexp"
	"slices"
	"sort"
)

func compileListPatterns(values []string) ([]*regexp.Regexp, error) {
	var patterns []*regexp.Regexp
	for _, value := range values {
		pattern, err := regexp.Compile(value)
		if err != nil {
			return nil, err
		}
		patterns = append(patterns, pattern)
	}
	return patterns, nil
}

func matchesListPattern(patterns []*regexp.Regexp, value string) bool {
	return len(patterns) == 0 || slices.ContainsFunc(patterns, func(p *regexp.Regexp) bool { return p.MatchString(value) })
}

// The resource handler holds e.mu while network membership is inspected.
func (e *engine) listNetworks(w http.ResponseWriter, r *http.Request) {
	filters, err := parseFilters(r.URL.Query().Get("filters"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	patterns := map[string][]*regexp.Regexp{}
	for key, values := range filters {
		switch key {
		case "name", "id":
			patterns[key], err = compileListPatterns(values)
			if err != nil {
				problem(w, 400, err)
				return
			}
		case "type":
			for _, value := range values {
				if value != "builtin" && value != "custom" {
					problem(w, 400, "invalid network type "+value)
					return
				}
			}
		case "dangling":
			if len(values) != 1 || !slices.Contains([]string{"0", "1", "false", "true"}, values[0]) {
				problem(w, 400, "dangling requires one boolean value")
				return
			}
		case "label", "scope", "driver":
		default:
			problem(w, 400, "unknown network filter "+key)
			return
		}
	}
	active := map[string]bool{}
	if len(filters["dangling"]) > 0 {
		for _, c := range e.containers {
			if c.Status == "running" {
				for _, ep := range c.endpoints() {
					active[ep.NetworkID] = true
				}
			}
		}
	}
	list := []*projectNetwork{}
	for _, n := range e.networks {
		kind := "custom"
		if n.Name == "bridge" {
			kind = "builtin"
		}
		if values := filters["dangling"]; len(values) != 0 {
			want := values[0] == "1" || values[0] == "true"
			if want != (kind == "custom" && !active[n.ID]) {
				continue
			}
		}
		if len(filters["type"]) > 0 && !slices.Contains(filters["type"], kind) ||
			len(filters["scope"]) > 0 && !slices.Contains(filters["scope"], n.Scope) ||
			len(filters["driver"]) > 0 && !slices.Contains(filters["driver"], n.Driver) {
			continue
		}
		if matchesListPattern(patterns["name"], n.Name) && matchesListPattern(patterns["id"], n.ID) && matchesLabels(n.Labels, filters["label"]) {
			list = append(list, n)
		}
	}
	sort.Slice(list, func(i, j int) bool { return list[i].Name < list[j].Name })
	reply(w, 200, list)
}
