package main

import (
	"net/http"
	"path/filepath"
	"strconv"
	"strings"
)

func (e *engine) pruneImages(w http.ResponseWriter, r *http.Request) {
	query, err := pruneQuery(r)
	if err != nil {
		problem(w, 400, err)
		return
	}
	onlyDangling := true
	if values, ok := query["dangling"]; ok {
		if len(values) != 1 {
			problem(w, 400, "expected one dangling filter")
			return
		}
		onlyDangling, err = strconv.ParseBool(values[0])
		if err != nil {
			problem(w, 400, "invalid dangling filter")
			return
		}
		delete(query, "dangling")
	}
	filters, err := parsePruneFilters(query)
	if err != nil {
		problem(w, 400, err)
		return
	}
	dir := filepath.Join(e.root, "images")
	images, err := localImageSummaries(dir, "")
	if err != nil {
		problem(w, 500, err)
		return
	}
	e.mu.Lock()
	for _, c := range e.containers {
		delete(images, c.ImageID)
	}
	e.mu.Unlock()
	delete(images, bundledAlpineID)
	deleted := []object{}
	var reclaimed int64
	for id, img := range images {
		if r.Context().Err() != nil {
			return
		}
		refs := append(img.RepoTags, img.RepoDigests...)
		if onlyDangling && len(refs) > 0 || filters.hasUntil && img.createdAt.IsZero() || !filters.matches(img.createdAt, img.Labels) {
			continue
		}
		if len(refs) == 0 {
			refs = []string{id}
		}
		disk := allocatedBytes(filepath.Join(dir, strings.TrimPrefix(id, "sha256:")+".tar.gz.disk"))
		for _, ref := range refs {
			result, status, err := e.deleteImageReference(ref, id)
			if err != nil {
				problem(w, status, err)
				return
			}
			deleted = append(deleted, result...)
		}
		if disk != nil {
			reclaimed += *disk
		}
	}
	reply(w, 200, object{"ImagesDeleted": deleted, "SpaceReclaimed": reclaimed})
}
