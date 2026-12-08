package main

import (
	"codeyard/runtime/shared"
	"maps"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
	"time"
)

// Only publish metadata needed by the workbench. Container specifications may
// include environment variables and registry credentials.
type inventoryRow struct {
	USBTarget                        bool     `json:",omitempty"`
	USBPorts                         []string `json:",omitempty"`
	ID, Name, Detail, State, Project string
	Created                          string   `json:",omitempty"`
	Command                          []string `json:",omitempty"`
	WorkingDir                       string   `json:",omitempty"`
	Bundled                          bool     `json:",omitempty"`
	Service                          string   `json:",omitempty"`
	ComposeFiles                     []string `json:",omitempty"`
	DependsOn                        []string `json:",omitempty"`
	SupportsExec                     bool     `json:",omitempty"`
	Paused                           bool     `json:",omitempty"`
	OOMKilled                        bool     `json:",omitempty"`
	ExitCode                         *int     `json:",omitempty"`
	Mounts                           []string `json:",omitempty"`
	Ports                            []string `json:",omitempty"`
	UsedBy                           []string `json:",omitempty"`
	CPUPercent                       *float64 `json:",omitempty"`
	MemoryBytes                      *uint64  `json:",omitempty"`
	AllocatedBytes                   *int64   `json:",omitempty"`
}

type inventory struct {
	FinderAvailable                       bool   `json:",omitempty"`
	ClusterID                             string `json:",omitempty"`
	Builds                                []buildRecord
	DefaultBuilder                        string `json:",omitempty"`
	BuilderSettingError                   string `json:",omitempty"`
	BuildHistoryError                     string `json:",omitempty"`
	Containers, Images, Volumes, Networks []inventoryRow
	BuildCacheBytes                       *int64 `json:",omitempty"`
}

// Host allocation excludes sparse holes in ext4 disk images.
func allocatedBytes(path string) *int64 {
	var stat syscall.Stat_t
	if syscall.Stat(path, &stat) != nil {
		return nil
	}
	bytes := stat.Blocks * 512
	return &bytes
}

func (e *engine) containerDiskBytes(id, sharedRoot string) *int64 {
	if n := allocatedBytes(filepath.Join(e.root, "containers", id, "root-volume", "ext4.disk")); n != nil {
		return n
	}
	return allocatedBytes(filepath.Join(sharedRoot, "ext4.disk"))
}

