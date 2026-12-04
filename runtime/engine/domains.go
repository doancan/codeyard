// Shared HTTP and HTTPS listeners for container hostnames in one runtime store.
package main

import (
	"crypto/tls"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"net"
	"net/http"
	"net/http/httputil"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

const domainPortLabel = "io.codeyard.domains.port"

type domainPorts struct{ HTTP, HTTPS uint16 }
type domainRoute struct {
	proxy     *httputil.ReverseProxy
	transport *http.Transport
	tls       *tls.Config
}
type domainEndpoint struct {
	server  *http.Server
	sockets []net.Listener
}

func (d domainEndpoint) close() {
	d.server.Close()
	for _, l := range d.sockets {
		l.Close()
	}
}

type domainRouter struct {
	engine       *engine
	admin        *http.Server
	mu           sync.Mutex
	ports        domainPorts
	active       map[uint16]domainEndpoint
	dns          *domainDNS
	aliasEnabled atomic.Bool
	dnsError     string
	startupError string
}

// Both public suffixes use the same container, Compose and label naming rules.
func canonicalDomain(host string) string {
	if prefix, ok := strings.CutSuffix(host, "."+aliasZone); ok && len(host) <= 253 {
		return prefix + ".localhost"
	}
	if strings.HasSuffix(host, ".localhost") {
		return host
	}
	return ""
}

func (d *domainRouter) route(host string) (*domainRoute, int, error) {
	e := d.engine
	e.mu.Lock()
	defer e.mu.Unlock()
	canonical := canonicalDomain(host)
	if canonical == "" || (canonical != host && !d.aliasEnabled.Load()) {
		return nil, http.StatusNotFound, fmt.Errorf("unknown runtime hostname")
	}
	var containerMatch *container
	for _, c := range e.containers {
		if c.Status != "running" || localHostname(c) != canonical {
			continue
		}
		if containerMatch != nil {
			return nil, http.StatusConflict, fmt.Errorf("multiple running containers use %s", host)
		}
		containerMatch = c
	}
	if containerMatch == nil {
		return nil, http.StatusNotFound, fmt.Errorf("unknown runtime hostname")
	}
	c := containerMatch
	if c.domains[host] == nil {
		port := c.Spec.Labels[domainPortLabel]
		if port != "" {
			port += "/tcp"
		}
		target, err := e.httpTarget(c, port)
		if err != nil {
			return nil, http.StatusConflict, err
		}
		var ca localCA
		if host == canonical {
			ca, err = openLocalCA(e.root)
		} else {
			ca, err = openAliasCA(e.root)
		}
		if err != nil {
			return nil, 500, err
		}
		config, err := ca.serverTLS(host, time.Now)
		if err != nil {
			return nil, 500, err
		}
		proxy, transport := e.httpProxy(c, target)
		if c.domains == nil {
			c.domains = make(map[string]*domainRoute)
		}
		c.domains[host] = &domainRoute{proxy, transport, config}
	}
	return c.domains[host], 200, nil
}

func (d *domainRouter) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	host := r.Host
	if h, _, err := net.SplitHostPort(host); err == nil {
		host = h
	}
	host = strings.TrimSuffix(strings.ToLower(host), ".")
	if canonicalDomain(host) == "" || (r.TLS != nil && !strings.EqualFold(strings.TrimSuffix(r.TLS.ServerName, "."), host)) {
		http.Error(w, "unknown runtime hostname", http.StatusMisdirectedRequest)
		return
	}
	route, status, err := d.route(host)
	if err != nil {
		http.Error(w, err.Error(), status)
		return
	}
	route.proxy.ServeHTTP(w, r)
}

