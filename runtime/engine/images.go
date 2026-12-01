package main

import (
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/remote"
)

type imageRecord struct {
	ID        string
	Reference string
	Config    v1.Config
	Disk      string
	Size      int64
}

const bundledAlpineID = "sha256:36091efacd083c1cf5a8c837272530bff4fc72db1fbfdef559f52de0d890bca4"

func atomicJSON(path string, v any) error {
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	f, err := os.CreateTemp(filepath.Dir(path), ".pending-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.Write(b); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(f.Name(), path)
}

func digestName(text string) string {
	digest := sha256.Sum256([]byte(text))
	return hex.EncodeToString(digest[:])
}

func imageRef(image string) (string, error) {
	ref, err := name.ParseReference(image)
	if err != nil {
		return "", err
	}
	return ref.Name(), nil
}

func readImage(dir, image string) (imageRecord, error) {
	if image == bundledAlpineID {
		image = "alpine"
	}
	key, err := imageRef(image)
	if err != nil {
		return imageRecord{}, err
	}
	if key == "index.docker.io/library/alpine:latest" || key == "index.docker.io/library/alpine:3.22.8" {
		return imageRecord{ID: bundledAlpineID, Reference: image, Config: v1.Config{Cmd: []string{"/bin/sh"}}}, nil
	}
	var r imageRecord
	file := digestName(key) + ".json"
	if strings.HasPrefix(image, "sha256:") {
		hash := strings.TrimPrefix(image, "sha256:")
		if len(hash) != 64 {
			return r, fmt.Errorf("invalid image ID")
		}
		if _, err := hex.DecodeString(hash); err != nil {
			return r, err
		}
		file = hash + ".config.json"
	}
	b, err := os.ReadFile(filepath.Join(dir, file))
	if err != nil {
		return r, err
	}
	if err = json.Unmarshal(b, &r); err != nil {
		return r, err
	}
	_, err = os.Stat(r.Disk)
	return r, err
}

// Cache a flattened image as opaque, read-only disk bytes. Only Linux extracts it.
func pull(ctx context.Context, dir, image string, refresh bool) (imageRecord, error) {
	if record, err := readImage(dir, image); err == nil && (!refresh || record.Disk == "") {
		return record, nil
	}
	ref, err := name.ParseReference(image)
	if err != nil {
		return imageRecord{}, err
	}
	if err = os.MkdirAll(dir, 0700); err != nil {
		return imageRecord{}, err
	}
	img, err := remote.Image(ref, remote.WithContext(ctx), remote.WithPlatform(v1.Platform{OS: "linux", Architecture: "arm64"}))
	if err != nil {
		return imageRecord{}, err
	}
	config, err := img.ConfigFile()
	if err != nil {
		return imageRecord{}, err
	}
	if config.OS != "linux" || config.Architecture != "arm64" {
		return imageRecord{}, fmt.Errorf("unsupported image platform %s/%s", config.OS, config.Architecture)
	}
	hash, err := img.ConfigName()
	if err != nil {
		return imageRecord{}, err
	}
	disk := filepath.Join(dir, hash.Hex+".tar.gz.disk")
	if _, err = os.Stat(disk); errors.Is(err, os.ErrNotExist) {
		out, err := os.CreateTemp(dir, ".disk-")
		if err != nil {
			return imageRecord{}, err
		}
		defer os.Remove(out.Name())
		defer out.Close()
		stream := mutate.Extract(img)
		defer stream.Close()
		compressed := gzip.NewWriter(out)
		if _, err := io.Copy(compressed, stream); err != nil {
			return imageRecord{}, err
		}
		if err := compressed.Close(); err != nil {
			return imageRecord{}, err
		}
		size, err := out.Seek(0, io.SeekCurrent)
		if err != nil {
			return imageRecord{}, err
		}
		if err = out.Truncate((size + 511) / 512 * 512); err != nil {
			return imageRecord{}, err
		}
		if err = out.Sync(); err != nil {
			return imageRecord{}, err
		}
		if err = out.Close(); err != nil {
			return imageRecord{}, err
		}
		if err = os.Rename(out.Name(), disk); err != nil {
			return imageRecord{}, err
		}
	} else if err != nil {
		return imageRecord{}, err
	}
	info, err := os.Stat(disk)
	if err != nil {
		return imageRecord{}, err
	}
	r := imageRecord{ID: hash.String(), Reference: image, Config: config.Config, Disk: disk, Size: info.Size()}
	if err := atomicJSON(filepath.Join(dir, hash.Hex+".config.json"), r); err != nil {
		return r, err
	}
	return r, atomicJSON(filepath.Join(dir, digestName(ref.Name())+".json"), r)
}
