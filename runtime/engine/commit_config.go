package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"strings"

	v1 "github.com/google/go-containerregistry/pkg/v1"
)

// An empty object, null, or no document leaves Dockerfile changes relative to
// the container config. A field in the request selects a custom starting config.
func decodeCommitConfig(body io.Reader) (*dockerImageConfig, error) {
	const limit = 4 << 20
	data, err := io.ReadAll(io.LimitReader(body, limit+1))
	if err != nil {
		return nil, err
	}
	if len(data) > limit {
		return nil, fmt.Errorf("commit configuration exceeds %d bytes", limit)
	}
	if len(bytes.TrimSpace(data)) == 0 {
		return nil, nil
	}
	type Config = dockerImageConfig
	var request struct{ *Config }
	if err := json.Unmarshal(data, &request); err != nil {
		return nil, fmt.Errorf("invalid commit configuration: %w", err)
	}
	return request.Config, nil
}

// Request entries take precedence. Keep their order and append container
// variables whose keys were not supplied, including entries without '='.
func inheritCommitEnv(request, source []string) []string {
	present := make(map[string]bool, len(request))
	for _, entry := range request {
		key, _, _ := strings.Cut(entry, "=")
		present[key] = true
	}
	for _, entry := range source {
		key, _, _ := strings.Cut(entry, "=")
		if !present[key] {
			request = append(request, entry)
			present[key] = true
		}
	}
	return request
}

func inheritCommitFields[V any](request, source map[string]V) map[string]V {
	if len(source) == 0 {
		return request
	}
	if request == nil {
		return maps.Clone(source)
	}
	for key, value := range source {
		if _, ok := request[key]; !ok {
			request[key] = value
		}
	}
	return request
}

func mergeCommitConfig(request, source dockerImageConfig) dockerImageConfig {
	if len(request.Entrypoint) == 0 {
		if len(request.Cmd) == 0 {
			request.Cmd = source.Cmd
		}
		if request.Entrypoint == nil {
			request.Entrypoint = source.Entrypoint
		}
	}
	if request.User == "" {
		request.User = source.User
	}
	if request.WorkingDir == "" {
		request.WorkingDir = source.WorkingDir
	}
	if request.StopSignal == "" {
		request.StopSignal = source.StopSignal
	}
	h := request.Healthcheck.inherit(source.Healthcheck)
	// Only image metadata is persisted from the container configuration.
	cfg := v1.Config{
		User: request.User, WorkingDir: request.WorkingDir, StopSignal: request.StopSignal,
		Cmd: request.Cmd, Entrypoint: request.Entrypoint, Env: inheritCommitEnv(request.Env, source.Env),
		Labels:       inheritCommitFields(request.Labels, source.Labels),
		Volumes:      inheritCommitFields(request.Volumes, source.Volumes),
		ExposedPorts: inheritCommitFields(request.ExposedPorts, source.ExposedPorts),
		Shell:        request.Shell, OnBuild: request.OnBuild, ArgsEscaped: request.ArgsEscaped,
	}
	if h != nil {
		cfg.Healthcheck = &h.HealthConfig
	}
	return dockerImageConfig{cfg, h}
}
