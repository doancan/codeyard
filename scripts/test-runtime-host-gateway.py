#!/usr/bin/env python3
"""Verify guest-to-host HTTP and offline network isolation on a private runtime."""
import http.server
import ipaddress
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tarfile
import tempfile
import threading

runtime = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as store:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store)

    def run(*args):
        return subprocess.check_output([runtime, *args], env=env, timeout=90, text=True).strip()

    try:
        container = run("run", "--dedicated", "-d", "alpine", "sleep", "90")
        gateway = run("exec", container, "sh", "-ec",
                      """awk '$2 == "host.docker.internal" {print $1; exit}' /etc/hosts""")
        ipaddress.IPv4Address(gateway)
        token = secrets.token_hex(16).encode()

        class Probe(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(200)
                self.end_headers()
                self.wfile.write(token)

            def log_message(self, *args):
                pass

        # QEMU's user network redirects its virtual host IP to Linux loopback.
        bind = "127.0.0.1" if sys.platform == "linux" else gateway
        with http.server.HTTPServer((bind, 0), Probe) as server:
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                url = f"http://host.docker.internal:{server.server_port}/probe"
                assert run("exec", container, "wget", "-T", "5", "-qO-", url).encode() == token
            finally:
                server.shutdown()
                worker.join()
        run("run", "--dedicated", "--network", "none", "alpine", "sh", "-ec",
            "! grep -qw host.docker.internal /etc/hosts; test -z \"$(ip route show default)\"")
        def docker(*args):
            return subprocess.check_output(["docker", "--host", f"unix://{store}/docker.sock", *args],
                                           env=env, timeout=90, text=True).strip()

        base = run("run", "--dedicated", "--network", "none", "-d", "alpine", "sleep", "90")
        run("exec", base, "sh", "-ec",
            "echo '127.0.0.9 image-local' >/etc/image-hosts; chmod 640 /etc/image-hosts; "
            "ln -sf /etc/image-hosts /etc/hosts")
        docker("commit", base, "gateway-fixture:test")
        custom = run("run", "--dedicated", "-d", "gateway-fixture:test", "sleep", "240")
        run("exec", custom, "sh", "-ec", "grep -qw host.docker.internal /etc/hosts; "
            "grep -qw image-local /etc/hosts; test $(stat -Lc %a /etc/hosts) = 640")
        docker("rm", "-f", container, base)
        docker("network", "create", "project")
        docker("run", "-d", "--label", "io.codeyard.runtime=dedicated", "--network", "project",
               "--name", "service", "busybox:1.37", "sh", "-ec",
               "echo live >/tmp/index.html; exec httpd -f -p 8080 -h /tmp")
        started = docker("inspect", "-f", "{{.State.StartedAt}}", custom)
        docker("network", "connect", "--alias", "probe", "project", custom)
        def fetch_service():
            return run("exec", custom, "sh", "-ec",
                       'for i in 1 2 3 4 5; do wget -T 3 -qO- http://service:8080/ && exit 0; sleep 1; done; exit 1')

        assert fetch_service() == "live"
        docker("exec", "--user", "65534:65534", custom, "sh", "-ec",
               "test ! -r /etc/hosts; test ! -x /run/codeyard-net/.staging")
        run("exec", custom, "sh", "-ec", "grep -qw image-local /etc/hosts; test $(stat -Lc %a /etc/hosts) = 640")
        docker("network", "disconnect", "project", custom)
        assert docker("inspect", "-f", "{{.State.StartedAt}}", custom) == started
        run("exec", custom, "sh", "-ec", 'for i in 1 2 3 4 5; do grep -qw service /etc/hosts || break; sleep 1; done; ! grep -qw service /etc/hosts && grep -qw image-local /etc/hosts && ip route | grep -q "^default "')
        with http.server.HTTPServer((bind, 0), Probe) as server:
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                url = f"http://host.docker.internal:{server.server_port}/probe"
                assert run("exec", custom, "wget", "-T", "5", "-qO-", url).encode() == token
            finally:
                server.shutdown()
                worker.join()
        docker("network", "connect", "project", custom)
        docker("restart", "-t", "1", custom)
        assert fetch_service() == "live"
        docker("network", "disconnect", "project", custom)
        run("exec", custom, "sh", "-ec", 'ip route | grep -q "^default "; grep -qw image-local /etc/hosts')
        archive = Path(store) / "check.tar"
        docker("export", "-o", str(archive), custom)
        with tarfile.open(archive) as contents:
            assert contents.getmember("etc/hosts").linkname == "/etc/image-hosts"
            assert contents.extractfile("etc/image-hosts").read() == b"127.0.0.9 image-local\n"
        print(f"Default NAT ({gateway}), live project membership, host HTTP after detach, restart and image hosts export verified")
    finally:
        run("shutdown")
