#!/usr/bin/env python3
"""Check command routing and batched inventory across two live guest kernels."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


cli = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(dir="/tmp") as store:
    socket = Path(store) / "docker.sock"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{socket}")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=120).strip()

    def api(path):
        return json.loads(run("curl", "--noproxy", "*", "--unix-socket", str(socket), "-fsS", "http://localhost" + path))

    ids = {}
    run(cli, "start")
    try:
        for name, backend in (("shared-a", "shared"), ("dedicated", "dedicated"), ("shared-b", "shared")):
            ids[name] = run("docker", "run", "-d", "--network", "none", "--label",
                            f"io.codeyard.runtime={backend}", "--name", name, "alpine", "sleep", "120")
        for cid in ids.values():
            assert run("docker", "exec", cid, "hostname") == cid[:12]
            stats = api(f"/containers/{cid}/stats?stream=false&one-shot=true")
            assert stats["id"] == cid and stats["memory_stats"]["usage"] > 0 and stats["pids_stats"]["current"] > 0, stats
            run("docker", "pause", cid)
            run("docker", "unpause", cid)

        rows = api("/codeyard/inventory")["Containers"]
        assert {row["Name"]: row["ID"] for row in rows} == ids
        assert all(row["SupportsExec"] and row["MemoryBytes"] > 0 for row in rows), rows
        print("Exec, stats, pause, unpause and inventory passed for workloads in both VMs")
    finally:
        run(cli, "shutdown")
