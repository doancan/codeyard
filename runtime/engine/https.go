// Per-user, loopback-only HTTPS endpoints for published HTTP services.
package main

import (
	"codeyard/runtime/shared"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"math/big"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

type localCA struct {
	cert *x509.Certificate
	key  *ecdsa.PrivateKey
}
type httpsService struct {
	listeners []net.Listener
	url       string
	server    *http.Server
	transport *http.Transport
}

func serial() (*big.Int, error) { return rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 128)) }
func openLocalCA(root string) (localCA, error) {
	return openDomainCA(root, "https-ca", "localhost", "Codeyard Local Runtime CA")
}

const aliasCADir = "https-codeyard-local-ca"
const aliasZone = "codeyard.local"

func openAliasCA(root string) (localCA, error) {
	return openDomainCA(root, aliasCADir, aliasZone, "Codeyard Local Domain CA")
}

func openDomainCA(root, directory, zone, commonName string) (localCA, error) {
	var ca localCA
	dir := filepath.Join(root, directory)
	load := func() error {
		pair, err := tls.LoadX509KeyPair(filepath.Join(dir, "ca.pem"), filepath.Join(dir, "key.pem"))
		if err != nil {
			return err
		}
		ca.cert, err = x509.ParseCertificate(pair.Certificate[0])
		if err != nil {
			return err
		}
		var ok bool
		ca.key, ok = pair.PrivateKey.(*ecdsa.PrivateKey)
		if !ok {
			return fmt.Errorf("invalid local CA private key")
		}
		return nil
	}
	if _, err := os.Stat(dir); err == nil {
		err = load()
		return ca, err
	} else if !os.IsNotExist(err) {
		return ca, err
	}
	stage, err := os.MkdirTemp(root, ".https-ca-")
	if err != nil {
		return ca, err
	}
	defer os.RemoveAll(stage)
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return ca, err
	}
	id, err := serial()
	if err != nil {
		return ca, err
	}
	now := time.Now()
	tmpl := &x509.Certificate{SerialNumber: id, Subject: pkix.Name{CommonName: commonName}, NotBefore: now.Add(-5 * time.Minute), NotAfter: now.AddDate(5, 0, 0), IsCA: true, BasicConstraintsValid: true, MaxPathLenZero: true, KeyUsage: x509.KeyUsageCertSign | x509.KeyUsageDigitalSignature, PermittedDNSDomainsCritical: true, PermittedDNSDomains: []string{zone}}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		return ca, err
	}
	raw, err := x509.MarshalECPrivateKey(key)
	if err != nil {
		return ca, err
	}
	if err = os.WriteFile(filepath.Join(stage, "key.pem"), pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: raw}), 0600); err != nil {
		return ca, err
	}
	if err = os.WriteFile(filepath.Join(stage, "ca.pem"), pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), 0644); err != nil {
		return ca, err
	}
	if err = os.Rename(stage, dir); err != nil {
		return ca, err
	}
	err = load()
	return ca, err
}
func (ca localCA) issue(host string, now time.Time) (*tls.Certificate, error) {
	if now.Before(ca.cert.NotBefore) || !now.Before(ca.cert.NotAfter) {
		return nil, fmt.Errorf("local HTTPS certificate authority is outside its validity period")
	}
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return nil, err
	}
	id, err := serial()
	if err != nil {
		return nil, err
	}
	end := now.AddDate(0, 1, 0)
	if ca.cert.NotAfter.Before(end) {
		end = ca.cert.NotAfter
	}
	tmpl := &x509.Certificate{SerialNumber: id, Subject: pkix.Name{CommonName: host}, DNSNames: []string{host}, NotBefore: now.Add(-5 * time.Minute), NotAfter: end, KeyUsage: x509.KeyUsageDigitalSignature, ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth}}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, ca.cert, &key.PublicKey, ca.key)
	if err != nil {
		return nil, err
	}
	leaf, err := x509.ParseCertificate(der)
	if err != nil {
		return nil, err
	}
	return &tls.Certificate{Certificate: [][]byte{der}, PrivateKey: key, Leaf: leaf}, nil
}

