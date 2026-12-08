package main

import (
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
)

func (e *engine) diskUsage(w http.ResponseWriter, r *http.Request) {
	types := r.URL.Query()["type"]
	for _, kind := range types {
		switch kind {
		case "image", "container", "volume", "build-cache":
		default:
			problem(w, 400, fmt.Errorf("unknown disk usage type %q", kind))
			return
		}
	}
	requested := func(kind string) bool { return len(types) == 0 || slices.Contains(types, kind) }
	result := object{}
	var images map[string]*imageSummary
	if requested("image") {
		dir := filepath.Join(e.root, "images")
		var err error
		images, err = localImageSummaries(dir, "")
		if err != nil {
			problem(w, 500, err)
			return
		}
		rows := make([]*imageSummary, 0, len(images))
		var total int64
		for id, img := range images {
			img.Size = 0
			if size := allocatedBytes(filepath.Join(dir, strings.TrimPrefix(id, "sha256:")+".tar.gz.disk")); size != nil {
				img.Size = *size
			}
			img.SharedSize = 0
			rows = append(rows, img)
			total += img.Size
		}
		result["LayersSize"], result["Images"] = total, rows
	}
	volumeUsers := map[string]int{}
	rows := []object{}
	e.mu.Lock()
	for _, c := range e.containers {
		if image := images[c.ImageID]; image != nil {
			image.Containers++
		}
		if requested("volume") {
			seen := map[string]bool{}
			for _, m := range c.mounts() {
				if m.Type == "volume" && !seen[m.Source] {
					seen[m.Source] = true
					volumeUsers[m.Source]++
				}
			}
		}
		if requested("container") {
			row := e.containerSummary(c)
			var writable int64
			if size := e.containerDiskBytes(c.ID, e.guestRoot(c)); size != nil {
				writable = *size
			}
			row["SizeRw"] = writable
			rows = append(rows, row)
		}
	}
	e.mu.Unlock()
	if requested("container") {
		result["Containers"] = rows
	}
	if requested("volume") {
		volumes, err := e.localVolumes()
		if err != nil {
			problem(w, 500, err)
			return
		}
		type volumeUsage struct {
			volume
			UsageData object
		}
		rows := make([]volumeUsage, 0, len(volumes))
		for _, v := range volumes {
			var bytes int64
			if size := allocatedBytes(filepath.Join(e.root, "volumes", v.Name, "ext4.disk")); size != nil {
				bytes = *size
			}
			rows = append(rows, volumeUsage{v, object{"Size": bytes, "RefCount": volumeUsers[v.Name]}})
		}
		result["Volumes"] = rows
	}
	if requested("build-cache") {
		cache := []object{}
		disk := filepath.Join(e.root, "builder", "root-volume", "ext4.disk")
		if size := allocatedBytes(disk); size != nil {
			busy, err := e.builderDiskInUse(filepath.Dir(disk))
			if err != nil {
				problem(w, 500, err)
				return
			}
			row := object{"ID": "codeyard-buildkit", "Description": "Codeyard BuildKit disk", "Type": "regular", "Size": *size, "InUse": busy}
			if info, err := os.Stat(disk); err == nil {
				row["LastUsedAt"] = info.ModTime()
			}
			cache = append(cache, row)
		}
		result["BuildCache"] = cache
	}
	reply(w, 200, result)
}

// BuildKit can hold the disk from another process between Engine builds.
func (e *engine) builderDiskInUse(dir string) (bool, error) {
	if !e.buildMu.TryLock() {
		return true, nil
	}
	defer e.buildMu.Unlock()
	lock, err := os.OpenFile(filepath.Join(dir, ".lock"), os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if os.IsNotExist(err) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	defer lock.Close()
	err = syscall.Flock(int(lock.Fd()), syscall.LOCK_SH|syscall.LOCK_NB)
	if err == syscall.EWOULDBLOCK {
		return true, nil
	}
	return false, err
}
