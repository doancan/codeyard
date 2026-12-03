package main

import (
	"archive/tar"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"

	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/patternmatcher"
	"github.com/moby/patternmatcher/ignorefile"
)

func contextExclusions(root *os.Root, dockerfile string) (*patternmatcher.PatternMatcher, error) {
	for _, filename := range []string{dockerfile + ".dockerignore", ".dockerignore"} {
		f, err := root.OpenFile(filename, os.O_RDONLY|syscall.O_NONBLOCK, 0)
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			return nil, err
		}
		defer f.Close()
		info, err := f.Stat()
		if err != nil {
			return nil, err
		}
		if !info.Mode().IsRegular() {
			return nil, fmt.Errorf("%s must be a regular file", filename)
		}
		lines, err := ignorefile.ReadAll(f)
		if err != nil {
			return nil, err
		}
		return patternmatcher.New(lines)
	}
	return patternmatcher.New(nil)
}

// Index the merged filesystem so COPY into existing directories, including
// implicit parent directories, preserves the base image's layout.
func copyDestinationTypes(img v1.Image) (map[string]byte, error) {
	r := mutate.Extract(img)
	defer r.Close()
	tr := tar.NewReader(r)
	types := map[string]byte{"/": tar.TypeDir}
	for {
		h, err := tr.Next()
		if err == io.EOF {
			return types, nil
		}
		if err != nil {
			return nil, err
		}
		name := path.Join("/", h.Name)
		types[name] = h.Typeflag
		for dir := path.Dir(name); dir != "/"; dir = path.Dir(dir) {
			if _, known := types[dir]; known {
				break
			}
			types[dir] = tar.TypeDir
		}
	}
}

// Emit the missing parent entries in order, including for an independent --link layer.
func copyParents(tw *tar.Writer, types map[string]byte, dir string) error {
	if t := types[dir]; t != 0 {
		if t != tar.TypeDir {
			return fmt.Errorf("destination parent %q requires codeyard-runtime build --builder buildkit", dir)
		}
		return nil
	}
	if err := copyParents(tw, types, path.Dir(dir)); err != nil {
		return err
	}
	if err := tw.WriteHeader(&tar.Header{Name: strings.TrimPrefix(dir, "/"), Typeflag: tar.TypeDir, Mode: 0755}); err != nil {
		return err
	}
	types[dir] = tar.TypeDir
	return nil
}

func unsupportedCopyOptions(cp *instructions.CopyCommand) bool {
	return cp.Chown != "" || cp.Parents || len(cp.ExcludePatterns) > 0 || len(cp.SourceContents) > 0
}