func (ca localCA) serverTLS(host string, clock func() time.Time) (*tls.Config, error) {
	current, err := ca.issue(host, clock())
	if err != nil {
		return nil, err
	}
	var mu sync.Mutex
	return &tls.Config{MinVersion: tls.VersionTLS12, GetCertificate: func(*tls.ClientHelloInfo) (*tls.Certificate, error) {
		mu.Lock()
		defer mu.Unlock()
		now := clock()
		end := current.Leaf.NotAfter
		if !now.Before(current.Leaf.NotBefore) && now.Before(end) &&
			(now.Add(24*time.Hour).Before(end) || !end.Before(ca.cert.NotAfter)) {
			return current, nil
		}
		next, err := ca.issue(host, now)
		if err != nil {
			return nil, err
		}
		current = next
		return current, nil
	}}, nil
}

const httpsNameLabel = "io.codeyard.https.name"

func validDNSLabel(s string) bool {
	if len(s) == 0 || len(s) > 63 || s[0] == '-' || s[len(s)-1] == '-' {
		return false
	}
	for _, v := range s {
		if !(v >= 'A' && v <= 'Z' || v >= 'a' && v <= 'z' || v >= '0' && v <= '9' || v == '-') {
			return false
		}
	}
	return true
}

func validHTTPSName(s string) bool {
	if len(s)+len(".localhost") > 253 {
		return false
	}
	for _, part := range strings.Split(s, ".") {
		if !validDNSLabel(part) {
			return false
		}
	}
	return true
}

func localHostname(c *container) string {
	if name := c.Spec.Labels[httpsNameLabel]; name != "" && validHTTPSName(name) {
		return strings.ToLower(name) + ".localhost"
	}
	project, svc := c.Spec.Labels["com.docker.compose.project"], c.Spec.Labels["com.docker.compose.service"]
	if validDNSLabel(project) && validDNSLabel(svc) {
		return strings.ToLower(svc+"."+project) + ".localhost"
	}
	if validDNSLabel(c.Name) {
		return strings.ToLower(c.Name) + ".localhost"
	}
	return c.ID[:12] + ".localhost"
}

// Reserve one port on both loopback addresses before publishing a URL. IPv6
// can be disabled on a Linux host, in which case the IPv4 endpoint is enough.
func listenHTTPSLoopback(preferred int) ([]net.Listener, error) {
	port := preferred
	var err error
	for range 16 {
		var v4 net.Listener
		v4, err = net.Listen("tcp4", net.JoinHostPort("127.0.0.1", strconv.Itoa(port)))
		if err != nil {
			if port == 0 {
				return nil, err
			}
			port = 0
			continue
		}
		assigned := v4.Addr().(*net.TCPAddr).Port
		var v6 net.Listener
		v6, err = net.Listen("tcp6", net.JoinHostPort("::1", strconv.Itoa(assigned)))
		if err == nil {
			return []net.Listener{v4, v6}, nil
		}
		if errors.Is(err, syscall.EAFNOSUPPORT) || errors.Is(err, syscall.EPROTONOSUPPORT) || errors.Is(err, syscall.EADDRNOTAVAIL) {
			return []net.Listener{v4}, nil
		}
		v4.Close()
		if !errors.Is(err, syscall.EADDRINUSE) {
			return nil, err
		}
		port = 0
	}
	return nil, fmt.Errorf("reserve HTTPS port on both loopback addresses: %w", err)
}

func (c *container) closeHTTPS() {
	for _, route := range c.domains {
		route.transport.CloseIdleConnections()
	}
	c.domains = nil
	for _, svc := range c.https {
		svc.server.Close()
		for _, listener := range svc.listeners {
			listener.Close()
		}
		svc.transport.CloseIdleConnections()
	}
	c.https = nil
}

