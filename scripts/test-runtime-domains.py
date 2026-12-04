#!/usr/bin/env python3
"""Route two container hostnames through one HTTP and one TLS port."""
import argparse
from contextlib import contextmanager, nullcontext
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("bundle", type=Path)
parser.add_argument("--existing-ca", type=Path, help="seed a disposable store with an earlier engine’s test https-ca directory")
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--linux-system-dns", action="store_true", help="use the runtime listener on port 53 in a private mount namespace")
mode.add_argument("--linux-resolved", action="store_true", help="use the active systemd-resolved stub on 127.0.0.53")
mode.add_argument("--macos-system-dns", action="store_true", help="temporarily register the codeyard.local resolver on this Mac (requires sudo -v)")
args = parser.parse_args()
bundle = args.bundle.resolve()
cli = bundle / "codeyard-runtime"


mac_rule = Path("/etc/resolver/codeyard.local")
if args.macos_system_dns:
    if sys.platform != "darwin" or os.geteuid() == 0:
        parser.error("--macos-system-dns requires a regular macOS user session")
    if os.path.lexists(mac_rule):
        parser.error(f"existing resolver rule at {mac_rule}")
    if subprocess.run(["sudo", "-n", "true"]).returncode:
        parser.error("authorize resolver registration with sudo -v in this terminal first")


@contextmanager
def mac_resolver(port):
    if os.path.lexists(mac_rule):
        raise RuntimeError(f"existing resolver rule at {mac_rule}")
    command = ["sudo", "-n", bundle / "codeyard-runtime-engine", "domains", "dns"]
    subprocess.run([*command, "register", str(port)], check=True)
    expected = f"# Managed by Codeyard Runtime\ndomain codeyard.local\nport {port}\nnameserver 127.0.0.1\n".encode()
    try:
        yield
    finally:
        if mac_rule.is_symlink() or mac_rule.read_bytes() != expected:
            raise RuntimeError(f"resolver rule changed during test at {mac_rule}")
        subprocess.run([*command, "unregister"], check=True)
        assert not os.path.lexists(mac_rule)