func nativeCopyLayer(root *os.Root, dockerfile string, cp *instructions.CopyCommand, img, source v1.Image, workdir, tmp string) (v1.Layer, error) {
	var mode int64 = -1
	if cp.Chmod != "" {
		n, err := strconv.ParseUint(cp.Chmod, 8, 12)
		if err != nil {
			return nil, fmt.Errorf("invalid octal --chmod %q", cp.Chmod)
		}
		mode = int64(n)
	}
	var err error
	types := map[string]byte{"/": tar.TypeDir}
	if !cp.Link {
		types, err = copyDestinationTypes(img)
		if err != nil {
			return nil, err
		}
	}
	dest := path.Join("/", workdir, cp.DestPath)
	if path.IsAbs(cp.DestPath) {
		dest = path.Clean(cp.DestPath)
	}
	intoDir := strings.HasSuffix(cp.DestPath, "/") || cp.DestPath == "." || types[dest] == tar.TypeDir
	if len(cp.SourcePaths) > 1 && !intoDir {
		return nil, fmt.Errorf("multiple sources require a directory destination")
	}

	f, err := os.CreateTemp(tmp, "copy-*.tar")
	if err != nil {
		return nil, err
	}
	defer f.Close()
	tw := tar.NewWriter(f)
	if source != nil {
		err := copyFromImage(tw, source, cp.SourcePaths, dest, intoDir, types, mode, tmp)
		if err != nil {
			return nil, err
		}
		if err := tw.Close(); err != nil {
			return nil, err
		}
		return tarball.LayerFromFile(f.Name())
	}
	ignore, err := contextExclusions(root, dockerfile)
	if err != nil {
		return nil, err
	}
	written := map[string]bool{}
	for _, raw := range cp.SourcePaths {
		src := path.Clean(strings.TrimLeft(raw, "/"))
		if !filepath.IsLocal(src) || strings.ContainsAny(src, "*?[") {
			return nil, fmt.Errorf("source %q requires codeyard-runtime build --builder buildkit", raw)
		}
		base, err := root.Lstat(src)
		if err != nil {
			return nil, err
		}
		for parent := path.Dir(src); parent != "."; parent = path.Dir(parent) {
			info, err := root.Lstat(parent)
			if err != nil {
				return nil, err
			}
			if !info.IsDir() {
				return nil, fmt.Errorf("indirect source %q requires codeyard-runtime build --builder buildkit", src)
			}
		}
		dst := dest
		if !base.IsDir() && intoDir {
			dst = path.Join(dest, path.Base(src))
		}
		included := false
		err = fs.WalkDir(root.FS(), src, func(name string, entry fs.DirEntry, walkErr error) error {
			if walkErr != nil {
				return walkErr
			}
			excluded, err := ignore.MatchesOrParentMatches(name)
			if err != nil {
				return err
			}
			if excluded {
				if entry.IsDir() && !ignore.Exclusions() {
					return fs.SkipDir
				}
				return nil
			}
			included = true
			rel, err := filepath.Rel(src, name)
			if err != nil {
				return err
			}
			out := path.Join(dst, rel)
			if strings.Contains(out, "/.wh.") {
				return fmt.Errorf("reserved layer path %q", out)
			}
			if err := copyParents(tw, types, path.Dir(out)); err != nil {
				return err
			}
			if out == "/" && entry.IsDir() {
				return nil
			}
			info, err := entry.Info()
			if err != nil {
				return err
			}
			if !info.Mode().IsRegular() && !info.IsDir() {
				return fmt.Errorf("source %q requires codeyard-runtime build --builder buildkit", name)
			}
			if t := types[out]; t != 0 && (t == tar.TypeDir) != info.IsDir() {
				return fmt.Errorf("destination type conflict at %q", out)
			}
			if t := types[out]; t != 0 && t != tar.TypeDir && t != tar.TypeReg {
				return fmt.Errorf("special destination %q requires codeyard-runtime build --builder buildkit", out)
			}
			if written[out] {
				return fmt.Errorf("overlapping sources at %q require codeyard-runtime build --builder buildkit", out)
			}
			if name == src && info.IsDir() && types[out] == tar.TypeDir {
				return nil
			}
			header, err := tar.FileInfoHeader(info, "")
			if err != nil {
				return err
			}
			header.Name = strings.TrimPrefix(out, "/")
			header.Uid, header.Gid = 0, 0
			header.Uname, header.Gname = "", ""
			if mode >= 0 {
				header.Mode = mode
			}
			if err := tw.WriteHeader(header); err != nil {
				return err
			}
			written[out] = true
			types[out] = header.Typeflag
			if info.IsDir() {
				return nil
			}
			in, err := root.OpenFile(name, os.O_RDONLY|syscall.O_NONBLOCK, 0)
			if err != nil {
				return err
			}
			defer in.Close()
			current, err := in.Stat()
			if err != nil {
				return err
			}
			if !current.Mode().IsRegular() || !os.SameFile(current, info) {
				return fmt.Errorf("source %q changed during build", name)
			}
			_, err = io.CopyN(tw, in, header.Size)
			return err
		})
		if err != nil {
			return nil, err
		}
		if !included {
			return nil, fmt.Errorf("%q excluded from build context", src)
		}
	}
	if err := tw.Close(); err != nil {
		return nil, err
	}
	return tarball.LayerFromFile(f.Name())
}
