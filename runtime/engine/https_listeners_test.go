package main

import (
	"errors"
	"net"
	"syscall"
	"testing"
)

func TestHTTPSLoopbackFamilies(t *testing.T) {
	v6, err := net.Listen("tcp6", "[::1]:0")
	want := 2
	switch {
	case err == nil:
		v6.Close()
	case errors.Is(err, syscall.EAFNOSUPPORT), errors.Is(err, syscall.EPROTONOSUPPORT), errors.Is(err, syscall.EADDRNOTAVAIL):
		want = 1
	default:
		t.Fatal(err)
	}
	listeners, err := listenHTTPSLoopback(0)
	if err != nil {
		t.Fatal(err)
	}
	for _, listener := range listeners {
		defer listener.Close()
	}
	if len(listeners) != want {
		t.Fatalf("got %d loopback listeners, want %d", len(listeners), want)
	}
	port := listeners[0].Addr().(*net.TCPAddr).Port
	for _, listener := range listeners {
		addr := listener.Addr().(*net.TCPAddr)
		if !addr.IP.IsLoopback() || addr.Port != port {
			t.Fatalf("unexpected HTTPS address %v", addr)
		}
	}
	t.Logf("verified %d loopback listeners", want)
}
