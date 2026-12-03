package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"syscall"

	"codeyard/runtime/shared"
	mtree "github.com/vbatts/go-mtree"
)

// umoci leaves the unpacked image's manifest beside rootfs, including in
// bundles created before native diff support. The child scans the same
// read-only detached mount used for export, across every container state.
func nativeBundleChanges(ctx context.Context, bundle string) (json.RawMessage, error) {
	entries, err := os.ReadDir(bundle)
	if err != nil {
		return nil, err
	}
	manifest := ""
	for _, entry := range entries {
		if filepath.Ext(entry.Name()) != ".mtree" || !entry.Type().IsRegular() {
			continue
		}
		if manifest != "" {
			return nil, fmt.Errorf("multiple native image manifests")
		}
		manifest = entry.Name()
	}
	if manifest == "" {
		return nil, fmt.Errorf("missing native image manifest")
	}
	input, err := os.Open(filepath.Join(bundle, manifest))
	if err != nil {
		return nil, err
	}
	defer input.Close()
	root, err := os.Open(filepath.Join(bundle, "rootfs"))
	if err != nil {
		return nil, err
	}
	defer root.Close()
	var result bytes.Buffer
	ownerMap := ""
	if os.Geteuid() != 0 {
		ownerMap = fmt.Sprintf("%d:%d", os.Geteuid(), os.Getegid())
	}
	_, err = nativeRootTransfer(ctx, root, "DIFF", ownerMap, input, &result)
	return json.RawMessage(result.Bytes()), err
}

type nativeDiffFS struct{ mtree.DefaultFsEval }

// A workload can replace the regular file observed by Walk before it opens it.
func (nativeDiffFS) Open(path string) (*os.File, error) {
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
	if err != nil {
		return nil, err
	}
	info, err := f.Stat()
	if err == nil && !info.Mode().IsRegular() {
		err = fmt.Errorf("file changed during diff: %s", path)
	}
	if err != nil {
		f.Close()
		return nil, err
	}
	return f, nil
}

func nativeRootChanges(ownerMap string) error {
	baseline, err := mtree.ParseSpec(os.Stdin)
	if err != nil {
		return err
	}
	// umoci recorded host ownership. The rootless archive helper maps the
	// engine user's UID and primary GID to zero in its private user namespace.
	if uid, gid, mapped := strings.Cut(ownerMap, ":"); mapped {
		for _, entry := range baseline.Entries {
			for i, key := range entry.Keywords {
				switch string(key) {
				case "uid=" + uid:
					entry.Keywords[i] = "uid=0"
				case "gid=" + gid:
					entry.Keywords[i] = "gid=0"
				}
			}
		}
	}
	keys := baseline.UsedKeywords()
	// umoci records xattrs only when they exist. Detect the first one added.
	if !mtree.InKeywordSlice("xattr", keys) {
		keys = append(keys, "xattr")
	}
	deltas, err := mtree.Check(".", baseline, keys, nativeDiffFS{})
	if err != nil {
		return err
	}
	found := map[string]int{}
	removedDirs := map[string]bool{}
	for _, d := range deltas {
		name := d.Path()
		if name == "." {
			continue
		}
		if old := d.Old(); old != nil && old.IsDir() && (d.New() == nil || !d.New().IsDir()) {
			removedDirs[name] = true
		}
		switch d.Type() {
		case mtree.Missing:
			found[name] = 2
		case mtree.Extra:
			found[name] = 1
		case mtree.Modified:
			found[name] = 0
		default:
			return fmt.Errorf("unexpected file change %q", d.Type())
		}
	}
	for name := range found {
		for parent := filepath.Dir(name); parent != "."; parent = filepath.Dir(parent) {
			if _, exists := found[parent]; exists {
				break
			}
			found[parent] = 0
		}
	}
	changes := make([]shared.Change, 0, len(found))
	for name, kind := range found {
		if kind == 2 && removedDirs[filepath.Dir(name)] {
			continue
		}
		changes = append(changes, shared.Change{Kind: kind, Path: "/" + name})
	}
	sort.Slice(changes, func(i, j int) bool { return changes[i].Path < changes[j].Path })
	return json.NewEncoder(os.Stdout).Encode(changes)
}
