package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"codeyard/runtime/shared"
	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/partial"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

// Retain the original compressed layer descriptors when extending the Docker config.
type snapshotImageConfig struct {
	v1.Image
	raw []byte
}

func (img snapshotImageConfig) RawConfigFile() ([]byte, error) { return img.raw, nil }
func (img snapshotImageConfig) RawManifest() ([]byte, error) {
	m, err := img.Image.Manifest()
	if err != nil {
		return nil, err
	}
	m = m.DeepCopy()
	m.Config.Digest, m.Config.Size, err = v1.SHA256(bytes.NewReader(img.raw))
	if err != nil {
		return nil, err
	}
	if m.Config.Data != nil {
		m.Config.Data = img.raw
	}
	return json.Marshal(m)
}
func (img snapshotImageConfig) LayerByDigest(hash v1.Hash) (partial.CompressedLayer, error) {
	return img.Image.LayerByDigest(hash)
}

func withDockerConfig(img v1.Image, cfg *v1.ConfigFile, changed dockerImageConfig) (v1.Image, error) {
	cfg.Config = changed.Config
	if changed.Healthcheck == nil || changed.Healthcheck.StartInterval == 0 {
		return mutate.ConfigFile(img, cfg)
	}
	raw, err := json.Marshal(struct {
		*v1.ConfigFile
		Config dockerImageConfig `json:"config"`
	}{cfg, changed})
	if err != nil {
		return nil, err
	}
	return partial.CompressedToImage(snapshotImageConfig{img, raw})
}

// Stop conflicting lifecycle operations only for the duration of the filesystem copy.
func (e *engine) snapshotRoot(ctx context.Context, key string, pause bool, dst io.Writer) (spec, imageRecord, error) {
	e.mu.Lock()
	c := e.lookup(key)
	if c == nil || c.restarting || c.snapshotting || c.archiveDone != nil {
		e.mu.Unlock()
		return spec{}, imageRecord{}, fmt.Errorf("snapshot requires an available container")
	}
	record, err := readImage(filepath.Join(e.root, "images"), c.ImageID)
	if err != nil {
		e.mu.Unlock()
		return spec{}, imageRecord{}, err
	}
	if c.Backend == "native" {
		e.mu.Unlock()
		return spec{}, imageRecord{}, fmt.Errorf("native container snapshots are unavailable")
	}
	if c.Status != "running" {
		config := c.Spec
		release, err := e.beginOfflineArchive(c)
		e.mu.Unlock()
		if err != nil {
			return spec{}, imageRecord{}, err
		}
		defer release()
		_, err = e.withOfflineArchive(ctx, c, true, func(req shared.Request, socket string) error {
			_, err := streamExport(ctx, dst, req, socket)
			return err
		})
		return config, record, err
	}
	c.snapshotting = true
	socket := e.workloadSocket(c)
	stopped := c.done
	if !c.sharedGuest() {
		e.mu.Unlock()
		err = awaitGuest(ctx, socket, stopped)
		e.mu.Lock()
		if err != nil || c.Status != "running" || c.done != stopped {
			c.snapshotting = false
			e.mu.Unlock()
			if err == nil {
				err = fmt.Errorf("container exited before snapshot")
			}
			return spec{}, imageRecord{}, err
		}
	}
	pause = pause && !c.Paused
	if pause {
		if _, err = e.controlWorkload(c, shared.Control{Action: "pause"}); err != nil {
			c.snapshotting = false
			e.mu.Unlock()
			return spec{}, imageRecord{}, err
		}
		c.Paused = true
	}
	config, id := c.Spec, c.ID
	e.mu.Unlock()
	_, err = streamExport(ctx, dst, shared.Request{ID: id, Export: true}, socket)
	e.mu.Lock()
	defer e.mu.Unlock()
	c.snapshotting = false
	if pause && c.Status == "running" && c.done == stopped {
		_, resumeErr := e.controlWorkload(c, shared.Control{Action: "resume"})
		if resumeErr == nil {
			c.Paused = false
		}
		err = errors.Join(err, resumeErr)
	}
	return config, record, err
}

