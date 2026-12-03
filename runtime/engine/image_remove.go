package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"
)

// The image resolver also runs in a separate CLI process. Readers and publishers
// may overlap. Removal needs exclusive access until it has checked every alias.
func lockImages(root string, exclusive bool) (*os.File, error) {
	flags := syscall.LOCK_SH
	if exclusive {
		flags = syscall.LOCK_EX | syscall.LOCK_NB
	}
	return lockImageFile(root, flags)
}

func lockImagesForBuild(ctx context.Context, root string) (*os.File, error) {
	for {
		lock, err := lockImageFile(root, syscall.LOCK_SH|syscall.LOCK_NB)
		if !errors.Is(err, syscall.EWOULDBLOCK) {
			return lock, err
		}
		select {
		case <-ctx.Done():
			return nil, context.Cause(ctx)
		case <-time.After(25 * time.Millisecond):
		}
	}
}

func lockImageFile(root string, flags int) (*os.File, error) {
	if err := os.MkdirAll(root, 0700); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(filepath.Join(root, "image-store.lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return nil, err
	}
	if err = syscall.Flock(int(f.Fd()), flags); err != nil {
		f.Close()
		return nil, err
	}
	return f, nil
}

func sha256File(id string) (string, error) {
	hash, ok := strings.CutPrefix(id, "sha256:")
	if !ok || len(hash) != 64 {
		return "", fmt.Errorf("invalid stored digest")
	}
	_, err := hex.DecodeString(hash)
	return hash, err
}

func (e *engine) removeImage(w http.ResponseWriter, reference, expected string) {
	result, status, err := e.deleteImageReference(reference, expected)
	if err != nil {
		problem(w, status, err)
		return
	}
	reply(w, 200, result)
}

// Both callers hold the exclusive image-store lock through the reference checks.
func (e *engine) deleteImageReference(reference, expected string) ([]object, int, error) {
	dir := filepath.Join(e.root, "images")
	reference, err := expandImageID(dir, reference)
	if err != nil {
		if errors.Is(err, errAmbiguousImage) {
			return nil, 409, err
		}
		return nil, 500, err
	}
	key, err := imageRef(reference)
	if err != nil {
		return nil, 400, err
	}
	if key == "index.docker.io/library/alpine:3.22.8" || reference == bundledAlpineID {
		return nil, 409, errors.New("remove an explicit, non-bundled image reference")
	}
	file := filepath.Join(dir, digestName(key)+".json")
	byID := strings.HasPrefix(reference, "sha256:")
	if byID {
		hash, err := sha256File(reference)
		if err != nil {
			return nil, 400, err
		}
		file = filepath.Join(dir, hash+".config.json")
	}
	data, err := os.ReadFile(file)
	if errors.Is(err, os.ErrNotExist) {
		return nil, 404, errors.New("image reference not found")
	}
	var selected imageRecord
	if err != nil {
		return nil, 500, err
	}
	if err = json.Unmarshal(data, &selected); err != nil {
		return nil, 500, err
	}
	if byID && reference != selected.ID || expected != "" && expected != selected.ID {
		return nil, 409, errors.New("image reference changed")
	}
	e.mu.Lock()
	for _, c := range e.containers {
		if c.ImageID == selected.ID {
			e.mu.Unlock()
			return nil, 409, errors.New("image is used by container " + c.Name)
		}
	}
	e.mu.Unlock()
	files, err := os.ReadDir(dir)
	if err != nil {
		return nil, 500, err
	}
	keepContent := selected.ID == bundledAlpineID
	keepManifest := false
	for _, f := range files {
		if f.Name() == filepath.Base(file) || !strings.HasSuffix(f.Name(), ".json") {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, f.Name()))
		if err != nil {
			return nil, 500, err
		}
		var other imageRecord
		if err = json.Unmarshal(data, &other); err != nil {
			return nil, 500, err
		}
		config := strings.HasSuffix(f.Name(), ".config.json")
		keepContent = keepContent || (!config && other.ID == selected.ID)
		keepManifest = keepManifest || (other.Manifest == selected.Manifest && (!config || other.ID != selected.ID))
	}
	if byID && keepContent {
		return nil, 409, errors.New("remove the image tags before deleting by ID")
	}
	hash, err := sha256File(selected.ID)
	if err != nil {
		return nil, 500, err
	}
	var manifest string
	if selected.Manifest != "" {
		manifest, err = sha256File(selected.Manifest)
		if err != nil {
			return nil, 500, err
		}
	}
	result := []object{}
	if !byID {
		result = append(result, object{"Untagged": key})
	}
	if !keepContent {
		for _, suffix := range []string{".tar.gz.disk", ".config.json"} {
			target := filepath.Join(dir, hash+suffix)
			if target == file {
				continue
			}
			if err = os.Remove(target); err != nil && !errors.Is(err, os.ErrNotExist) {
				return nil, 500, err
			}
		}
		result = append(result, object{"Deleted": selected.ID})
	}
	if !keepManifest && !keepContent && manifest != "" {
		if err = os.RemoveAll(filepath.Join(dir, manifest+".oci")); err != nil {
			return nil, 500, err
		}
	}
	if err = os.Remove(file); err != nil {
		return nil, 500, err
	}
	if !byID {
		e.imageEvent(selected, "untag", key)
	}
	if !keepContent {
		e.imageEvent(selected, "delete", key)
	}
	return result, 200, nil
}
