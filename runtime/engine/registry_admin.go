package main

import (
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
)

func validateRegistryHost(host string) error {
	u, err := url.Parse("https://" + host)
	if err != nil || u.Host != host || u.Hostname() == "" || strings.ContainsAny(host, "/?#@*%") || strings.HasSuffix(host, ":") {
		return fmt.Errorf("expected a registry hostname with optional port: %q", host)
	}
	if port := u.Port(); port != "" {
		n, err := strconv.ParseUint(port, 10, 16)
		if err != nil || n == 0 {
			return fmt.Errorf("invalid port in %q", host)
		}
	}
	hostname := strings.TrimSuffix(u.Hostname(), ".")
	if strings.Contains(hostname, ":") || host[0] == '[' {
		if net.ParseIP(hostname) == nil || host[0] != '[' || !strings.Contains(hostname, ":") {
			return fmt.Errorf("invalid IPv6 registry address: %q", host)
		}
		return nil
	}
	if len(hostname) > 253 {
		return fmt.Errorf("registry hostname too long: %q", host)
	}
	for _, label := range strings.Split(hostname, ".") {
		if !validDNSLabel(label) {
			return fmt.Errorf("invalid registry hostname: %q", host)
		}
	}
	return nil
}

func (cfg registrySettings) validate() error {
	for _, host := range cfg.Insecure {
		if strings.Contains(host, "/") {
			if _, err := registryNetwork(host); err != nil {
				return err
			}
			continue
		}
		if err := validateRegistryHost(host); err != nil {
			return err
		}
		if !cfg.allowsPrivate(host) {
			return fmt.Errorf("Docker Hub requires verified HTTPS")
		}
	}
	mirrors, err := cfg.mirrors()
	if err != nil {
		return err
	}
	for _, mirror := range mirrors {
		if err := validateRegistryHost(mirror.Host); err != nil {
			return err
		}
	}
	_, err = cfg.buildkitConfig(nil)
	return err
}

// Called under the private admin socket's request lock. Keep unrelated
// daemon.json properties and reject stale edits from another settings window.
func registryAdmin(root string, w http.ResponseWriter, r *http.Request) {
	path := filepath.Join(root, "daemon.json")
	values := map[string]json.RawMessage{}
	current := registrySettings{}
	data, err := os.ReadFile(path)
	if err == nil {
		if err = json.Unmarshal(data, &values); err == nil {
			err = json.Unmarshal(data, &current)
		}
		if err != nil || values == nil {
			problem(w, 409, "invalid daemon.json")
			return
		}
	} else if !os.IsNotExist(err) {
		problem(w, 500, err)
		return
	}
	switch r.Method {
	case "GET":
	case "PUT":
		var update struct{ Previous, Settings *registrySettings }
		if err := decode(r, &update); err != nil || update.Settings == nil || update.Previous == nil {
			problem(w, 400, "expected previous and new registry settings")
			return
		}
		if !slices.Equal(current.Insecure, update.Previous.Insecure) || !slices.Equal(current.Mirrors, update.Previous.Mirrors) {
			problem(w, 409, "registry settings changed; reopen the form")
			return
		}
		current = *update.Settings
		if err := current.validate(); err != nil {
			problem(w, 400, err)
			return
		}
		for key, list := range map[string][]string{"registry-mirrors": current.Mirrors, "insecure-registries": current.Insecure} {
			if len(list) == 0 {
				delete(values, key)
			} else {
				values[key], _ = json.Marshal(list)
			}
		}
		if err := atomicJSON(path, values); err != nil {
			problem(w, 500, err)
			return
		}
	default:
		problem(w, 405, "unknown method")
		return
	}
	if current.Mirrors == nil {
		current.Mirrors = []string{}
	}
	if current.Insecure == nil {
		current.Insecure = []string{}
	}
	reply(w, 200, current)
}
