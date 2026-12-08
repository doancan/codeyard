package main

import (
	"net/http"

	"os"
	"path/filepath"
	"sort"
)

func (e *engine) networkInUse(n *projectNetwork) bool {
	for _, c := range e.containers {
		for _, ep := range c.endpoints() {
			if ep.NetworkID == n.ID {
				return true
			}
		}
	}
	return false
}

func (e *engine) removeNetwork(n *projectNetwork) error {
	if err := os.RemoveAll(filepath.Join(e.root, "networks", n.ID)); err != nil {
		return err
	}
	if t := e.shared.trunk; t != nil {
		t.detach(n)
	}
	for _, m := range e.groups {
		if m.trunk != nil {
			m.trunk.detach(n)
		}
	}
	delete(e.networks, n.ID)
	e.networkEvent(n, "destroy", "")
	return nil
}

func (e *engine) pruneNetworks(w http.ResponseWriter, r *http.Request) {
	filters, err := readPruneFilters(r)
	if err != nil {
		problem(w, 400, err)
		return
	}
	deleted := []string{}
	for _, n := range e.networks {
		if n.Name == "bridge" || e.networkInUse(n) || !filters.matches(n.Created, n.Labels) {
			continue
		}
		if err := e.removeNetwork(n); err != nil {
			problem(w, 500, err)
			return
		}
		deleted = append(deleted, n.Name)
	}
	sort.Strings(deleted)
	reply(w, 200, object{"NetworksDeleted": deleted})
}
