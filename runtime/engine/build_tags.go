package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"syscall"
)

// Publish aliases only after the complete build has succeeded. Readers and competing
// publishers must not see a subset of the new names while the files are replaced.
func publishBuildTags(ctx context.Context, lock *os.File, dir, id string, tags []string) error {
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	// Upgrading the lock can temporarily release it. A prune may have removed
	// the untagged result in that interval.
	record, err := readImage(dir, id)
	if err != nil {
		return err
	}
	stage, err := os.MkdirTemp(dir, ".build-tags-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(stage)
	var files []string
	for _, tag := range tags {
		file := digestName(tag) + ".json"
		path := filepath.Join(stage, file)
		record.Reference = tag
		if err := atomicJSON(path, record); err != nil {
			return err
		}
		if err := os.Link(filepath.Join(dir, file), path+".old"); err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
		files = append(files, file)
	}
	for i, file := range files {
		if err := os.Rename(filepath.Join(stage, file), filepath.Join(dir, file)); err != nil {
			for _, published := range files[:i] {
				dst := filepath.Join(dir, published)
				undo := os.Rename(filepath.Join(stage, published+".old"), dst)
				if errors.Is(undo, os.ErrNotExist) {
					undo = os.Remove(dst)
				}
				err = errors.Join(err, undo)
			}
			return err
		}
	}
	return nil
}
