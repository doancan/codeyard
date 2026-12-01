package main

import (
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/layout"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/remote"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

type imageRecord struct {
	ID        string
	Reference string
	Config    v1.Config
	Manifest  string `json:",omitempty"`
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
	if r.ID == bundledAlpineID && r.Disk == "" {
		return r, nil
	}
	_, err = os.Stat(r.Disk)
	return r, err
}

// Docker supplies credentials for this pull through the request header. Normal
// Codeyard CLI pulls use the current user's Docker keychain.
func registryAuth(header string) (remote.Option, error) {
	if header == "" {
		return remote.WithAuthFromKeychain(authn.DefaultKeychain), nil
	}
	data, err := base64.RawURLEncoding.DecodeString(strings.TrimRight(header, "="))
	if err != nil {
		return nil, errors.New("invalid registry auth encoding")
	}
	var config authn.AuthConfig
	if err := json.Unmarshal(data, &config); err != nil {
		return nil, errors.New("invalid registry auth configuration")
	}
	return remote.WithAuth(authn.FromConfig(config)), nil
}

// Cache a flattened image as opaque, read-only disk bytes. Only Linux extracts it.
func pull(ctx context.Context, dir, image string, refresh bool, auth remote.Option) (imageRecord, error) {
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
	img, err := remote.Image(ref, auth, remote.WithContext(ctx), remote.WithPlatform(v1.Platform{OS: "linux", Architecture: "arm64"}))
	if err != nil {
		return imageRecord{}, err
	}
	return storeImage(dir, ref, img)
}

func storeImage(dir string, ref name.Reference, img v1.Image) (imageRecord, error) {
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
	digest, err := img.Digest()
	if err != nil {
		return imageRecord{}, err
	}
	archive := filepath.Join(dir, digest.Hex+".oci")
	if _, err := os.Stat(archive); errors.Is(err, os.ErrNotExist) {
		tmp, err := os.MkdirTemp(dir, ".oci-")
		if err != nil {
			return imageRecord{}, err
		}
		defer os.RemoveAll(tmp)
		l, err := layout.Write(tmp, empty.Index)
		if err != nil {
			return imageRecord{}, err
		}
		if err := l.AppendImage(img); err != nil {
			return imageRecord{}, err
		}
		if err := os.Rename(tmp, archive); err != nil {
			if _, statErr := os.Stat(archive); statErr != nil {
				return imageRecord{}, err
			}
		}
	}
	img, err = layout.Path(archive).Image(digest)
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
	r := imageRecord{ID: hash.String(), Manifest: digest.String(), Reference: ref.Name(), Config: config.Config, Disk: disk, Size: info.Size()}
	if err := atomicJSON(filepath.Join(dir, hash.Hex+".config.json"), r); err != nil {
		return r, err
	}
	return r, atomicJSON(filepath.Join(dir, digestName(ref.Name())+".json"), r)
}

func tagImage(dir, source string, target name.Tag) error {
	record, err := readImage(dir, source)
	if err != nil {
		return err
	}
	// These built-in names always resolve to the bundled root filesystem.
	if (target.Name() == "index.docker.io/library/alpine:latest" || target.Name() == "index.docker.io/library/alpine:3.22.8") && record.ID != bundledAlpineID {
		return fmt.Errorf("tag is reserved for the bundled Alpine image")
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	record.Reference = target.Name()
	return atomicJSON(filepath.Join(dir, digestName(target.Name())+".json"), record)
}

func pushImage(ctx context.Context, dir string, target name.Tag, auth remote.Option) (string, error) {
	record, err := readImage(dir, target.Name())
	if err != nil {
		return "", err
	}
	var img v1.Image
	if record.ID == bundledAlpineID {
		exe, err := os.Executable()
		if err != nil {
			return "", err
		}
		base := filepath.Dir(exe)
		guest := filepath.Join(base, "guest")
		if filepath.Base(base) == "MacOS" {
			guest = filepath.Join(base, "..", "Resources", "runtime")
		}
		layer, err := tarball.LayerFromFile(filepath.Join(guest, "alpine.tar.gz"))
		if err != nil {
			return "", err
		}
		img, err = mutate.AppendLayers(empty.Image, layer)
		if err != nil {
			return "", err
		}
		config, err := img.ConfigFile()
		if err != nil {
			return "", err
		}
		config.Config, config.OS, config.Architecture = record.Config, "linux", "arm64"
		img, err = mutate.ConfigFile(img, config)
		if err != nil {
			return "", err
		}
	} else {
		if record.Manifest == "" {
			return "", fmt.Errorf("pull the source image again to cache its registry layers before pushing")
		}
		hash, err := v1.NewHash(record.Manifest)
		if err != nil {
			return "", err
		}
		img, err = layout.Path(filepath.Join(dir, hash.Hex+".oci")).Image(hash)
		if err != nil {
			return "", err
		}
	}
	if err := remote.Write(target, img, auth, remote.WithContext(ctx)); err != nil {
		return "", err
	}
	digest, err := img.Digest()
	return digest.String(), err
}