// Duplicate an existing pair when the two protocols exchange ports. Both
// reservations must succeed before retiring the current configuration.
func domainSockets(port uint16, previous domainEndpoint) (sockets []net.Listener, err error) {
	defer func() {
		if err != nil {
			for _, l := range sockets {
				l.Close()
			}
		}
	}()
	if len(previous.sockets) > 0 {
		for _, l := range previous.sockets {
			file, e := l.(*net.TCPListener).File()
			if e != nil {
				return sockets, e
			}
			copy, e := net.FileListener(file)
			file.Close()
			if e != nil {
				return sockets, e
			}
			sockets = append(sockets, copy)
		}
		return sockets, nil
	}
	for _, host := range []string{"127.0.0.1", "::1"} {
		network := "tcp4"
		if host == "::1" {
			network = "tcp6"
		}
		l, e := net.Listen(network, net.JoinHostPort(host, strconv.Itoa(int(port))))
		if e != nil {
			if network == "tcp6" && (errors.Is(e, syscall.EAFNOSUPPORT) || errors.Is(e, syscall.EPROTONOSUPPORT) || errors.Is(e, syscall.EADDRNOTAVAIL)) {
				continue
			}
			return sockets, e
		}
		sockets = append(sockets, l)
	}
	return sockets, nil
}

func (d *domainRouter) configure(ports domainPorts, persist bool) error {
	if ports != (domainPorts{}) && (ports.HTTP == 0 || ports.HTTPS == 0 || ports.HTTP == ports.HTTPS) {
		return fmt.Errorf("choose two distinct ports between 1 and 65535")
	}
	staged := map[uint16]domainEndpoint{}
	applied := false
	defer func() {
		if !applied {
			for _, ep := range staged {
				ep.close()
			}
		}
	}()
	for _, port := range []uint16{ports.HTTP, ports.HTTPS} {
		if port == 0 {
			continue
		}
		current := d.active[port]
		if current.server != nil && (port == ports.HTTP) == (port == d.ports.HTTP) {
			continue
		}
		sockets, err := domainSockets(port, current)
		if err != nil {
			return err
		}
		staged[port] = domainEndpoint{&http.Server{Handler: d, ReadHeaderTimeout: 5 * time.Second, IdleTimeout: 30 * time.Second}, sockets}
	}
	if ports.HTTPS != 0 {
		d.engine.mu.Lock()
		_, err := openLocalCA(d.engine.root)
		d.engine.mu.Unlock()
		if err != nil {
			return err
		}
	}
	if persist {
		if err := atomicJSON(filepath.Join(d.engine.root, "domains.json"), ports); err != nil {
			return err
		}
	}
	for port, ep := range d.active {
		if (port != ports.HTTP && port != ports.HTTPS) || staged[port].server != nil {
			ep.close()
			delete(d.active, port)
		}
	}
	for port, ep := range staged {
		d.active[port] = ep
		for _, l := range ep.sockets {
			if port == ports.HTTPS {
				l = tls.NewListener(l, &tls.Config{MinVersion: tls.VersionTLS12, GetCertificate: func(hello *tls.ClientHelloInfo) (*tls.Certificate, error) {
					host := strings.TrimSuffix(strings.ToLower(hello.ServerName), ".")
					route, _, err := d.route(host)
					if err != nil {
						return nil, err
					}
					return route.tls.GetCertificate(hello)
				}})
			}
			go ep.server.Serve(l)
		}
	}
	d.ports = ports
	d.startupError = ""
	applied = true
	return nil
}

