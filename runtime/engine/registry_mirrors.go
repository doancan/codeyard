package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/google/go-containerregistry/pkg/v1/remote"
)

type registrySettings struct {
	Mirrors  []string `json:"registry-mirrors"`
	Insecure []string `json:"insecure-registries"`
}

func pullMirrors(dir string) ([]*url.URL, error) {
	file := filepath.Join(filepath.Dir(dir), "daemon.json")
	data, err := os.ReadFile(file)
	if os.IsNotExist(err) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var cfg registrySettings
	if err := json.Unmarshal(data, &cfg); err != nil {
		return nil, fmt.Errorf("read daemon.json: %w", err)
	}
	var mirrors []*url.URL
	for _, entry := range cfg.Mirrors {
		u, err := url.Parse(entry)
		if err != nil || u.Hostname() == "" || u.User != nil || strings.Trim(u.EscapedPath(), "/") != "" || u.RawQuery != "" || u.Fragment != "" || u.ForceQuery {
			return nil, fmt.Errorf("registry-mirrors entries must be HTTP or HTTPS registry origins")
		}
		switch u.Scheme {
		case "https":
		case "http":
			if slices.Contains([]string{"docker.io", "index.docker.io", "registry-1.docker.io"}, strings.TrimSuffix(strings.ToLower(u.Hostname()), ".")) {
				return nil, fmt.Errorf("Docker Hub requires HTTPS")
			}
			if !slices.Contains(cfg.Insecure, u.Host) {
				return nil, fmt.Errorf("HTTP registry mirror %s must be listed in insecure-registries", u.Host)
			}
		default:
			return nil, fmt.Errorf("registry mirror %s must use HTTP or HTTPS", u.Host)
		}
		mirrors = append(mirrors, u)
	}
	return mirrors, nil
}

// Enforce the configured origin scheme even when the registry library probes
// loopback over HTTP. Token and blob requests to other hosts must use TLS.
type mirrorTransport struct{ origin *url.URL }

func (t mirrorTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	if strings.EqualFold(req.URL.Host, t.origin.Host) {
		if req.URL.Scheme != t.origin.Scheme {
			req = req.Clone(req.Context())
			req.URL.Scheme = t.origin.Scheme
		}
	} else if req.URL.Scheme != "https" {
		return nil, fmt.Errorf("registry mirror requested an insecure external URL")
	}
	return remote.DefaultTransport.RoundTrip(req)
}

// BuildKit configures the transport by host, separately from mirror order.
func buildkitMirrors(mirrors []*url.URL) (string, error) {
	var config strings.Builder
	var tables strings.Builder
	config.WriteString("[registry.\"docker.io\"]\n  mirrors = [")
	schemes := map[string]string{}
	for i, mirror := range mirrors {
		host := strings.ToLower(mirror.Host)
		if i > 0 {
			config.WriteString(", ")
		}
		fmt.Fprintf(&config, "%q", host)
		if previous, ok := schemes[host]; ok {
			if previous != mirror.Scheme {
				return "", fmt.Errorf("BuildKit requires a single scheme for mirror %s", host)
			}
			continue
		}
		schemes[host] = mirror.Scheme
		if host != "docker.io" {
			fmt.Fprintf(&tables, "[registry.%q]\n  http = %t\n", host, mirror.Scheme == "http")
		}
	}
	config.WriteString("]\n")
	config.WriteString(tables.String())
	return config.String(), nil
}
