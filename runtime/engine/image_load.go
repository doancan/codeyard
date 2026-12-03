package main

import (
	"archive/tar"
	"bufio"
	"bytes"
	"compress/bzip2"
	"compress/gzip"
	"encoding/binary"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
	"github.com/klauspost/compress/zstd"
	"github.com/ulikunitz/xz"
)

// Stage a fully decoded tar before inspecting its manifest or publishing tags.
func copyImageArchive(dst io.Writer, src io.Reader) error {
	return withDecodedArchive(src, func(r io.Reader) error {
		_, err := io.Copy(dst, r)
		return err
	})
}

func withDecodedArchive(src io.Reader, read func(io.Reader) error) error {
	input := bufio.NewReader(src)
	header, err := input.Peek(6)
	if err != nil && err != io.EOF {
		return err
	}
	var decoded io.Reader = input
	switch {
	case bytes.HasPrefix(header, []byte{0x1f, 0x8b}):
		r, err := gzip.NewReader(input)
		if err != nil {
			return err
		}
		defer r.Close()
		decoded = r
	case bytes.HasPrefix(header, []byte("BZh")):
		decoded = bzip2.NewReader(input)
	case bytes.HasPrefix(header, []byte("\xfd7zXZ\x00")):
		decoded, err = xz.NewReader(input)
		if err != nil {
			return err
		}
	case len(header) >= 4:
		magic := binary.LittleEndian.Uint32(header)
		if magic == 0xfd2fb528 || magic&0xfffffff0 == 0x184d2a50 {
			// Zstandard streams may begin with a skippable frame.
			r, err := zstd.NewReader(input, zstd.WithDecoderConcurrency(1), zstd.WithDecoderMaxMemory(128<<20))
			if err != nil {
				return err
			}
			defer r.Close()
			decoded = r
		}
	}
	return read(decoded)
}

// Select a manifest entry by descriptor. Archives can contain the same tag on
// two architectures, so resolving by tag alone would always pick the first.
func archiveEntry(file string, item tarball.Descriptor) (v1.Image, error) {
	data, err := json.Marshal(tarball.Manifest{item})
	if err != nil {
		return nil, err
	}
	var prefix bytes.Buffer
	tw := tar.NewWriter(&prefix)
	if err := tw.WriteHeader(&tar.Header{Name: "manifest.json", Mode: 0600, Size: int64(len(data))}); err != nil {
		return nil, err
	}
	if _, err := tw.Write(data); err != nil {
		return nil, err
	}
	// Pad to a tar block without emitting the end-of-archive marker.
	if err := tw.Flush(); err != nil {
		return nil, err
	}
	return tarball.Image(func() (io.ReadCloser, error) {
		src, err := os.Open(file)
		if err != nil {
			return nil, err
		}
		return struct {
			io.Reader
			io.Closer
		}{io.MultiReader(bytes.NewReader(prefix.Bytes()), src), src}, nil
	}, nil)
}

func (e *engine) loadArchive(w http.ResponseWriter, r *http.Request) {
	platforms, err := parseArchivePlatforms(r.URL.Query()["platform"])
	if err != nil {
		problem(w, 400, err)
		return
	}
	dir := filepath.Join(e.root, "images")
	if err := os.MkdirAll(dir, 0700); err != nil {
		problem(w, 500, err)
		return
	}
	f, err := os.CreateTemp(dir, ".load-")
	if err != nil {
		problem(w, 500, err)
		return
	}
	defer os.Remove(f.Name())
	err = copyImageArchive(f, r.Body)
	closeErr := f.Close()
	if err == nil {
		err = closeErr
	}
	if err != nil {
		problem(w, 400, err)
		return
	}
	manifest, err := tarball.LoadManifest(func() (io.ReadCloser, error) { return os.Open(f.Name()) })
	if err != nil {
		problem(w, 400, err)
		return
	}
	type selectedImage struct {
		img  v1.Image
		tags []name.Tag
	}
	var selected []selectedImage
	found := map[string]bool{}
	for _, item := range manifest {
		img, err := archiveEntry(f.Name(), item)
		if err != nil {
			problem(w, 400, err)
			return
		}
		cfg, err := img.ConfigFile()
		if err != nil {
			problem(w, 400, err)
			return
		}
		platform := cfg.OS + "/" + cfg.Architecture
		if !platforms.matches(platform) {
			continue
		}
		entry := selectedImage{img: img}
		for _, tag := range item.RepoTags {
			ref, err := name.NewTag(tag)
			if err != nil {
				problem(w, 400, err)
				return
			}
			entry.tags = append(entry.tags, ref)
		}
		found[platform] = true
		selected = append(selected, entry)
	}
	if err := platforms.check(found); err != nil {
		problem(w, 400, err)
		return
	}
	var messages []string
	for _, entry := range selected {
		var first name.Reference
		if len(entry.tags) > 0 {
			first = entry.tags[0]
		}
		record, err := storeImage(dir, first, entry.img, "")
		if err != nil {
			problem(w, 500, err)
			return
		}
		if first == nil {
			e.imageEvent(record, "load", record.ID)
			messages = append(messages, "Loaded image ID: "+record.ID)
		}
		for i, ref := range entry.tags {
			if i > 0 {
				if _, err = tagImage(dir, record.ID, ref); err != nil {
					problem(w, 500, err)
					return
				}
			}
			e.imageEvent(record, "load", ref.Name())
			messages = append(messages, "Loaded image: "+ref.Name())
		}
	}
	if len(messages) == 0 {
		problem(w, 400, "image archive contains no images")
		return
	}
	w.Header().Set("Content-Type", "application/json")
	for _, msg := range messages {
		json.NewEncoder(w).Encode(object{"stream": msg + "\n"})
	}
}
