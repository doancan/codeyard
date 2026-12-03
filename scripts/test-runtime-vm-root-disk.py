#!/usr/bin/env python3
"""Check grow-only persistent roots across VM boots with real guest I/O."""
import os
import platform
from pathlib import Path
import subprocess
import sys
import tempfile

cli = Path(sys.argv[1]).resolve() / "codeyard-runtime"
with tempfile.TemporaryDirectory() as store:
    env = {**os.environ, "CODEYARD_RUNTIME_STORE": store, "DOCKER_HOST": f"unix://{store}/docker.sock"}
    for key in ("DOCKER_CONTEXT", "CODEYARD_VM_DISK_GIB"):
        env.pop(key, None)

    def run(*args):
        result = subprocess.run(args, env=env, text=True, capture_output=True, timeout=120)
        if result.returncode:
            raise RuntimeError(f"{args}: {result.stderr}")
        return result.stdout.strip()

    def capacity(name, gib):
        size = int(run("docker", "exec", name, "sh", "-ec", "df -Pk / | tail -1 | awk '{print $2}'"))
        assert gib * 0.9 < size / (1 << 20) <= gib, (name, size, gib)
        assert run("docker", "exec", name, "cat", "/marker") == name
        print(f"{name}: {size} KiB, marker intact", flush=True)
        return size

    names = ["dedicated", "shared"]
    private_owner = sys.platform == "darwin" or (sys.platform == "linux" and platform.machine() == "aarch64")
    if private_owner:
        names.append("dedicated-offline")
    try:
        run(cli, "start")
        for name in names:
            backend = "shared" if name == "shared" else "dedicated"
            network = "bridge" if name == "dedicated" else "none"
            # Exercise both dedicated root layouts. An application with
            # more mounts than private group slots uses the standalone runner.
            mounts = []
            if private_owner and name == "dedicated":
                for i in range(17):
                    mounts.extend(["--tmpfs", f"/scratch{i}"])
            run("docker", "run", "-d", *mounts, "--network", network, "--name", name, "--label",
                f"io.codeyard.runtime={backend}", "alpine", "sleep", "300")
            run("docker", "exec", name, "sh", "-ec", f"echo {name} >/marker; sync")
            capacity(name, 2)
        run(cli, "vm-settings", "set", "--disk-gib", "3")
        for name in names:
            capacity(name, 2)
        # A new workload joining the old shared VM still uses its boot settings.
        run("docker", "run", "-d", "--network", "none", "--name", "peer", "--label",
            "io.codeyard.runtime=shared", "alpine", "sleep", "300")
        run("docker", "exec", "peer", "sh", "-ec", "echo peer >/marker")
        capacity("peer", 2)
        for name in (*names, "peer"):
            run("docker", "stop", "-t", "1", name)
        run(cli, "shutdown")
        grown = {}
        for requested in (3, 2):
            run(cli, "vm-settings", "set", "--disk-gib", str(requested))
            run(cli, "start")
            for name in names:
                run("docker", "start", name)
                actual = capacity(name, 3)
                if requested == 3:
                    grown[name] = actual
                else:
                    assert actual == grown[name]
                run("docker", "stop", "-t", "1", name)
            run(cli, "shutdown")
        env["CODEYARD_VM_DISK_GIB"] = "4"
        run(cli, "start")
        for name in names:
            run("docker", "start", name)
            capacity(name, 4)
            run("docker", "stop", "-t", "1", name)
        ids = {name: run("docker", "inspect", "-f", "{{.Id}}", name) for name in names}
        run(cli, "shutdown")
        # Model a runner that extended its disposable backing file and exited
        # before ext4 grew. The next boot must finish despite the lower setting.
        del env["CODEYARD_VM_DISK_GIB"]
        disks = [Path(store) / "containers" / ids["dedicated"] / "root-volume" / "ext4.disk",
                 Path(store) / "shared-roots" / ids["shared"] / "ext4.disk"]
        if "dedicated-offline" in ids:
            owner = ids["dedicated-offline"]
            disks.append(Path(store) / "peer-groups" / owner / "shared-roots" / owner / "ext4.disk")
        for disk in disks:
            with disk.open("r+b") as backing:
                assert backing.seek(0, os.SEEK_END) == 4 << 30
                backing.truncate(5 << 30)
        run(cli, "start")
        for name in names:
            run("docker", "start", name)
            capacity(name, 5)
    finally:
        run(cli, "shutdown")
