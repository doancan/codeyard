package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"time"
)

type buildRecord struct {
	ID, Builder, Dockerfile, Platform, State string
	Tags                                     []string
	Started, Finished                        time.Time
	DurationMs                               int64
	ImageID, Error                           string `json:",omitempty"`
}

func newBuildRecord(builder, dockerfile, platform string) buildRecord {
	if platform == "" {
		platform = "linux/" + defaultImageArch()
	}
	return buildRecord{ID: makeID(), Builder: builder, Dockerfile: dockerfile, Platform: platform, Started: time.Now().UTC()}
}

func readBuildHistory(root string) ([]buildRecord, error) {
	data, err := os.ReadFile(filepath.Join(root, "build-history.json"))
	if errors.Is(err, os.ErrNotExist) {
		return []buildRecord{}, nil
	}
	if err != nil {
		return nil, err
	}
	var entries []buildRecord
	err = json.Unmarshal(data, &entries)
	return entries, err
}

func (b *buildRecord) finish(root string, failure error) {
	b.Finished = time.Now().UTC()
	b.DurationMs = b.Finished.Sub(b.Started).Milliseconds()
	switch {
	case b.ImageID != "":
		b.State = "succeeded"
	case errors.Is(failure, context.Canceled) || errors.Is(failure, context.DeadlineExceeded):
		b.State = "cancelled"
	default:
		b.State = "failed"
		if failure != nil {
			b.Error = failure.Error()
		}
	}
	if err := appendBuildRecord(root, *b); err != nil {
		fmt.Fprintln(os.Stderr, "record build history:", err)
	}
}

// The standalone native builder and the Engine can finish builds concurrently.
func appendBuildRecord(root string, record buildRecord) error {
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	lock, err := os.OpenFile(filepath.Join(root, "build-history.lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	entries, err := readBuildHistory(root)
	if err != nil {
		return err
	}
	const limit = 100
	entries = append([]buildRecord{record}, entries[:min(len(entries), limit-1)]...)
	return atomicJSON(filepath.Join(root, "build-history.json"), entries)
}
