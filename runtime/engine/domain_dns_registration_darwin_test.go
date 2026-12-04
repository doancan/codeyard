package main

import (
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

func TestMacResolverFile(t *testing.T) {
	dir := t.TempDir()
	udp, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	tcp, err := net.Listen("tcp4", udp.LocalAddr().String())
	if err != nil {
		udp.Close()
		t.Fatal(err)
	}
	server := &domainDNS{port: uint16(udp.LocalAddr().(*net.UDPAddr).Port), udp: udp, tcp: tcp}
	server.serve(&engine{containers: map[string]*container{"test": {Name: "test", Status: "running"}}})
	defer server.close()
	apply := func(port uint16) error { return macDomainResolver.change(dir, port, func() error { return nil }) }
	path := filepath.Join(dir, aliasZone)
	// Existing installations used a port appended to the nameserver address.
	if err := os.WriteFile(path, []byte(oldMacResolverHeader+"1053\n"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := apply(server.port); err != nil {
		t.Fatal(err)
	}
	// Open the generated file with Apple's DNS client. This exercises the
	// custom port without registering a system-wide resolver on the test Mac.
	out, err := exec.Command("python3", "-c", `
import ctypes as c, socket, struct, sys
lib = c.CDLL("/usr/lib/libresolv.dylib")
lib.dns_open.argtypes = [c.c_char_p]
lib.dns_open.restype = c.c_void_p
lib.dns_free.argtypes = [c.c_void_p]
lib.dns_query.argtypes = [c.c_void_p, c.c_char_p, c.c_uint32, c.c_uint32, c.c_void_p, c.c_uint32, c.c_void_p, c.POINTER(c.c_uint32)]
handle = lib.dns_open(sys.argv[1].encode())
assert handle
try:
    for kind, family, expected in ((1, socket.AF_INET, "127.0.0.1"), (28, socket.AF_INET6, "::1")):
        answer = c.create_string_buffer(4096)
        source = c.create_string_buffer(128)
        length = c.c_uint32(len(source))
        n = lib.dns_query(handle, b"test.codeyard.local", 1, kind, answer, len(answer), source, c.byref(length))
        assert n >= 12 and struct.unpack_from("!H", answer, 6)[0] == 1, n
        assert socket.inet_ntop(family, answer.raw[:n][-(4 if kind == 1 else 16):]) == expected
finally:
    lib.dns_free(handle)
`, path).CombinedOutput()
	if err != nil {
		t.Fatalf("Apple DNS client: %v: %s", err, out)
	}
	if err = apply(0); err != nil {
		t.Fatal(err)
	}
	if _, err = os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("unregister: %v", err)
	}
	if err = os.WriteFile(path, []byte("nameserver 192.0.2.1\n"), 0644); err != nil {
		t.Fatal(err)
	}
	if err = apply(server.port); err == nil {
		t.Fatal("overwrote a foreign configuration")
	}
}
