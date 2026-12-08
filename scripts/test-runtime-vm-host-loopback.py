#!/usr/bin/env python3
"""Reach a host-only TCP service from shared and dedicated host-mode VMs."""
from contextlib import contextmanager, ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import argparse
import socket
import os
import secrets
import subprocess
import tempfile
import threading
import time

from runtime_loopback_probe import add_peer_options, start_loopback_probe

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("engine")
parser.add_argument("--ipv6", action="store_true")
add_peer_options(parser)
args = parser.parse_args()
engine = args.engine
loopback = "::1" if args.ipv6 else "127.0.0.1"
table = "/proc/net/tcp6" if args.ipv6 else "/proc/net/tcp"

class IPv6Server(ThreadingHTTPServer):
    address_family = socket.AF_INET6

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(self.server.token)

    def log_message(self, *args):
        pass

@contextmanager
def http_service(address, port=0):
    server_type = IPv6Server if ":" in address else ThreadingHTTPServer
    with server_type((address, port), Handler) as server:
        server.token = secrets.token_bytes(16)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


with tempfile.TemporaryDirectory() as store, ExitStack() as services:
    host = services.enter_context(http_service(loopback))
    port = host.server_port
    other = services.enter_context(http_service("127.0.0.1", port)) if args.ipv6 else None
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST="unix://" + store + "/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    url = f"http://[{loopback}]:{port}/" if args.ipv6 else f"http://{loopback}:{port}/"

    def expect_host(cid, endpoint=url, expected=host.token):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            result = subprocess.run(["docker", "exec", cid, "wget", "-T", "2", "-qO-", endpoint],
                                    env=env, capture_output=True, timeout=30)
            if result.returncode == 0 and result.stdout == expected:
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
            if other:
                expect_host(cid, f"http://127.0.0.1:{port}/", other.token)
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
