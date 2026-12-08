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
    for key in ("DOCKER_CONTEXT", "CODEYARD_VM_CPUS", "CODEYARD_VM_MEMORY_MIB", "CODEYARD_VM_SWAP_MIB"):
        env.pop(key, None)

    def run(*args, check=True):
        result = subprocess.run(args, env=env, capture_output=True, text=True, timeout=90)
        if check and result.returncode:
            raise RuntimeError(f"{args}: {result.stderr}")
        return result

    def settings(*args):
        return json.loads(run(cli, "vm-settings", *args).stdout)

    def admin(method="GET", body=None, status=200):
        args = ["curl", "--silent", "--show-error", "--unix-socket", f"{store}/web.sock",
                "-X", method, "-w", "\n%{http_code}", "http://localhost/vm-settings"]
        if body is not None:
            args += ["-d", json.dumps(body)]
        data, code = run(*args).stdout.rsplit("\n", 1)
        assert int(code) == status, (code, data)
        return json.loads(data)

    def start(name, backend):
        run("docker", "run", "-d", "--network", "none", "--name", name, "--label",
            f"io.codeyard.runtime={backend}", "alpine", "sleep", "300")

    def info():
        return tuple(map(int, run("docker", "info", "--format", "{{.NCPU}} {{.MemTotal}}").stdout.split()))

    def verify(name, cpus, memory, swap=0):
        probe = r"""grep -c '^processor' /proc/cpuinfo; awk '/^MemTotal:/ {print $2}' /proc/meminfo"""
        actual, kib = map(int, run("docker", "exec", name, "sh", "-ec", probe).stdout.split())
        assert actual == cpus and memory - 160 < kib / 1024 <= memory, (name, actual, kib, cpus, memory)
        devices = run("docker", "exec", name, "cat", "/proc/swaps").stdout.splitlines()[1:]
        if swap:
            assert len(devices) == 1, (name, devices)
            device, kind, size, *_ = devices[0].split()
            assert device.startswith(("/dev/vd", "/dev/loop")) and kind == "partition", (name, devices)
            assert swap * 1024 - 64 <= int(size) < swap * 1024, (name, devices)
        else:
            assert not devices, (name, devices)
        if name.startswith("shared-"):
            assert info() == (actual, kib * 1024), (name, info(), actual, kib)
            assert admin()["running"] == {"cpus": actual, "memoryBytes": kib * 1024}
        print(f"{name}: {actual} vCPU, guest MemTotal {kib} KiB, swap {devices}", flush=True)

    try:
        default = settings()
        assert default == {"cpus": 1, "memoryMiB": 1024 if sys.platform == "darwin" else 768}
        assert settings("set", "--cpus", "2", "--memory-mib", "1152") == {"cpus": 2, "memoryMiB": 1152}
        assert run(cli, "vm-settings", "set", "--memory-mib", "0", check=False).returncode
        first = {"cpus": 2, "memoryMiB": 1152, "swapMiB": 64}
        assert settings("set", "--swap-mib", "64") == first
        assert run(cli, "vm-settings", "set", "--swap-mib", "-1", check=False).returncode
        run(cli, "start")
        assert info() == (2, 1152 << 20)
        assert admin() == {"saved": first, "nextBoot": first, "running": None}
        start("dedicated-first", "dedicated")
        start("shared-first", "shared")
        for name in ("dedicated-first", "shared-first"):
            verify(name, 2, 1152, 64)
        if sys.platform == "darwin":
            binds = []
            for index in range(16):
                directory = Path(store) / f"bind-{index}"
                directory.mkdir()
                (directory / "marker").write_text(str(index))
                binds += ["-v", f"{directory}:/mnt/{index}:ro"]
            check_binds = 'for i in $(seq 0 15); do test "$(cat /mnt/$i/marker)" = "$i"; done'
            run("docker", "run", "--rm", "--network", "none", "--label", "io.codeyard.runtime=shared",
                *binds, "alpine", "sh", "-ec", check_binds)
        assert settings("set", "--memory-mib", "704") == {"cpus": 2, "memoryMiB": 704, "swapMiB": 64}
        next_size = {"cpus": 1, "memoryMiB": 704, "swapMiB": 32}
        admin("PUT", {"previous": first, "settings": next_size}, 409)
        saved = settings()
        admin("PUT", {"previous": saved, "settings": {"cpus": 0, "memoryMiB": 704}}, 400)
        assert admin("PUT", {"previous": saved, "settings": next_size})["nextBoot"] == next_size
        start("dedicated-next", "dedicated")
        verify("dedicated-next", 1, 704, 32)
        start("shared-same", "shared")
        verify("shared-same", 2, 1152, 64)
        verify("dedicated-first", 2, 1152, 64)
        run(cli, "shutdown")
        run(cli, "start")
        start("shared-next", "shared")
        verify("shared-next", 1, 704, 32)
        assert admin("DELETE", {"previous": next_size})["saved"] == default
        assert not (Path(store) / "vm.json").exists()
        run(cli, "shutdown")
        env.update(CODEYARD_VM_CPUS="2", CODEYARD_VM_MEMORY_MIB="896")
        run(cli, "start")
        assert admin() == {"saved": default, "nextBoot": {"cpus": 2, "memoryMiB": 896}, "running": None}
        start("environment-override", "dedicated")
        verify("environment-override", 2, 896)
        start("shared-reset", "shared")
        verify("shared-reset", 2, 896)
        assert not (Path(store) / "vm.json").exists()
        run(cli, "shutdown")
        saved = settings("set", "--swap-mib", "64")
        env["CODEYARD_VM_SWAP_MIB"] = "16"
        run(cli, "start")
        assert admin()["saved"] == saved
        assert admin()["nextBoot"]["swapMiB"] == 16
        for backend in ("dedicated", "shared"):
            name = backend + "-override"
            start(name, backend)
            verify(name, 2, 896, 16)
        print("VM settings applied at boot, persisted across restart, and reset to platform defaults")
    finally:
        run(cli, "shutdown", check=False)
