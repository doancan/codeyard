package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"os"
	"path/filepath"
	"strconv"
	"time"

	"codeyard/runtime/shared"
)

type localService struct {
	address  string
	listener net.Listener
	cancel   context.CancelFunc
}

func listClusterServices(ctx context.Context, root string) (map[uint16]string, error) {
	data, err := os.ReadFile(filepath.Join(root, "kubernetes", "kubeconfig"))
	if err != nil {
		return nil, err
	}
	var cfg struct {
		Clusters []struct {
			Cluster struct {
				Server string
				CA     []byte `json:"certificate-authority-data"`
			}
		}
		Users []struct {
			User struct {
				Cert []byte `json:"client-certificate-data"`
				Key  []byte `json:"client-key-data"`
			}
		}
	}
	if err = json.Unmarshal(data, &cfg); err != nil {
		return nil, err
	}
	if len(cfg.Clusters) != 1 || len(cfg.Users) != 1 {
		return nil, fmt.Errorf("invalid cluster credentials")
	}
	cluster, user := cfg.Clusters[0].Cluster, cfg.Users[0].User
	req, err := http.NewRequestWithContext(ctx, "GET", cluster.Server+"/api/v1/services", nil)
	if err != nil {
		return nil, err
	}
	if req.URL.Scheme != "https" || req.URL.Hostname() != "127.0.0.1" {
		return nil, fmt.Errorf("cluster API must use local HTTPS")
	}
	pair, err := tls.X509KeyPair(user.Cert, user.Key)
	if err != nil {
		return nil, err
	}
	roots := x509.NewCertPool()
	if !roots.AppendCertsFromPEM(cluster.CA) {
		return nil, fmt.Errorf("invalid cluster CA")
	}
	transport := &http.Transport{TLSClientConfig: &tls.Config{MinVersion: tls.VersionTLS12, RootCAs: roots, Certificates: []tls.Certificate{pair}}, DisableKeepAlives: true}
	client := http.Client{Transport: transport, Timeout: 4 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	res, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	if res.StatusCode != 200 {
		return nil, fmt.Errorf("service list: %s", res.Status)
	}
	var list struct {
		Items []struct {
			Spec struct {
				Type, ClusterIP string
				Ports           []struct {
					Port     uint16
					Protocol string
				}
			}
		}
	}
	if err = json.NewDecoder(io.LimitReader(res.Body, 8<<20)).Decode(&list); err != nil {
		return nil, err
	}
	wanted := map[uint16]string{}
	for _, item := range list.Items {
		s := item.Spec
		ip, err := netip.ParseAddr(s.ClusterIP)
		if s.Type != "LoadBalancer" || err != nil || !netip.MustParsePrefix("10.43.0.0/16").Contains(ip) {
			continue
		}
		for _, p := range s.Ports {
			if p.Protocol != "TCP" || p.Port == 0 {
				continue
			}
			if _, exists := wanted[p.Port]; exists {
				wanted[p.Port] = ""
			} else {
				wanted[p.Port] = ip.String()
			}
		}
	}
	return wanted, nil
}

// Follow Service changes for this VM lifetime. Close old clients as well as
// listeners when a service changes its destination or loses ownership of a port.
func publishClusterServices(root, socket string, done <-chan struct{}) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		select {
		case <-done:
			cancel()
		case <-ctx.Done():
		}
	}()
	active := map[uint16]localService{}
	defer func() {
		for _, service := range active {
			service.cancel()
			service.listener.Close()
		}
	}()
	tick := time.NewTicker(3 * time.Second)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
		wanted, err := listClusterServices(ctx, root)
		if err != nil {
			continue
		}
		for port, l := range active {
			if wanted[port] != l.address {
				l.cancel()
				l.listener.Close()
				delete(active, port)
			}
		}
		for port, address := range wanted {
			if address == "" || active[port].listener != nil {
				continue
			}
			ln, err := net.Listen("tcp4", net.JoinHostPort("127.0.0.1", strconv.Itoa(int(port))))
			if err != nil {
				continue
			}
			serviceCtx, closeService := context.WithCancel(ctx)
			active[port] = localService{address, ln, closeService}
			go serveClusterPort(serviceCtx, ln, socket, shared.Request{Forward: port, ServiceIP: address})
		}
	}
}
func serveClusterPort(ctx context.Context, ln net.Listener, socket string, req shared.Request) {
	slots := make(chan struct{}, 128)
	for {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		select {
		case slots <- struct{}{}:
			go func() {
				defer func() { <-slots }()
				stop := context.AfterFunc(ctx, func() { conn.Close() })
				defer stop()
				relayGuestPort(socket, req, conn.(*net.TCPConn))
			}()
		default:
			conn.Close()
		}
	}
}
