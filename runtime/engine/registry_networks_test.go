package main

import (
	"context"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestRegistryNetworkScope(t *testing.T) {
	for _, tc := range []struct {
		network, host  string
		valid, allowed bool
	}{
		{"10.0.0.0/8", "10.2.3.4:5000", true, true},
		{"10.0.0.0/8", "10.registry.example:5000", true, false},
		{"10.0.0.0/8", "11.2.3.4:5000", true, false},
		{"127.0.0.0/24", "localhost:5000", true, false},
		{"0.0.0.0/0", "10.2.3.4:5000", false, false},
		{"192.168.0.0/12", "192.160.2.3", false, false},
		{"192.0.2.0/24", "192.0.2.3", true, true},
		{"fc00::/7", "[fd12::123]:5000", true, true},
		{"2001:db8::/48", "[2001:db8:1::1]:5000", true, false},
		{"2001:db8::/48", "[2001:db8::1]:5000", true, true},
		{"2001:db8::/32", "[2001:db8::1]:5000", false, false},
		{"::ffff:0:0/96", "127.0.0.1", false, false},
		{"10.0.0.0/33", "docker.io:443", false, false},
	} {
		cfg := registrySettings{Insecure: []string{tc.network}}
		if (cfg.validate() == nil) != tc.valid || cfg.allowsPrivate(tc.host) != tc.allowed {
			t.Errorf("%q %q: expected valid=%v, allowed=%v", tc.network, tc.host, tc.valid, tc.allowed)
		}
	}
}

func TestRegistryBuildUsesCurrentNetwork(t *testing.T) {
	root := t.TempDir()
	const host = "10.2.3.4:5000"
	if err := rememberRegistryOrigin(root, registryOriginTransport{host: host, scheme: "http"}); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		network string
		allowed bool
	}{{"10.0.0.0/8", true}, {"10.3.0.0/16", false}, {host, true}, {"10.2.3.4:5001", false}} {
		cfg := registrySettings{Insecure: []string{tc.network}}
		origins, err := cfg.buildkitOrigins(root)
		if err != nil {
			t.Fatal(err)
		}
		config, err := cfg.buildkitConfig(origins)
		if err != nil || strings.Contains(config, `[registry."10.2.3.4:5000"]`) != tc.allowed || strings.Contains(config, "http = true") != tc.allowed || strings.Contains(tc.network, "/") && strings.Contains(config, tc.network) {
			t.Fatalf("unexpected config: %s, %v", config, err)
		}
	}
}

func TestRegistryNetworkIPv6TLS(t *testing.T) {
	listener, err := net.Listen("tcp6", "[::1]:0")
	if err != nil {
		t.Skipf("IPv6 loopback unavailable: %v", err)
	}
	server := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(http.StatusNoContent) }))
	server.Listener.Close()
	server.Listener = listener
	server.StartTLS()
	defer server.Close()
	for _, rule := range []string{"2001:db8::/48", "::1/128"} {
		cfg := registrySettings{Insecure: []string{rule}}
		transport, err := cfg.directTransport(context.Background(), listener.Addr().String())
		if err != nil {
			t.Fatal(err)
		}
		client := http.Client{Transport: transport}
		resp, err := client.Get(server.URL + "/v2/")
		if resp != nil {
			resp.Body.Close()
		}
		if rule == "::1/128" && (err != nil || resp.StatusCode != http.StatusNoContent) {
			t.Fatalf("IPv6 registry request failed: %v", err)
		}
		if rule != "::1/128" && err == nil {
			t.Fatalf("unexpected success for %s", rule)
		}
	}
}

func TestBuildKitUsesObservedHTTPForExactRegistryHostname(t *testing.T) {
	const host = "registry.internal:5000"
	root := t.TempDir()
	if err := rememberRegistryOrigin(root, registryOriginTransport{host: host, scheme: "http"}); err != nil {
		t.Fatal(err)
	}
	for _, rule := range []string{host, "10.0.0.0/8", "registry.internal:5001"} {
		cfg := registrySettings{Insecure: []string{rule}}
		origins, err := cfg.buildkitOrigins(root)
		if err != nil {
			t.Fatal(err)
		}
		if (origins[host] == "http") != (rule == host) {
			t.Fatalf("unexpected origins for %s: %v", rule, origins)
		}
	}
}
