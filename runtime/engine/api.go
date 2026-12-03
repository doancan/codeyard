package main

import (
	"codeyard/runtime/shared"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/google/go-containerregistry/pkg/name"
	"io"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const apiVersion = "1.48"

var versionPath = regexp.MustCompile(`^/v[0-9]+\.[0-9]+(/|$)`)
var validName = regexp.MustCompile(`^[a-zA-Z0-9][a-zA-Z0-9_.-]*$`)

type object = map[string]any

func reply(w http.ResponseWriter, code int, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	if value != nil {
		json.NewEncoder(w).Encode(value)
	}
}
func problem(w http.ResponseWriter, code int, err any) {
	reply(w, code, object{"message": fmt.Sprint(err)})
}
func decode(r *http.Request, v any) error {
	return json.NewDecoder(io.LimitReader(r.Body, 4<<20)).Decode(v)
}
func parseFilters(raw string) (map[string][]string, error) {
	filters := map[string][]string{}
	if raw == "" {
		return filters, nil
	}
	if err := json.Unmarshal([]byte(raw), &filters); err == nil && filters != nil {
		return filters, nil
	}
	var legacy map[string]map[string]bool
	if err := json.Unmarshal([]byte(raw), &legacy); err != nil || legacy == nil {
		return nil, fmt.Errorf("invalid filters")
	}
	filters = make(map[string][]string, len(legacy))
	for key, values := range legacy {
		filters[key] = nil
		for value, wanted := range values {
			if wanted {
				filters[key] = append(filters[key], value)
			}
		}
	}
	return filters, nil
}
func matchesContainerFilters(c *container, filters map[string][]string) bool {
	for key, values := range filters {
		found := false
		for _, v := range values {
			switch key {
			case "label":
				k, expected, withValue := strings.Cut(v, "=")
				actual, ok := c.Spec.Labels[k]
				if !ok || withValue && actual != expected {
					return false
				}
				found = true
			case "name":
				found = found || strings.Contains(c.Name, strings.Trim(v, "^/$"))
			case "id":
				found = found || strings.HasPrefix(c.ID, v)
			case "health":
				found = found || c.healthStatus() == v
			case "status":
				found = found || c.state() == v
			}
		}
		if !found {
			return false
		}
	}
	return true
}
func (e *engine) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := versionPath.ReplaceAllString(r.URL.Path, "/")
	method := r.Method
	q := r.URL.Query()
	if os.Getenv("CODEYARD_RUNTIME_TRACE") == "1" {
		fmt.Fprintln(os.Stderr, method, path, q.Get("all"), q.Get("filters"))
	}
	deletingImage := strings.HasPrefix(path, "/images/") && method == "DELETE"
	pruningImages := path == "/images/prune" && method == "POST"
	if (strings.HasPrefix(path, "/images/") && path != "/images/search") || path == "/commit" || path == "/build" || path == "/containers/create" || path == "/codeyard/import-container" || path == "/codeyard/inventory" || path == "/system/df" {
		lock, err := lockImages(e.root, deletingImage || pruningImages)
		if err != nil {
			if errors.Is(err, syscall.EWOULDBLOCK) {
				problem(w, 409, "image store is busy")
			} else {
				problem(w, 500, err)
			}
			return
		}
		defer lock.Close()
	}
	w.Header().Set("API-Version", apiVersion)
	w.Header().Set("OSType", "linux")
	switch {
	case path == "/events" && method == "GET":
		e.streamEvents(w, r)
	case path == "/codeyard/files" && method == "GET":
		e.browseFiles(w, r)
	case path == "/codeyard/import-volume" && method == "POST":
		e.publishImportedVolume(w, r)
	case path == "/codeyard/engine-wake" && method == "POST":
		if err := e.wakeSharedVM(); err != nil {
			problem(w, 500, err)
			return
		}
		w.WriteHeader(204)
	case path == "/codeyard/engine-status" && method == "GET":
		reply(w, 200, e.activity())
	case path == "/codeyard/inventory" && method == "GET":
		data, err := e.inventory()
		if err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 200, data)
	case path == "/codeyard/build-log" && method == "GET":
		id := q.Get("id")
		if len(id) != 64 || strings.Trim(id, "0123456789abcdef") != "" {
			problem(w, 400, "invalid build ID")
			return
		}
		data, err := os.ReadFile(buildLogPath(e.root, id))
		if errors.Is(err, os.ErrNotExist) {
			problem(w, 404, "build log unavailable")
			return
		}
		if err != nil {
			problem(w, 500, err)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		w.Write(data)
	case path == "/codeyard/build-cache" && method == "DELETE":
		e.pruneBuildDisk(w, r, true)
	case path == "/build/prune" && method == "POST":
		e.pruneBuildDisk(w, r, false)
	case path == "/codeyard/shutdown" && method == "POST":
		var expected []string
		confirm := q.Get("confirm") == "1"
		if confirm {
			if err := decode(r, &expected); err != nil {
				problem(w, 400, err)
				return
			}
			slices.Sort(expected)
		}
		e.mu.Lock()
		if confirm {
			var active []string
			for _, c := range e.containers {
				if c.Status == "running" {
					active = append(active, c.ID)
				}
			}
			slices.Sort(active)
			if !slices.Equal(active, expected) {
				e.mu.Unlock()
				problem(w, 409, "running containers changed")
				return
			}
		}
		if q.Get("hold") == "1" {
			if err := e.holdRestarts(); err != nil {
				e.mu.Unlock()
				problem(w, 500, err)
				return
			}
		}
		e.shuttingDown.Store(true)
		e.mu.Unlock()
		w.WriteHeader(204)
		w.(http.Flusher).Flush()
		e.stop()
	case path == "/_ping" && (method == "GET" || method == "HEAD"):
		if e.shuttingDown.Load() {
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
		w.Write([]byte("OK"))
	case path == "/version" && method == "GET":
		reply(w, 200, object{"Version": "0.1.0", "ApiVersion": apiVersion, "MinAPIVersion": "1.44", "Os": "linux", "Arch": defaultImageArch(), "Platform": object{"Name": "Codeyard Runtime"}})
	case path == "/system/df" && method == "GET":
		e.diskUsage(w, r)
	case path == "/info" && method == "GET":
		machine := "aarch64"
		if defaultImageArch() == "amd64" {
			machine = "x86_64"
		}
		cpus, memory, err := e.vmCapacity()
		if err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 200, object{"Name": "Codeyard Runtime", "OSType": "linux", "Architecture": machine, "ServerVersion": "0.1.0", "OperatingSystem": "Codeyard Runtime", "NCPU": cpus, "MemTotal": memory})
	case path == "/auth" && method == "POST":
		registryLogin(e.root, w, r)
	case path == "/build" && method == "POST":
		e.buildImage(w, r)
	case pruningImages:
		e.pruneImages(w, r)
	case deletingImage:
		e.removeImage(w, strings.TrimPrefix(path, "/images/"), q.Get("expectedID"))
	case method == "GET" && (path == "/images/get" || strings.HasPrefix(path, "/images/") && strings.HasSuffix(path, "/get")):
		refs := q["names"]
		if path != "/images/get" {
			refs = []string{strings.TrimSuffix(strings.TrimPrefix(path, "/images/"), "/get")}
		}
		platforms, err := parseArchivePlatforms(q["platform"])
		if err != nil {
			problem(w, 400, err)
			return
		}
		e.saveImages(w, refs, platforms)
	case path == "/commit" && method == "POST":
		e.commitImage(w, r)
	case path == "/images/search" && method == "GET":
		searchImages(w, r)
	case path == "/images/json" && method == "GET":
		e.listImages(w, r)
	case path == "/images/load" && method == "POST":
		e.loadArchive(w, r)
	case path == "/images/create" && method == "POST":
		image := q.Get("fromImage")
		if tag := q.Get("tag"); tag != "" {
			if strings.HasPrefix(tag, "sha256:") {
				image += "@" + tag
			} else {
				image += ":" + tag
			}
		}
		auth, err := registryAuth(r.Header.Get("X-Registry-Auth"))
		if err != nil {
			problem(w, 400, err)
			return
		}
		var progress *pullProgress
		if q.Get("progress") == "1" {
			w.Header().Set("Content-Type", "application/x-ndjson")
			progress = &pullProgress{w: w, ctx: r.Context()}
			progress.phase("Resolving", 0)
		}
		record, err := pullPlatform(r.Context(), filepath.Join(e.root, "images"), image, true, auth, q.Get("platform"), progress)
		if err != nil {
			if progress != nil {
				json.NewEncoder(w).Encode(object{"error": err.Error()})
			} else {
				problem(w, 502, err)
			}
			return
		}
		e.imageEvent(record, "pull", image)
		ready := object{"status": "Image ready", "id": record.ID}
		if progress != nil {
			json.NewEncoder(w).Encode(ready)
		} else {
			reply(w, 200, ready)
		}
		if record.pulledDigest != "" {
			json.NewEncoder(w).Encode(object{"status": "Digest: " + record.pulledDigest})
		}
	case strings.HasPrefix(path, "/images/") && method == "POST" && (strings.HasSuffix(path, "/tag") || strings.HasSuffix(path, "/push")):
		source := strings.TrimPrefix(path, "/images/")
		split := strings.LastIndexByte(source, '/')
		source, action := source[:split], source[split+1:]
		repo := source
		if action == "tag" {
			repo = q.Get("repo")
		}
		if tag := q.Get("tag"); tag != "" {
			repo += ":" + tag
		}
		target, err := name.NewTag(repo)
		if err != nil {
			problem(w, 400, err)
			return
		}
		dir := filepath.Join(e.root, "images")
		if action == "tag" {
			record, err := tagImage(dir, source, target)
			if err != nil {
				problem(w, 400, err)
				return
			}
			e.imageEvent(record, "tag", target.Name())
			w.WriteHeader(201)
			return
		}
		auth, err := registryAuth(r.Header.Get("X-Registry-Auth"))
		if err != nil {
			problem(w, 400, err)
			return
		}
		record, digest, err := pushImage(r.Context(), dir, target, auth)
		if err != nil {
			problem(w, 502, err)
			return
		}
		e.imageEvent(record, "push", target.Name())
		reply(w, 200, object{"status": digest, "aux": object{"Digest": digest, "Tag": target.TagStr()}})
	case strings.HasPrefix(path, "/images/") && strings.HasSuffix(path, "/history") && method == "GET":
		dir := filepath.Join(e.root, "images")
		ref := strings.TrimSuffix(strings.TrimPrefix(path, "/images/"), "/history")
		record, err := readImage(dir, ref)
		if err != nil {
			problem(w, 404, err)
			return
		}
		platform, err := historyPlatform(q["platform"])
		if err != nil {
			problem(w, 400, err)
			return
		}
		rows, err := imageHistory(dir, record, platform)
		if errors.Is(err, errHistoryPlatform) {
			problem(w, 404, err)
			return
		}
		if err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 200, rows)
	case strings.HasPrefix(path, "/images/") && strings.HasSuffix(path, "/json") && method == "GET":
		image := strings.TrimSuffix(strings.TrimPrefix(path, "/images/"), "/json")
		record, err := readImage(filepath.Join(e.root, "images"), image)
		if err != nil {
			problem(w, 404, err)
			return
		}
		layers := []string{}
		details := object{"Id": record.ID, "Config": record.dockerConfig(), "Architecture": strings.TrimPrefix(record.platform(), "linux/"), "Os": "linux", "Size": record.Size, "Created": "", "Comment": "", "Author": ""}
		if record.PullMirror != "" {
			details["CodeyardPullMirror"] = record.PullMirror
		}
		if record.Manifest != "" || record.ID == bundledAlpineID {
			img, err := cachedOCIImage(filepath.Join(e.root, "images"), record)
			if err != nil {
				problem(w, 500, err)
				return
			}
			cfg, err := img.ConfigFile()
			if err != nil {
				problem(w, 500, err)
				return
			}
			details["Author"] = cfg.Author
			if !cfg.Created.IsZero() {
				details["Created"] = cfg.Created.Format(time.RFC3339Nano)
			}
			if n := len(cfg.History); n > 0 {
				details["Comment"] = cfg.History[n-1].Comment
			}
			if cfg.Variant != "" {
				details["Variant"] = cfg.Variant
			}
			if cfg.OSVersion != "" {
				details["OsVersion"] = cfg.OSVersion
			}
			for _, digest := range cfg.RootFS.DiffIDs {
				layers = append(layers, digest.String())
			}
		}
		summaries, err := localImageSummaries(filepath.Join(e.root, "images"), record.ID)
		if err != nil {
			problem(w, 500, err)
			return
		}
		summary := summaries[record.ID]
		if summary == nil {
			problem(w, 404, "image no longer exists")
			return
		}
		details["RepoTags"] = summary.RepoTags
		details["RepoDigests"] = summary.RepoDigests
		details["RootFS"] = object{"Type": "layers", "Layers": layers}
		reply(w, 200, details)
	case strings.HasPrefix(path, "/networks") || strings.HasPrefix(path, "/volumes"):
		e.resource(w, r, path)
	case (path == "/containers/create" || path == "/codeyard/import-container") && method == "POST":
		var request struct {
			spec
			ImportedVolumes  []volumeImport
			ImportedNetworks []resourceRequest
		}
		if err := decode(r, &request); err != nil {
			problem(w, 400, err)
			return
		}
		s := request.spec
		if (len(request.ImportedVolumes) > 0 || len(request.ImportedNetworks) > 0) && path != "/codeyard/import-container" {
			problem(w, 400, "unexpected import resources")
			return
		}
		if port, set := s.Labels[domainPortLabel]; set {
			if n, err := strconv.ParseUint(port, 10, 16); err != nil || n == 0 {
				problem(w, 400, domainPortLabel+" must be a TCP port between 1 and 65535")
				return
			}
		}
		if name, set := s.Labels[httpsNameLabel]; set && !validHTTPSName(name) {
			problem(w, 400, httpsNameLabel+" must contain a valid relative DNS name")
			return
		}
		platform, err := normalPlatform(q.Get("platform"))
		if err != nil {
			problem(w, 400, err)
			return
		}
		img, err := readImage(filepath.Join(e.root, "images"), s.Image)
		if errors.Is(err, errAmbiguousImage) {
			problem(w, 409, err)
			return
		}
		if err == nil && q.Get("platform") != "" && img.platform() != platform {
			problem(w, 404, "No such image for "+platform)
			return
		}
		if err != nil {
			problem(w, 404, "No such image: "+s.Image)
			return
		}
		if s.HostConfig.ShmSize == 0 {
			s.HostConfig.ShmSize = defaultShmSize
		}
		s.resolveCommand(img.Config)
		if s.WorkingDir == "" {
			s.WorkingDir = img.Config.WorkingDir
		}
		if s.WorkingDir != "" && !filepath.IsAbs(s.WorkingDir) {
			problem(w, 400, "working directory must be absolute")
			return
		}
		if len(s.Entrypoint) == 0 && len(s.Cmd) == 0 {
			problem(w, 400, "no command specified")
			return
		}
		for port := range img.Config.ExposedPorts {
			if s.ExposedPorts == nil {
				s.ExposedPorts = map[string]struct{}{}
			}
			s.ExposedPorts[port] = struct{}{}
		}
		if s.StopSignal == "" {
			s.StopSignal = img.Config.StopSignal
		}
		if _, err := s.arguments(); err != nil {
			problem(w, 400, err)
			return
		}
		for path := range img.Config.Volumes {
			if s.Volumes == nil {
				s.Volumes = map[string]struct{}{}
			}
			s.Volumes[path] = struct{}{}
		}
		s.Healthcheck = s.Healthcheck.inherit(img.dockerConfig().Healthcheck)
		if err := s.Healthcheck.validate(); err != nil {
			problem(w, 400, err)
			return
		}
		id := makeID()
		if s.Hostname == "" {
			s.Hostname = id[:12]
		}
		for _, value := range []string{s.Hostname, s.Domainname} {
			if value != "" && (len(value) > 64 || !validName.MatchString(value)) {
				problem(w, 400, "hostname and domainname must be valid host names of at most 64 bytes")
				return
			}
		}
		name := strings.TrimPrefix(q.Get("name"), "/")
		if name == "" {
			name = "codeyard-" + id[:12]
		}
		if !validName.MatchString(name) {
			problem(w, 400, "invalid container name")
			return
		}
		e.mu.Lock()
		defer e.mu.Unlock()
		if holder := e.exactContainer(name); holder != nil {
			problem(w, 409, containerNameConflict(name, holder.ID))
			return
		}
		c := &container{HealthShell: img.Config.Shell, ID: id, Name: name, Status: "created", Spec: s, ImageID: img.ID, Created: time.Now().UTC(), done: make(chan struct{}), changed: make(chan struct{})}
		var createdNetworks []*projectNetwork
		defer func() {
			if e.containers[c.ID] != c {
				for _, n := range createdNetworks {
					if err := e.removeNetwork(n); err != nil {
						fmt.Fprintln(os.Stderr, "rolling back imported network:", err)
					}
				}
			}
		}()
		for _, request := range request.ImportedNetworks {
			if _, ok := s.NetworkingConfig.EndpointsConfig[request.Name]; !ok || request.Name == "bridge" || request.Name == "none" || request.Name == "default" {
				problem(w, 400, "invalid imported network attachment")
				return
			}
			n, status, err := e.createProjectNetwork(request, true)
			if err != nil {
				problem(w, status, err)
				return
			}
			if status == 201 {
				createdNetworks = append(createdNetworks, n)
			}
		}
		c.Backend = s.Labels["io.codeyard.runtime"]
		if c.Backend == "" && c.joinsNetwork() {
			if peer := e.lookup(c.networkPeer()); peer != nil {
				c.Backend = peer.Backend
			}
		}
		if s.buildxWorker() || (c.Backend == "" && s.HostConfig.NetworkMode == "host") {
			c.Backend = "dedicated"
		}
		if runtime.GOOS == "linux" {
			if c.Backend == "" {
				c.Backend = "dedicated"
			}
		}
		if c.Backend == "" {
			c.Backend = "shared"
			// Preserve connectivity when adding a service to a pre-upgrade project.
			names := []string{s.HostConfig.NetworkMode}
			for name := range s.NetworkingConfig.EndpointsConfig {
				names = append(names, name)
			}
			for _, name := range names {
				if n, _ := e.resolveNetwork(name); n != nil && n.Name != "bridge" {
					for _, peer := range e.containers {
						if peer.NetworkID == n.ID && !peer.sharedGuest() {
							c.Backend = "dedicated"
							break
						}
					}
				}
			}
		}
		if len(s.HostConfig.VolumesFrom) != 0 {
			if err := e.inheritMounts(c); err != nil {
				problem(w, 400, err)
				return
			}
			if _, err := c.Spec.arguments(); err != nil {
				problem(w, 400, err)
				return
			}
		}
		if c.Backend == "native" {
			if err := validateNativeContainer(c, img); err != nil {
				problem(w, 400, err)
				return
			}
		} else if c.Backend != "shared" && c.Backend != "dedicated" {
			problem(w, 400, "unknown Codeyard runtime mode")
			return
		}
		if s.HostConfig.ReadonlyRootfs && (!c.supportsWorkloadControls() || s.Labels[machineLabel] != "") {
			problem(w, 400, "read-only roots require an application container")
			return
		}
		if !c.supportsWorkloadControls() && (s.HostConfig.CPUShares != 0 || s.HostConfig.NanoCPUs != 0 || s.HostConfig.Memory != 0 || s.HostConfig.PidsLimit != nil && *s.HostConfig.PidsLimit > 0) {
			problem(w, 400, "resource limits are unavailable for system workloads")
			return
		}
		if err = c.assignAnonymousVolumes(); err != nil {
			problem(w, 400, err)
			return
		}
		// Give a new application its own supervised VM so a later
		// workload can join its network namespace without replacing PID 1.
		privateGuest := runtime.GOOS == "darwin" || runtime.GOOS == "linux" && runtime.GOARCH == "arm64" && img.platform() == "linux/arm64"
		if privateGuest && c.Backend == "dedicated" && !c.joinsNetwork() &&
			len(c.mounts()) <= len(e.shared.binds) && e.groupCompatible(c) == nil {
			c.PeerGroup = c.ID
		}
		if err = e.assignNetwork(c); err != nil {
			problem(w, 400, err)
			return
		}
		if err = e.assignBridgeLinks(c); err != nil {
			problem(w, 400, err)
			return
		}
		if c.Backend == "native" && !c.joinsNetwork() && c.Spec.HostConfig.NetworkMode != "none" && c.Spec.HostConfig.NetworkMode != "host" {
			if c.NetworkID == "" {
				problem(w, 400, "native networking requires none or a bridge")
				return
			}
			if os.Geteuid() != 0 {
				problem(w, 400, "native bridge networking requires a privileged Linux engine")
				return
			}
		}
		defer func() {
			if e.containers[c.ID] != c {
				_ = e.removeAnonymousVolumes(c)
			}
		}()
		var installed []volume
		defer func() {
			if e.containers[c.ID] != c {
				for _, v := range installed {
					if _, err := e.removeVolume(v); err != nil {
						fmt.Fprintln(os.Stderr, "rolling back imported volume:", err)
					}
				}
			}
		}()
		for _, imp := range request.ImportedVolumes {
			v, status, err := e.installImportedVolume(imp)
			if err != nil {
				problem(w, status, err)
				return
			}
			installed = append(installed, v)
		}
		for _, m := range c.mounts() {
			if m.Type == "volume" {
				if !validName.MatchString(m.Source) {
					problem(w, 400, "invalid volume name")
					return
				}
				if _, err := e.ensureVolume(m.Source, nil, nil, c.AnonymousVolumes[m.Source]); err != nil {
					problem(w, 500, err)
					return
				}
			}
		}
		if err = e.prepareVolumes(c, img); err != nil {
			problem(w, 500, err)
			return
		}
		if err = os.Mkdir(e.path(c, ""), 0700); err == nil {
			err = os.WriteFile(e.path(c, "log"), nil, 0600)
		}
		if err == nil {
			err = e.save(c)
		}
		if err != nil {
			os.RemoveAll(e.path(c, ""))
			problem(w, 500, err)
			return
		}
		e.containers[id] = c
		if err = e.updateHosts(c); err != nil {
			e.remove(c, true)
			problem(w, 500, err)
			return
		}
		if err = e.activatePeerOwner(c); err != nil {
			e.remove(c, true)
			problem(w, 500, err)
			return
		}
		e.emit(c, "create")
		reply(w, 201, object{"Id": id, "Warnings": []string{}})
	case path == "/containers/prune" && method == "POST":
		e.pruneContainers(w, r)
	case path == "/containers/json" && method == "GET":
		e.listContainers(w, r)
	case strings.HasPrefix(path, "/exec/"):
		e.execAction(w, r, strings.TrimPrefix(path, "/exec/"))
	case strings.HasPrefix(path, "/containers/"):
		key, action, _ := strings.Cut(strings.TrimPrefix(path, "/containers/"), "/")
		e.containerAction(w, r, key, action)
	default:
		problem(w, 501, "unsupported Codeyard Runtime endpoint: "+method+" "+path)
	}
}

