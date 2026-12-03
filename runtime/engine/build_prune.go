package main

import (
	"errors"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"syscall"
)

func (e *engine) pruneBuildDisk(w http.ResponseWriter, r *http.Request, explicit bool) {
	var reclaimed int64
	deleted := []string{}
	finish := func() {
		if explicit {
			w.WriteHeader(204)
		} else {
			reply(w, 200, object{"CachesDeleted": deleted, "SpaceReclaimed": reclaimed})
		}
	}
	if !explicit {
		q, err := url.ParseQuery(r.URL.RawQuery)
		if err != nil {
			problem(w, 400, err)
			return
		}
		all := false
		if q.Has("all") {
			all, err = strconv.ParseBool(q.Get("all"))
			if err != nil {
				problem(w, 400, err)
				return
			}
		}
		// The engine exposes one reusable cache disk. Default prune only
		// selects dangling cache, and cannot discard that whole disk.
		if !all {
			finish()
			return
		}
		for key := range q {
			switch key {
			case "all":
			case "filters":
				f, err := parseFilters(q.Get(key))
				if err != nil {
					problem(w, 400, err)
					return
				}
				if len(f) > 0 {
					finish()
					return
				}
			case "keep-storage", "reserved-space", "max-used-space", "min-free-space":
				if q.Get(key) != "0" {
					finish()
					return
				}
			default:
				problem(w, 400, "unknown build prune option: "+key)
				return
			}
		}
	}
	if !e.buildMu.TryLock() {
		if explicit {
			problem(w, 409, "a build is using the cache")
		} else {
			finish()
		}
		return
	}
	defer e.buildMu.Unlock()
	lock, err := os.OpenFile(filepath.Join(e.root, "builder", "root-volume", ".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if os.IsNotExist(err) {
		finish()
		return
	}
	if err != nil {
		problem(w, 500, err)
		return
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		if errors.Is(err, syscall.EWOULDBLOCK) {
			if explicit {
				problem(w, 409, "builder disk is attached")
			} else {
				finish()
			}
		} else {
			problem(w, 500, err)
		}
		return
	}
	disk := filepath.Join(e.root, "builder", "root-volume", "ext4.disk")
	size := allocatedBytes(disk)
	if err := os.Remove(disk); err == nil {
		if size != nil {
			reclaimed = *size
		}
		deleted = append(deleted, "codeyard-buildkit")
	} else if !os.IsNotExist(err) {
		problem(w, 500, err)
		return
	}
	finish()
}
