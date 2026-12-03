#!/usr/bin/env python3
"""Reach a host-only TCP service from shared and dedicated host-mode VMs."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import argparse
import socket
import os
import secrets
import subprocess
import tempfile
import threading
import time

from runtime_loopback_probe import start_loopback_probe

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("engine")
parser.add_argument("--ipv6", action="store_true")
parser.add_argument("--peer-group", action="store_true", help="probe a sidecar in a dedicated VM")
args = parser.parse_args()
engine = args.engine
loopback = "::1" if args.ipv6 else "127.0.0.1"
table = "/proc/net/tcp6" if args.ipv6 else "/proc/net/tcp"

class Server(ThreadingHTTPServer):
    address_family = socket.AF_INET6 if args.ipv6 else socket.AF_INET

token = secrets.token_hex(12)

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(token.encode())

    def log_message(self, *args):
        pass

with tempfile.TemporaryDirectory() as store, Server((loopback, 0), Handler) as host:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST="unix://" + store + "/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    thread = threading.Thread(target=host.serve_forever, daemon=True)
    thread.start()
    port = host.server_port
    url = f"http://[{loopback}]:{port}/" if args.ipv6 else f"http://{loopback}:{port}/"

    def expect_host(cid):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            result = subprocess.run(["docker", "exec", cid, "wget", "-T", "2", "-qO-", url],
                                    env=env, capture_output=True, timeout=30)
            if result.returncode == 0 and result.stdout == token.encode():
                return
            time.sleep(.2)
        raise RuntimeError(f"host-only HTTP service unreachable from {cid}")

    try:
        run(engine, "start")
        for backend in (("dedicated",) if args.peer_group else ("dedicated", "shared")):
            cid, owner = start_loopback_probe(run, args.peer_group, backend, "host")
            expect_host(cid)
            if owner:
                run("docker", "stop", "-t", "1", owner)
                expect_host(cid)
            run("docker", "exec", "-d", cid, "sh", "-ec",
                'echo $$ >/tmp/local.pid; exec nc -ll -s "$2" -p "$1" -e cat', "sh", str(port), loopback)
            run("docker", "exec", cid, "sh", "-ec",
                'for i in $(seq 1 40); do grep -q ":$1 .* 0A " "$2" && exit 0; sleep .1; done; exit 1',
                "sh", f"{port:04X}", table)
            assert run("docker", "exec", cid, "sh", "-ec",
                       'echo local | nc -w 2 "$2" "$1"', "sh", str(port), loopback) == "local"
            run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/local.pid)"')
            expect_host(cid)
            if backend == "shared":
                remaining = run("docker", "run", "-d", "--label", "io.codeyard.runtime=shared",
                                "--network", "host", "alpine", "sleep", "90")
                expect_host(remaining)
            isolated, offline_owner = start_loopback_probe(run, args.peer_group, backend, "none")
            result = subprocess.run(["docker", "exec", isolated, "wget", "-T", "2", "-O-", url],
                                    env=env, capture_output=True, timeout=30)
            if result.returncode == 0 or b"Connection refused" not in result.stderr:
                raise RuntimeError(f"{backend} isolated VM probe: {result}")
            run("docker", "rm", "-f", isolated)
            run("docker", "rm", "-f", cid)
            if owner:
                run("docker", "rm", "-f", owner, offline_owner)
            if backend == "shared":
                expect_host(remaining)
                run("docker", "rm", "-f", remaining)
            subject = "dedicated sidecar after owner stop" if owner else backend
            print(f"{subject} {loopback}: host HTTP, guest-local precedence, host HTTP after guest release, and none isolation verified", flush=True)
    finally:
        run(engine, "shutdown")
        host.shutdown()
        thread.join()
