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
	"runtime"
	"strings"
	"time"

	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/layout"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/remote"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

// Keep the first position of each variable and its last assignment. A bare
// key from the Docker API removes the inherited variable. KEY= keeps it empty.
func imageEnvironment(base, overrides []string) []string {
	var keys []string
	values := make(map[string]string, len(base)+len(overrides))
	for _, entries := range [][]string{base, overrides} {
		for _, entry := range entries {
			key, _, assigned := strings.Cut(entry, "=")
			if _, seen := values[key]; !seen {
				keys = append(keys, key)
			}
			if assigned {
				values[key] = entry
			} else {
				values[key] = ""
			}
		}
	}
	env := make([]string, 0, len(keys))
	for _, key := range keys {
		if entry := values[key]; entry != "" {
			env = append(env, entry)
		}
	}
	return env
}

// Docker inherits the image command only when the caller does not supply an entrypoint.
func (s *spec) resolveCommand(base v1.Config) {
	if len(s.Entrypoint) == 0 {
		if len(s.Cmd) == 0 {
			s.Cmd = base.Cmd
		}
		if s.Entrypoint == nil {
			s.Entrypoint = base.Entrypoint
		}
	}
	if len(s.Entrypoint) == 1 && s.Entrypoint[0] == "" {
		s.Entrypoint = []string{}
	}
}

func (r imageRecord) platform() string {
	if r.Architecture == "" {
		return "linux/arm64"
	}
	return "linux/" + r.Architecture
}
func defaultImageArch() string {
	if runtime.GOOS == "linux" && runtime.GOARCH == "amd64" {
		return "amd64"
	}
	return "arm64"
}

func normalPlatform(p string) (string, error) {
	switch p {
	case "":
		return "linux/" + defaultImageArch(), nil
	case "linux/arm64", "linux/arm64/v8":
		return "linux/arm64", nil
	case "linux/amd64":
		return p, nil
	default:
		return "", fmt.Errorf("unsupported image platform %s", p)
	}
}

type imageRecord struct {
	originReference string // Original name on a config-ID record. Only identifies immutable build sources.
	Source          string `json:",omitempty"` // "local" or the digest returned by the source registry. Older records omit it.
	startInterval   time.Duration
	Architecture    string `json:",omitempty"`
	ID              string
	Reference       string
	Config          v1.Config
	PullMirror      string `json:",omitempty"`
	Manifest        string `json:",omitempty"`
	Disk            string
	Size            int64
}

const bundledAlpineID = "sha256:36091efacd083c1cf5a8c837272530bff4fc72db1fbfdef559f52de0d890bca4"

func atomicJSON(path string, v any) error {
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	return atomicWrite(path, b)
}

func atomicWrite(path string, b []byte) error {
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

func imageReferences(dir string) ([]imageRecord, error) {
	return readImageRecords(dir, false)
}

// Config-ID records keep untagged images addressable. Their saved reference
// describes their origin and may now point at a different image.
func readImageRecords(dir string, includeUntagged bool) ([]imageRecord, error) {
	var records []imageRecord
	images, err := os.ReadDir(dir)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return nil, err
	}
	for _, f := range images {
		config := strings.HasSuffix(f.Name(), ".config.json")
		if !strings.HasSuffix(f.Name(), ".json") || config && !includeUntagged {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, f.Name()))
		if err != nil {
			return nil, err
		}
		var image imageRecord
		if err := json.Unmarshal(data, &image); err != nil {
			return nil, err
		}
		if config {
			image.originReference = image.Reference
			image.Reference = ""
		}
		records = append(records, image)
	}
	return records, nil
}

func imageRef(image string) (string, error) {
	ref, err := name.ParseReference(image)
	if err != nil {
		return "", err
	}
	return ref.Name(), nil
}

var errAmbiguousImage = errors.New("ambiguous image ID")

