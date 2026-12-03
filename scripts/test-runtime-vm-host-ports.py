#!/usr/bin/env python3
"""Verify VM TCP and UDP listeners on engine host loopback."""
import argparse
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("engine")
parser.add_argument("--shared", action="store_true", help="run workloads in the shared VM")
parser.add_argument("--ipv6", action="store_true")
parser.add_argument("--interface-address", help="non-loopback engine address to probe")
args = parser.parse_args()
engine = args.engine
runtime_labels = ["--label", "io.codeyard.runtime=shared"] if args.shared else []
family = socket.AF_INET6 if args.ipv6 else socket.AF_INET
loopback = "::1" if args.ipv6 else "127.0.0.1"
wildcard = "::" if args.ipv6 else "0.0.0.0"
table = "/proc/net/tcp6" if args.ipv6 else "/proc/net/tcp"
with tempfile.TemporaryDirectory() as store, socket.socket(family) as occupied:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST="unix://" + store + "/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    occupied.bind((loopback, 0))
    occupied.listen()
    port = occupied.getsockname()[1]

    def await_echo(address=loopback):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            try:
                with socket.create_connection((address, port), timeout=2) as client:
                    client.sendall(b"vm-host\n")
                    if client.makefile("rb").readline() == b"vm-host\n":
                        return
            except OSError:
                pass
            time.sleep(0.1)
        raise RuntimeError("guest listener did not become reachable on host loopback")

    def udp_echo(address):
        with socket.socket(family, socket.SOCK_DGRAM) as udp:
            udp.settimeout(1)
            udp.connect(socket.getaddrinfo(address, port, family, socket.SOCK_DGRAM)[0][4])
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                udp.send(b"first")
                try:
                    if udp.recv(64) == b"first":
                        break
                except (socket.timeout, ConnectionRefusedError):
                    pass
            else:
                raise RuntimeError("guest UDP server unreachable")
            # BusyBox connects the bound socket to the first client. Allow
            # rediscovery before checking that the association still works.
            time.sleep(2)
            for payload in (b"second", bytes(range(256)) * 4):
                udp.send(payload)
                assert udp.recv(2048) == payload

    def await_release(kind=socket.SOCK_STREAM):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            with socket.socket(family, kind) as probe:
                probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                try:
                    probe.bind((loopback, port))
                    return
                except OSError:
                    time.sleep(0.1)
        raise RuntimeError("host port still occupied")

    try:
        run(engine, "start")
        cid = run("docker", "run", "-d", *runtime_labels, "--network", "host", "alpine", "sleep", "120")

        def start_service():
            run("docker", "exec", "-d", cid, "sh", "-ec",
                'echo $$ >/tmp/server.pid; exec nc -ll -s "$2" -p "$1" -e /bin/cat', "sh", str(port), loopback)

        start_service()
        run("docker", "exec", "-d", cid, "sh", "-ec",
            'echo $$ >/tmp/udp.pid; exec nc -u -l -s "$2" -p "$1" -e /bin/cat', "sh", str(port), loopback)
        # Give the engine time to observe both listeners. The existing host
        # service must retain the port until it explicitly releases it.
        run("docker", "exec", cid, "sh", "-ec",
            'for i in $(seq 1 40); do grep -q ":$1 .* 0A " "$2" && exit 0; sleep .1; done; exit 1',
            "sh", f"{port:04X}", table)
        time.sleep(2)
        with socket.create_connection((loopback, port), timeout=2) as client:
            occupied.settimeout(2)
            server, _ = occupied.accept()
            with server:
                client.shutdown(socket.SHUT_WR)
                assert server.recv(1) == b""
                server.sendall(b"host")
                assert client.makefile("rb").read(4) == b"host"
        occupied.close()
        await_echo()
        if args.interface_address:
            try:
                other = socket.create_connection((args.interface_address, port), timeout=1)
            except OSError:
                pass
            else:
                other.close()
                raise RuntimeError("loopback-only service accepted a non-loopback connection")
        udp_echo(loopback)
        run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/udp.pid)"')
        await_release(socket.SOCK_DGRAM)
        await_echo()
        run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/server.pid)"')
        await_release()
        start_service()
        await_echo()
        if args.shared:
            other = run("docker", "run", "-d", *runtime_labels, "--network", "host", "alpine", "sleep", "90")
            ns = run("docker", "exec", cid, "readlink", "/proc/self/ns/net")
            assert run("docker", "exec", other, "readlink", "/proc/self/ns/net") == ns
            assert run("docker", "exec", other, "sh", "-ec", 'echo peer | nc -w 2 "$1" "$2"',
                       "sh", loopback, str(port)) == "peer"
            assert run("docker", "run", "--rm", *runtime_labels, "--network", "none",
                       "alpine", "readlink", "/proc/self/ns/net") != ns
        run("docker", "rm", "-f", cid)
        if args.shared:
            assert run("docker", "exec", other, "readlink", "/proc/self/ns/net") == ns
            assert "default via" in run("docker", "exec", other, "ip", "route")
            if args.interface_address and not args.ipv6:
                with socket.socket() as service:
                    service.bind((args.interface_address, 0))
                    service.listen()
                    service.settimeout(6)
                    with subprocess.Popen(["docker", "exec", other, "nc", "-w", "4", args.interface_address,
                                           str(service.getsockname()[1])], env=env, stdout=subprocess.PIPE) as client:
                        conn, _ = service.accept()
                        with conn:
                            conn.sendall(b"host-service")
                        assert client.communicate(timeout=6)[0] == b"host-service"
            run("docker", "rm", "-f", other)
        await_release()
        compose_file = Path(store) / "compose.yaml"
        labels = '    labels: ["io.codeyard.runtime=shared"]\n' if args.shared else ""
        compose_file.write_text(f"""services:
  echo:
    image: alpine
    network_mode: host
{labels}    command: ["nc", "-ll", "-s", "{wildcard}", "-p", "{port}", "-e", "/bin/cat"]
""")
        compose = [str(Path(engine).with_name("codeyard-compose")), "-p", "hostcheck", "-f", str(compose_file)]
        run(*compose, "up", "-d")
        await_echo()
        if args.interface_address:
            await_echo(args.interface_address)
            if not args.ipv6:
                response = run("docker", "run", "--rm", "--label", "io.codeyard.runtime=dedicated",
                               "alpine", "sh", "-ec", 'echo external | nc -w 3 "$1" "$2"',
                               "sh", args.interface_address, str(port))
                assert response == "external"
            web = run(*compose, "ps", "-q", "echo")
            run("docker", "exec", "-d", web, "nc", "-u", "-l", "-s", wildcard, "-p", str(port), "-e", "/bin/cat")
            udp_echo(args.interface_address)
        run(*compose, "down", "-t", "0")
        await_release()
        print(f"{loopback}: TCP and UDP shared a host port, datagrams survived rediscovery, and listeners closed on exit")
    finally:
        run(engine, "shutdown")
