package main

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/name"
	"github.com/google/go-containerregistry/pkg/registry"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/remote"
)

func TestPrivateRegistryPull(t *testing.T) {
	const user, password = "test", "local-fixture"
	backend := registry.New()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		u, p, ok := r.BasicAuth()
		if !ok || u != user || p != password {
			w.Header().Set("WWW-Authenticate", `Basic realm="test registry"`)
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		backend.ServeHTTP(w, r)
	}))
	defer server.Close()
	for _, tc := range []struct {
		password string
		status   int
	}{{password, 200}, {"invalid", 401}} {
		body, err := json.Marshal(map[string]string{"username": user, "password": tc.password, "serveraddress": server.URL})
		if err != nil {
			t.Fatal(err)
		}
		rec := httptest.NewRecorder()
		registryLogin(t.TempDir(), rec, httptest.NewRequest("POST", "/auth", strings.NewReader(string(body))))
		if rec.Code != tc.status {
			t.Fatalf("login returned %d, expected %d", rec.Code, tc.status)
		}
	}
	raw, err := json.Marshal(map[string]authn.AuthConfig{server.URL: {Username: user, Password: password}})
	if err != nil {
		t.Fatal(err)
	}
	config, err := buildCredentials(base64.URLEncoding.EncodeToString(raw))
	var file struct{ Auths map[string]authn.AuthConfig }
	if err != nil || json.Unmarshal(config, &file) != nil || file.Auths[server.URL].Password != password {
		t.Fatal("missing build registry credentials")
	}

	ref, err := name.NewTag(strings.TrimPrefix(server.URL, "http://") + "/fixture:local")
	if err != nil {
		t.Fatal(err)
	}
	img, err := mutate.ConfigFile(empty.Image, &v1.ConfigFile{OS: "linux", Architecture: "arm64", RootFS: v1.RootFS{Type: "layers"}})
	if err != nil {
		t.Fatal(err)
	}
	if err := remote.Write(ref, img, remote.WithAuth(&authn.Basic{Username: user, Password: password})); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	if _, err := pull(context.Background(), dir, ref.Name(), true, remote.WithAuth(authn.Anonymous)); err == nil {
		t.Fatal("anonymous pull unexpectedly succeeded")
	}
	header := base64.URLEncoding.EncodeToString([]byte(`{"username":"test","password":"local-fixture"}`))
	auth, err := registryAuth(header)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := pull(context.Background(), dir, ref.Name(), true, auth); err != nil {
		t.Fatal(err)
	}
	target, err := name.NewTag(strings.TrimPrefix(server.URL, "http://") + "/copy:verified")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := tagImage(dir, ref.Name(), target); err != nil {
		t.Fatal(err)
	}
	input := t.TempDir()
	if ok, err := prepareBuildSources(input, dir, buildSourceRequest{}); !ok || err != nil {
		t.Fatalf("prepare local tag: %v, %v", ok, err)
	}
	data, err := os.ReadFile(filepath.Join(input, "sources.json"))
	if err != nil || !strings.Contains(string(data), target.Name()) || strings.Contains(string(data), ref.Name()) {
		t.Fatalf("unexpected source policy: %s, %v", data, err)
	}
	_, pushed, err := pushImage(context.Background(), dir, target, auth)
	if err != nil {
		t.Fatal(err)
	}
	original, err := img.Digest()
	if err != nil || pushed != original.String() {
		t.Fatalf("pushed %s, expected %s: %v", pushed, original, err)
	}
	input = t.TempDir()
	if ok, err := prepareBuildSources(input, dir, buildSourceRequest{}); !ok || err != nil {
		t.Fatalf("missing digest policy: %v, %v", ok, err)
	}
	data, err = os.ReadFile(filepath.Join(input, "sources.json"))
	if err != nil || strings.Contains(string(data), target.Name()) || strings.Contains(string(data), ref.Name()) {
		t.Fatalf("published or pulled tag selected as local: %s, %v", data, err)
	}
	alias := target.Context().Tag("unpublished")
	if _, err := tagImage(dir, target.Name(), alias); err != nil {
		t.Fatal(err)
	}
	input = t.TempDir()
	if ok, err := prepareBuildSources(input, dir, buildSourceRequest{}); !ok || err != nil {
		t.Fatalf("lost unpublished alias: %v, %v", ok, err)
	}
	data, err = os.ReadFile(filepath.Join(input, "sources.json"))
	if err != nil || !strings.Contains(string(data), alias.Name()) || strings.Contains(string(data), target.Name()) {
		t.Fatalf("unexpected policy after push and retag: %s, %v", data, err)
	}
	fetched, err := remote.Head(target, auth)
	if err != nil || fetched.Digest != original {
		t.Fatalf("unexpected target manifest %v: %v", fetched, err)
	}

}

func TestClosingPullStreamCancelsRegistryRequest(t *testing.T) {
	arrived := make(chan struct{})
	stopped := make(chan struct{})
	reg := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/v2/" {
			w.WriteHeader(http.StatusOK)
			return
		}
		if !strings.Contains(r.URL.Path, "/manifests/") {
			http.NotFound(w, r)
			return
		}
		close(arrived)
		select {
		case <-r.Context().Done():
			close(stopped)
		case <-time.After(4 * time.Second):
		}
	}))
	defer reg.Close()
	e := &engine{root: t.TempDir()}
	server := httptest.NewServer(e)
	defer server.Close()
	image := strings.TrimPrefix(reg.URL, "http://") + "/panel/cancel:latest"
	res, err := server.Client().Post(server.URL+"/images/create?progress=1&fromImage="+url.QueryEscape(image), "application/json", nil)
	if err != nil {
		t.Fatal(err)
	}
	defer res.Body.Close()
	var first struct{ Status string }
	if err := json.NewDecoder(res.Body).Decode(&first); err != nil || first.Status != "Resolving" {
		t.Fatalf("first update: %v %v", first, err)
	}
	select {
	case <-arrived:
	case <-time.After(3 * time.Second):
		t.Fatal("registry never received the pull")
	}
	res.Body.Close()
	select {
	case <-stopped:
	case <-time.After(3 * time.Second):
		t.Fatal("registry download continued after client disconnected")
	}
	if _, err := readImage(filepath.Join(e.root, "images"), image); err == nil {
		t.Fatal("cancelled image appeared in inventory")
	}
}

func TestRegistryTLSExceptionScope(t *testing.T) {
	ok := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(200) })
	for _, serve := range []func(http.Handler) *httptest.Server{httptest.NewTLSServer, httptest.NewServer} {
		reg := serve(ok)
		defer reg.Close()
		origin, _ := url.Parse(reg.URL)
		settings := registrySettings{Insecure: []string{origin.Host}}
		base, err := settings.directTransport(context.Background(), origin.Host)
		if err != nil {
			t.Fatal(err)
		}
		client := http.Client{Transport: base}
		res, err := client.Get(reg.URL + "/v2/")
		if err != nil {
			t.Fatal(err)
		}
		res.Body.Close()
		otherTLS := httptest.NewTLSServer(ok)
		defer otherTLS.Close()
		otherHTTP := httptest.NewServer(ok)
		defer otherHTTP.Close()
		for _, target := range []string{otherTLS.URL, otherHTTP.URL} {
			if res, err := client.Get(target); err == nil {
				res.Body.Close()
				t.Fatalf("accepted external registry target %s", target)
			}
		}
	}
}