// Resolve against config IDs only. Tags are separate files and can move.
func expandImageID(dir, ref string) (string, error) {
	prefix, explicit := strings.CutPrefix(ref, "sha256:")
	if len(prefix) == 0 || len(prefix) > 64 || strings.Trim(prefix, "0123456789abcdef") != "" {
		return ref, nil
	}
	if !explicit {
		if key, err := imageRef(ref); err == nil {
			_, err = os.Stat(filepath.Join(dir, digestName(key)+".json"))
			if err == nil {
				return ref, nil
			}
			if !errors.Is(err, os.ErrNotExist) {
				return "", err
			}
		}
	}
	if len(prefix) == 64 {
		return "sha256:" + prefix, nil
	}
	entries, err := os.ReadDir(dir)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	match := ""
	if strings.HasPrefix(bundledAlpineID, "sha256:"+prefix) {
		match = bundledAlpineID
	}
	for _, entry := range entries {
		hash, ok := strings.CutSuffix(entry.Name(), ".config.json")
		if !ok || len(hash) != 64 || !strings.HasPrefix(hash, prefix) {
			continue
		}
		id := "sha256:" + hash
		if match != "" && match != id {
			return "", fmt.Errorf("%w: %s", errAmbiguousImage, ref)
		}
		match = id
	}
	if match != "" {
		return match, nil
	}
	return ref, nil
}

