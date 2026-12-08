#!/usr/bin/env python3
"""Exercise internal bridges and live egress changes on a private engine."""
import http.server
import ipaddress
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

engine = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as store:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store)
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    def docker(*args):
        return run("docker", "-H", f"unix://{store}/docker.sock", *args)

    def isolated(name):
        docker("exec", name, "sh", "-ec",
               'test -z "$(ip -4 route show default)" && test -z "$(ip -6 route show default)"')

    def peer(name, dest):
        assert docker("exec", name, "sh", "-ec", 'echo isolated | timeout 5 nc "$1" 8181', "sh", dest) == "isolated"

    class Probe(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"egress")

        def log_message(self, *args):
            pass

    try:
        run(engine, "start")
        docker("network", "create", "--internal", "--ipv6", "--subnet", "fd42:83::/64", "private")
        for net in ("first", "second"):
            docker("network", "create", net)
        assert docker("network", "inspect", "-f", "{{.Internal}}", "private") == "true"
        for i, mode in enumerate(("dedicated", "shared"), 2):
            docker("run", "-d", "--name", mode, "--label", "io.codeyard.runtime="+mode,
                   "--network", "private", "--ip6", f"fd42:83::{i}", "alpine",
                   "nc", "-lk", "-s", "::", "-p", "8181", "-e", "/bin/cat")
            isolated(mode)
        peer("dedicated", "fd42:83::3")
        peer("shared", "fd42:83::2")
        private_gateway = docker("network", "inspect", "-f", "{{(index .IPAM.Config 0).Gateway}}", "private")
        for mode in ("dedicated", "shared"):
            docker("network", "connect", "first", mode)
            gateway = docker("exec", mode, "awk", '$2 == "host.docker.internal" {print $1; exit}', "/etc/hosts")
            ipaddress.IPv4Address(gateway)
            bind = "127.0.0.1" if sys.platform == "linux" else gateway
            with http.server.HTTPServer((bind, 0), Probe) as server:
                threading.Thread(target=server.serve_forever, daemon=True).start()
                url = f"http://{gateway}:{server.server_port}/"
                try:
                    assert docker("exec", mode, "wget", "-T", "5", "-qO-", url) == "egress"
                    docker("network", "connect", "second", mode)
                    docker("network", "disconnect", "first", mode)
                    assert docker("exec", mode, "wget", "-T", "5", "-qO-", url) == "egress"
                    docker("network", "disconnect", "second", mode)
                    isolated(mode)
                    docker("exec", mode, "sh", "-ec", '! wget -T 2 -qO- "$1"', "sh", url)
                    peer(mode, "fd42:83::3" if mode == "dedicated" else "fd42:83::2")
                    if mode == "dedicated":
                        # The private bridge itself must have no onward path to the host.
                        docker("exec", mode, "ip", "route", "add", gateway+"/32", "via", private_gateway)
                        docker("exec", mode, "sh", "-ec", '! wget -T 2 -qO- "$1"', "sh", url)
                        docker("exec", mode, "ip", "route", "del", gateway+"/32")
                finally:
                    server.shutdown()
        docker("stop", "shared", "dedicated")
        run(engine, "shutdown")
        run(engine, "start")
        docker("start", "dedicated", "shared")
        for mode in ("dedicated", "shared"):
            isolated(mode)
        peer("shared", "fd42:83::2")
        peer("dedicated", "fd42:83::3")
        print("Internal mixed-backend traffic, egress isolation, route failover and cold restart verified")
    finally:
        run(engine, "shutdown")
