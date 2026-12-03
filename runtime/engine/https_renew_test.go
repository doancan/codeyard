package main

import (
	"crypto/tls"
	"crypto/x509"
	"fmt"
	"io"
	"net"
	"net/http"
	"sync/atomic"
	"testing"
	"time"
)

func TestLocalHTTPSRenewsOnSameListener(t *testing.T) {
	ca, err := openLocalCA(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	var seconds atomic.Int64
	seconds.Store(time.Now().Unix())
	clock := func() time.Time { return time.Unix(seconds.Load(), 0) }
	const host = "web.localhost"
	config, err := ca.serverTLS(host, clock)
	if err != nil {
		t.Fatal(err)
	}
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	server := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, "service") })}
	go server.Serve(tls.NewListener(ln, config))
	defer server.Close()
	pool := x509.NewCertPool()
	pool.AddCert(ca.cert)
	client := http.Client{Timeout: 3 * time.Second, Transport: &http.Transport{DisableKeepAlives: true, TLSClientConfig: &tls.Config{RootCAs: pool, ServerName: host, Time: clock}}}
	address := "https://" + ln.Addr().String()
	fetch := func() *x509.Certificate {
		t.Helper()
		res, err := client.Get(address)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		body, err := io.ReadAll(res.Body)
		if err != nil || string(body) != "service" {
			t.Fatalf("response %q, %v", body, err)
		}
		return res.TLS.PeerCertificates[0]
	}
	first := fetch()
	seconds.Store(first.NotAfter.Add(-48 * time.Hour).Unix())
	if !fetch().Equal(first) {
		t.Fatal("premature renewal")
	}
	seconds.Store(first.NotAfter.Add(-time.Hour).Unix())
	second := fetch()
	if second.Equal(first) || !second.NotAfter.After(first.NotAfter) {
		t.Fatal("certificate did not renew")
	}
	seconds.Store(second.NotAfter.Add(time.Hour).Unix())
	if fetch().Equal(second) {
		t.Fatal("idle endpoint kept an expired certificate")
	}
	seconds.Store(ca.cert.NotAfter.Add(-time.Hour).Unix())
	last := fetch()
	if !last.NotAfter.Equal(ca.cert.NotAfter) || !fetch().Equal(last) {
		t.Fatal("unexpected renewal near CA expiry")
	}
	seconds.Store(ca.cert.NotAfter.Unix())
	if _, err := client.Get(address); err == nil {
		t.Fatal("expired CA accepted")
	}
}
