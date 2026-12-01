package main

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// Only publish metadata needed by the workbench. Container specifications may
// include environment variables and registry credentials.
type inventoryRow struct {
	ID, Name, Detail, State, Project string
	Ports                            []string `json:",omitempty"`
}

type inventory struct {
	Containers, Images, Volumes, Networks []inventoryRow
}

func (e *engine) inventory() (inventory, error) {
	result := inventory{[]inventoryRow{}, []inventoryRow{}, []inventoryRow{}, []inventoryRow{}}
	e.mu.Lock()
	for _, c := range e.containers {
		row := inventoryRow{ID: c.ID, Name: c.Name, Detail: c.Spec.Image, State: c.Status, Project: c.Spec.Labels["com.docker.compose.project"]}
		for port, bindings := range c.Spec.HostConfig.PortBindings {
			for _, b := range bindings {
				row.Ports = append(row.Ports, "127.0.0.1:"+b.HostPort+" → "+port)
			}
		}
		sort.Strings(row.Ports)
		result.Containers = append(result.Containers, row)
	}
	for _, n := range e.networks {
		result.Networks = append(result.Networks, inventoryRow{ID: n.ID, Name: n.Name, Detail: n.Driver, Project: n.Labels["com.docker.compose.project"]})
	}
	e.mu.Unlock()
	volumes, err := os.ReadDir(filepath.Join(e.root, "volumes"))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return result, err
	}
	for _, v := range volumes {
		if v.IsDir() {
			result.Volumes = append(result.Volumes, inventoryRow{Name: v.Name(), Detail: "ext4"})
		}
	}
	base, err := readImage(filepath.Join(e.root, "images"), "alpine")
	if err != nil {
		return result, err
	}
	result.Images = append(result.Images, inventoryRow{ID: base.ID, Name: "alpine:3.22.8", Detail: "linux/arm64"})
	images, err := os.ReadDir(filepath.Join(e.root, "images"))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return result, err
	}
	for _, f := range images {
		if !strings.HasSuffix(f.Name(), ".json") || strings.HasSuffix(f.Name(), ".config.json") {
			continue
		}
		data, err := os.ReadFile(filepath.Join(e.root, "images", f.Name()))
		if err != nil {
			return result, err
		}
		var image imageRecord
		if err := json.Unmarshal(data, &image); err != nil {
			return result, err
		}
		result.Images = append(result.Images, inventoryRow{ID: image.ID, Name: image.Reference, Detail: "linux/arm64"})
	}
	for _, rows := range [][]inventoryRow{result.Containers, result.Images, result.Networks, result.Volumes} {
		sort.Slice(rows, func(i, j int) bool {
			if rows[i].Project != rows[j].Project {
				return rows[i].Project < rows[j].Project
			}
			return rows[i].Name < rows[j].Name
		})
	}
	return result, nil
}