func readImage(dir, image string) (imageRecord, error) {
	image, err := expandImageID(dir, image)
	if err != nil {
		return imageRecord{}, err
	}
	if image == bundledAlpineID {
		image = "alpine:3.22.8"
	}
	key, err := imageRef(image)
	if err != nil {
		return imageRecord{}, err
	}
	_, aliasErr := os.Stat(filepath.Join(dir, digestName(key)+".json"))
	if key == "index.docker.io/library/alpine:latest" && errors.Is(aliasErr, os.ErrNotExist) || key == "index.docker.io/library/alpine:3.22.8" {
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
	// The OCI library's typed config predates StartInterval. The archived
	// config is authoritative, including for images cached by older versions.
	if r.Config.Healthcheck != nil && r.Manifest != "" {
		manifest, err := v1.NewHash(r.Manifest)
		if err != nil {
			return r, err
		}
		hash, err := v1.NewHash(r.ID)
		if err != nil {
			return r, err
		}
		data, err := os.ReadFile(filepath.Join(dir, manifest.Hex+".oci", "blobs", hash.Algorithm, hash.Hex))
		if err != nil {
			return r, err
		}
		var raw struct {
			Config struct {
				Healthcheck struct{ StartInterval time.Duration }
			}
		}
		if err = json.Unmarshal(data, &raw); err != nil {
			return r, err
		}
		r.startInterval = raw.Config.Healthcheck.StartInterval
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
	return pullPlatform(ctx, dir, image, refresh, auth, "", nil)
}
func pullPlatform(ctx context.Context, dir, image string, refresh bool, auth remote.Option, platform string, progress *pullProgress) (imageRecord, error) {
	wanted, err := normalPlatform(platform)
	if err != nil {
		return imageRecord{}, err
	}
	if record, err := readImage(dir, image); err == nil && (platform == "" && (!refresh || record.Disk == "") || record.platform() == wanted) && (!refresh || record.Disk == "") {
		return record, nil
	} else if errors.Is(err, errAmbiguousImage) {
		return imageRecord{}, err
	}
	ref, err := name.ParseReference(image)
	if err != nil {
		return imageRecord{}, err
	}
	if err = os.MkdirAll(dir, 0700); err != nil {
		return imageRecord{}, err
	}
	if ref.Name() == "index.docker.io/library/alpine:3.22.8" && wanted != "linux/arm64" {
		return imageRecord{}, fmt.Errorf("tag reserved for bundled Alpine; choose another tag")
	}
	settings, err := readRegistrySettings(filepath.Dir(dir))
	if err != nil {
		return imageRecord{}, err
	}
	if ref.Context().RegistryStr() == name.DefaultRegistry && strings.HasPrefix(ref.Context().RepositoryStr(), "library/") {
		mirrors, err := settings.mirrors()
		if err != nil {
			return imageRecord{}, err
		}
		for _, mirror := range mirrors {
			repo, err := name.NewRepository(ref.Context().RepositoryStr(), name.WithDefaultRegistry(mirror.Host))
			if err != nil {
				return imageRecord{}, err
			}
			var source name.Reference = repo.Tag(ref.Identifier())
			if _, ok := ref.(name.Digest); ok {
				source = repo.Digest(ref.Identifier())
			}
			record, err := fetchImage(ctx, dir, ref, source, wanted, mirror.Scheme+"://"+mirror.Host, progress, remote.WithAuth(authn.Anonymous), remote.WithTransport(registryOriginTransport{mirror.Host, mirror.Scheme, settings.allowsPrivate(mirror.Host)}))
			if err == nil {
				return record, nil
			}
			if ctx.Err() != nil {
				return imageRecord{}, ctx.Err()
			}
		}
	}
	base, err := settings.directTransport(ctx, ref.Context().RegistryStr())
	if err != nil {
		return imageRecord{}, err
	}
	record, err := fetchImage(ctx, dir, ref, ref, wanted, "", progress, auth, remote.WithTransport(base))
	if origin, ok := base.(registryOriginTransport); ok && err == nil {
		err = rememberRegistryOrigin(filepath.Dir(dir), origin)
	}
	return record, err
}

func fetchImage(ctx context.Context, dir string, ref, source name.Reference, wanted, mirror string, progress *pullProgress, options ...remote.Option) (imageRecord, error) {
	options = append(options, remote.WithContext(ctx), remote.WithPlatform(v1.Platform{OS: "linux", Architecture: strings.TrimPrefix(wanted, "linux/")}))
	descriptor, err := remote.Get(source, options...)
	if err != nil {
		return imageRecord{}, err
	}
	img, err := descriptor.Image()
	if err != nil {
		return imageRecord{}, err
	}
	cfg, err := img.ConfigFile()
	if err != nil {
		return imageRecord{}, err
	}
	if cfg.OS+"/"+cfg.Architecture != wanted {
		return imageRecord{}, fmt.Errorf("image does not match %s", wanted)
	}
	return storeImageContext(ctx, dir, ref, img, mirror, descriptor.Digest.String(), progress)
}

func storeImage(dir string, ref name.Reference, img v1.Image, mirror string) (imageRecord, error) {
	return storeImageContext(context.Background(), dir, ref, img, mirror, "local", nil)
}

func storeImageContext(ctx context.Context, dir string, ref name.Reference, img v1.Image, mirror, source string, progress *pullProgress) (imageRecord, error) {
	config, err := img.ConfigFile()
	if err != nil {
		return imageRecord{}, err
	}
	if config.OS != "linux" || (config.Architecture != "arm64" && config.Architecture != "amd64") {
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
		if progress != nil {
			manifest, err := img.Manifest()
			if err != nil {
				return imageRecord{}, err
			}
			var total int64
			for _, layer := range manifest.Layers {
				total += layer.Size
			}
			progress.phase("Downloading", total)
			img = progressImage{img, progress}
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
		progress.phase("Extracting", 0)
		if _, err := io.Copy(compressed, &pullReader{stream, ctx, progress}); err != nil {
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
	r := imageRecord{Source: source, PullMirror: mirror, Architecture: config.Architecture, ID: hash.String(), Manifest: digest.String(), Config: config.Config, Disk: disk, Size: info.Size()}
	if ref != nil {
		r.Reference = ref.Name()
	}
	if err := ctx.Err(); err != nil {
		return r, err
	}
	if ref != nil && source != "local" && source != r.Manifest {
		index := registryBuildIndex{Reference: ref.Name(), Digest: source}
		if err := index.save(archive); err != nil {
			return r, err
		}
	}
	if err := atomicJSON(filepath.Join(dir, hash.Hex+".config.json"), r); err != nil {
		return r, err
	}
	if ref == nil {
		return r, nil
	}
	return r, atomicJSON(filepath.Join(dir, digestName(ref.Name())+".json"), r)
}

func tagImage(dir, source string, target name.Tag) (imageRecord, error) {
	record, err := readImage(dir, source)
	if err != nil {
		return record, err
	}
	// These built-in names always resolve to the bundled root filesystem.
	if (target.Name() == "index.docker.io/library/alpine:latest" || target.Name() == "index.docker.io/library/alpine:3.22.8") && record.ID != bundledAlpineID {
		return record, fmt.Errorf("tag is reserved for the bundled Alpine image")
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return record, err
	}
	if record.Reference != target.Name() {
		record.Source = "local"
	}
	record.Reference = target.Name()
	return record, atomicJSON(filepath.Join(dir, digestName(target.Name())+".json"), record)
}

func pushImage(ctx context.Context, dir string, target name.Tag, auth remote.Option) (imageRecord, string, error) {
	record, err := readImage(dir, target.Name())
	if err != nil {
		return record, "", err
	}
	img, err := cachedOCIImage(dir, record)
	if err != nil {
		return record, "", err
	}
	settings, err := readRegistrySettings(filepath.Dir(dir))
	if err != nil {
		return record, "", err
	}
	base, err := settings.directTransport(ctx, target.Context().RegistryStr())
	if err != nil {
		return record, "", err
	}
	if err := remote.Write(target, img, auth, remote.WithContext(ctx), remote.WithTransport(base)); err != nil {
		return record, "", err
	}
	digest, err := img.Digest()
	if err != nil {
		return record, "", err
	}
	if origin, ok := base.(registryOriginTransport); ok {
		if err := rememberRegistryOrigin(filepath.Dir(dir), origin); err != nil {
			return record, digest.String(), fmt.Errorf("pushed %s but could not record registry transport: %w", target.Name(), err)
		}
	}
	if record.Manifest != "" || record.ID == bundledAlpineID {
		// Track the manifest/tag pair. A concurrent retag must
		// not turn the replacement image into a registry-backed source.
		file, err := record.registryPublication(dir, target)
		if err == nil {
			err = os.MkdirAll(filepath.Dir(file), 0700)
		}
		if err == nil {
			err = atomicWrite(file, nil)
		}
		if err != nil {
			return record, digest.String(), fmt.Errorf("pushed %s but could not record publication: %w", target.Name(), err)
		}
	}
	return record, digest.String(), nil
}

func guestDirectory(base string) string {
	if filepath.Base(base) == "MacOS" {
		return filepath.Join(base, "..", "Resources", "runtime")
	}
	return filepath.Join(base, "guest")
}

func cachedOCIImage(dir string, record imageRecord) (v1.Image, error) {
	var img v1.Image
	if record.ID == bundledAlpineID {
		exe, err := os.Executable()
		if err != nil {
			return nil, err
		}
		guest := guestDirectory(filepath.Dir(exe))
		layer, err := tarball.LayerFromFile(filepath.Join(guest, "alpine.tar.gz"))
		if err != nil {
			return nil, err
		}
		img, err = mutate.AppendLayers(empty.Image, layer)
		if err != nil {
			return nil, err
		}
		config, err := img.ConfigFile()
		if err != nil {
			return nil, err
		}
		config.Config, config.OS, config.Architecture = record.Config, "linux", "arm64"
		img, err = mutate.ConfigFile(img, config)
		if err != nil {
			return nil, err
		}
	} else {
		if record.Manifest == "" {
			return nil, fmt.Errorf("pull the source image again to cache its registry layers for this operation")
		}
		hash, err := v1.NewHash(record.Manifest)
		if err != nil {
			return nil, err
		}
		img, err = layout.Path(filepath.Join(dir, hash.Hex+".oci")).Image(hash)
		if err != nil {
			return nil, err
		}
	}
	return img, nil
}
