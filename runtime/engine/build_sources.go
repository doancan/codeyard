package main

import (
	"encoding/json"
	"errors"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/google/go-containerregistry/pkg/name"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/layout"
	policy "github.com/moby/buildkit/sourcepolicy/pb"
)

// A successful push makes this particular tag resolvable through the registry.
func (r imageRecord) registryPublication(dir string, tag name.Tag) (string, error) {
	if r.ID == bundledAlpineID && r.Manifest == "" {
		// Bundled aliases reference the packaged Alpine layer, outside the OCI store.
		return filepath.Join(dir, ".bundled-publications", digestName(tag.Name())), nil
	}
	hash, err := sha256File(r.Manifest)
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, hash+".oci", "published", digestName(tag.Name())), nil
}

// Keep the result of registry platform selection with the immutable manifest.
type registryBuildIndex struct{ Reference, Digest string }

func (index registryBuildIndex) save(archive string) error {
	dir := filepath.Join(archive, "registry-indexes")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	return atomicJSON(filepath.Join(dir, digestName(index.Reference+"@"+index.Digest)+".json"), index)
}

func addIndexContexts(contexts map[string]string, ref name.Reference, index, platform, manifest string) {
	if _, err := sha256File(index); err != nil || index == manifest {
		return
	}
	repo := familiarImageName(ref.Context().Name())
	value := "oci-layout://codeyard@" + manifest
	suffix := "@" + index + "::" + platform
	contexts[repo+suffix] = value
	if tag, ok := ref.(name.Tag); ok {
		contexts[repo+":"+tag.TagStr()+suffix] = value
	}
}

func readIndexContexts(contexts map[string]string, archive string, r imageRecord) error {
	dir := filepath.Join(archive, "registry-indexes")
	files, err := os.ReadDir(dir)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	for _, f := range files {
		if !strings.HasSuffix(f.Name(), ".json") {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, f.Name()))
		if err != nil {
			return err
		}
		var index registryBuildIndex
		if err := json.Unmarshal(data, &index); err != nil {
			return err
		}
		ref, err := name.ParseReference(index.Reference)
		if err != nil {
			return err
		}
		addIndexContexts(contexts, ref, index.Digest, r.platform(), r.Manifest)
	}
	return nil
}

// Snapshot immutable blobs into the read-only build input. Only image source
// operations are converted, so Dockerfile stage names keep their usual meaning.
func prepareBuildSources(input, dir string, request buildSourceRequest) (bool, error) {
	refs, err := readImageRecords(dir, true)
	if err != nil {
		return false, err
	}
	// Earlier versions did not record where a tag came from. A successful
	// build recording that exact tag and config ID is evidence of a local image.
	history, _ := readBuildHistory(filepath.Dir(dir))
	type buildTag struct{ tag, id string }
	built := make(map[buildTag]bool)
	for _, b := range history {
		if b.State != "succeeded" {
			continue
		}
		for _, tag := range b.Tags {
			built[buildTag{tag, b.ImageID}] = true
		}
	}
	var p policy.Policy
	seen := make(map[string]bool)
	rules := make(map[string]bool)
	contexts := make(map[string]string)
	var bundledDigest string
	store := filepath.Join(input, "sources")
	for _, r := range refs {
		reference := r.Reference
		if reference == "" {
			reference = r.originReference
		}
		if reference == "" {
			continue
		}
		ref, err := name.ParseReference(reference)
		if err != nil {
			return false, err
		}
		tag, tagged := ref.(name.Tag)
		localTag := tagged && r.Reference != "" && (r.Source == "local" || r.Source == "" && (built[buildTag{r.Reference, r.ID}] || r.ID == bundledAlpineID))
		if localTag && (r.Manifest != "" || r.ID == bundledAlpineID) {
			marker, err := r.registryPublication(dir, tag)
			if err != nil {
				return false, err
			}
			if _, err := os.Stat(marker); err == nil {
				localTag = false
			} else if !errors.Is(err, os.ErrNotExist) {
				return false, err
			}
		}
		if r.ID == bundledAlpineID && r.Manifest == "" {
			if bundledDigest == "" {
				img, err := cachedOCIImage(dir, r)
				if err != nil {
					return false, err
				}
				l, err := layout.Write(store, empty.Index)
				if err != nil {
					return false, err
				}
				if err := l.AppendImage(img); err != nil {
					return false, err
				}
				digest, err := img.Digest()
				if err != nil {
					return false, err
				}
				bundledDigest = digest.String()
				seen[digest.Hex] = true
			}
			r.Manifest = bundledDigest
		}
		if r.Manifest == "" {
			continue
		}
		hex, err := sha256File(r.Manifest)
		if err != nil {
			return false, err
		}
		if !seen[hex] {
			archive := filepath.Join(dir, hex+".oci")
			if err := linkBuildBlobs(filepath.Join(archive, "blobs", "sha256"), filepath.Join(store, "blobs", "sha256")); err != nil {
				if errors.Is(err, os.ErrNotExist) {
					continue
				} // Older stores can have disk-only images.
				return false, err
			}
			if err := readIndexContexts(contexts, archive, r); err != nil {
				return false, err
			}
			seen[hex] = true
		}
		repo := ref.Context().Name()
		if ref.Context().RegistryStr() == name.DefaultRegistry {
			repo = strings.TrimPrefix(repo, "index.")
		}
		pinned := repo + "@" + r.Manifest
		// The registry resolved this index to this platform manifest during the
		// pull. Other platforms must still be able to resolve through the registry.
		index := r.Source
		if digest, ok := ref.(name.Digest); ok && index == "" {
			index = digest.DigestStr()
		}
		addIndexContexts(contexts, ref, index, r.platform(), r.Manifest)
		selectors := []string{pinned, repo + ":*@" + r.Manifest}
		if localTag {
			selectors = append(selectors, repo+":"+tag.TagStr())
		}
		for _, from := range selectors {
			if rules[from] {
				continue
			}
			rules[from] = true
			p.Rules = append(p.Rules, &policy.Rule{
				Action:   policy.PolicyAction_CONVERT,
				Selector: &policy.Selector{Identifier: "docker-image://" + from},
				Updates:  &policy.Update{Identifier: "oci-layout://" + pinned, Attrs: map[string]string{"oci.store": "codeyard"}},
			})
		}
	}
	if len(p.Rules) == 0 {
		return false, nil
	}
	if len(contexts) > 0 {
		request.addIndexAliases(contexts, filepath.Join(input, "context.tar"))
		var options strings.Builder
		for _, key := range slices.Sorted(maps.Keys(contexts)) {
			options.WriteString("context:" + key + "=" + contexts[key] + "\n")
		}
		if err := os.WriteFile(filepath.Join(input, "index-contexts"), []byte(options.String()), 0600); err != nil {
			return false, err
		}
	}
	return true, atomicJSON(filepath.Join(input, "sources.json"), &p)
}

func linkBuildBlobs(src, dst string) error {
	blobs, err := os.ReadDir(src)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(dst, 0700); err != nil {
		return err
	}
	for _, blob := range blobs {
		if err := os.Link(filepath.Join(src, blob.Name()), filepath.Join(dst, blob.Name())); err != nil && !errors.Is(err, os.ErrExist) {
			return err
		}
	}
	return nil
}
