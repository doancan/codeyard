#!/usr/bin/env python3
"""Verify guest-to-host UDP, including handover on an existing client socket."""
import argparse
from contextlib import contextmanager, ExitStack
import os
import secrets
import select
import socket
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
loopback = "::1" if args.ipv6 else "127.0.0.1"

@contextmanager
def udp_service(address, port=0):
    family = socket.AF_INET6 if ":" in address else socket.AF_INET
    with socket.socket(family, socket.SOCK_DGRAM) as server:
        server.bind((address, port))
        server.settimeout(.2)
        prefix = secrets.token_bytes(8)
        seen = {}
        stop = threading.Event()

        def echo():
            while not stop.is_set():
                try:
                    packet, peer = server.recvfrom(65535)
                except socket.timeout:
                    continue
                seen[packet] = peer
                server.sendto(prefix + packet, peer)

        worker = threading.Thread(target=echo)
        worker.start()
        try:
            yield server.getsockname()[1], prefix, seen
        finally:
            stop.set()
            worker.join()


with tempfile.TemporaryDirectory() as store, ExitStack() as services:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST="unix://" + store + "/docker.sock")
    env.pop("DOCKER_CONTEXT", None)
    number, prefix, seen = services.enter_context(udp_service(loopback))
    port = str(number)
    if args.ipv6:
        _, ipv4_prefix, _ = services.enter_context(udp_service("127.0.0.1", number))

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    @contextmanager
    def client(cid, address=loopback):
        with subprocess.Popen(["docker", "exec", "-i", cid, "sh", "-ec",
                               'printf R; exec nc -u "$1" "$2"', "sh", address, port],
                              env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                # Start the datagram deadline after Docker has entered the guest.
                if not select.select([proc.stdout], [], [], 30)[0] or os.read(proc.stdout.fileno(), 1) != b"R":
                    raise RuntimeError("guest UDP client did not start")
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

    def await_reply(proc, tag):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            packet = secrets.token_bytes(24)
            if exchange(proc, packet) == tag + packet:
                return packet
            time.sleep(.15)
        raise RuntimeError("UDP service handover timed out")

    try:
        run(args.engine, "start")
        for backend in (("dedicated",) if args.peer_group else ("dedicated", "shared")):
            cid, owner = start_loopback_probe(run, args.peer_group, backend, "host")
            # A connected UDP socket can receive ECONNREFUSED until the first
            # port inventory arrives. Establish readiness with a disposable client.
            deadline = time.monotonic() + 20
            while True:
                with client(cid) as probe:
                    packet = secrets.token_bytes(12)
                    if exchange(probe, packet) == prefix + packet:
                        break
                if time.monotonic() >= deadline:
                    raise RuntimeError(f"{backend}: {loopback} UDP unreachable")
            with client(cid) as proc:
                first = await_reply(proc, prefix)
                if owner:
                    run("docker", "stop", "-t", "1", owner)
                packet = bytes(range(256)) * 4
                assert exchange(proc, packet) == prefix + packet
                assert seen[first] == seen[packet]
                run("docker", "exec", "-d", cid, "sh", "-ec",
                    'echo $$ >/tmp/udp.pid; exec nc -u -l -s "$1" -p "$2" -e cat', "sh", loopback, port)
                await_reply(proc, b"")
                if args.ipv6:
                    with client(cid, "127.0.0.1") as ipv4:
                        await_reply(ipv4, ipv4_prefix)
                run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/udp.pid)"')
                await_reply(proc, prefix)
            isolated, offline_owner = start_loopback_probe(run, args.peer_group, backend, "none")
            with client(isolated) as probe:
                packet = secrets.token_bytes(20)
                assert exchange(probe, packet) == b"" and packet not in seen
            run("docker", "rm", "-f", isolated, cid)
            if owner:
                run("docker", "rm", "-f", owner, offline_owner)
            subject = "dedicated sidecar after owner stop" if owner else backend
            print(f"{subject} {loopback}: host UDP, packet boundaries, stable source, local precedence, "
                  "host recovery and none isolation verified", flush=True)
    finally:
        run(args.engine, "shutdown")
