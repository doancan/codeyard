package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"slices"

	v1 "github.com/google/go-containerregistry/pkg/v1"
)

var errHistoryPlatform = errors.New("image history is unavailable for the requested platform")

func historyPlatform(values []string) (*v1.Platform, error) {
	if len(values) == 0 {
		return nil, nil
	}
	var p v1.Platform
	if len(values) != 1 {
		return nil, fmt.Errorf("image history accepts a single platform")
	}
	if err := json.Unmarshal([]byte(values[0]), &p); err != nil {
		return nil, fmt.Errorf("invalid image history platform: %w", err)
	}
	if p.OS == "" || p.Architecture == "" {
		return nil, fmt.Errorf("image history platform requires os and architecture")
	}
	return &p, nil
}

func imageHistory(dir string, record imageRecord, wanted *v1.Platform) ([]object, error) {
	img, err := cachedOCIImage(dir, record)
	if err != nil {
		return nil, err
	}
	cfg, err := img.ConfigFile()
	if err != nil {
		return nil, err
	}
	if wanted != nil {
		actual := cfg.Platform()
		if actual != nil && actual.Variant == "" {
			switch actual.Architecture {
			case "arm64":
				actual.Variant = "v8"
			case "amd64":
				actual.Variant = "v1"
			}
		}
		if actual == nil || !actual.Satisfies(*wanted) {
			return nil, fmt.Errorf("%w: %s", errHistoryPlatform, wanted)
		}
	}
	manifest, err := img.Manifest()
	if err != nil {
		return nil, err
	}
	rows := make([]object, 0, len(cfg.History))
	layer := 0
	for _, step := range cfg.History {
		var created, size int64
		if !step.Created.IsZero() {
			created = step.Created.Unix()
		}
		if !step.EmptyLayer {
			if layer >= len(manifest.Layers) {
				return nil, fmt.Errorf("image history references a missing filesystem layer")
			}
			size = manifest.Layers[layer].Size
			layer++
		}
		rows = append(rows, object{"Id": "<missing>", "Created": created, "CreatedBy": step.CreatedBy, "Size": size, "Comment": step.Comment, "Tags": []string{}})
	}
	if len(rows) > 0 {
		slices.Reverse(rows)
		rows[0]["Id"] = record.ID
		summaries, err := localImageSummaries(dir, record.ID)
		if err != nil {
			return nil, err
		}
		if summary := summaries[record.ID]; summary != nil {
			rows[0]["Tags"] = summary.RepoTags
		}
	}
	return rows, nil
}
