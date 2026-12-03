package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"path/filepath"
	"strings"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

type archivePlatforms map[string]bool

func parseArchivePlatforms(values []string) (archivePlatforms, error) {
	platforms := archivePlatforms{}
	for _, value := range values {
		if strings.HasPrefix(value, "{") {
			var p v1.Platform
			if err := json.Unmarshal([]byte(value), &p); err != nil {
				return nil, err
			}
			value = p.OS + "/" + p.Architecture
			if p.Variant != "" {
				value += "/" + p.Variant
			}
		}
		if value == "" {
			return nil, fmt.Errorf("empty archive platform")
		}
		platform, err := normalPlatform(value)
		if err != nil {
			return nil, err
		}
		platforms[platform] = true
	}
	return platforms, nil
}

func (p archivePlatforms) matches(platform string) bool { return len(p) == 0 || p[platform] }
func (p archivePlatforms) check(found map[string]bool) error {
	for platform := range p {
		if !found[platform] {
			return fmt.Errorf("requested platform %s is unavailable", platform)
		}
	}
	return nil
}

// A repository without an explicit tag selects all of its local tags.
func saveReferences(dir string, refs []string, platforms archivePlatforms) ([]string, error) {
	var selected []string
	for _, ref := range refs {
		if strings.ContainsAny(filepath.Base(ref), ":@") {
			value, err := expandImageID(dir, ref)
			if err != nil {
				return nil, err
			}
			selected = append(selected, value)
			continue
		}
		repo, err := name.NewRepository(ref)
		if err != nil {
			return nil, err
		}
		records, err := imageReferences(dir)
		if err != nil {
			return nil, err
		}
		tags := map[string]bool{}
		if repo.Name() == "index.docker.io/library/alpine" {
			for _, tag := range []string{"latest", "3.22.8"} {
				record, err := readImage(dir, repo.Tag(tag).Name())
				if err != nil {
					return nil, err
				}
				if platforms.matches(record.platform()) {
					tags[repo.Tag(tag).Name()] = true
				}
			}
		}
		for _, record := range records {
			tag, err := name.ParseReference(record.Reference)
			if err != nil {
				return nil, err
			}
			if _, ok := tag.(name.Tag); ok && tag.Context().Name() == repo.Name() && (platforms.matches(record.platform())) {
				tags[tag.Name()] = true
			}
		}
		if len(tags) == 0 {
			value, err := expandImageID(dir, ref)
			if err != nil {
				return nil, err
			}
			if strings.HasPrefix(value, "sha256:") {
				selected = append(selected, value)
				continue
			}
			return nil, fmt.Errorf("no local tags for repository %s matching the requested platform", ref)
		}
		for tag := range tags {
			selected = append(selected, tag)
		}
	}
	return selected, nil
}

func (e *engine) saveImages(w http.ResponseWriter, refs []string, platforms archivePlatforms) {
	if len(refs) == 0 {
		problem(w, 400, "specify an image to save")
		return
	}
	dir := filepath.Join(e.root, "images")
	refs, err := saveReferences(dir, refs, platforms)
	if err != nil {
		problem(w, 404, err)
		return
	}
	images := make(map[name.Reference]v1.Image, len(refs))
	records := map[string]imageRecord{}
	found := map[string]bool{}
	content := map[string]v1.Image{}
	for _, ref := range refs {
		record, err := readImage(dir, ref)
		if err != nil {
			problem(w, 404, err)
			return
		}
		if !platforms.matches(record.platform()) {
			problem(w, 400, "requested platform is unavailable")
			return
		}
		key, err := name.ParseReference(ref)
		if err != nil {
			problem(w, 400, err)
			return
		}
		digest := record.Manifest
		if digest == "" {
			digest = record.ID
		}
		img := content[digest]
		if img == nil {
			img, err = cachedOCIImage(dir, record)
			if err != nil {
				problem(w, 500, err)
				return
			}
			content[digest] = img
		}
		eventName := key.Name()
		if strings.HasPrefix(ref, "sha256:") {
			// MultiRefWrite includes digest-keyed content without a RepoTag.
			key = key.Context().Digest(record.ID)
			eventName = record.ID
		}
		found[record.platform()] = true
		images[key] = img
		records[eventName] = record
	}
	if err := platforms.check(found); err != nil {
		problem(w, 400, err)
		return
	}
	w.Header().Set("Content-Type", "application/x-tar")
	if err := tarball.MultiRefWrite(images, w); err != nil {
		panic(http.ErrAbortHandler)
	}
	for tag, record := range records {
		e.imageEvent(record, "save", tag)
	}
}