func (e *engine) containerAction(w http.ResponseWriter, r *http.Request, key, action string) {
	e.mu.Lock()
	c := e.lookup(key)
	if c == nil {
		e.mu.Unlock()
		problem(w, 404, "No such container: "+key)
		return
	}
	if (c.restarting || c.snapshotting || c.archiveDone != nil) && (r.Method == "DELETE" || r.Method == "POST" && action != "wait") {
		e.mu.Unlock()
		problem(w, 409, "container lifecycle operation in progress")
		return
	}
	if r.Method == "DELETE" && r.URL.Query().Has("link") {
		unlink, err := strconv.ParseBool(r.URL.Query().Get("link"))
		if err != nil {
			e.mu.Unlock()
			problem(w, 400, "invalid link flag")
			return
		}
		if unlink {
			defer e.mu.Unlock()
			if action == "" {
				problem(w, 409, "cannot remove the default link name of the container")
				return
			}
			status, err := e.removeBridgeLink(c, action)
			if err != nil {
				problem(w, status, err)
				return
			}
			w.WriteHeader(204)
			return
		}
	}
	switch r.Method + " " + action {
	case "GET codeyard-finder-path":
		id, running := c.ID, c.Status == "running" && !c.Paused
		e.mu.Unlock()
		if !running || e.finderDirectory == nil {
			problem(w, 409, "Finder is unavailable for this container")
			return
		}
		root := e.finderDirectory()
		if root == "" {
			problem(w, 409, "Finder volume is not mounted")
			return
		}
		path := r.URL.Query().Get("path")
		if !filepath.IsAbs(path) || filepath.Clean(path) != path || strings.ContainsRune(path, 0) {
			problem(w, 400, "invalid container path")
			return
		}
		// The hidden ID alias continues to identify this container across renames.
		target := filepath.Join(root, "@"+id, path)
		if _, err := os.Lstat(target); err != nil {
			problem(w, 404, err)
			return
		}
		reply(w, 200, target)
	case "POST resize":
		socket, id, running := c.control, c.ID, c.Status == "running" && c.Spec.Tty
		e.mu.Unlock()
		if !running {
			problem(w, 409, "resize requires a running terminal")
			return
		}
		rows, err1 := strconv.ParseUint(r.URL.Query().Get("h"), 10, 16)
		cols, err2 := strconv.ParseUint(r.URL.Query().Get("w"), 10, 16)
		if err1 != nil || err2 != nil {
			problem(w, 400, "invalid terminal size")
			return
		}
		if _, err := sendWorkloadControl(r.Context(), socket, id, shared.Control{Action: "resize", Size: [2]uint16{uint16(rows), uint16(cols)}}); err != nil {
			problem(w, 503, err)
			return
		}
		w.WriteHeader(200)
	case "POST codeyard-usb":
		if !c.supportsUSB() {
			e.mu.Unlock()
			problem(w, 409, "USB changes require a running dedicated Linux application container")
			return
		}
		c.usbRequested = true
		target := usbAssignment{monitor: filepath.Join(filepath.Dir(c.control), "usb.sock"), done: c.done}
		if c.PeerGroup != "" {
			target.vmExited = e.guestMachine(c).exited
		}
		e.mu.Unlock()
		if err := e.changeUSB(target, r.URL.Query().Get("action"), r.URL.Query().Get("port")); err != nil {
			problem(w, 400, err)
			return
		}
		w.WriteHeader(204)
	case "POST codeyard-https":
		defer e.mu.Unlock()
		addr, err := e.localHTTPS(c, r.URL.Query().Get("port"))
		if err != nil {
			problem(w, 409, err)
			return
		}
		reply(w, 200, object{"URL": addr, "CA": filepath.Join(e.root, "https-ca", "ca.pem")})
	case "GET changes":
		e.containerChanges(w, r, c)
	case "POST restart", "POST pause", "POST unpause", "POST update", "GET top":
		defer e.mu.Unlock()
		e.workloadAction(w, r, c, action)
	case "POST rename":
		defer e.mu.Unlock()
		next := strings.TrimPrefix(r.URL.Query().Get("name"), "/")
		if !validName.MatchString(next) {
			problem(w, 400, "invalid container name")
			return
		}
		if next == c.Name {
			problem(w, 400, "Renaming a container with the same name as its current name")
			return
		}
		if other := e.exactContainer(next); other != nil && other != c {
			problem(w, 409, containerNameConflict(next, other.ID))
			return
		}
		previous := c.Name
		previousHost := localHostname(c)
		c.Name = next
		if err := e.save(c); err != nil {
			c.Name = previous
			problem(w, 500, err)
			return
		}
		if err := e.updateHosts(c); err != nil {
			c.Name = previous
			_ = e.save(c)
			_ = e.updateHosts(c)
			problem(w, 500, err)
			return
		}
		if previousHost != localHostname(c) {
			c.closeHTTPS()
			if c.Status == "running" {
				e.restoreHTTPS(c)
			}
		}
		e.emit(c, "rename", map[string]string{"oldName": "/" + previous})
		w.WriteHeader(204)
	case "GET json":
		defer e.mu.Unlock()
		state := object{"Restarting": c.retry != nil, "Status": c.state(), "Paused": c.Paused, "Running": c.Status == "running" || c.retry != nil, "OOMKilled": c.OOMKilled, "ExitCode": c.ExitCode, "StartedAt": c.Started, "FinishedAt": c.Finished}
		if c.Backend == "native" && c.Status == "running" {
			if pid, err := nativePID(e.path(c, "")); err == nil {
				state["Pid"] = pid
			}
		}
		if c.Health != nil {
			state["Health"] = c.Health
		}
		config := c.Spec
		if len(c.InheritedMounts) > 0 {
			config.HostConfig.Mounts = slices.DeleteFunc(slices.Clone(config.HostConfig.Mounts), func(m mount) bool {
				return c.InheritedMounts[m.Target]
			})
		}
		config.HostConfig.Links = e.inspectBridgeLinks(c)
		command := append(append([]string{}, config.Entrypoint...), config.Cmd...)
		path := ""
		args := []string{}
		if len(command) > 0 {
			path, args = command[0], command[1:]
		}
		reply(w, 200, object{"Id": c.ID, "Name": "/" + c.Name, "Created": c.Created, "Image": c.ImageID, "Path": path, "Args": args, "Config": config, "HostConfig": config.HostConfig,
			"ExecIDs":         e.containerExecIDs(c),
			"RestartCount":    c.RestartCount,
			"State":           state,
			"NetworkSettings": object{"Ports": c.publishedPorts(), "Networks": e.networksFor(c)}, "Mounts": mountSummary(c)})
	case "POST start":
		defer e.mu.Unlock()
		if c.Status == "running" || c.retry != nil {
			w.WriteHeader(304)
			return
		}
		if err := e.manualStart(c); err != nil {
			problem(w, 500, err)
			return
		}
		w.WriteHeader(204)
	case "POST wait":
		var result *waitResult
		switch r.URL.Query().Get("condition") {
		case "", "not-running":
			if c.Status != "running" && c.retry == nil {
				code := c.ExitCode
				e.mu.Unlock()
				reply(w, 200, object{"StatusCode": code})
				return
			}
			result = waitFor(&c.notRunning)
		case "next-exit":
			result = waitFor(&c.nextExit)
		case "removed":
			result = waitFor(&c.removed)
		default:
			e.mu.Unlock()
			problem(w, 400, "invalid wait condition")
			return
		}
		e.mu.Unlock()
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(200)
		w.(http.Flusher).Flush()
		select {
		case <-result.ready:
			json.NewEncoder(w).Encode(object{"StatusCode": result.code})
		case <-r.Context().Done():
		}
	case "POST stop", "POST kill":
		var grace time.Duration
		var err error
		signal := 15
		if action == "stop" {
			grace, signal, err = stopOptions(r, c)
			if err != nil {
				e.mu.Unlock()
				problem(w, 400, err)
				return
			}
		}
		if action == "kill" {
			signal, err = linuxSignal(r.URL.Query().Get("signal"))
			if err != nil {
				e.mu.Unlock()
				problem(w, 400, err)
				return
			}
			if c.signal == nil && (c.retry == nil || signal != 9 && signal != c.Spec.stopSignal()) {
				e.mu.Unlock()
				problem(w, 409, "container is not running")
				return
			}
		}
		if c.signal == nil {
			if c.retry != nil {
				c.ManuallyStopped = true
				if err := e.save(c); err != nil {
					c.ManuallyStopped = false
					e.mu.Unlock()
					problem(w, 500, err)
					return
				}
				c.cancelRetry()
				e.mu.Unlock()
				w.WriteHeader(204)
				return
			}
			e.mu.Unlock()
			w.WriteHeader(304)
			return
		}
		if action == "stop" {
			err = e.stopWorkload(c, grace, signal)
		} else if signal == 9 || signal == 15 || c.supportsWorkloadControls() {
			err = e.sendLinuxSignal(c, signal)
		} else {
			e.mu.Unlock()
			problem(w, 409, "this workload accepts only TERM and KILL")
			return
		}
		if err == nil {
			if action == "kill" {
				e.emit(c, "kill", map[string]string{"signal": strconv.Itoa(signal)})
			}
			if action == "stop" || signal == 9 || signal == c.Spec.stopSignal() {
				c.ManuallyStopped = true
				if saveErr := e.save(c); saveErr != nil {
					e.mu.Unlock()
					problem(w, 500, saveErr)
					return
				}
			}
		}
		done := c.done
		e.mu.Unlock()
		if err != nil && !errors.Is(err, os.ErrProcessDone) {
			problem(w, 500, err)
			return
		}
		if action == "kill" && signal != 9 {
			w.WriteHeader(204)
			return
		}
		select {
		case <-done:
			if action == "stop" {
				e.mu.Lock()
				e.emit(c, "stop")
				e.mu.Unlock()
			}
			w.WriteHeader(204)
		case <-r.Context().Done():
		}
	case "DELETE ":
		if c.Status == "running" {
			if r.URL.Query().Get("force") != "1" && r.URL.Query().Get("force") != "true" {
				e.mu.Unlock()
				problem(w, 409, "container is running")
				return
			}
			c.ManuallyStopped = true
			_ = c.signal(syscall.SIGKILL)
			done := c.done
			e.mu.Unlock()
			<-done
			e.mu.Lock()
		}
		defer e.mu.Unlock()
		if err := e.remove(c, c.Spec.HostConfig.AutoRemove || r.URL.Query().Get("v") == "1" || r.URL.Query().Get("v") == "true"); err != nil {
			problem(w, 500, err)
			return
		}
		w.WriteHeader(204)
	case "HEAD archive", "GET archive", "PUT archive", "GET export":
		export := action == "export"
		var preserveOwner bool
		if raw := r.URL.Query().Get("copyUIDGID"); r.Method == "PUT" && raw != "" {
			var err error
			preserveOwner, err = strconv.ParseBool(raw)
			if err != nil {
				e.mu.Unlock()
				problem(w, 400, "invalid copyUIDGID value")
				return
			}
		}
		if export && c.Backend == "native" && c.Status == "running" {
			bundle := e.path(c, "native-bundle")
			e.mu.Unlock()
			nativeBundleFiles(w, r, bundle, false, true)
			return
		}
		if c.Status == "running" && (!c.Paused || export) {
			socket := c.control
			id, stopped, dedicated := c.ID, c.done, !c.sharedGuest()
			e.mu.Unlock()
			if dedicated {
				if err := awaitGuest(r.Context(), socket, stopped); err != nil {
					problem(w, 503, err)
					return
				}
			}
			liveArchive(w, r, shared.Request{ID: id, Export: export}, socket, preserveOwner)
			return
		}
		if c.Status != "running" {
			if r.Method == "PUT" && c.Spec.HostConfig.ReadonlyRootfs && c.archiveRootOnly() {
				e.mu.Unlock()
				problem(w, 409, "container filesystem is read-only")
				return
			}
			release, err := e.beginOfflineArchive(c)
			if err != nil {
				e.mu.Unlock()
				problem(w, 409, err)
				return
			}
			if !export {
				err = e.preparePendingVolumes(c)
			}
			e.mu.Unlock()
			defer release()
			if err != nil {
				problem(w, 409, err)
				return
			}
			if c.Backend == "native" {
				bundle, err := e.nativeBundle(c)
				if err != nil {
					problem(w, 500, err)
					return
				}
				if !export && !c.archiveRootOnly() {
					serveFileArchive(w, r, preserveOwner, func(method, file string, in io.Reader, out io.Writer) (bool, error) {
						return nativeVolumeTransfer(r.Context(), bundle, method, file, in, out)
					})
				} else {
					nativeBundleFiles(w, r, bundle, preserveOwner, export)
				}
				return
			}
			status, err := e.withOfflineArchive(r.Context(), c, export, func(req shared.Request, socket string) error {
				liveArchive(w, r, req, socket, preserveOwner)
				return nil
			})
			if err != nil {
				problem(w, status, err)
			}
			return
		}
		e.mu.Unlock()
		problem(w, 409, "archive access requires an unpaused container")
	case "POST exec":
		defer e.mu.Unlock()
		if c.control == "" && c.Status == "running" {
			problem(w, 501, "this backend has no guest exec channel")
			return
		}
		e.createExec(w, r, c)
	case "GET stats":
		if c.control == "" && c.Status == "running" {
			e.mu.Unlock()
			problem(w, 501, "this backend has no guest statistics channel")
			return
		}
		if c.Status != "running" {
			e.mu.Unlock()
			problem(w, 409, "stats require a running container")
			return
		}
		id, name, control := c.ID, c.Name, c.control
		e.mu.Unlock()
		e.containerStats(w, r, id, name, control)
	case "GET logs":
		path := e.path(c, "log")
		e.mu.Unlock()
		if offset := r.URL.Query().Get("codeyard-offset"); offset != "" {
			start, err := strconv.ParseInt(offset, 10, 64)
			if err != nil || start < 0 {
				problem(w, 400, "invalid log offset")
				return
			}
			file, err := os.Open(path)
			if os.IsNotExist(err) {
				w.Header().Set("X-Codeyard-Log-Offset", "0")
				w.WriteHeader(200)
				return
			}
			if err != nil {
				problem(w, 500, err)
				return
			}
			defer file.Close()
			info, err := file.Stat()
			if err != nil {
				problem(w, 500, err)
				return
			}
			if start > info.Size() {
				start = 0
			}
			w.Header().Set("Content-Type", "application/vnd.docker.raw-stream")
			w.Header().Set("X-Codeyard-Log-Offset", strconv.FormatInt(start, 10))
			_, _ = io.Copy(w, io.NewSectionReader(file, start, info.Size()-start))
			return
		}
		w.Header().Set("Content-Type", "application/vnd.docker.raw-stream")
		options, err := parseLogOptions(r.URL.Query())
		if err != nil {
			problem(w, 400, err)
			return
		}
		if options.filtered() || c.Spec.Tty {
			if err := e.filteredLogs(c, w, r.Context(), options); err != nil && r.Context().Err() == nil {
				fmt.Fprintln(os.Stderr, "read container log:", err)
			}
			return
		}
		_ = e.stream(c, w, options.follow, r.Context().Done())
	case "POST attach":
		file, err := os.Open(e.path(c, "log"))
		if err == nil && r.URL.Query().Get("logs") != "1" {
			_, err = file.Seek(0, io.SeekEnd)
		}
		if err != nil {
			if file != nil {
				file.Close()
			}
			e.mu.Unlock()
			problem(w, 500, err)
			return
		}
		defer file.Close()
		end := waitFor(&c.nextExit).ready
		var input *io.PipeWriter
		if r.URL.Query().Get("stdin") == "1" && c.Spec.OpenStdin {
			input = c.inputPipe().writer
		}
		once := c.Spec.StdinOnce
		e.mu.Unlock()
		conn, rw, err := w.(http.Hijacker).Hijack()
		if err != nil {
			return
		}
		defer conn.Close()
		fmt.Fprint(rw, "HTTP/1.1 101 UPGRADED\r\nContent-Type: application/vnd.docker.raw-stream\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n")
		if err := rw.Flush(); err != nil {
			return
		}
		stop := r.Context().Done()
		if input != nil {
			// The client's write-half close ends stdin. Keep its read half
			// attached until the workload has emitted its final output.
			stop = nil
			go func() {
				io.Copy(input, rw.Reader)
				if once {
					input.Close()
				}
			}()
		}
		_ = e.streamLog(c, file, conn, true, stop, end)
	default:
		e.mu.Unlock()
		problem(w, 501, "unsupported container action: "+action)
	}
}

