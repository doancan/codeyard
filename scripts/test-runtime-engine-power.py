"""Exercise explicit engine stop, start and restart with persistent containers and Docker restart policies."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("helpers", type=Path)
helpers = parser.parse_args().helpers.resolve()
cli = helpers / "codeyard-runtime"
docker = helpers / "docker"

with tempfile.TemporaryDirectory(dir="/tmp", prefix="cy-power-") as tmp:
    store = Path(tmp) / "store"
    sock = store / "docker.sock"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_CONFIG=tmp)
    client = [docker if docker.is_file() else shutil.which("docker"), "--host", f"unix://{sock}"]

    def run(cmd):
        return subprocess.check_output(cmd, env=env, text=True, timeout=120).strip()

    def stopped():
        result = subprocess.run([cli, "engine", "status", "--json"], capture_output=True, env=env)
        assert result.returncode == 1 and json.loads(result.stdout)["engine"] == "stopped"
        result = subprocess.run([cli, "ps"], capture_output=True, env=env)
        assert result.returncode and b"engine is stopped" in result.stderr, result
        run([helpers / "codeyard-runtime-engine", "serve"])
        assert not sock.exists()

    def workload(name, policy, *, create=False, mode="shared", network="none"):
        return run(client + (["create"] if create else ["run", "-d"]) +
                   ["--name", name, "--restart", policy, "--label", f"io.codeyard.runtime={mode}",
                    "--network", network, "alpine", "sleep", "600"])

    try:
        store.mkdir()
        with socket.socket(socket.AF_UNIX) as stale:
            stale.bind(str(sock))
        run([cli, "engine", "stop"])
        sock.unlink()  # Drop the leftover inode from the simulated daemon crash.
        stopped()
        run([cli, "engine", "start"])
        assert json.loads(run([cli, "engine", "status", "--json"]))["sharedVM"] == "awake"
        ids = {}
        for name, policy in (("plain", "no"), ("failed", "on-failure:2"), ("keep", "unless-stopped"),
                             ("manual", "always"), ("manual-unless", "unless-stopped")):
            ids[name] = workload(name, policy)
        ids["created"] = workload("created", "always", create=True)
        ids["owner"] = workload("owner", "always", mode="dedicated")
        ids["sidecar"] = workload("sidecar", "unless-stopped", mode="dedicated", network="container:"+ids["owner"])
        run(client + ["exec", "owner", "sh", "-c", "echo retained >/root/marker"])
        run(client + ["stop", "manual", "manual-unless"])

        for cycle, action in enumerate(("start", "restart"), 1):
            if action == "start":
                run([cli, "engine", "stop"])
                run([cli, "engine", "stop"])
                stopped()
                with ThreadPoolExecutor(max_workers=3) as callers:
                    list(callers.map(lambda _: run([cli, "engine", "start"]), range(3)))
            else:
                run([cli, "engine", "restart"])
            deadline = time.monotonic() + 60
            while True:
                records = json.loads(run(client + ["inspect", *ids.values()]))
                rows = {r["Name"].lstrip("/"): r for r in records}
                running = {name for name, r in rows.items() if r["State"]["Status"] == "running"}
                if running == {"owner", "sidecar", "keep"}:
                    break
                assert time.monotonic() < deadline, running
                time.sleep(.2)
            for name in running:
                assert rows[name]["RestartCount"] == cycle, (name, rows[name]["RestartCount"], cycle)
            assert rows["created"]["State"]["Status"] == "created"
            assert run(client + ["exec", "owner", "cat", "/root/marker"]) == "retained"
            ns = ["readlink", "/proc/self/ns/net"]
            assert run(client + ["exec", "owner", *ns]) == run(client + ["exec", "sidecar", *ns])
        # Stop during automatic backoff. The seventh attempt should occur only
        # after explicit start, even though no process was running at stop time.
        pending = run(client + ["run", "-d", "--restart", "always", "--label", "io.codeyard.runtime=shared",
                                "--network", "none", "alpine", "sh", "-c",
                                "n=$(cat /tmp/n 2>/dev/null || echo 0); n=$((n+1)); echo $n >/tmp/n; "
                                "echo $n; [ $n -ge 7 ] || exit 11; exec sleep 300"])
        deadline = time.monotonic() + 60
        while run(client + ["inspect", "-f", "{{.State.Status}} {{.RestartCount}}", pending]) != "restarting 5":
            assert time.monotonic() < deadline, "backoff not reached"
            time.sleep(.05)
        run([cli, "engine", "stop"])
        stopped()
        run([cli, "engine", "start"])
        deadline = time.monotonic() + 60
        while run(client + ["inspect", "-f", "{{.State.Status}}", pending]) != "running":
            assert time.monotonic() < deadline, "pending restart was lost"
            time.sleep(.1)
        assert run(client + ["exec", pending, "cat", "/tmp/n"]) == "7"
        assert run(client + ["inspect", "-f", "{{.RestartCount}}", pending]) == "6"
        print("Explicit stop survived demand and login; start and restart restored only eligible workloads, with their namespaces and data.")
    finally:
        subprocess.run([cli, "shutdown"], env=env, timeout=60, check=True)
