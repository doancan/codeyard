package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/netip"
	"os"
	"path/filepath"
	"time"
)

func listClusterServices(ctx context.Context, root string) (map[servicePort]serviceTarget, error) {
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
	wanted := map[servicePort]serviceTarget{}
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
			port := servicePort{number: p.Port}
			if _, exists := wanted[port]; exists {
				wanted[port] = serviceTarget{}
			} else {
				wanted[port] = serviceTarget{clusterIP: ip.String()}
			}
		}
	}
	return wanted, nil
}

// Follow Service changes for this VM lifetime. Close old clients as well as
// listeners when a service changes its destination or loses ownership of a port.
func publishClusterServices(root, socket string, done <-chan struct{}) {
	publishGuestServices(socket, done, 3*time.Second, func(ctx context.Context) (map[servicePort]serviceTarget, error) {
		return listClusterServices(ctx, root)
	})
}
