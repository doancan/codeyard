package main

import (
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"

	"github.com/google/go-containerregistry/pkg/name"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

func (e *engine) loadArchive(w http.ResponseWriter, r *http.Request) {
	dir := filepath.Join(e.root, "images")
	if err := os.MkdirAll(dir, 0700); err != nil {
		problem(w, 500, err)
		return
	}
	f, err := os.CreateTemp(dir, ".load-")
	if err != nil {
		problem(w, 500, err)
		return
	}
	defer os.Remove(f.Name())
	_, err = io.Copy(f, r.Body)
	closeErr := f.Close()
	if err == nil {
		err = closeErr
	}
	if err != nil {
		problem(w, 400, err)
		return
	}
	manifest, err := tarball.LoadManifest(func() (io.ReadCloser, error) { return os.Open(f.Name()) })
	if err != nil {
		problem(w, 400, err)
		return
	}
	var names []string
	for _, item := range manifest {
		for i, tag := range item.RepoTags {
			ref, err := name.NewTag(tag)
			if err != nil {
				problem(w, 400, err)
				return
			}
			if i == 0 {
				img, err := tarball.ImageFromPath(f.Name(), &ref)
				if err == nil {
					_, err = storeImage(dir, ref, img)
				}
				if err != nil {
					problem(w, 500, err)
					return
				}
			} else if err := tagImage(dir, item.RepoTags[0], ref); err != nil {
				problem(w, 500, err)
				return
			}
			names = append(names, ref.Name())
		}
	}
	if len(names) == 0 {
		problem(w, 400, "image archive contains no tagged images")
		return
	}
	w.Header().Set("Content-Type", "application/json")
	for _, n := range names {
		json.NewEncoder(w).Encode(object{"stream": "Loaded image: " + n + "\n"})
	}
}
