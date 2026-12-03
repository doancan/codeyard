package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	v1 "github.com/google/go-containerregistry/pkg/v1"
)

type buildLayer struct {
	Digest string
	Size   int64
}

type buildRecord struct {
	BaseLayerCount                           *int          `json:",omitempty"`
	Layers                                   *[]buildLayer `json:",omitempty"`
	ID, Builder, Dockerfile, Platform, State string
	Tags                                     []string
	Started, Finished                        time.Time
	DurationMs                               int64
	ImageID, Error                           string `json:",omitempty"`
	HasLog                                   bool   `json:",omitempty"`
	log                                      []byte
	truncated                                bool
}

const buildLogLimit = 128 << 10

// Keep the end, including failure diagnostics, without copying the buffer on every line.
func (b *buildRecord) logLine(line string) {
	if len(line) >= buildLogLimit {
		b.truncated = b.truncated || len(b.log) > 0 || len(line) > buildLogLimit
		b.log = append(b.log[:0], line[len(line)-buildLogLimit:]...)
		return
	}
	b.log = append(b.log, line...)
	if len(b.log) >= 2*buildLogLimit {
		b.log = append(b.log[:0], b.log[len(b.log)-buildLogLimit:]...)
		b.truncated = true
	}
}

func (b *buildRecord) Write(p []byte) (int, error) {
	b.logLine(string(p))
	return len(p), nil
}

func (b *buildRecord) logMessage(message string) {
	if n := len(b.log); n > 0 && b.log[n-1] != '\n' {
		b.logLine("\n")
	}
	b.logLine(message)
	b.logLine("\n")
}

func buildLogPath(root, id string) string {
	return filepath.Join(root, "build-logs", id+".json")
}

type buildLog struct {
	Output    string
	Truncated bool
}

// Record the exact manifest at build time: a tag can move, and images can be removed.
func (b *buildRecord) setOutput(id string, img v1.Image) {
	b.ImageID = id
	m, err := img.Manifest()
	if err != nil {
		fmt.Fprintln(os.Stderr, "record build layers:", err)
		return
	}
	b.Layers = manifestLayers(m)
}

// The Dockerfile frontend records the immutable external base before exporting.
// For scratch it omits the base config and starts with an empty root filesystem.
func (b *buildRecord) readBuildKitBase(path string, img v1.Image) {
	data, err := os.ReadFile(path)
	if err != nil || b.Layers == nil {
		return
	}
	var result struct {
		Base, Frontend *struct{ RootFS v1.RootFS }
	}
	if json.Unmarshal(data, &result) != nil {
		return
	}
	base := result.Base
	if base == nil {
		base = result.Frontend
		if base == nil || len(base.RootFS.DiffIDs) != 0 {
			return
		}
	}
	if base.RootFS.Type != "layers" {
		return
	}
	cfg, err := img.ConfigFile()
	n := len(base.RootFS.DiffIDs)
	if err == nil && len(cfg.RootFS.DiffIDs) == len(*b.Layers) && n <= len(cfg.RootFS.DiffIDs) && slices.Equal(base.RootFS.DiffIDs, cfg.RootFS.DiffIDs[:n]) {
		b.BaseLayerCount = &n
	}
}

func manifestLayers(m *v1.Manifest) *[]buildLayer {
	layers := make([]buildLayer, 0, len(m.Layers))
	for _, l := range m.Layers {
		layers = append(layers, buildLayer{Digest: l.Digest.String(), Size: l.Size})
	}
	return &layers
}

// Older records contain only the output config ID. Resolve it against the
// current local store, without turning that observation into a historic snapshot.
func resolveLocalBuildLayers(dir string, builds []buildRecord, images []imageRecord) {
	pending := make(map[string][]int)
	for i, b := range builds {
		if b.Layers == nil && b.ImageID != "" {
			pending[b.ImageID] = append(pending[b.ImageID], i)
		}
	}
	for _, image := range images {
		indices := pending[image.ID]
		// Use the config-ID record (no reference). A tag may have been reassigned.
		if len(indices) == 0 || image.Reference != "" || image.Manifest == "" {
			continue
		}
		img, err := cachedOCIImage(dir, image)
		if err != nil {
			continue
		}
		manifest, err := img.Manifest()
		if err != nil || manifest.Config.Digest.String() != image.ID {
			continue
		}
		layers := manifestLayers(manifest)
		for _, i := range indices {
			builds[i].Layers = layers
		}
		delete(pending, image.ID)
	}
}

func newBuildRecord(builder, dockerfile, platform string) buildRecord {
	if platform == "" {
		platform = "linux/" + defaultImageArch()
	}
	return buildRecord{ID: makeID(), Builder: builder, Dockerfile: dockerfile, Platform: platform, Started: time.Now().UTC()}
}

func readBuildHistory(root string) ([]buildRecord, error) {
	data, err := os.ReadFile(filepath.Join(root, "build-history.json"))
	if errors.Is(err, os.ErrNotExist) {
		return []buildRecord{}, nil
	}
	if err != nil {
		return nil, err
	}
	var entries []buildRecord
	err = json.Unmarshal(data, &entries)
	return entries, err
}

func (b *buildRecord) finish(root string, failure error) {
	b.Finished = time.Now().UTC()
	b.DurationMs = b.Finished.Sub(b.Started).Milliseconds()
	switch {
	case b.ImageID != "":
		b.State = "succeeded"
	case errors.Is(failure, context.Canceled) || errors.Is(failure, context.DeadlineExceeded):
		b.State = "cancelled"
	default:
		b.State = "failed"
		if failure != nil {
			b.Error = failure.Error()
		}
	}
	if err := appendBuildRecord(root, *b); err != nil {
		fmt.Fprintln(os.Stderr, "record build history:", err)
	}
}

// The standalone native builder and the Engine can finish builds concurrently.
func appendBuildRecord(root string, record buildRecord) error {
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	lock, err := os.OpenFile(filepath.Join(root, "build-history.lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	entries, err := readBuildHistory(root)
	if err != nil {
		return err
	}
	const limit = 100
	if len(record.log) != 0 {
		path := buildLogPath(root, record.ID)
		err := os.MkdirAll(filepath.Dir(path), 0700)
		if err == nil {
			start := max(0, len(record.log)-buildLogLimit)
			log := buildLog{Output: strings.ToValidUTF8(string(record.log[start:]), "�"), Truncated: record.truncated || start > 0}
			err = atomicJSON(path, log)
		}
		if err == nil {
			record.HasLog = true
		} else {
			fmt.Fprintln(os.Stderr, "save build log:", err)
		}
	}
	keep := min(len(entries), limit-1)
	expired := entries[keep:]
	if err := atomicJSON(filepath.Join(root, "build-history.json"), append([]buildRecord{record}, entries[:keep]...)); err != nil {
		if record.HasLog {
			os.Remove(buildLogPath(root, record.ID))
		}
		return err
	}
	for _, old := range expired {
		if old.HasLog && len(old.ID) == 64 && strings.Trim(old.ID, "0123456789abcdef") == "" {
			if err := os.Remove(buildLogPath(root, old.ID)); err != nil && !errors.Is(err, os.ErrNotExist) {
				return err
			}
		}
	}
	return nil
}
