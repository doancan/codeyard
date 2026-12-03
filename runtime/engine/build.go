package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"

	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/name"
	"github.com/google/go-containerregistry/pkg/v1/remote"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

// This upstream multi-architecture manifest pins the buildctl client, daemon
// and OCI worker together. Only the Linux arm64 image is pulled.
const builderImage = "moby/buildkit@sha256:cec9f139f45e93c5c69c60f8b07cfad9f43f4ef6b6a6cd917527fea5ff2e3dea"

func (e *engine) buildImage(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	if q.Get("remote") != "" {
		problem(w, 400, "send the build context as a tar archive")
		return
	}
	dockerfile := q.Get("dockerfile")
	if dockerfile == "" {
		dockerfile = "Dockerfile"
	}
	if !filepath.IsLocal(dockerfile) {
		problem(w, 400, "Dockerfile must be inside the build context")
		return
	}
	platform, err := normalPlatform(q.Get("platform"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	var buildArgs map[string]*string
	if raw := q.Get("buildargs"); raw != "" {
		if err := json.Unmarshal([]byte(raw), &buildArgs); err != nil {
			problem(w, 400, "invalid buildargs")
			return
		}
	}
	var labels map[string]string
	if raw := q.Get("labels"); raw != "" {
		if err := json.Unmarshal([]byte(raw), &labels); err != nil {
			problem(w, 400, "invalid image labels")
			return
		}
	}
	network := q.Get("networkmode")
	switch network {
	case "", "default", "none", "host":
	default:
		problem(w, 400, "build networking supports default, none or host")
		return
	}
	var tags []name.Tag
	for _, tag := range q["t"] {
		ref, err := name.NewTag(tag)
		if err != nil {
			problem(w, 400, err)
			return
		}
		tags = append(tags, ref)
	}
	if len(tags) == 0 {
		ref, _ := name.NewTag("codeyard-build:" + makeID()[:12])
		tags = append(tags, ref)
	}
	history := newBuildRecord("BuildKit", dockerfile, platform)
	for _, tag := range tags {
		history.Tags = append(history.Tags, tag.Name())
	}
	var buildErr error
	defer func() {
		if buildErr == nil {
			buildErr = r.Context().Err()
		}
		history.finish(e.root, buildErr)
	}()
	recordFailure := func(err error) {
		buildErr = err
		if r.Context().Err() != nil {
			buildErr = r.Context().Err()
		}
	}
	reject := func(code int, err error) { recordFailure(err); problem(w, code, err) }
	temp, err := os.MkdirTemp(e.root, ".build-")
	if err != nil {
		reject(500, err)
		return
	}
	defer os.RemoveAll(temp)
	input, output := filepath.Join(temp, "input"), filepath.Join(temp, "output")
	if err := os.Mkdir(input, 0700); err != nil {
		reject(500, err)
		return
	}
	if err := os.Mkdir(output, 0700); err != nil {
		reject(500, err)
		return
	}
	if header := r.Header.Get("X-Registry-Config"); header != "" {
		cfg, err := buildCredentials(header)
		if err != nil {
			reject(400, err)
			return
		}
		if err := os.WriteFile(filepath.Join(input, "config.json"), cfg, 0600); err != nil {
			reject(500, err)
			return
		}
	}
	settings, err := readRegistrySettings(e.root)
	if err != nil {
		reject(400, err)
		return
	}
	flags := "--oci-worker-snapshotter=native --oci-worker-net=host"
	if network == "host" {
		flags += " --allow-insecure-entitlement network.host"
	}
	origins, err := settings.buildkitOrigins(e.root)
	if err != nil {
		reject(500, err)
		return
	}
	config, err := settings.buildkitConfig(origins)
	if err != nil {
		reject(400, err)
		return
	}
	if config != "" {
		if err := os.WriteFile(filepath.Join(input, "buildkitd.toml"), []byte(config), 0600); err != nil {
			reject(500, err)
			return
		}
		flags += " --config=/codeyard-input/buildkitd.toml"
	}
	f, err := os.Create(filepath.Join(input, "context.tar"))
	if err != nil {
		reject(500, err)
		return
	}
	_, err = io.Copy(f, r.Body)
	cerr := f.Close()
	if err == nil {
		err = cerr
	}
	if err != nil {
		reject(400, err)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	writer := json.NewEncoder(w)
	var lock sync.Mutex
	send := func(msg object) { lock.Lock(); defer lock.Unlock(); writer.Encode(msg); w.(http.Flusher).Flush() }
	fail := func(err error) {
		recordFailure(err)
		send(object{"error": err.Error(), "errorDetail": object{"message": err.Error()}})
	}
	send(object{"stream": "Building with Codeyard Runtime and BuildKit\n"})
	e.buildMu.Lock()
	defer e.buildMu.Unlock()
	if err := r.Context().Err(); err != nil {
		return
	}
	dir := filepath.Join(e.root, "images")
	builder, err := pull(r.Context(), dir, builderImage, false, remote.WithAuthFromKeychain(authn.DefaultKeychain))
	if err != nil {
		fail(err)
		return
	}
	root := filepath.Join(e.root, "builder", "root-volume")
	if err := os.MkdirAll(root, 0700); err != nil {
		fail(err)
		return
	}
	script := "set -eu\nctx=$(mktemp -d)\ntrap 'rm -rf \"$ctx\"' EXIT\ntar -xf /codeyard-input/context.tar -C \"$ctx\"\nbuildctl-daemonless.sh build --progress plain --frontend dockerfile.v0 --local context=\"$ctx\" --local dockerfile=\"$ctx\" \"$@\""
	argv := []string{"run", "-v", input + ":/codeyard-input:ro", "-v", output + ":/codeyard-output", "-e", "DOCKER_CONFIG=/codeyard-input", "-e", "BUILDKITD_FLAGS=" + flags, builder.ID, script, "build", "--opt", "filename=" + dockerfile, "--output", "type=docker,name=" + tags[0].Name() + ",dest=/codeyard-output/image.tar"}
	argv = append(argv, "--opt", "platform="+platform)
	if network == "host" {
		argv = append(argv, "--allow", "network.host")
	}
	if network == "none" || network == "host" {
		argv = append(argv, "--opt", "force-network-mode="+network)
	}
	if q.Get("pull") == "1" || q.Get("pull") == "true" {
		argv = append(argv, "--opt", "image-resolve-mode=pull")
	}
	for _, k := range slices.Sorted(maps.Keys(labels)) {
		argv = append(argv, "--opt", "label:"+k+"="+labels[k])
	}
	if target := q.Get("target"); target != "" {
		argv = append(argv, "--opt", "target="+target)
	}
	if q.Get("nocache") == "1" || q.Get("nocache") == "true" {
		argv = append(argv, "--no-cache")
	}
	for _, k := range slices.Sorted(maps.Keys(buildArgs)) {
		if v := buildArgs[k]; v != nil {
			argv = append(argv, "--opt", "build-arg:"+k+"="+*v)
		}
	}
	cmd := exec.CommandContext(r.Context(), e.runner, argv...)
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_MANAGED=1", "CODEYARD_RUNTIME_BUILDER=1", "CODEYARD_RUNTIME_STORE="+e.root, "CODEYARD_RUNTIME_ROOT_VOLUME="+root, `CODEYARD_RUNTIME_OVERRIDES={"Entrypoint":["/bin/sh","-c"]}`)
	if runtime.GOOS == "linux" {
		// QEMU stages its boot files beside the socket. The engine owns this
		// directory so cancellation also cleans up an interrupted launcher.
		controlDir, err := os.MkdirTemp("/tmp", "cy-build-")
		if err != nil {
			fail(err)
			return
		}
		defer os.RemoveAll(controlDir)
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_CONTROL="+filepath.Join(controlDir, "agent.sock"))
	}
	life, err := cmd.StdinPipe()
	if err != nil {
		fail(err)
		return
	}
	defer life.Close()
	rd, wr, err := os.Pipe()
	if err != nil {
		fail(err)
		return
	}
	defer rd.Close()
	cmd.Stdout, cmd.Stderr = wr, wr
	if err := cmd.Start(); err != nil {
		wr.Close()
		fail(err)
		return
	}
	wr.Close()
	lines := bufio.NewReader(rd)
	var diagnostic string
	for {
		line, err := lines.ReadString('\n')
		if len(line) > 0 {
			if strings.HasPrefix(line, "error: ") {
				diagnostic = strings.TrimSpace(line)
			}
			history.logLine(line)
			send(object{"stream": line})
		}
		if err != nil {
			break
		}
	}
	if err := cmd.Wait(); err != nil {
		if diagnostic != "" {
			fail(fmt.Errorf("BuildKit failed: %w: %s", err, diagnostic))
		} else {
			fail(fmt.Errorf("BuildKit failed: %w", err))
		}
		return
	}
	img, err := tarball.ImageFromPath(filepath.Join(output, "image.tar"), nil)
	if err != nil {
		fail(err)
		return
	}
	record, err := storeImage(dir, tags[0], img, "")
	if err != nil {
		fail(err)
		return
	}
	e.imageEvent(record, "tag", tags[0].Name())
	for _, tag := range tags[1:] {
		if _, err := tagImage(dir, record.ID, tag); err != nil {
			fail(err)
			return
		}
		e.imageEvent(record, "tag", tag.Name())
	}
	history.setOutput(record.ID, img)
	send(object{"stream": "Successfully built " + strings.TrimPrefix(record.ID, "sha256:")[:12] + "\n", "aux": object{"ID": record.ID}})
}
