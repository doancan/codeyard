package main

import (
	"crypto/tls"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strings"

	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/name"
	"github.com/google/go-containerregistry/pkg/v1/remote/transport"
)

func registryLogin(root string, w http.ResponseWriter, r *http.Request) {
	var body json.RawMessage
	if err := decode(r, &body); err != nil {
		problem(w, 400, "invalid registry credentials")
		return
	}
	var server struct{ ServerAddress string }
	var credentials authn.AuthConfig
	if json.Unmarshal(body, &server) != nil || json.Unmarshal(body, &credentials) != nil {
		problem(w, 400, "invalid registry credentials")
		return
	}
	address := server.ServerAddress
	if address == "" {
		address = name.DefaultRegistry
	}
	if strings.Contains(address, "://") {
		parsed, err := url.Parse(address)
		if err != nil || parsed.Host == "" || parsed.User != nil {
			problem(w, 400, "invalid registry address")
			return
		}
		address = parsed.Host
	}
	reg, err := name.NewRegistry(address)
	if err != nil {
		problem(w, 400, err)
		return
	}
	settings, err := readRegistrySettings(root)
	if err != nil {
		problem(w, 500, err)
		return
	}
	base, err := settings.directTransport(r.Context(), reg.RegistryStr())
	if err != nil {
		problem(w, 502, err)
		return
	}
	round, err := transport.NewWithContext(r.Context(), reg, authn.FromConfig(credentials), base, nil)
	if err != nil {
		registryLoginError(w, err, 401, "registry authentication failed")
		return
	}
	req, err := http.NewRequestWithContext(r.Context(), "GET", reg.Scheme()+"://"+reg.RegistryStr()+"/v2/", nil)
	if err != nil {
		problem(w, 400, "invalid registry address")
		return
	}
	res, err := round.RoundTrip(req)
	if err != nil {
		registryLoginError(w, err, 502, "registry unavailable")
		return
	}
	defer res.Body.Close()
	if res.StatusCode/100 != 2 {
		problem(w, 401, "registry authentication failed")
		return
	}
	reply(w, 200, object{"Status": "Login Succeeded"})
}

// Report the local TLS verifier's reason without returning registry response
// bodies or token request URLs, which may carry credentials.
func registryLoginError(w http.ResponseWriter, err error, status int, fallback string) {
	var certErr *tls.CertificateVerificationError
	if errors.As(err, &certErr) {
		problem(w, http.StatusBadGateway, fmt.Errorf("registry TLS certificate verification failed: %w", certErr.Err))
		return
	}
	problem(w, status, fallback)
}

func buildCredentials(header string) ([]byte, error) {
	data, err := base64.RawURLEncoding.DecodeString(strings.TrimRight(header, "="))
	if err != nil {
		return nil, fmt.Errorf("invalid registry configuration encoding")
	}
	var entries map[string]authn.AuthConfig
	if json.Unmarshal(data, &entries) != nil {
		return nil, fmt.Errorf("invalid registry configuration")
	}
	return json.Marshal(object{"auths": entries})
}
