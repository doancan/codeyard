package main

import (
	"archive/tar"
	"fmt"
	"io"
	"io/fs"
	"maps"
	"os"
	"path"
	"slices"
	"strings"

	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
)

type imageCopyEntry struct {
	header tar.Header
	offset int64
}

// Index the merged image without materializing Linux paths or links on the host.
// A hard link may refer to data outside the selected source directory.
func indexCopyImage(img v1.Image, data *os.File) (map[string]imageCopyEntry, error) {
	stream := mutate.Extract(img)
	defer stream.Close()
	tr := tar.NewReader(stream)
	entries := map[string]imageCopyEntry{"/": {header: tar.Header{Typeflag: tar.TypeDir, Mode: 0755}}}
	var offset int64
	for {
		h, err := tr.Next()
		if err == io.EOF {
			return entries, nil
		}
		if err != nil {
			return nil, err
		}
		name := path.Clean(h.Name)
		if !fs.ValidPath(name) {
			return nil, fmt.Errorf("invalid image path %q", h.Name)
		}
		name = path.Join("/", name)
		entries[name] = imageCopyEntry{*h, offset}
		for parent := path.Dir(name); parent != "/"; parent = path.Dir(parent) {
			if _, ok := entries[parent]; ok {
				break
			}
			entries[parent] = imageCopyEntry{header: tar.Header{Typeflag: tar.TypeDir, Mode: 0755}}
		}
		n, err := io.Copy(data, tr)
		if err != nil {
			return nil, err
		}
		offset += n
	}
}

// Follow a source argument's links inside the image root, as Dockerfile COPY
// does. Links encountered inside a copied directory remain links.
func resolveCopySource(entries map[string]imageCopyEntry, src string) (string, error) {
	for depth := 0; depth < 40; depth++ {
		parts := strings.Split(strings.TrimPrefix(src, "/"), "/")
		current := "/"
		followed := false
		for i, part := range parts {
			current = path.Join(current, part)
			e, ok := entries[current]
			if !ok {
				return "", fmt.Errorf("source %q absent from image", current)
			}
			if e.header.Typeflag == tar.TypeSymlink {
				target := e.header.Linkname
				if !path.IsAbs(target) {
					target = path.Join(path.Dir(current), target)
				}
				src = path.Join(target, path.Join(parts[i+1:]...))
				followed = true
				break
			}
		}
		if !followed {
			return current, nil
		}
	}
	return "", fmt.Errorf("too many links in image source %q", src)
}

func copyFromImage(tw *tar.Writer, img v1.Image, sources []string, dest string, intoDir bool, types map[string]byte, mode int64, tmp string) error {
	data, err := os.CreateTemp(tmp, "source-*")
	if err != nil {
		return err
	}
	defer os.Remove(data.Name())
	defer data.Close()
	entries, err := indexCopyImage(img, data)
	if err != nil {
		return err
	}
	names := slices.Sorted(maps.Keys(entries))
	written := map[string]bool{}
	firstCopy := map[string]string{}
	for _, raw := range sources {
		if strings.ContainsAny(raw, "*?[") {
			return fmt.Errorf("wildcard sources require codeyard-runtime build --builder buildkit")
		}
		src, err := resolveCopySource(entries, path.Join("/", raw))
		if err != nil {
			return err
		}
		isDir := entries[src].header.Typeflag == tar.TypeDir
		dst := dest
		if !isDir && intoDir {
			dst = path.Join(dest, path.Base(raw))
		}
		prefix := strings.TrimSuffix(src, "/") + "/"
		for _, name := range names {
			if name != src && (!isDir || !strings.HasPrefix(name, prefix)) {
				continue
			}
			out := dst
			if name != src {
				out = path.Join(dst, strings.TrimPrefix(name, prefix))
			}
			entry := entries[name]
			identity := name
			// Materialize hard links when their target lives in another layer or
			// outside the subtree copied to the destination.
			for depth := 0; entry.header.Typeflag == tar.TypeLink; depth++ {
				if depth >= 40 {
					return fmt.Errorf("too many hard links at %q", name)
				}
				target := path.Join("/", entry.header.Linkname)
				identity = target
				var ok bool
				entry, ok = entries[target]
				if !ok {
					return fmt.Errorf("missing hard link target %q", target)
				}
			}
			h := entry.header
			switch h.Typeflag {
			case tar.TypeDir, tar.TypeReg, tar.TypeSymlink:
			default:
				return fmt.Errorf("special source %q requires codeyard-runtime build --builder buildkit", name)
			}
			if strings.Contains(out, "/.wh.") {
				return fmt.Errorf("reserved layer path %q", out)
			}
			if err := copyParents(tw, types, path.Dir(out)); err != nil {
				return err
			}
			if name == src && isDir && types[out] == tar.TypeDir {
				continue
			}
			if t := types[out]; t != 0 && (t == tar.TypeDir) != (h.Typeflag == tar.TypeDir) {
				return fmt.Errorf("destination type conflict at %q", out)
			}
			if t := types[out]; t != 0 && t != tar.TypeReg && t != tar.TypeDir {
				return fmt.Errorf("special destination %q requires codeyard-runtime build --builder buildkit", out)
			}
			if written[out] {
				return fmt.Errorf("overlapping sources at %q require codeyard-runtime build --builder buildkit", out)
			}
			h.Name = strings.TrimPrefix(out, "/")
			h.PAXRecords = maps.Clone(h.PAXRecords)
			delete(h.PAXRecords, "path")
			delete(h.PAXRecords, "linkpath")
			if mode >= 0 && h.Typeflag != tar.TypeSymlink {
				h.Mode = mode
			}
			if h.Typeflag == tar.TypeReg {
				if first := firstCopy[identity]; first != "" {
					h.Typeflag, h.Size, h.Linkname = tar.TypeLink, 0, first
				} else {
					firstCopy[identity] = h.Name
				}
			}
			if err := tw.WriteHeader(&h); err != nil {
				return err
			}
			if h.Size > 0 {
				if _, err := io.CopyN(tw, io.NewSectionReader(data, entry.offset, h.Size), h.Size); err != nil {
					return err
				}
			}
			types[out] = h.Typeflag
			written[out] = true
		}
	}
	return nil
}
