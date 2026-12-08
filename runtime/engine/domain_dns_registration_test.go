package main

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestDNSRegistrationRollback(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "codeyard-localhost.conf")
	restarts := 0
	restart := func() error { restarts++; return nil }
	for i := 0; i < 2; i++ {
		if err := dnsmasqResolver.change(dir, 1053, restart); err != nil {
			t.Fatal(err)
		}
	}
	if restarts != 1 {
		t.Fatalf("unexpected restarts: %d", restarts)
	}
	for _, port := range []uint16{2053, 0} {
		calls := 0
		err := dnsmasqResolver.change(dir, port, func() error {
			calls++
			if calls == 1 {
				return errors.New("reload failed")
			}
			return nil
		})
		b, readErr := os.ReadFile(path)
		if err == nil || calls != 2 || readErr != nil || string(b) != string(dnsmasqResolver.contents(1053)) {
			t.Fatalf("failed rollback of %d: %s %v %v", port, b, err, readErr)
		}
	}
	if err := dnsmasqResolver.change(dir, 0, restart); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("server=/example/127.0.0.2\n"), 0644); err != nil {
		t.Fatal(err)
	}
	for _, port := range []uint16{1053, 0} {
		if err := dnsmasqResolver.change(dir, port, restart); err == nil {
			t.Fatal("foreign rule changed")
		}
	}
}

func TestDNSRegistrationUpgradesLocalhostRule(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "codeyard-localhost.conf")
	if err := os.WriteFile(path, []byte(dnsmasqDomainHeader+"1053\n"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := dnsmasqResolver.change(dir, 1053, func() error { return nil }); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil || string(data) != string(dnsmasqResolver.contents(1053)) {
		t.Fatalf("upgrade: %q %v", data, err)
	}
}