func startDomainRouter(e *engine) (*domainRouter, error) {
	d := &domainRouter{engine: e, active: map[uint16]domainEndpoint{}}
	path := filepath.Join(e.root, "web.sock")
	if info, err := os.Lstat(path); err == nil && info.Mode()&os.ModeSocket != 0 {
		conn, dialErr := net.DialTimeout("unix", path, time.Second)
		if dialErr == nil {
			conn.Close()
			return nil, fmt.Errorf("domain management socket already in use: %s", path)
		}
		if !errors.Is(dialErr, syscall.ECONNREFUSED) {
			return nil, dialErr
		}
		if err = os.Remove(path); err != nil {
			return nil, err
		}
	}
	l, err := net.Listen("unix", path)
	if err != nil {
		return nil, err
	}
	data, err := os.ReadFile(filepath.Join(e.root, "domains.json"))
	if err == nil {
		var saved domainPorts
		if err = json.Unmarshal(data, &saved); err == nil {
			err = d.configure(saved, false)
		}
	}
	if err != nil && !os.IsNotExist(err) {
		d.startupError = err.Error()
		fmt.Fprintln(os.Stderr, "restore domain router:", err)
	}
	d.restoreDNS()
	d.admin = &http.Server{ReadHeaderTimeout: 5 * time.Second, Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/vm-settings" {
			e.vmSettingsAdmin(w, r)
			return
		}
		d.mu.Lock()
		defer d.mu.Unlock()
		if r.URL.Path == "/domains/dns" {
			d.dnsAdmin(w, r)
			return
		}
		if r.URL.Path == "/registries" {
			registryAdmin(e.root, w, r)
			return
		}
		if r.URL.Path != "/domains" {
			http.NotFound(w, r)
			return
		}
		switch r.Method {
		case "GET":
		case "PUT", "PATCH":
			var ports domainPorts
			if err := decode(r, &ports); err != nil {
				problem(w, 400, err)
				return
			}
			if r.Method == "PATCH" {
				defaults := d.ports
				if defaults == (domainPorts{}) {
					defaults = domainPorts{80, 443}
				}
				if ports.HTTP == 0 {
					ports.HTTP = defaults.HTTP
				}
				if ports.HTTPS == 0 {
					ports.HTTPS = defaults.HTTPS
				}
			}
			if err := d.configure(ports, true); err != nil {
				problem(w, 409, err)
				return
			}
		default:
			problem(w, 405, "unknown method")
			return
		}
		reply(w, 200, object{"HTTP": d.ports.HTTP, "HTTPS": d.ports.HTTPS, "CA": filepath.Join(e.root, "https-ca", "ca.pem"), "Error": d.startupError})
	})}
	go d.admin.Serve(l)
	return d, nil
}
func (d *domainRouter) close() {
	d.admin.Close()
	d.mu.Lock()
	defer d.mu.Unlock()
	d.dns.close()
	for _, ep := range d.active {
		ep.close()
	}
}
func domainsCLI(root string, args []string) error {
	if len(args) > 0 && args[0] == "dns" {
		return domainsDNSCLI(root, args[1:])
	}
	method := "GET"
	var ports domainPorts
	if len(args) > 0 {
		method = "PUT"
		switch args[0] {
		case "trust", "untrust":
			zone := "localhost"
			if len(args) == 2 {
				zone = args[1]
			} else if len(args) != 1 {
				return fmt.Errorf("usage: codeyard-runtime domains %s [localhost|codeyard.local]", args[0])
			}
			if runtime.GOOS == "darwin" && os.Geteuid() == 0 {
				return fmt.Errorf("run domains %s as the macOS login user", args[0])
			}
			if runtime.GOOS == "linux" && os.Geteuid() != 0 {
				return fmt.Errorf("system CA changes require administrator privileges; run as root with CODEYARD_RUNTIME_STORE set to %s", root)
			}
			install := args[0] == "trust"
			cert, err := domainCertificate(root, zone, install)
			if err != nil {
				return err
			}
			if runtime.GOOS == "darwin" {
				return changeMacDomainTrust(cert, install)
			}
			store, err := systemTrustStore()
			if err != nil {
				return err
			}
			return store.change(cert, install)
		case "off", "reset":
			if len(args) != 1 {
				return fmt.Errorf("unexpected arguments")
			}
			if args[0] == "reset" {
				ports = domainPorts{80, 443}
			}
		case "set":
			flags := flag.NewFlagSet("domains set", flag.ContinueOnError)
			httpPort := flags.Int("http", 0, "HTTP port")
			httpsPort := flags.Int("https", 0, "HTTPS port")
			if err := flags.Parse(args[1:]); err != nil {
				return err
			}
			method = "PATCH"
			valid := flags.NFlag() > 0 && flags.NArg() == 0
			flags.Visit(func(f *flag.Flag) {
				n, err := strconv.ParseUint(f.Value.String(), 10, 16)
				valid = valid && err == nil && n > 0
			})
			if !valid {
				return fmt.Errorf("choose HTTP and HTTPS ports between 1 and 65535")
			}
			ports = domainPorts{uint16(*httpPort), uint16(*httpsPort)}
		default:
			return fmt.Errorf("usage: codeyard-runtime domains [set --http PORT --https PORT | reset | off | trust | untrust]")
		}
	}
	if err := ensureEngine(root); err != nil {
		return err
	}
	var status json.RawMessage
	if err := socketJSON(filepath.Join(root, "web.sock"), 10*time.Second)(method, "/domains", ports, &status); err != nil {
		return err
	}
	fmt.Println(string(status))
	return nil
}