func (e *engine) commitImage(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	changes, err := parseCommitChanges(q["changes"])
	if err != nil {
		problem(w, 400, err)
		return
	}
	override, err := decodeCommitConfig(r.Body)
	if err != nil {
		problem(w, 400, err)
		return
	}
	pause := true
	if p := q.Get("pause"); p != "" {
		v, err := strconv.ParseBool(p)
		if err != nil {
			problem(w, 400, err)
			return
		}
		pause = v
	}
	var ref name.Reference
	if repo := q.Get("repo"); repo != "" {
		if tag := q.Get("tag"); tag != "" {
			repo += ":" + tag
		}
		ref, err = name.NewTag(repo)
		if err != nil {
			problem(w, 400, err)
			return
		}
		if ref.Name() == "index.docker.io/library/alpine:3.22.8" || ref.Name() == "index.docker.io/library/alpine:latest" {
			problem(w, 409, "tag reserved for bundled Alpine")
			return
		}
	}
	file, err := os.CreateTemp(e.root, ".commit-")
	if err != nil {
		problem(w, 500, err)
		return
	}
	defer os.Remove(file.Name())
	s, base, err := e.snapshotRoot(r.Context(), q.Get("container"), pause, file)
	closeErr := file.Close()
	if err != nil {
		problem(w, 409, err)
		return
	}
	if closeErr != nil {
		problem(w, 500, closeErr)
		return
	}
	layer, err := tarball.LayerFromFile(file.Name())
	if err != nil {
		problem(w, 500, err)
		return
	}
	img, err := mutate.AppendLayers(empty.Image, layer)
	if err != nil {
		problem(w, 500, err)
		return
	}
	cfg, err := img.ConfigFile()
	if err != nil {
		problem(w, 500, err)
		return
	}
	cfg.Config = base.Config
	if s.StopSignal != "" {
		cfg.Config.StopSignal = s.StopSignal
	}
	if s.ExposedPorts != nil {
		cfg.Config.ExposedPorts = s.ExposedPorts
	}
	if s.Volumes != nil {
		cfg.Config.Volumes = s.Volumes
	}
	if s.Healthcheck != nil {
		cfg.Config.Healthcheck = &s.Healthcheck.HealthConfig
	}
	s.resolveCommand(base.Config)
	cfg.Config.Cmd, cfg.Config.Entrypoint = s.Cmd, s.Entrypoint
	if s.User != "" {
		cfg.Config.User = s.User
	}
	if s.WorkingDir != "" {
		cfg.Config.WorkingDir = s.WorkingDir
	}
	cfg.Config.Env = imageEnvironment(base.Config.Env, s.Env)
	if len(s.Labels) > 0 {
		if cfg.Config.Labels == nil {
			cfg.Config.Labels = map[string]string{}
		}
		for k, v := range s.Labels {
			cfg.Config.Labels[k] = v
		}
	}
	cfg.OS, cfg.Architecture = "linux", strings.TrimPrefix(base.platform(), "linux/")
	dir := filepath.Join(e.root, "images")
	if base.Manifest != "" {
		parent, err := cachedOCIImage(dir, base)
		if err != nil {
			problem(w, 500, err)
			return
		}
		parentConfig, err := parent.ConfigFile()
		if err != nil {
			problem(w, 500, err)
			return
		}
		cfg.Variant, cfg.OSVersion, cfg.OSFeatures = parentConfig.Variant, parentConfig.OSVersion, parentConfig.OSFeatures
	}
	source := dockerImageConfig{cfg.Config, s.Healthcheck}
	if source.Healthcheck == nil {
		source.Healthcheck = base.dockerConfig().Healthcheck
	}
	changed := source
	if override != nil {
		changed = *override
	}
	if err := changes.apply(&changed); err != nil {
		problem(w, 400, err)
		return
	}
	if override != nil {
		changed = mergeCommitConfig(changed, source)
	}
	cfg.Created = v1.Time{Time: time.Now().UTC()}
	cfg.Author = q.Get("author")
	cfg.History = []v1.History{{Created: cfg.Created, Author: cfg.Author, Comment: q.Get("comment"), CreatedBy: "docker commit"}}
	img, err = withDockerConfig(img, cfg, changed)
	if err == nil {
		err = os.MkdirAll(dir, 0700)
	}
	if err != nil {
		problem(w, 500, err)
		return
	}
	record, err := storeImage(dir, ref, img, "")
	if err != nil {
		problem(w, 500, err)
		return
	}
	if ref == nil {
		e.imageEvent(record, "create", record.ID)
	} else {
		e.imageEvent(record, "tag", ref.Name())
	}
	reply(w, 201, object{"Id": record.ID})
}
