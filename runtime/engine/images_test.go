package main

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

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
		registryLogin(rec, httptest.NewRequest("POST", "/auth", strings.NewReader(string(body))))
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
	_, pushed, err := pushImage(context.Background(), dir, target, auth)
	if err != nil {
		t.Fatal(err)
	}
	original, err := img.Digest()
	if err != nil || pushed != original.String() {
		t.Fatalf("pushed %s, expected %s: %v", pushed, original, err)
	}
	fetched, err := remote.Head(target, auth)
	if err != nil || fetched.Digest != original {
		t.Fatalf("unexpected target manifest %v: %v", fetched, err)
	}

}