func (e *engine) inventory() (inventory, error) {
	result := inventory{Containers: []inventoryRow{}, Images: []inventoryRow{}, Volumes: []inventoryRow{}, Networks: []inventoryRow{}, BuildCacheBytes: allocatedBytes(filepath.Join(e.root, "builder", "root-volume", "ext4.disk"))}
	result.FinderAvailable = e.finderDirectory != nil && e.finderDirectory() != ""
	builder, builderErr := selectedBuilder(e.root)
	if builderErr != nil {
		result.BuilderSettingError = builderErr.Error()
	} else {
		result.DefaultBuilder = builder
	}
	var historyErr error
	result.Builds, historyErr = readBuildHistory(e.root)
	if historyErr != nil {
		result.BuildHistoryError = historyErr.Error()
		result.Builds = []buildRecord{}
	}
	volumeUsers, networkUsers, imageUsers := map[string][]string{}, map[string][]string{}, map[string][]string{}
	e.usbMu.Lock()
	owners := maps.Clone(e.usbOwners)
	e.usbMu.Unlock()
	e.mu.Lock()
	guests := map[string][]string{}
	diskRoots := make([]string, 0, len(e.containers))
	for _, c := range e.containers {
		if c.Name == clusterName && c.Spec.Image == clusterImage && c.Spec.Labels[clusterLabel] == "1" {
			result.ClusterID = c.ID
		}
		if c.Status == "running" && c.control != "" {
			guests[c.control] = append(guests[c.control], c.ID)
		}
		row := inventoryRow{Created: c.Created.UTC().Format(time.RFC3339), SupportsExec: c.Status == "running" && !c.Paused && c.control != "", ID: c.ID, Name: c.Name, Detail: c.Spec.Image, State: c.state(), Paused: c.Paused, Project: c.Spec.Labels["com.docker.compose.project"], Service: c.Spec.Labels["com.docker.compose.service"]}
		if row.USBTarget = c.supportsUSB(); row.USBTarget {
			for port, owner := range owners {
				if owner.done == c.done {
					row.USBPorts = append(row.USBPorts, port)
				}
			}
			sort.Strings(row.USBPorts)
		}
		if row.Project != "" {
			for _, file := range strings.Split(c.Spec.Labels["com.docker.compose.project.config_files"], ",") {
				if file != "" {
					row.ComposeFiles = append(row.ComposeFiles, file)
				}
			}
			for _, dep := range strings.Split(c.Spec.Labels["com.docker.compose.depends_on"], ",") {
				if name, _, _ := strings.Cut(dep, ":"); name != "" {
					row.DependsOn = append(row.DependsOn, name)
				}
			}
			sort.Strings(row.DependsOn)
		}
		imageUsers[c.ImageID] = append(imageUsers[c.ImageID], c.Name)
		if bridge := e.implicitBridge(c); bridge != nil {
			networkUsers[bridge.ID] = append(networkUsers[bridge.ID], c.Name)
		}
		for _, ep := range c.endpoints() {
			networkUsers[ep.NetworkID] = append(networkUsers[ep.NetworkID], c.Name)
		}
		for _, m := range mountSummary(c) {
			binding := m["Source"].(string) + " → " + m["Destination"].(string)
			if m["RW"] == false {
				binding += " (ro)"
			}
			row.Mounts = append(row.Mounts, binding)
			if name, ok := m["Name"].(string); ok {
				volumeUsers[name] = append(volumeUsers[name], c.Name)
			}
		}
		if c.Status == "exited" {
			code := c.ExitCode
			row.OOMKilled = c.OOMKilled
			row.ExitCode = &code
		}
		published := c.publishedPorts()
		for port := range c.Spec.ExposedPorts {
			if len(published[port]) == 0 {
				row.Ports = append(row.Ports, port)
			}
		}
		for port, bindings := range published {
			for _, b := range bindings {
				row.Ports = append(row.Ports, b.hostAddress()+":"+b.HostPort+" → "+port)
			}
		}
		sort.Strings(row.Ports)
		result.Containers = append(result.Containers, row)
		diskRoots = append(diskRoots, e.guestRoot(c))
	}
	for _, n := range e.networks {
		result.Networks = append(result.Networks, inventoryRow{ID: n.ID, UsedBy: networkUsers[n.ID], Name: n.Name, Detail: n.Driver, Project: n.Labels["com.docker.compose.project"]})
	}
	e.mu.Unlock()
	stats := map[string]shared.Sample{}
	results := make(chan map[string]shared.Sample, len(guests))
	for socket, ids := range guests {
		go func() { result, _ := socketSamples(socket, ids); results <- result }()
	}
	for range guests {
		maps.Copy(stats, <-results)
	}
	e.mu.Lock()
	for i := range result.Containers {
		row := &result.Containers[i]
		sample, ok := stats[row.ID]
		c := e.containers[row.ID]
		if !ok || c == nil {
			continue
		}
		row.MemoryBytes = &sample.Memory
		prev := c.lastSample
		if sample.Time > prev.Time {
			if prev.Time > 0 && sample.CPU >= prev.CPU {
				v := 100 * float64(sample.CPU-prev.CPU) / float64(sample.Time-prev.Time)
				row.CPUPercent = &v
			}
			c.lastSample = sample
		}
	}
	e.mu.Unlock()
	for i, root := range diskRoots {
		row := &result.Containers[i]
		row.AllocatedBytes = e.containerDiskBytes(row.ID, root)
	}
	volumes, err := e.localVolumes()
	if err != nil {
		return result, err
	}
	for _, v := range volumes {
		detail := "ext4"
		if device := v.Options["device"]; device != "" {
			detail = device
		}
		result.Volumes = append(result.Volumes, inventoryRow{Name: v.Name, Detail: detail, UsedBy: volumeUsers[v.Name], AllocatedBytes: allocatedBytes(filepath.Join(e.root, "volumes", v.Name, "ext4.disk"))})
	}
	base, err := readImage(filepath.Join(e.root, "images"), bundledAlpineID)
	if err != nil {
		return result, err
	}
	result.Images = append(result.Images, inventoryRow{ID: base.ID, UsedBy: imageUsers[base.ID], Name: "alpine:3.22.8", Bundled: true, Command: base.Config.Cmd, Detail: "linux/arm64"})
	images, err := readImageRecords(filepath.Join(e.root, "images"), true)
	if err != nil {
		return result, err
	}
	resolveLocalBuildLayers(filepath.Join(e.root, "images"), result.Builds, images)
	named := map[string]bool{base.ID: true}
	for _, image := range images {
		if image.Reference != "" {
			named[image.ID] = true
		}
	}
	for _, image := range images {
		if image.Reference == "" {
			if named[image.ID] {
				continue
			}
			image.Reference = image.ID
		}
		result.Images = append(result.Images, inventoryRow{ID: image.ID, UsedBy: imageUsers[image.ID], AllocatedBytes: allocatedBytes(image.Disk), Name: image.Reference, WorkingDir: image.Config.WorkingDir, Command: append(append([]string{}, image.Config.Entrypoint...), image.Config.Cmd...), Detail: image.platform()})
	}
	for _, rows := range [][]inventoryRow{result.Containers, result.Images, result.Networks, result.Volumes} {
		for _, row := range rows {
			sort.Strings(row.UsedBy)
		}
		sort.Slice(rows, func(i, j int) bool {
			if rows[i].Project != rows[j].Project {
				return rows[i].Project < rows[j].Project
			}
			return rows[i].Name < rows[j].Name
		})
	}
	return result, nil
}