def lookup(port, name, kind, tcp=False, server="127.0.0.1"):
    qname = b"".join(bytes([len(label)]) + label.encode() for label in name.split(".")) + b"\0"
    packet = struct.pack("!6H", 41, 256, 1, 0, 0, 0) + qname + struct.pack("!HH", kind, 1)
    with socket.socket(type=socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as sock:
        sock.settimeout(3)
        sock.connect((server, port))
        if tcp:
            sock.sendall(struct.pack("!H", len(packet)) + packet)
            with sock.makefile("rb") as stream:
                data = stream.read(struct.unpack("!H", stream.read(2))[0])
        else:
            sock.sendall(packet)
            data = sock.recv(4096)
    ident, flags, questions, answers, _, _ = struct.unpack_from("!6H", data)
    assert ident == 41 and flags & 0x8000 and questions == 1
    address = None
    if answers:
        assert answers == 1 and kind in (1, 28)
        address = socket.inet_ntop(socket.AF_INET if kind == 1 else socket.AF_INET6, data[-(4 if kind == 1 else 16):])
    return flags & 15, address

with tempfile.TemporaryDirectory() as store:
    if args.existing_ca:
        shutil.copytree(args.existing_ca, Path(store) / "https-ca")
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args, check=True):
        result = subprocess.run(args, env=env, capture_output=True, text=True, timeout=90)
        if check and result.returncode:
            print(result.stderr, file=sys.stderr)
            result.check_returncode()
        return result

    def create(name, token, *options):
        run("docker", "run", "-d", "--name", name, *options, "--expose", "8080", "alpine", "sh", "-ec",
            r"""echo "$0" >/tmp/body
cat >/tmp/serve <<'SH'
#!/bin/sh
while IFS= read -r line && [ "${#line}" -gt 1 ]; do :; done
printf 'HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n'
cat /tmp/body
SH
chmod +x /tmp/serve
exec nc -ll -p 8080 -e /tmp/serve""", token)

    def probe(host, scheme, port, address="127.0.0.1", authority=None):
        return run("curl", "-fsS", "--noproxy", "*", "--cacert", authority or (alias_ca if host.endswith(".codeyard.local") else ca), "--max-time", "3",
                   "--resolve", f"{host}:{port}:{address}", f"{scheme}://{host}:{port}/", check=False)

    def expect(host, token, plain, secure):
        for scheme, port in (("http", plain), ("https", secure)):
            for addr in ("127.0.0.1", "[::1]"):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    result = probe(host, scheme, port, addr)
                    if result.returncode == 0 and result.stdout.strip() == token:
                        break
                    time.sleep(.2)
                else:
                    raise RuntimeError(f"{host} {scheme} {addr}: {result}; {run('docker', 'ps', '-a').stdout}")

    def configure(plain, secure, check=True):
        return run(cli, "domains", "set", "--http", str(plain), "--https", str(secure), check=check)

    with socket.socket() as a, socket.socket() as b, socket.socket() as occupied:
        for sock in (a, b, occupied):
            sock.bind(("127.0.0.1", 0))
        http, https, busy = (sock.getsockname()[1] for sock in (a, b, occupied))
        a.close()
        b.close()
        try:
            info = json.loads(configure(http, https).stdout)
            assert (info["HTTP"], info["HTTPS"]) == (http, https)
            ca = info["CA"]
            original_ca = Path(ca).read_bytes()
            with socket.socket() as available:
                available.bind(("127.0.0.1", 0))
                dns = 53 if args.linux_system_dns else available.getsockname()[1]
            assert json.loads(run(cli, "domains", "dns").stdout)["Port"] == 0
            dns_info = json.loads(run(cli, "domains", "dns", str(dns)).stdout)
            assert dns_info["Port"] == dns
            alias_ca = dns_info["AliasCA"]
            with socket.socket(type=socket.SOCK_DGRAM) as used:
                used.bind(("127.0.0.1", 0))
                assert run(cli, "domains", "dns", str(used.getsockname()[1]), check=False).returncode
            assert lookup(dns, "unrelated.example", 1) == (5, None)
            assert lookup(dns, "one.localhost", 1) == (3, None)
            create("one", "dedicated", "--label", "io.codeyard.runtime=dedicated")
            create("two", "shared", "--label", "io.codeyard.runtime=shared",
                   "--label", "io.codeyard.https.name=api.demo", "--expose", "8000",
                   "--label", "io.codeyard.domains.port=8080")
            expect("one.localhost", "dedicated", http, https)
            expect("api.demo.localhost", "shared", http, https)
            expect("one.codeyard.local", "dedicated", http, https)
            expect("api.demo.codeyard.local", "shared", http, https)
            assert probe("one.codeyard.local", "https", https, authority=ca).returncode == 60
            assert probe("one.localhost", "https", https, authority=alias_ca).returncode == 60
            for name in ("one.localhost", "api.demo.localhost", "one.codeyard.local", "api.demo.codeyard.local"):
                for tcp in (True, False):
                    assert lookup(dns, name, 1, tcp) == (0, "127.0.0.1")
                    assert lookup(dns, name, 28, tcp) == (0, "::1")
                    assert lookup(dns, name, 16, tcp) == (0, None)
            if args.linux_resolved:
                assert json.loads(run(cli, "domains", "dns", "off").stdout)["Port"] == 0
                for host in ("one.localhost", "api.demo.localhost"):
                    for kind, address in ((1, "127.0.0.1"), (28, "::1")):
                        assert lookup(53, host, kind, server="127.0.0.53") == (0, address)
            if args.linux_system_dns or args.linux_resolved or sys.platform == "darwin":
                # A private mount namespace lets glibc use the runtime DNS server
                # without touching the host/container resolver configuration.
                prefix = []
                if args.linux_system_dns or args.linux_resolved:
                    resolv = Path(store) / "resolv.conf"
                    address = "127.0.0.53" if args.linux_resolved else "127.0.0.1"
                    resolv.write_text(f"nameserver {address}\noptions timeout:1 attempts:1\n")
                    prefix = ["unshare", "--mount", "--propagation", "private", "sh", "-ec",
                              'mount --bind "$1" /etc/resolv.conf; shift; exec "$@"', "sh", str(resolv)]
                services = [("one.localhost", "dedicated", ca), ("api.demo.localhost", "shared", ca)]
                if args.linux_system_dns or args.macos_system_dns:
                    services += [("one.codeyard.local", "dedicated", alias_ca), ("api.demo.codeyard.local", "shared", alias_ca)]
                with mac_resolver(dns) if args.macos_system_dns else nullcontext():
                    for host, body, authority in services:
                        run(*prefix, sys.executable, "-c", """
import http.client, socket, ssl, sys, time
host, port, ca, body, system_alias = sys.argv[1:]
deadline = time.monotonic() + 20
while system_alias == "True":
    try:
        for family, expected in ((socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")):
            records = socket.getaddrinfo(host, int(port), family, socket.SOCK_STREAM)
            assert {record[4][0] for record in records} == {expected}, records
        break
    except (socket.gaierror, AssertionError):
        if time.monotonic() >= deadline:
            raise
        time.sleep(.25)
c = http.client.HTTPSConnection(host, int(port), timeout=4, context=ssl.create_default_context(cafile=ca))
c.request("GET", "/")
r = c.getresponse()
assert r.status == 200 and r.read().strip() == body.encode()
""", host, str(https), authority, body, str(args.macos_system_dns and host.endswith(".codeyard.local")))
                if args.macos_system_dns:
                    print("macOS resolved both codeyard.local aliases over IPv4 and IPv6, served dedicated and shared HTTPS responses and removed the resolver rule")
            if args.linux_system_dns and Path("/usr/sbin/update-ca-certificates").is_file():
                # Bind private Debian-family CA directories over their system paths
                # for every trust operation and client probe in this namespace.
                private = Path(store) / "system-trust"
                private.mkdir()
                for name, path in (("anchors", "/usr/local/share/ca-certificates"), ("certs", "/etc/ssl/certs")):
                    shutil.copytree(path, private / name, symlinks=True)
                (private / "hooks").mkdir()
                run(*prefix, "sh", "-ecu", """
mount --bind "$1/anchors" /usr/local/share/ca-certificates
mount --bind "$1/certs" /etc/ssl/certs
mount --bind "$1/hooks" /etc/ca-certificates/update.d
cli=$2
port=$3
unset CURL_CA_BUNDLE SSL_CERT_DIR SSL_CERT_FILE
probe() {
    curl -q --noproxy '*' --fail --silent --show-error --max-time 5 "https://$1:$port/"
}
expect_body() {
    body=$(probe "$1")
    test "$body" = "$2"
}
reject() {
    status=0
    probe "$1" >/dev/null || status=$?
    test "$status" -eq 60
}
reject one.localhost
reject one.codeyard.local
"$cli" domains trust codeyard.local
expect_body one.codeyard.local dedicated
expect_body api.demo.codeyard.local shared
reject one.localhost
"$cli" domains trust
expect_body one.localhost dedicated
"$cli" domains untrust codeyard.local
reject one.codeyard.local
expect_body api.demo.localhost shared
"$cli" domains untrust
reject api.demo.localhost
""", "sh", str(private), str(cli), str(https))
                print("System TLS independently trusted and removed both zones, using DNS and live VM responses")
            if args.linux_resolved:
                print("systemd-resolved returned loopback A/AAAA and both VMs served HTTPS with Codeyard DNS off")
                run(cli, "domains", "dns", str(dns))
            assert json.loads(run(cli, "domains", "set", "--http", str(http)).stdout)["HTTPS"] == https
            assert run(cli, "domains", "set", "--http", "0", check=False).returncode
            assert configure(http, busy, check=False).returncode
            expect("one.localhost", "dedicated", http, https)
            configure(https, http)
            expect("api.demo.localhost", "shared", https, http)
            run("docker", "rename", "one", "new")
            assert lookup(dns, "one.localhost", 1) == (3, None)
            assert lookup(dns, "new.localhost", 1) == (0, "127.0.0.1")
            assert probe("one.localhost", "http", https).returncode
            expect("new.localhost", "dedicated", https, http)
            create("collision", "duplicate", "--label", "io.codeyard.https.name=api.demo")
            assert lookup(dns, "api.demo.localhost", 1) == (2, None)
            assert probe("api.demo.localhost", "http", https).returncode
            run("docker", "rm", "-f", "collision")
            expect("api.demo.localhost", "shared", https, http)
            run(cli, "shutdown")
            state = json.loads(run(cli, "domains").stdout)
            assert (state["HTTP"], state["HTTPS"]) == (https, http)
            assert json.loads(run(cli, "domains", "dns").stdout)["Port"] == dns
            assert lookup(dns, "new.localhost", 1) == (3, None)
            run("docker", "start", "new")
            expect("new.localhost", "dedicated", https, http)
            assert lookup(dns, "new.localhost", 1) == (0, "127.0.0.1")
            run(cli, "domains", "dns", "off")
            with socket.socket() as closed:
                assert closed.connect_ex(("127.0.0.1", dns)) != 0
            assert probe("new.codeyard.local", "http", https).returncode
            assert probe("new.codeyard.local", "https", http).returncode
            expect("new.localhost", "dedicated", https, http)
            assert Path(ca).read_bytes() == original_ca
            if args.existing_ca:
                assert original_ca == (args.existing_ca / "ca.pem").read_bytes()
            run(cli, "domains", "off")
            assert probe("new.localhost", "https", http).returncode
            print("Shared HTTP/HTTPS hostnames, IPv4/IPv6, port conflict rollback, live swap, "
                  "authoritative DNS over UDP/TCP, rename, duplicate hostname, engine restart and disable verified")
        finally:
            run(cli, "shutdown")
