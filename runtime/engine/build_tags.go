package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
)

type buildTags []name.Tag

func (tags *buildTags) add(value string) error {
	ref, err := name.NewTag(value)
	if err != nil {
		return err
	}
	switch ref.Name() {
	case "index.docker.io/library/alpine:3.22.8", "index.docker.io/library/alpine:latest":
		return fmt.Errorf("cannot replace the bundled Alpine image (%s)", ref.Name())
	}
	for _, existing := range *tags {
		if existing.Name() == ref.Name() {
			return nil
		}
	}
	*tags = append(*tags, ref)
	return nil
}

func (tags buildTags) names() []string {
	var names []string
	for _, tag := range tags {
		names = append(names, tag.Name())
	}
	return names
}

func (tags buildTags) store(ctx context.Context, lock *os.File, dir string, img v1.Image) (imageRecord, error) {
	var target name.Reference
	if len(tags) == 1 {
		target = tags[0]
	}
	result, err := storeImageContext(ctx, dir, target, img, "", "local", nil)
	if err == nil && len(tags) > 1 {
		err = publishBuildTags(ctx, lock, dir, result.ID, tags.names())
	}
	return result, err
}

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
