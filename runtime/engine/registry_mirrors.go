package main

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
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

func readRegistrySettings(root string) (registrySettings, error) {
	var cfg registrySettings
	file := filepath.Join(root, "daemon.json")
	data, err := os.ReadFile(file)
	if os.IsNotExist(err) {
		return cfg, nil
	}
	if err != nil {
		return cfg, err
	}
	if err := json.Unmarshal(data, &cfg); err != nil {
		return cfg, fmt.Errorf("read daemon.json: %w", err)
	}
	return cfg, nil
}

func (cfg registrySettings) mirrors() ([]*url.URL, error) {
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
			if !cfg.allowsPrivate(u.Host) {
				return nil, fmt.Errorf("HTTP registry mirror %s must be listed in insecure-registries", u.Host)
			}
		default:
			return nil, fmt.Errorf("registry mirror %s must use HTTP or HTTPS", u.Host)
		}
		mirrors = append(mirrors, u)
	}
	return mirrors, nil
}

// BuildKit configures the transport by host, separately from mirror order.
func (cfg registrySettings) buildkitConfig(origins map[string]string) (string, error) {
	mirrors, err := cfg.mirrors()
	if err != nil {
		return "", err
	}
	if len(mirrors)+len(cfg.Insecure) == 0 {
		return "", nil
	}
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
			if mirror.Scheme == "https" && cfg.allowsPrivate(host) {
				tables.WriteString("  insecure = true\n")
			}
		}
	}
	config.WriteString("]\n")
	if origins == nil {
		origins = map[string]string{}
	}
	for _, entry := range cfg.Insecure {
		if !strings.Contains(entry, "/") {
			host := strings.ToLower(entry)
			if _, ok := origins[host]; !ok {
				origins[host] = "https"
			}
		}
	}
	for _, host := range slices.Sorted(maps.Keys(origins)) {
		if _, exists := schemes[host]; exists {
			continue
		}
		origin, err := url.Parse("https://" + host)
		if err != nil || origin.Hostname() == "" || origin.Host != host || !cfg.allowsPrivate(host) {
			continue
		}
		fmt.Fprintf(&tables, "[registry.%q]\n  insecure = true\n", host)
		if origins[host] == "http" {
			tables.WriteString("  http = true\n")
		}
	}
	config.WriteString(tables.String())
	return config.String(), nil
}

// Only use the relaxed TLS client for the configured registry authority.
// Redirects and token services at other origins retain standard TLS validation.
var privateRegistryTLS = func() *http.Transport {
	t := remote.DefaultTransport.(*http.Transport).Clone()
	t.TLSClientConfig = &tls.Config{InsecureSkipVerify: true}
	return t
}()

type registryOriginTransport struct {
	host, scheme      string
	allowUntrustedTLS bool
}

func (t registryOriginTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	if !strings.EqualFold(req.URL.Host, t.host) {
		if req.URL.Scheme != "https" {
			return nil, fmt.Errorf("registry requested an insecure external URL")
		}
		return remote.DefaultTransport.RoundTrip(req)
	}
	next := req.Clone(req.Context())
	next.URL.Scheme = t.scheme
	if t.scheme == "https" && t.allowUntrustedTLS {
		return privateRegistryTLS.RoundTrip(next)
	}
	return remote.DefaultTransport.RoundTrip(next)
}

func (cfg registrySettings) directTransport(ctx context.Context, host string) (http.RoundTripper, error) {
	if !cfg.allowsPrivate(host) {
		return remote.DefaultTransport, nil
	}
	origin := url.URL{Scheme: "https", Host: host, Path: "/v2/"}
	// Probe without credentials or redirects before selecting a scheme.
	probe, err := http.NewRequestWithContext(ctx, http.MethodGet, origin.String(), nil)
	if err != nil {
		return nil, err
	}
	client := http.Client{Transport: privateRegistryTLS, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err := client.Do(probe)
	if errors.Is(err, http.ErrSchemeMismatch) {
		return registryOriginTransport{host: host, scheme: "http"}, nil
	}
	if err != nil {
		return nil, err
	}
	resp.Body.Close()
	return registryOriginTransport{host: host, scheme: "https", allowUntrustedTLS: true}, nil
}

func (cfg registrySettings) allowsPrivate(host string) bool {
	origin := url.URL{Host: host}
	switch strings.TrimSuffix(strings.ToLower(origin.Hostname()), ".") {
	case "docker.io", "index.docker.io", "registry-1.docker.io", "auth.docker.io":
		return false
	}
	ip := registryAddress(host)
	for _, entry := range cfg.Insecure {
		if !strings.Contains(entry, "/") {
			if strings.EqualFold(entry, host) {
				return true
			}
			continue
		}
		if ip.IsValid() {
			if prefix, err := registryNetwork(entry); err == nil && prefix.Contains(ip) {
				return true
			}
		}
	}
	return false
}
