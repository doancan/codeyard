package main

import (
	"errors"
	"io/fs"
	"os"
	"path"
	"sort"
	"syscall"

	"codeyard/runtime/shared"
)

type workloadLayers struct{ bundle, lower, upper string }

// Walk the copy-on-write layer. Checking the merged directory also finds entries
// hidden by an opaque directory, which need not have individual whiteouts.
func (l workloadLayers) changes() ([]shared.Change, error) {
	lower, err := os.OpenRoot(l.lower)
	if err != nil {
		return nil, err
	}
	defer lower.Close()
	merged, err := os.OpenRoot(path.Join(l.bundle, "rootfs"))
	if err != nil {
		return nil, err
	}
	defer merged.Close()
	upper, err := os.OpenRoot(l.upper)
	if err != nil {
		return nil, err
	}
	defer upper.Close()
	found := map[string]int{}
	lowerDirs := map[string]bool{".": true}
	err = fs.WalkDir(upper.FS(), ".", func(name string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if name != "." {
			_, err := merged.Lstat(name)
			if errors.Is(err, fs.ErrNotExist) {
				found[name] = 2
				return nil
			}
			if err != nil {
				return err
			}
			if !lowerDirs[path.Dir(name)] {
				found[name] = 1
				return nil
			}
			info, err := lower.Lstat(name)
			if errors.Is(err, fs.ErrNotExist) || errors.Is(err, syscall.ENOTDIR) {
				found[name] = 1
				return nil
			}
			if err != nil {
				return err
			}
			found[name] = 0
			if !info.IsDir() {
				return nil
			}
			if entry.IsDir() {
				lowerDirs[name] = true
			}
		}
		if !entry.IsDir() {
			return nil
		}
		children, err := fs.ReadDir(lower.FS(), name)
		if err != nil {
			return err
		}
		for _, child := range children {
			file := path.Join(name, child.Name())
			if _, err := merged.Lstat(file); errors.Is(err, fs.ErrNotExist) {
				found[file] = 2
			} else if err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	return sortedChanges(found), nil
}

func sortedChanges(found map[string]int) []shared.Change {
	changes := make([]shared.Change, 0, len(found))
	for name, kind := range found {
		changes = append(changes, shared.Change{Path: "/" + name, Kind: kind})
	}
	sort.Slice(changes, func(i, j int) bool { return changes[i].Path < changes[j].Path })
	return changes
}
