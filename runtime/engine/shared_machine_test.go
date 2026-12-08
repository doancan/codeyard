package main

import (
	"codeyard/runtime/shared"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// Uses the packaged VM runner and its bundled offline image on either host OS.
func TestIndependentGuestLifetimes(t *testing.T) {
	runner := os.Getenv("CODEYARD_TEST_VM_RUNNER")
	if runner == "" {
		t.Skip("set CODEYARD_TEST_VM_RUNNER to the packaged runner")
	}
	e := &engine{root: t.TempDir(), runner: runner}
	first := &e.shared
	second := &sharedMachine{dataDir: filepath.Join(e.root, "group")}
	t.Cleanup(first.close)
	t.Cleanup(second.close)

	// The group receives one image through its own read-only image share.
	data, err := os.ReadFile(filepath.Join(filepath.Dir(runner), "guest", "alpine.tar.gz"))
	if err != nil {
		t.Fatal(err)
	}
	digest := fmt.Sprintf("%x", sha256.Sum256(data))
	images := filepath.Join(second.dataDir, "images")
	if err = os.MkdirAll(images, 0700); err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(filepath.Join(images, digest+".tar.gz.disk"), data, 0600); err != nil {
		t.Fatal(err)
	}
	start := func(m *sharedMachine, req shared.Request) (net.Conn, *json.Decoder) {
		t.Helper()
		e.mu.Lock()
		conn, err := m.acquire(e)
		e.mu.Unlock()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { conn.Close(); m.release() })
		conn.SetDeadline(time.Now().Add(90 * time.Second))
		if err = json.NewEncoder(conn).Encode(req); err != nil {
			t.Fatal(err)
		}
		return conn, json.NewDecoder(conn)
	}
	read := func(dec *json.Decoder, stream string) shared.Event {
		t.Helper()
		var ev shared.Event
		if err := dec.Decode(&ev); err != nil {
			t.Fatal(err)
		}
		if ev.Stream != stream {
			t.Fatalf("expected %s, got %s: %s", stream, ev.Stream, ev.Data)
		}
		return ev
	}
	// Identical workload IDs and listen ports exercise independent agent state.
	id := makeID()
	server := shared.Request{ID: id, Args: []string{"/bin/sh", "-ec", "cat /proc/sys/kernel/random/boot_id; exec nc -ll -s 127.0.0.1 -p 8787 -e /bin/cat"}}
	_, one := start(first, server)
	boot1 := strings.TrimSpace(string(read(one, "stdout").Data))
	server.Image = "sha256:" + digest
	owner, two := start(second, server)
	boot2 := strings.TrimSpace(string(read(two, "stdout").Data))
	if len(boot1) != 36 || len(boot2) != 36 || boot1 == boot2 {
		t.Fatalf("guest boot IDs: %q %q", boot1, boot2)
	}
	_, missing := start(first, shared.Request{ID: makeID(), Image: server.Image, Args: []string{"/bin/true"}})
	if msg := string(read(missing, "stderr").Data); !strings.Contains(msg, digest) || !strings.Contains(msg, "no such file") {
		t.Fatal(msg)
	}
	if ev := read(missing, "exit"); ev.Code != 125 {
		t.Fatal(ev)
	}

	sideID := makeID()
	_, side := start(second, shared.Request{ID: sideID, NetworkPeer: id, Args: []string{"/bin/sh", "-ec",
		"echo joined | nc -w 3 127.0.0.1 8787; exec nc -ll -s 127.0.0.1 -p 8788 -e /bin/cat"}})
	if output := strings.TrimSpace(string(read(side, "stdout").Data)); output != "joined" {
		t.Fatal(output)
	}
	first.close()
	if err := json.NewEncoder(owner).Encode(shared.Signal{Kill: true}); err != nil {
		t.Fatal(err)
	}
	read(two, "exit")
	result := probeWorkload(second.socket, sideID, []string{"/bin/sh", "-ec", "echo alive | nc -w 3 127.0.0.1 8788"}, 5*time.Second)
	if result.ExitCode != 0 || strings.TrimSpace(result.Output) != "alive" {
		t.Fatalf("sidecar after owner exit: %+v", result)
	}
}

func TestVolumeLeaseKernelOwnership(t *testing.T) {
	e := &engine{root: t.TempDir()}
	other := &sharedMachine{}
	vol := shared.Volume{Name: "data"}
	scratch := shared.Volume{Name: "scratch"}
	// The lease manager only opens the lock; no guest mounts these fixtures.
	for _, v := range []shared.Volume{vol, scratch} {
		dir := filepath.Join(e.root, "volumes", v.Name)
		if err := os.MkdirAll(dir, 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, "ext4.disk"), nil, 0600); err != nil {
			t.Fatal(err)
		}
	}
	acquire := func(vm *sharedMachine, volumes ...shared.Volume) func() {
		t.Helper()
		release, err := e.lockVolumes(vm, volumes)
		if err != nil {
			t.Fatal(err)
		}
		return release
	}
	a := acquire(&e.shared, vol)
	b := acquire(&e.shared, vol)
	a()
	if release, err := e.lockVolumes(other, []shared.Volume{scratch, vol}); err == nil {
		release()
		t.Fatal("two kernels acquired the same writable disk")
	}
	// The earlier scratch acquisition in the failed request rolled back.
	acquire(&e.shared, scratch)()
	b()
	acquire(other, vol)()
}
