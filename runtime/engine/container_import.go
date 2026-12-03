package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

type importPeer func(...string) *exec.Cmd

// These inspect fields include defaults supplied by the source daemon. Only
// discard values identical to that daemon's defaults for the same image.
func importedHost(peer importPeer, image string, fields map[string]any) (h hostConfig, err error) {
	keys := []string{"LogConfig", "CgroupnsMode", "Runtime", "MaskedPaths", "ReadonlyPaths", "MemorySwap"}
	needDefaults := false
	for _, k := range keys {
		needDefaults = needDefaults || specified(fields[k])
	}
	if needDefaults {
		var raw []byte
		options := []string{"create", "--pull", "never", "--entrypoint", "/bin/true"}
		if memory, ok := fields["Memory"].(json.Number); ok && memory.String() != "0" {
			options = append(options, "--memory", memory.String())
		}
		raw, err = peer(append(options, "--", image)...).Output()
		if err != nil {
			return h, fmt.Errorf("inspect source runtime defaults: %w", err)
		}
		id := strings.TrimSpace(string(raw))
		defer func() { err = errors.Join(err, peer("rm", "-v", "--", id).Run()) }()
		defaults, err := peer("container", "inspect", "--format", "{{json .HostConfig}}", "--", id).Output()
		if err != nil {
			return h, err
		}
		var baseline map[string]any
		dec := json.NewDecoder(bytes.NewReader(defaults))
		dec.UseNumber()
		if err = dec.Decode(&baseline); err != nil {
			return h, err
		}
		for _, k := range keys {
			if reflect.DeepEqual(fields[k], baseline[k]) {
				delete(fields, k)
			} else {
				return h, fmt.Errorf("custom source HostConfig.%s is unsupported", k)
			}
		}
	}
	data, err := json.Marshal(fields)
	if err != nil {
		return h, err
	}
	err = json.Unmarshal(data, &h)
	return h, err
}