func httpsCLI(root string, args []string) error {
	asJSON := len(args) > 0 && args[0] == "--json"
	if asJSON {
		args = args[1:]
	}
	if len(args) < 1 || len(args) > 2 || args[0] == "" {
		return fmt.Errorf("usage: codeyard-runtime https [--json] CONTAINER [HOST_PORT | CONTAINER_PORT/tcp]")
	}
	if err := ensureEngine(root); err != nil {
		return err
	}
	path := "/containers/" + url.PathEscape(args[0]) + "/codeyard-https"
	if len(args) == 2 {
		path += "?port=" + url.QueryEscape(args[1])
	}
	var endpoint struct{ URL, CA string }
	call := socketJSON(filepath.Join(root, "docker.sock"), 10*time.Second)
	if err := call("POST", path, nil, &endpoint); err != nil {
		return err
	}
	if asJSON {
		return json.NewEncoder(os.Stdout).Encode(endpoint)
	}
	fmt.Println(endpoint.URL)
	return nil
}

// Identify each publication by container port and binding position. The host
// port assigned by Docker can change independently on every start.
type httpsBinding struct{ key, address string }

func httpsBindings(c *container) map[string]httpsBinding {
	ports := map[string]httpsBinding{}
	for dst, bindings := range c.publishedPorts() {
		if strings.HasSuffix(dst, "/tcp") {
			for i, b := range bindings {
				if _, exists := ports[b.HostPort]; exists {
					ports[b.HostPort] = httpsBinding{}
					continue
				}
				ports[b.HostPort] = httpsBinding{key: dst + "#" + strconv.Itoa(i), address: b.hostAddress()}
			}
		}
	}
	return ports
}

func (e *engine) restoreHTTPS(c *container) {
	if len(c.HTTPSPorts) == 0 {
		return
	}
	ports := httpsBindings(c)
	for key := range c.HTTPSPorts {
		if strings.HasSuffix(key, "/tcp") {
			ports[key] = httpsBinding{key: key}
		}
	}
	for port, target := range ports {
		if c.HTTPSPorts[target.key] != 0 {
			if _, err := e.localHTTPS(c, port); err != nil {
				fmt.Fprintf(os.Stderr, "restore HTTPS for %s port %s: %v\n", c.Name, port, err)
			}
		}
	}
}

type httpTarget struct {
	port, key, host, number string
	direct                  bool
	guestPort               uint16
}

// Bare ports select a host binding. The /tcp suffix selects the container port.
func (e *engine) httpTarget(c *container, port string) (httpTarget, error) {
	if c.Status != "running" {
		return httpTarget{}, fmt.Errorf("container is stopped")
	}
	ports := httpsBindings(c)
	if port == "" {
		var choices []string
		for p := range ports {
			choices = append(choices, p)
		}
		kind := "published TCP host port"
		if len(choices) == 0 {
			kind = "container TCP port"
			for p := range c.Spec.ExposedPorts {
				if strings.HasSuffix(p, "/tcp") {
					choices = append(choices, p)
				}
			}
		}
		if len(choices) == 0 && c.Backend != "native" && c.supportsWorkloadControls() {
			if live, err := e.controlWorkload(c, shared.Control{Action: "listeners"}); err == nil {
				for _, p := range live.ListeningTCP {
					choices = append(choices, strconv.Itoa(int(p))+"/tcp")
				}
			}
		}
		switch len(choices) {
		case 0:
			return httpTarget{}, fmt.Errorf("specify a container port such as 8080/tcp")
		case 1:
			port = choices[0]
		default:
			sort.Strings(choices)
			return httpTarget{}, fmt.Errorf("choose a %s: %s", kind, strings.Join(choices, ", "))
		}
	}
	portNumber, direct := strings.CutSuffix(port, "/tcp")
	n, err := strconv.ParseUint(portNumber, 10, 16)
	if err != nil || n == 0 {
		return httpTarget{}, fmt.Errorf("invalid TCP port")
	}
	if direct {
		port = strconv.FormatUint(n, 10) + "/tcp"
	}
	target, ok := ports[port]
	key := target.key
	if direct {
		key, ok = port, true
	}
	if !ok {
		return httpTarget{}, fmt.Errorf("container has no matching published TCP port")
	}
	if key == "" {
		return httpTarget{}, fmt.Errorf("host port is published on multiple addresses; select the container port with /tcp")
	}
	return httpTarget{port: port, key: key, host: target.address, number: portNumber, direct: direct, guestPort: uint16(n)}, nil
}

