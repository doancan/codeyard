#!/usr/bin/env python3
"""Verify next-boot VM sizing using Linux guest observations in both backends."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

cli = Path(sys.argv[1]).resolve() / "codeyard-runtime"
with tempfile.TemporaryDirectory() as store:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
    for key in ("DOCKER_CONTEXT", "CODEYARD_VM_CPUS", "CODEYARD_VM_MEMORY_MIB"):
        env.pop(key, None)

    def run(*args, check=True):
        result = subprocess.run(args, env=env, capture_output=True, text=True, timeout=90)
        if check and result.returncode:
            raise RuntimeError(f"{args}: {result.stderr}")
        return result

    def settings(*args):
        return json.loads(run(cli, "vm-settings", *args).stdout)

    def start(name, backend):
        run("docker", "run", "-d", "--network", "none", "--name", name, "--label",
            f"io.codeyard.runtime={backend}", "alpine", "sleep", "300")

    def info():
        return tuple(map(int, run("docker", "info", "--format", "{{.NCPU}} {{.MemTotal}}").stdout.split()))

    def verify(name, cpus, memory):
        probe = r"""grep -c '^processor' /proc/cpuinfo; awk '/^MemTotal:/ {print $2}' /proc/meminfo"""
        actual, kib = map(int, run("docker", "exec", name, "sh", "-ec", probe).stdout.split())
        assert actual == cpus and memory - 160 < kib / 1024 <= memory, (name, actual, kib, cpus, memory)
        if name.startswith("shared-"):
            assert info() == (actual, kib * 1024), (name, info(), actual, kib)
        print(f"{name}: {actual} vCPU, guest MemTotal {kib} KiB", flush=True)

    try:
        default = settings()
        assert default == {"cpus": 1, "memoryMiB": 1024 if sys.platform == "darwin" else 768}
        assert settings("set", "--cpus", "2", "--memory-mib", "1152") == {"cpus": 2, "memoryMiB": 1152}
        assert run(cli, "vm-settings", "set", "--memory-mib", "0", check=False).returncode
        run(cli, "start")
        assert info() == (2, 1152 << 20)
        start("dedicated-first", "dedicated")
        start("shared-first", "shared")
        for name in ("dedicated-first", "shared-first"):
            verify(name, 2, 1152)
        assert settings("set", "--memory-mib", "704") == {"cpus": 2, "memoryMiB": 704}
        settings("set", "--cpus", "1")
        start("dedicated-next", "dedicated")
        verify("dedicated-next", 1, 704)
        start("shared-same", "shared")
        verify("shared-same", 2, 1152)
        verify("dedicated-first", 2, 1152)
        run(cli, "shutdown")
        run(cli, "start")
        start("shared-next", "shared")
        verify("shared-next", 1, 704)
        assert settings("reset") == default
        assert not (Path(store) / "vm.json").exists()
        run(cli, "shutdown")
        env.update(CODEYARD_VM_CPUS="2", CODEYARD_VM_MEMORY_MIB="896")
        run(cli, "start")
        start("environment-override", "dedicated")
        verify("environment-override", 2, 896)
        assert not (Path(store) / "vm.json").exists()
        print("VM settings applied at boot, persisted across restart, and reset to platform defaults")
    finally:
        run(cli, "shutdown", check=False)
