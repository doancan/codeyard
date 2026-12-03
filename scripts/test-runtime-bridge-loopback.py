#!/usr/bin/env python3
"""Verify bridge access to Mac loopback across external attachment changes."""
from contextlib import contextmanager
import http.server
import os
from pathlib import Path
import secrets
import select
import socketserver
import subprocess
import sys
import tempfile
import threading
import time

engine = Path(sys.argv[1]).resolve()
token = secrets.token_hex(16)


class Probe(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(token.encode())
        if self.path == "/hold":
            self.server.opened.set()
            self.connection.settimeout(15)
            if not self.rfile.read(1):
                self.server.closed.set()

    def log_message(self, *args):
        pass


@contextmanager
def probe_server(address):
    with http.server.ThreadingHTTPServer((address, 0), Probe) as server:
        server.opened, server.closed = threading.Event(), threading.Event()
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        packet, sock = self.request
        self.server.seen[packet] = self.client_address
        sock.sendto(token.encode() + packet, self.client_address)


@contextmanager
def udp_client(env, name, host, port):
    with subprocess.Popen(["docker", "exec", "-i", name, "nc", "-u", host, str(port)], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as proc:
        try:
            yield proc
        finally:
            proc.stdin.close()
            if proc.poll() is None:
                proc.terminate()


def exchange(proc, packet):
    proc.stdin.write(packet)
    proc.stdin.flush()
    if select.select([proc.stdout], [], [], 1)[0]:
        return os.read(proc.stdout.fileno(), 8192)
    return b""


def verify(server, udp, enabled):
    port = server.server_port
    with tempfile.TemporaryDirectory() as store:
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
        env.pop("DOCKER_CONTEXT", None)
        env.pop("CODEYARD_BRIDGE_HOST_LOOPBACK", None)
        if not enabled:
            env["CODEYARD_BRIDGE_HOST_LOOPBACK"] = "off"

        def run(*args):
            return subprocess.check_output(args, env=env, text=True, timeout=60).strip()

        def fetch(name, host, target_port=port):
            return subprocess.run(["docker", "exec", name, "wget", "-T", "2", "-qO-", f"http://{host}:{target_port}/"],
                                  env=env, capture_output=True, text=True, timeout=10)

        try:
            run(engine, "start")
            run("docker", "network", "create", "--internal", "private")
            run("docker", "network", "create", "external")
            run("docker", "network", "create", "external2")
            def require_host(name):
                deadline = time.monotonic() + 15
                while fetch(name, "host.docker.internal").stdout != token:
                    if time.monotonic() >= deadline:
                        raise AssertionError(f"{name}: Mac loopback HTTP response missing")
                    time.sleep(0.2)

            def require_udp(name, host):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    with udp_client(env, name, host, port) as proc:
                        packet = secrets.token_bytes(16)
                        if exchange(proc, packet) == token.encode() + packet:
                            second = secrets.token_bytes(1024)
                            assert exchange(proc, second) == token.encode() + second
                            assert udp.seen[packet] == udp.seen[second]
                            return
                    time.sleep(0.2)
                raise AssertionError(f"{name}: Mac loopback UDP response missing")

            def isolated_udp(name, host):
                with udp_client(env, name, host, port) as proc:
                    packet = secrets.token_bytes(24)
                    assert not exchange(proc, packet) and packet not in udp.seen

            for mode in ("dedicated", "shared"):
                names = {}
                for network in ("bridge", "private", "none"):
                    name = names[network] = f"{mode}-{network}"
                    run("docker", "run", "-d", "--label", "io.codeyard.runtime="+mode, "--name", name,
                        "--network", network, "alpine", "sleep", "240")
                bridge, private = names["bridge"], names["private"]
                gateway = run("docker", "exec", bridge, "awk", '$2 == "host.docker.internal" {print $1; exit}', "/etc/hosts")
                assert gateway
                if enabled:
                    require_host(bridge)
                    run("docker", "exec", "-d", bridge, "nc", "-u", "-l", "-s", "127.0.0.1", "-p", str(port), "-e", "cat")
                    require_udp(bridge, "host.docker.internal")
                    with udp_client(env, bridge, "127.0.0.1", port) as proc:
                        packet = secrets.token_bytes(36)
                        assert exchange(proc, packet) == packet and packet not in udp.seen
                    assert fetch(bridge, "127.0.0.1").returncode != 0
                else:
                    isolated_udp(bridge, gateway)
                    with probe_server(gateway) as direct:
                        assert fetch(bridge, "host.docker.internal", direct.server_port).stdout == token
                        # Cover several listener-discovery ticks after the guest is ready.
                        for _ in range(4):
                            assert fetch(bridge, "host.docker.internal").returncode != 0
                            time.sleep(0.5)
                for name in (private, names["none"]):
                    run("docker", "exec", name, "true")
                    isolated_udp(name, gateway)
                    assert fetch(name, gateway).returncode != 0
                    assert fetch(name, "host.docker.internal").returncode != 0
                run("docker", "network", "connect", "external", private)
                if enabled:
                    require_host(private)
                    server.opened.clear()
                    server.closed.clear()
                    run("docker", "exec", "-d", private, "wget", "-qO", "/dev/null", f"http://{gateway}:{port}/hold")
                    assert server.opened.wait(5)
                    run("docker", "network", "connect", "external2", private)
                    run("docker", "network", "disconnect", "external", private)
                    require_host(private)
                    assert not server.closed.is_set()
                    with udp_client(env, private, gateway, port) as proc:
                        packet = secrets.token_bytes(128)
                        assert exchange(proc, packet) == token.encode() + packet
                        run("docker", "network", "disconnect", "external2", private)
                        blocked = secrets.token_bytes(128)
                        assert not exchange(proc, blocked) and blocked not in udp.seen
                    assert server.closed.wait(5), "disconnect kept an established host flow"
                    assert fetch(private, gateway).returncode != 0
                    require_host(bridge)
                    run("docker", "network", "connect", "external", private)
                    require_host(private)
                    require_udp(private, gateway)
                else:
                    assert fetch(private, gateway).returncode != 0
        finally:
            run(engine, "shutdown")


if sys.platform != "darwin":
    raise SystemExit("requires macOS")
with probe_server("127.0.0.1") as server, socketserver.UDPServer(("127.0.0.1", server.server_port), Echo) as udp:
    udp.seen = {}
    worker = threading.Thread(target=udp.serve_forever)
    worker.start()
    try:
        for enabled in (True, False):
            verify(server, udp, enabled)
    finally:
        udp.shutdown()
        worker.join()
print("Mac bridge HTTP and UDP on the same port, external network failover, active flow revocation, opt-out and internal/offline isolation verified in both VM modes")
