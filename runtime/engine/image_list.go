package main

import (
	"fmt"
	"net/http"
	"path"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/google/go-containerregistry/pkg/name"
)

type imageSummary struct {
	createdAt                             time.Time
	ID                                    string `json:"Id"`
	RepoTags, RepoDigests                 []string
	Created, Size, SharedSize, Containers int64
	Labels                                map[string]string
}

func familiarImageName(ref string) string {
	for _, registry := range []string{"index.docker.io/", "docker.io/"} {
		if s, ok := strings.CutPrefix(ref, registry); ok {
			return strings.TrimPrefix(s, "library/")
		}
	}
	return ref
}

func localImageSummaries(dir, id string) (map[string]*imageSummary, error) {
	records, err := readImageRecords(dir, true)
	if err != nil {
		return nil, err
	}
	// These two names are available even with an empty image store.
	for _, alias := range []string{"alpine:3.22.8", "alpine:latest"} {
		record, err := readImage(dir, alias)
		if err != nil {
			return nil, err
		}
		record.Reference = alias
		records = append(records, record)
	}
	results := map[string]*imageSummary{}
	for _, record := range records {
		if id != "" && record.ID != id {
			continue
		}
		s := results[record.ID]
		if s == nil {
			s = &imageSummary{ID: record.ID, Size: record.Size, SharedSize: -1, Labels: record.Config.Labels, RepoTags: []string{}, RepoDigests: []string{}}
			results[record.ID] = s
			if id == "" && record.Manifest != "" {
				img, err := cachedOCIImage(dir, record)
				if err != nil {
					return nil, err
				}
				cfg, err := img.ConfigFile()
				if err != nil {
					return nil, err
				}
				if !cfg.Created.IsZero() {
					s.createdAt = cfg.Created.Time
					s.Created = cfg.Created.Unix()
				}
			}
		}
		if record.Reference == "" {
			continue
		}
		ref, err := name.ParseReference(record.Reference)
		if err != nil {
			return nil, err
		}
		label := familiarImageName(ref.Name())
		if label == "alpine:3.22.8" && record.ID != bundledAlpineID {
			continue
		}
		if _, ok := ref.(name.Digest); ok {
			s.RepoDigests = append(s.RepoDigests, label)
		} else {
			s.RepoTags = append(s.RepoTags, label)
		}
	}
	for _, s := range results {
		sort.Strings(s.RepoTags)
		s.RepoTags = slices.Compact(s.RepoTags)
		sort.Strings(s.RepoDigests)
		s.RepoDigests = slices.Compact(s.RepoDigests)
	}
	return results, nil
}

func imageReferenceMatch(ref string, patterns []string) bool {
	repo, _, _ := strings.Cut(ref, "@")
	if idx := strings.LastIndexByte(repo, ':'); idx > strings.LastIndexByte(repo, '/') {
		repo = repo[:idx]
	}
	for _, pattern := range patterns {
		pattern = familiarImageName(pattern)
		for _, value := range []string{ref, repo} {
			if ok, _ := path.Match(pattern, value); ok {
				return true
			}
		}
	}
	return false
}

func imageListPivot(images map[string]*imageSummary, value string) (*imageSummary, error) {
	if image := images[value]; image != nil {
		return image, nil
	}
	if ref, err := name.ParseReference(value); err == nil {
		tag := familiarImageName(ref.Name())
		for _, image := range images {
			if slices.Contains(image.RepoTags, tag) || slices.Contains(image.RepoDigests, tag) {
				return image, nil
			}
		}
	}
	prefix := strings.TrimPrefix(value, "sha256:")
	var found *imageSummary
	if prefix != "" {
		for id, image := range images {
			if strings.HasPrefix(strings.TrimPrefix(id, "sha256:"), prefix) {
				if found != nil {
					return nil, fmt.Errorf("ambiguous image ID %q", value)
				}
				found = image
			}
		}
	}
	if found == nil {
		return nil, fmt.Errorf("no such image: %s", value)
	}
	return found, nil
}

func (e *engine) listImages(w http.ResponseWriter, r *http.Request) {
	filters, err := parseFilters(r.URL.Query().Get("filters"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	var dangling *bool
	for key, vals := range filters {
		switch key {
		case "label", "reference", "before", "since":
		case "dangling":
			if len(vals) != 1 {
				problem(w, 400, "expected one dangling filter")
				return
			}
			b, err := strconv.ParseBool(vals[0])
			if err != nil {
				problem(w, 400, err)
				return
			}
			dangling = &b
		default:
			problem(w, 400, fmt.Sprintf("unsupported image list filter %q", key))
			return
		}
	}
	images, err := localImageSummaries(filepath.Join(e.root, "images"), "")
	if err != nil {
		problem(w, 500, err)
		return
	}
	var before, since time.Time
	for _, key := range []string{"before", "since"} {
		for _, value := range filters[key] {
			image, err := imageListPivot(images, value)
			if err != nil {
				problem(w, 404, err)
				return
			}
			t := image.createdAt
			if !t.IsZero() && key == "before" && (before.IsZero() || t.Before(before)) {
				before = t
			}
			if key == "since" && t.After(since) {
				since = t
			}
		}
	}
	e.mu.Lock()
	for _, c := range e.containers {
		if s := images[c.ImageID]; s != nil {
			s.Containers++
		}
	}
	e.mu.Unlock()
	result := []*imageSummary{}
	for _, s := range images {
		if !before.IsZero() && (s.createdAt.IsZero() || !s.createdAt.Before(before)) ||
			!since.IsZero() && !s.createdAt.After(since) {
			continue
		}
		isDangling := len(s.RepoTags) == 0 && len(s.RepoDigests) == 0
		if dangling != nil && *dangling != isDangling || !matchesLabels(s.Labels, filters["label"]) {
			continue
		}
		if patterns := filters["reference"]; len(patterns) > 0 {
			s.RepoTags = slices.DeleteFunc(s.RepoTags, func(tag string) bool { return !imageReferenceMatch(tag, patterns) })
			s.RepoDigests = slices.DeleteFunc(s.RepoDigests, func(ref string) bool { return !imageReferenceMatch(ref, patterns) })
			if len(s.RepoTags)+len(s.RepoDigests) == 0 {
				continue
			}
		}
		result = append(result, s)
	}
	sort.Slice(result, func(i, j int) bool {
		if result[i].Created == result[j].Created {
			return result[i].ID < result[j].ID
		}
		return result[i].Created > result[j].Created
	})
	reply(w, 200, result)
}
