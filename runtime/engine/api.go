package main

import (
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
func matchFilters(c *container, raw string) bool {
	var filters map[string][]string
	if raw != "" && json.Unmarshal([]byte(raw), &filters) != nil {
		var legacy map[string]map[string]bool
		if json.Unmarshal([]byte(raw), &legacy) != nil {
			return false
		}
		filters = map[string][]string{}
		for key, choices := range legacy {
			for value, wanted := range choices {
				if wanted {
					filters[key] = append(filters[key], value)
				}
			}
		}
	}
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
			case "status":
				found = found || c.Status == v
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
	w.Header().Set("API-Version", apiVersion)
	w.Header().Set("OSType", "linux")
	switch {
	case path == "/codeyard/inventory" && method == "GET":
		data, err := e.inventory()
		if err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 200, data)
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
		e.shuttingDown = true
		e.mu.Unlock()
		w.WriteHeader(204)
		w.(http.Flusher).Flush()
		e.stop()
	case path == "/_ping" && (method == "GET" || method == "HEAD"):
		w.Write([]byte("OK"))
	case path == "/version" && method == "GET":
		reply(w, 200, object{"Version": "0.1.0", "ApiVersion": apiVersion, "MinAPIVersion": "1.44", "Os": "linux", "Arch": "arm64", "Platform": object{"Name": "Codeyard Runtime"}})
	case path == "/info" && method == "GET":
		reply(w, 200, object{"Name": "Codeyard Runtime", "OSType": "linux", "Architecture": "aarch64", "ServerVersion": "0.1.0", "OperatingSystem": "Codeyard Runtime", "NCPU": 1, "MemTotal": 1024 << 20})
	case path == "/auth" && method == "POST":
		registryLogin(w, r)
	case path == "/build" && method == "POST":
		e.buildImage(w, r)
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
		record, err := pull(r.Context(), filepath.Join(e.root, "images"), image, true, auth)
		if err != nil {
			problem(w, 502, err)
			return
		}
		reply(w, 200, object{"status": "Image ready", "id": record.ID})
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
			if err := tagImage(dir, source, target); err != nil {
				problem(w, 400, err)
				return
			}
			w.WriteHeader(201)
			return
		}
		auth, err := registryAuth(r.Header.Get("X-Registry-Auth"))
		if err != nil {
			problem(w, 400, err)
			return
		}
		digest, err := pushImage(r.Context(), dir, target, auth)
		if err != nil {
			problem(w, 502, err)
			return
		}
		reply(w, 200, object{"status": digest, "aux": object{"Digest": digest, "Tag": target.TagStr()}})
	case strings.HasPrefix(path, "/images/") && strings.HasSuffix(path, "/json") && method == "GET":
		image := strings.TrimSuffix(strings.TrimPrefix(path, "/images/"), "/json")
		record, err := readImage(filepath.Join(e.root, "images"), image)
		if err != nil {
			problem(w, 404, err)
			return
		}
		reply(w, 200, object{"Id": record.ID, "RepoTags": []string{record.Reference}, "Config": record.Config, "Architecture": "arm64", "Os": "linux", "Size": record.Size, "RootFS": object{"Type": "layers", "Layers": []string{}}})
	case strings.HasPrefix(path, "/networks") || strings.HasPrefix(path, "/volumes"):
		e.resource(w, r, path)
	case path == "/containers/create" && method == "POST":
		var s spec
		if err := decode(r, &s); err != nil {
			problem(w, 400, err)
			return
		}
		if _, err := s.arguments(); err != nil {
			problem(w, 400, err)
			return
		}
		img, err := readImage(filepath.Join(e.root, "images"), s.Image)
		if err != nil {
			problem(w, 404, "No such image: "+s.Image)
			return
		}
		id := makeID()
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
		if e.lookup(name) != nil {
			problem(w, 409, "container name already in use")
			return
		}
		c := &container{ID: id, Name: name, Status: "created", Spec: s, ImageID: img.ID, Created: time.Now().UTC(), done: make(chan struct{}), changed: make(chan struct{})}
		c.Backend = s.Labels["io.codeyard.runtime"]
		if s.buildxWorker() {
			c.Backend = "dedicated"
		}
		if c.Backend == "" {
			c.Backend = "shared"
			// Preserve connectivity when adding a service to a pre-upgrade project.
			netName := s.HostConfig.NetworkMode
			for k := range s.NetworkingConfig.EndpointsConfig {
				netName = k
			}
			if n := e.network(netName); n != nil && n.Name != "bridge" {
				for _, peer := range e.containers {
					if peer.NetworkID == n.ID && !peer.sharedGuest() {
						c.Backend = "dedicated"
						break
					}
				}
			}
		}
		if c.Backend != "shared" && c.Backend != "dedicated" {
			problem(w, 400, "unknown Codeyard runtime mode")
			return
		}
		if err = e.assignNetwork(c); err != nil {
			problem(w, 400, err)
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
		if n := e.networks[c.NetworkID]; n != nil {
			if err = e.writeHosts(n); err != nil {
				e.remove(c)
				problem(w, 500, err)
				return
			}
		}
		reply(w, 201, object{"Id": id, "Warnings": []string{}})
	case path == "/containers/json" && method == "GET":
		result := []object{}
		e.mu.Lock()
		defer e.mu.Unlock()
		for _, c := range e.containers {
			if c.Status != "running" && q.Get("all") != "1" && q.Get("all") != "true" || !matchFilters(c, q.Get("filters")) {
				continue
			}
			result = append(result, object{"Id": c.ID, "Names": []string{"/" + c.Name}, "Image": c.Spec.Image, "ImageID": c.ImageID, "Created": c.Created.Unix(), "State": c.Status, "Status": c.Status, "Labels": c.Spec.Labels, "Command": strings.Join(c.Spec.Cmd, " "), "Ports": portSummary(c), "Mounts": mountSummary(c), "NetworkSettings": object{"Networks": e.networksFor(c)}})
		}
		reply(w, 200, result)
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
	switch r.Method + " " + action {
	case "POST rename":
		defer e.mu.Unlock()
		next := r.URL.Query().Get("name")
		if !validName.MatchString(next) {
			problem(w, 400, "invalid container name")
			return
		}
		if other := e.lookup(next); other != nil && other != c {
			problem(w, 409, "container name already in use")
			return
		}
		previous := c.Name
		c.Name = next
		if err := e.save(c); err != nil {
			c.Name = previous
			problem(w, 500, err)
			return
		}
		if n := e.networks[c.NetworkID]; n != nil {
			if err := e.writeHosts(n); err != nil {
				c.Name = previous
				_ = e.save(c)
				problem(w, 500, err)
				return
			}
		}
		w.WriteHeader(204)
	case "GET json":
		defer e.mu.Unlock()
		reply(w, 200, object{"Id": c.ID, "Name": "/" + c.Name, "Created": c.Created, "Image": c.ImageID, "Config": c.Spec, "HostConfig": c.Spec.HostConfig,
			"State":           object{"Status": c.Status, "Running": c.Status == "running", "ExitCode": c.ExitCode, "StartedAt": c.Started, "FinishedAt": c.Finished},
			"NetworkSettings": object{"Ports": c.Spec.HostConfig.PortBindings, "Networks": e.networksFor(c)}, "Mounts": mountSummary(c)})
	case "POST start":
		defer e.mu.Unlock()
		if c.Status == "running" {
			w.WriteHeader(304)
			return
		}
		if err := e.start(c); err != nil {
			problem(w, 500, err)
			return
		}
		w.WriteHeader(204)
	case "POST wait":
		done := c.done
		e.mu.Unlock()
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(200)
		w.(http.Flusher).Flush()
		select {
		case <-done:
			e.mu.Lock()
			code := c.ExitCode
			e.mu.Unlock()
			json.NewEncoder(w).Encode(object{"StatusCode": code})
		case <-r.Context().Done():
		}
	case "POST stop", "POST kill":
		if c.signal == nil {
			e.mu.Unlock()
			w.WriteHeader(304)
			return
		}
		signal := syscall.SIGTERM
		if action == "kill" {
			switch strings.ToUpper(r.URL.Query().Get("signal")) {
			case "", "KILL", "SIGKILL", "9":
				signal = syscall.SIGKILL
			case "TERM", "SIGTERM", "15":
			default:
				e.mu.Unlock()
				problem(w, 400, "supported signals are TERM and KILL")
				return
			}
		}
		err := c.signal(signal)
		done := c.done
		e.mu.Unlock()
		if err != nil && !errors.Is(err, os.ErrProcessDone) {
			problem(w, 500, err)
			return
		}
		select {
		case <-done:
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
			_ = c.signal(syscall.SIGKILL)
			done := c.done
			e.mu.Unlock()
			<-done
			e.mu.Lock()
		}
		defer e.mu.Unlock()
		if err := e.remove(c); err != nil {
			problem(w, 500, err)
			return
		}
		w.WriteHeader(204)
	case "PUT archive":
		defer e.mu.Unlock()
		if c.Status == "running" || c.sharedGuest() {
			problem(w, 409, "offline archive import requires a stopped dedicated container")
			return
		}
		if err := e.queueArchive(c, r); err != nil {
			problem(w, 400, err)
			return
		}
		w.WriteHeader(200)
	case "POST exec":
		defer e.mu.Unlock()
		e.createExec(w, r, c)
	case "GET stats":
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
		follow := r.URL.Query().Get("follow")
		_ = e.stream(c, w, follow == "1" || follow == "true", r.Context().Done())
	case "POST attach":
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
		_ = e.stream(c, conn, true, r.Context().Done())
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
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	e := &engine{root: root, runner: filepath.Join(filepath.Dir(exe), "codeyard-runtime"), containers: make(map[string]*container)}
	defer e.shared.close()
	if err := e.load(); err != nil {
		return err
	}
	if err := e.loadNetworks(); err != nil {
		return err
	}
	server := http.Server{Handler: e, ReadHeaderTimeout: 10 * time.Second}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	e.stop = cancel

	go func() { <-ctx.Done(); server.Close() }()
	fmt.Fprintln(os.Stderr, "Codeyard Runtime listening on", path)
	stopMenu := startMenu(exe, root, path)
	defer stopMenu()
	err = server.Serve(listener)
	if err != http.ErrServerClosed {
		return err
	}
	e.mu.Lock()
	var waits []chan struct{}
	for _, c := range e.containers {
		if c.signal != nil {
			c.signal(syscall.SIGTERM)
			waits = append(waits, c.done)
		}
	}
	e.mu.Unlock()
	for _, done := range waits {
		<-done
	}
	return nil
}