func (e *engine) httpProxy(c *container, target httpTarget) (*httputil.ReverseProxy, *http.Transport) {
	backendIP := target.host
	if backendIP == "" || backendIP == "0.0.0.0" {
		backendIP = "127.0.0.1"
	}
	backend := &url.URL{Scheme: "http", Host: net.JoinHostPort(backendIP, target.number)}
	started := c.Started
	transport := &http.Transport{ResponseHeaderTimeout: 30 * time.Second, IdleConnTimeout: 30 * time.Second, DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
		e.mu.Lock()
		defer e.mu.Unlock()
		live := func() bool { return e.containers[c.ID] == c && c.Status == "running" && c.Started == started }
		if !live() {
			return nil, fmt.Errorf("container endpoint expired")
		}
		// Native host-mode services bind directly to the engine host loopback.
		if target.direct && !(c.Backend == "native" && c.Spec.HostConfig.NetworkMode == "host") {
			socket := e.workloadSocket(c)
			e.mu.Unlock()
			conn, err := dialGuestPort(ctx, socket, shared.Request{ID: c.ID, Forward: target.guestPort})
			e.mu.Lock()
			if err != nil {
				return nil, err
			}
			if !live() {
				conn.Close()
				return nil, fmt.Errorf("container endpoint expired")
			}
			return conn, nil
		}
		return (&net.Dialer{Timeout: 2 * time.Second}).DialContext(ctx, network, address)
	}}
	proxy := &httputil.ReverseProxy{Transport: transport, Rewrite: func(r *httputil.ProxyRequest) { r.SetURL(backend); r.Out.Host = r.In.Host; r.SetXForwarded() }}
	return proxy, transport
}
func (e *engine) localHTTPS(c *container, port string) (string, error) {
	target, err := e.httpTarget(c, port)
	if err != nil {
		return "", err
	}
	port, key := target.port, target.key
	if svc := c.https[port]; svc != nil {
		return svc.url, nil
	}
	ca, err := openLocalCA(e.root)
	if err != nil {
		return "", err
	}
	host := localHostname(c)
	tlsConfig, err := ca.serverTLS(host, time.Now)
	if err != nil {
		return "", err
	}
	preferred := c.HTTPSPorts[key]
	listeners, err := listenHTTPSLoopback(preferred)
	if err != nil {
		return "", err
	}
	assigned := listeners[0].Addr().(*net.TCPAddr).Port
	if assigned != preferred {
		if c.HTTPSPorts == nil {
			c.HTTPSPorts = map[string]int{}
		}
		c.HTTPSPorts[key] = assigned
		if err := e.save(c); err != nil {
			if preferred == 0 {
				delete(c.HTTPSPorts, key)
			} else {
				c.HTTPSPorts[key] = preferred
			}
			for _, listener := range listeners {
				listener.Close()
			}
			return "", err
		}
	}
	endpoint := net.JoinHostPort(host, strconv.Itoa(assigned))
	proxy, transport := e.httpProxy(c, target)
	server := &http.Server{ReadHeaderTimeout: 5 * time.Second, IdleTimeout: 30 * time.Second, Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Host != endpoint {
			http.Error(w, "unknown runtime hostname", http.StatusMisdirectedRequest)
			return
		}
		proxy.ServeHTTP(w, r)
	})}
	if c.https == nil {
		c.https = map[string]*httpsService{}
	}
	address := "https://" + endpoint
	c.https[port] = &httpsService{url: address, server: server, transport: transport, listeners: listeners}
	for _, listener := range listeners {
		go server.Serve(tls.NewListener(listener, tlsConfig))
	}
	return address, nil
}
