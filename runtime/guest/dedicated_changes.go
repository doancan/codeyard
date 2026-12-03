package main

import (
	"archive/tar"
	"compress/gzip"
	"crypto/sha256"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"syscall"

	"codeyard/runtime/shared"
	"golang.org/x/sys/unix"
)

// The dedicated root is an unpacked copy. Compare its private disk view with
// the same compressed image that init extracted, independent of workload mounts.
type imageEntry struct {
	mode        fs.FileMode
	uid, gid    int
	mtime, size int64
	device      uint64
	link        string
	digest      [sha256.Size]byte
}

func contentDigest(r io.Reader) ([sha256.Size]byte, error) {
	h := sha256.New()
	_, err := io.Copy(h, r)
	var sum [sha256.Size]byte
	copy(sum[:], h.Sum(nil))
	return sum, err
}

func imageEntries(input io.Reader) (map[string]imageEntry, error) {
	zipped, err := gzip.NewReader(input)
	if err != nil {
		return nil, err
	}
	defer zipped.Close()
	reader := tar.NewReader(zipped)
	entries := map[string]imageEntry{}
	for {
		h, err := reader.Next()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return nil, err
		}
		name := path.Clean(h.Name)
		if name == "." {
			continue
		}
		if !fs.ValidPath(name) {
			return nil, fmt.Errorf("invalid image path %q", name)
		}
		entry := imageEntry{mode: h.FileInfo().Mode(), uid: h.Uid, gid: h.Gid, mtime: h.ModTime.Unix(), size: h.Size}
		switch h.Typeflag {
		case tar.TypeReg, tar.TypeRegA:
			entry.digest, err = contentDigest(reader)
			if err != nil {
				return nil, err
			}
		case tar.TypeLink:
			var ok bool
			entry, ok = entries[path.Clean(h.Linkname)]
			if !ok {
				return nil, fmt.Errorf("missing image hardlink target %s", h.Linkname)
			}
		case tar.TypeSymlink:
			entry.link = h.Linkname
		case tar.TypeBlock, tar.TypeChar:
			entry.device = unix.Mkdev(uint32(h.Devmajor), uint32(h.Devminor))
		}
		entries[name] = entry
		// Tar archives may omit parent directory records.
		for parent := path.Dir(name); parent != "."; parent = path.Dir(parent) {
			if _, ok := entries[parent]; ok {
				break
			}
			entries[parent] = imageEntry{mode: fs.ModeDir, uid: -1}
		}
	}
	return entries, nil
}

func (entry imageEntry) matches(root *os.Root, name string, info fs.FileInfo) (bool, error) {
	if entry.uid == -1 {
		return info.IsDir(), nil
	}
	stat := info.Sys().(*syscall.Stat_t)
	if info.Mode() != entry.mode || int(stat.Uid) != entry.uid || int(stat.Gid) != entry.gid {
		return false, nil
	}
	switch {
	case info.Mode().IsRegular():
		if info.Size() != entry.size || info.ModTime().Unix() != entry.mtime {
			return false, nil
		}
		f, err := root.OpenFile(name, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
		if err != nil {
			return false, err
		}
		defer f.Close()
		current, err := f.Stat()
		if err != nil {
			return false, err
		}
		if !os.SameFile(current, info) {
			return false, fmt.Errorf("file changed during diff: %s", name)
		}
		sum, err := contentDigest(io.LimitReader(f, entry.size+1))
		return sum == entry.digest, err
	case info.Mode()&fs.ModeSymlink != 0:
		target, err := root.Readlink(name)
		return target == entry.link, err
	case info.Mode()&fs.ModeDevice != 0:
		return stat.Rdev == entry.device, nil
	default:
		return true, nil
	}
}

func dedicatedChanges() ([]shared.Change, error) {
	source := "/alpine.tar.gz"
	if _, err := os.Stat("/codeyard-image-disk"); err == nil {
		source = "/dev/vda"
	} else if !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	image, err := os.Open(source)
	if err != nil {
		return nil, err
	}
	defer image.Close()
	entries, err := imageEntries(image)
	if err != nil {
		return nil, err
	}
	root, err := os.OpenRoot("/container-disk/rootfs")
	if err != nil {
		return nil, err
	}
	defer root.Close()
	found := map[string]int{}
	directories := map[string]bool{".": true}
	err = fs.WalkDir(root.FS(), ".", func(name string, item fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if name == "." {
			return nil
		}
		if item.IsDir() {
			directories[name] = true
		}
		entry, ok := entries[name]
		if !ok {
			found[name] = 1
			return nil
		}
		delete(entries, name)
		info, err := root.Lstat(name)
		if err != nil {
			return err
		}
		same, err := entry.matches(root, name, info)
		if err == nil && !same {
			found[name] = 0
		}
		return err
	})
	if err != nil {
		return nil, err
	}
	for name := range entries {
		if directories[path.Dir(name)] {
			found[name] = 2
		}
	}
	// Include existing parent directories of added, changed or deleted entries.
	for name := range found {
		for parent := path.Dir(name); parent != "."; parent = path.Dir(parent) {
			if _, ok := found[parent]; !ok && directories[parent] {
				found[parent] = 0
			}
		}
	}
	return sortedChanges(found), nil
}
