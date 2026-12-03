#!/usr/bin/env python3
"""Check DHCP lease reuse and concurrent VM addresses across two macOS stores."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

runner = Path(sys.argv[1]).resolve()

with tempfile.TemporaryDirectory() as temp:
    def run(store, *args):
        path = Path(temp, store)
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(path), DOCKER_HOST=f"unix://{path}/docker.sock")
        env.pop("DOCKER_CONTEXT", None)
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    def start(store):
        cid = run(store, "docker", "run", "-d", "--label", "io.codeyard.runtime=dedicated",
                  "--network", "host", "alpine", "sleep", "180")
        mac = run(store, "docker", "exec", cid, "cat", "/sys/class/net/eth0/address")
        addr = run(store, "docker", "exec", cid, "ip", "-4", "-o", "addr", "show", "eth0")
        return cid, mac, addr.split(" inet ")[1].split()[0]

    try:
        for store in ("a", "b"):
            run(store, runner, "start")
        first, mac, ip = start("a")
        other, second_mac, second_ip = start("b")
        assert mac != second_mac and ip != second_ip
        run("a", "docker", "rm", "-f", first)
        _, again_mac, again_ip = start("b")
        assert (again_mac, again_ip) == (mac, ip)
        assert run("b", "docker", "exec", other, "cat", "/sys/class/net/eth0/address") == second_mac
        print("Concurrent VMs had distinct MACs and IPv4 addresses; a new VM reused the stopped VM's lease.")
    finally:
        for store in ("a", "b"):
            run(store, runner, "shutdown")