func serve(root string, args []string) error {
	path := filepath.Join(root, "docker.sock")
	if len(args) > 1 {
		return fmt.Errorf("usage: codeyard-runtime serve [SOCKET]")
	}
	if len(args) == 1 {
		path = args[0]
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	lock, err := os.OpenFile(filepath.Join(root, "engine.lock"), os.O_RDWR|os.O_CREATE, 0600)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return fmt.Errorf("another Codeyard Runtime server owns this store: %w", err)
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	if stopped, err := engineStopped(root); err != nil {
		return err
	} else if stopped {
		closeMenuPipe := startMenu(exe, root, path, true)
		closeMenuPipe()
		return nil
	}
	if info, err := os.Lstat(path); err == nil {
		if info.Mode()&os.ModeSocket == 0 {
			return fmt.Errorf("socket path already exists: %s", path)
		}
		probe, err := net.DialTimeout("unix", path, time.Second)
		if err == nil {
			probe.Close()
			return fmt.Errorf("socket already in use")
		}
		if err := os.Remove(path); err != nil {
			return err
		}
	}
	syscall.Umask(0077)
	listener, err := net.Listen("unix", path)
	if err != nil {
		return err
	}
	defer listener.Close()
	e := &engine{root: root, runner: filepath.Join(filepath.Dir(exe), "codeyard-runtime"), containers: make(map[string]*container)}
	defer e.closeGuests()
	if err := e.load(); err != nil {
		return err
	}
	if err := e.loadNetworks(); err != nil {
		return err
	}
	for _, c := range e.containers {
		if err := e.activatePeerOwner(c); err != nil {
			return err
		}
	}
	router, err := startDomainRouter(e)
	if err != nil {
		fmt.Fprintln(os.Stderr, "start domain router:", err)
	} else {
		defer router.close()
	}
	server := http.Server{Handler: e, ReadHeaderTimeout: 10 * time.Second}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	e.stop = cancel
	e.mu.Lock()
	err = e.resumePolicies()
	e.mu.Unlock()
	if err != nil {
		return err
	}

	go func() { <-ctx.Done(); server.Close() }()
	fmt.Fprintln(os.Stderr, "Codeyard Runtime listening on", path)
	stopFinder, finderErr := startFinder(e)
	if finderErr != nil {
		fmt.Fprintln(os.Stderr, "start Finder:", finderErr)
	}
	defer stopFinder()
	stopMenu := startMenu(exe, root, path, false)
	defer stopMenu()
	err = server.Serve(listener)
	if err != http.ErrServerClosed {
		return err
	}
	e.mu.Lock()
	e.shuttingDown.Store(true)
	var waits []chan struct{}
	for _, c := range e.containers {
		c.cancelRetry()
		if c.archiveDone != nil {
			waits = append(waits, c.archiveDone)
		}
		if c.signal != nil {
			if err := e.stopWorkload(c, 10*time.Second, c.Spec.stopSignal()); err != nil {
				_ = c.signal(syscall.SIGKILL)
			}
			waits = append(waits, c.done)
		}
	}
	e.mu.Unlock()
	for _, done := range waits {
		<-done
	}
	return nil
}