func importContextContainer(root string, args []string) (err error) {
	const usage = "usage: codeyard-runtime import-container [--bind CONTAINER_PATH LOCAL_PATH]... CONTEXT CONTAINER [DESTINATION]"
	localBinds := map[string]string{}
	for len(args) > 0 && args[0] == "--bind" {
		if len(args) < 3 {
			return errors.New(usage)
		}
		target, local := args[1], args[2]
		if !filepath.IsAbs(target) || target == "/" || filepath.Clean(target) != target || strings.Contains(target, ":") {
			return fmt.Errorf("invalid bind destination %q", target)
		}
		if _, exists := localBinds[target]; exists {
			return fmt.Errorf("duplicate bind mapping for %s", target)
		}
		if !filepath.IsAbs(local) {
			return fmt.Errorf("expected an absolute local path for %s", target)
		}
		path, err := filepath.EvalSymlinks(local)
		if err != nil {
			return err
		}
		info, err := os.Stat(path)
		if err != nil {
			return err
		}
		if strings.Contains(path, ":") {
			return fmt.Errorf("bind source %q contains the mount delimiter", path)
		}
		if !info.IsDir() && !info.Mode().IsRegular() {
			return fmt.Errorf("bind source %q must be a regular file or directory", local)
		}
		localBinds[target] = path
		args = args[3:]
	}
	if len(args) < 2 || len(args) > 3 || args[0] == "" || args[1] == "" {
		return errors.New(usage)
	}
	cli, err := dockerCLI()
	if err != nil {
		return err
	}
	peer := func(args2 ...string) *exec.Cmd {
		cmd := exec.Command(cli, append([]string{"--context", args[0]}, args2...)...)
		cmd.Stderr = os.Stderr
		return cmd
	}
	raw, err := peer("container", "inspect", "--format", "{{json .}}", "--", args[1]).Output()
	if err != nil {
		return err
	}
	var source struct {
		ID, Name, Image string
		Config          json.RawMessage
		HostConfig      map[string]any
		Mounts          []struct {
			Type, Name, Destination, Driver, Subpath, Propagation, Mode string
			RW                                                          bool
		}
		NetworkSettings struct{ Networks map[string]json.RawMessage }
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err = dec.Decode(&source); err != nil {
		return err
	}
	dest := strings.TrimPrefix(source.Name, "/")
	if len(args) == 3 {
		dest = args[2]
	}
	if !validName.MatchString(dest) {
		return fmt.Errorf("invalid destination container name %q", dest)
	}
	for _, m := range source.Mounts {
		if m.Type != "volume" && m.Subpath != "" {
			return fmt.Errorf("volume subpath at %s requires migration", m.Destination)
		}
		if m.Type == "bind" {
			if _, ok := localBinds[m.Destination]; !ok {
				return fmt.Errorf("source bind at %s requires --bind %s LOCAL_PATH", m.Destination, m.Destination)
			}
			for _, mode := range strings.Split(m.Mode, ",") {
				switch mode {
				case "", "rw", "ro", "rprivate":
				default:
					return fmt.Errorf("unsupported bind mode %q at %s", mode, m.Destination)
				}
			}
			if m.Propagation != "" && m.Propagation != "rprivate" {
				return fmt.Errorf("unsupported bind propagation %q at %s", m.Propagation, m.Destination)
			}
			continue
		}
		if m.Type != "tmpfs" && (m.Type != "volume" || m.Driver != "" && m.Driver != "local") {
			return fmt.Errorf("source uses %s storage; automatic migration of this mount type is unsupported", m.Type)
		}
	}
	var cfg spec
	if err = json.Unmarshal(source.Config, &cfg); err != nil {
		return err
	}
	cfg.HostConfig, err = importedHost(peer, source.Image, source.HostConfig)
	if err != nil {
		return err
	}
	// Docker inspect resolves both named and anonymous volume declarations.
	// Rebuild those from the actual mount names and per-destination access modes.
	actual := map[string]string{}
	for _, m := range source.Mounts {
		if m.Type == "volume" || m.Type == "bind" {
			actual[m.Destination] = m.Type
		}
	}
	for _, bind := range cfg.HostConfig.Binds {
		parts := strings.Split(bind, ":")
		target := parts[0]
		if len(parts) > 1 {
			target = parts[1]
		}
		if actual[target] == "" {
			return fmt.Errorf("missing source mount at %q", target)
		}
	}
	subpaths := map[string]string{}
	for _, m := range cfg.HostConfig.Mounts {
		if m.VolumeOptions != nil {
			subpaths[m.Target] = m.VolumeOptions.Subpath
		}
		if m.Type == "volume" && actual[m.Target] != "volume" {
			return fmt.Errorf("unsupported or unresolved source volume at %s", m.Target)
		}
		if m.Type == "bind" && actual[m.Target] != "bind" {
			return fmt.Errorf("unresolved source bind at %s", m.Target)
		}
	}
	for target := range localBinds {
		if actual[target] != "bind" {
			return fmt.Errorf("source has no bind mount at %s", target)
		}
	}
	if mounts, ok := source.HostConfig["Mounts"].([]any); ok {
		for _, entry := range mounts {
			m, _ := entry.(map[string]any)
			if m["Type"] != "bind" {
				continue
			}
			if consistency, _ := m["Consistency"].(string); consistency != "" && consistency != "consistent" && consistency != "default" {
				return fmt.Errorf("unsupported bind consistency %q at %v", consistency, m["Target"])
			}
			options, _ := m["BindOptions"].(map[string]any)
			for key, v := range options {
				if key == "CreateMountpoint" || key == "Propagation" && v == "rprivate" {
					continue
				}
				if specified(v) {
					return fmt.Errorf("unsupported bind option %s at %v", key, m["Target"])
				}
			}
		}
	}
	cfg.HostConfig.VolumesFrom = nil // The source engine has already resolved these into Mounts.
	cfg.HostConfig.Binds = nil
	cfg.HostConfig.Mounts = slices.DeleteFunc(cfg.HostConfig.Mounts, func(m mount) bool { return m.Type == "volume" || m.Type == "bind" })
	var volumes []string
	for _, m := range source.Mounts {
		if m.Type == "bind" {
			cfg.HostConfig.Mounts = append(cfg.HostConfig.Mounts, mount{Type: "bind", Source: localBinds[m.Destination], Target: m.Destination, ReadOnly: !m.RW})
			continue
		}
		if m.Type != "volume" {
			continue
		}
		if !validName.MatchString(m.Name) || !filepath.IsAbs(m.Destination) || filepath.Clean(m.Destination) != m.Destination || m.Destination == "/" {
			return fmt.Errorf("invalid source volume at %q", m.Destination)
		}
		if !slices.Contains(volumes, m.Name) {
			volumes = append(volumes, m.Name)
		}
		subpath := subpaths[m.Destination]
		if m.Subpath != "" {
			if subpath != "" && subpath != m.Subpath {
				return fmt.Errorf("conflicting volume subpaths at %s", m.Destination)
			}
			subpath = m.Subpath
		}
		cfg.HostConfig.Mounts = append(cfg.HostConfig.Mounts, mount{Type: "volume", Source: m.Name, Target: m.Destination, ReadOnly: !m.RW, VolumeOptions: &volumeOptions{NoCopy: true, Subpath: subpath}})
	}
	networks, err := importNetworkSettings(peer, &cfg, source.NetworkSettings.Networks)
	if err != nil {
		return err
	}
	if _, err = cfg.arguments(); err != nil {
		return err
	}
	platform, err := peer("image", "inspect", "--format", "{{.Os}}/{{.Architecture}}", "--", source.Image).Output()
	if err != nil {
		return err
	}
	arch, err := normalPlatform(strings.TrimSpace(string(platform)))
	if err != nil {
		return err
	}
	if err = ensureEngine(root); err != nil {
		return err
	}
	call := socketJSON(filepath.Join(root, "docker.sock"), 0)
	filters, _ := json.Marshal(map[string][]string{"name": {"^/" + regexp.QuoteMeta(dest) + "$"}})
	var existing []json.RawMessage
	if err = call("GET", "/containers/json?all=1&filters="+url.QueryEscape(string(filters)), nil, &existing); err != nil {
		return err
	}
	if len(existing) != 0 {
		return fmt.Errorf("container name %q already in use", dest)
	}
	archive, err := os.CreateTemp(root, ".container-import-*.tar")
	if err != nil {
		return err
	}
	defer os.Remove(archive.Name())
	export := peer("container", "export", "--", source.ID)
	export.Stdout = archive
	if err = errors.Join(export.Run(), archive.Close()); err != nil {
		return fmt.Errorf("export source filesystem: %w", err)
	}
	layer, err := tarball.LayerFromFile(archive.Name())
	if err != nil {
		return err
	}
	img, err := mutate.AppendLayers(empty.Image, layer)
	if err != nil {
		return err
	}
	meta, err := img.ConfigFile()
	if err != nil {
		return err
	}
	if err = json.Unmarshal(source.Config, &meta.Config); err != nil {
		return err
	}
	meta.Created = v1.Time{Time: time.Now().UTC()}
	meta.OS, meta.Architecture = "linux", strings.TrimPrefix(arch, "linux/")
	img, err = mutate.ConfigFile(img, meta)
	if err != nil {
		return err
	}
	ref, err := name.NewTag("codeyard-import/container:" + makeID())
	if err != nil {
		return err
	}
	dir := filepath.Join(root, "images")
	if err = os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	var staged []volumeImport
	for _, name := range volumes {
		var imp volumeImport
		if err := copyContextVolume(root, []string{args[0], name, name}, &imp); err != nil {
			return err
		}
		defer os.RemoveAll(filepath.Join(root, ".volume-import-"+imp.Token))
		staged = append(staged, imp)
	}
	lock, err := lockImages(root, false)
	if err != nil {
		return err
	}
	record, err := storeImage(dir, ref, img, "")
	lock.Close()
	if err != nil {
		return err
	}
	cfg.Image = record.ID
	var created struct{ ID string }
	err = call("POST", "/codeyard/import-container?"+url.Values{"name": {dest}, "platform": {arch}}.Encode(), struct {
		spec
		ImportedVolumes  []volumeImport
		ImportedNetworks []resourceRequest
	}{cfg, staged, networks}, &created)
	if err != nil {
		cleanup := socketJSON(filepath.Join(root, "docker.sock"), 30*time.Second)
		return errors.Join(err, cleanup("DELETE", "/images/"+ref.Name()+"?expectedID="+url.QueryEscape(record.ID), nil, nil))
	}
	fmt.Println(created.ID)
	return nil
}

func importNetworkSettings(peer importPeer, cfg *spec, points map[string]json.RawMessage) ([]resourceRequest, error) {
	var networks []resourceRequest
	mode := cfg.HostConfig.NetworkMode
	cfg.NetworkingConfig.EndpointsConfig = map[string]*endpoint{}
	for _, name := range slices.Sorted(maps.Keys(points)) {
		data := points[name]
		if name == "bridge" {
			var ep endpoint
			if err := json.Unmarshal(data, &ep); err != nil {
				return nil, err
			}
			if ep.MacAddress != "" {
				cfg.NetworkingConfig.EndpointsConfig[name] = &endpoint{MacAddress: ep.MacAddress}
			}
			continue
		}
		if name == "none" || name == "default" {
			continue
		}
		var ep struct {
			endpoint
			Links      []string
			DriverOpts map[string]string
			GwPriority int
			IPAMConfig *struct {
				IPv4Address, IPv6Address string
				LinkLocalIPs             []string
			}
		}
		if err := json.Unmarshal(data, &ep); err != nil {
			return nil, err
		}
		if len(ep.Links) > 0 || len(ep.DriverOpts) > 0 || ep.GwPriority != 0 || ep.IPAMConfig != nil && len(ep.IPAMConfig.LinkLocalIPs) > 0 {
			return nil, fmt.Errorf("unsupported endpoint options on network %s", name)
		}
		raw, err := peer("network", "inspect", "--format", "{{json .}}", "--", name).Output()
		if err != nil {
			return nil, err
		}
		var source struct {
			resourceRequest
			ID, Scope           string
			ConfigFrom          struct{ Network string }
			Ingress, ConfigOnly bool
		}
		if err := json.Unmarshal(raw, &source); err != nil {
			return nil, err
		}
		if source.Name != name || source.Driver != "bridge" || source.Scope != "local" || source.ConfigFrom.Network != "" || source.ConfigOnly || source.Ingress || ep.NetworkID != "" && source.ID != ep.NetworkID {
			return nil, fmt.Errorf("unsupported or changed source network %q", name)
		}
		// Some Docker daemons also report address-family flags as driver options.
		for key, enabled := range map[string]bool{"com.docker.network.enable_ipv4": source.EnableIPv4 == nil || *source.EnableIPv4, "com.docker.network.enable_ipv6": source.EnableIPv6} {
			if source.Options[key] == strconv.FormatBool(enabled) {
				delete(source.Options, key)
			}
		}
		if mode == source.ID {
			cfg.HostConfig.NetworkMode = name
		}
		requested := &endpoint{Aliases: ep.Aliases, MacAddress: ep.MacAddress}
		if ep.IPAMConfig != nil {
			requested.IPAMConfig = &addressRequest{ep.IPAMConfig.IPv4Address, ep.IPAMConfig.IPv6Address}
		}
		cfg.NetworkingConfig.EndpointsConfig[name] = requested
		networks = append(networks, source.resourceRequest)
	}
	if len(networks) > 0 {
		if _, ok := points["bridge"]; ok && cfg.NetworkingConfig.EndpointsConfig["bridge"] == nil {
			cfg.NetworkingConfig.EndpointsConfig["bridge"] = &endpoint{}
		}
	}
	switch cfg.HostConfig.NetworkMode {
	case "", "default", "bridge", "none":
	default:
		if _, ok := cfg.NetworkingConfig.EndpointsConfig[cfg.HostConfig.NetworkMode]; !ok {
			return nil, fmt.Errorf("source network mode %q requires migration", mode)
		}
	}
	return networks, nil
}
