"""Check engine status against real VM processes, including the idle timeout."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("helpers", type=Path)
parser.add_argument("--native", action="store_true", help="also exercise the privileged Linux native backend")
args = parser.parse_args()
helpers = args.helpers.resolve()
cli = helpers / "codeyard-runtime"
docker = helpers / "docker"

with tempfile.TemporaryDirectory(dir="/tmp", prefix="cy-status-") as tmp:
    store = Path(tmp) / "store"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_CONFIG=tmp)
    client = [docker if docker.is_file() else shutil.which("docker"), "--host", f"unix://{store}/docker.sock"]

    def run(command):
        return subprocess.check_output(command, env=env, timeout=90, text=True).strip()

    def status(offline=False):
        result = subprocess.run([cli, "engine", "status", "--json"], env=env, capture_output=True, text=True, timeout=15)
        assert result.returncode == int(offline), result
        data = json.loads(result.stdout)
        assert data["socket"] == str(store / "docker.sock")
        assert data["engine"] == ("offline" if offline else "online")
        return data

    def check(shared, dedicated, running, stopped):
        data = status()
        assert (data["sharedVM"], data["dedicatedVMs"], data["runningContainers"],
                data["stoppedContainers"]) == (shared, dedicated, running, stopped), data

    status(offline=True)
    assert not store.exists()
    server = subprocess.Popen([helpers / "codeyard-runtime-engine", "serve"], env=env)
    try:
        deadline = time.monotonic() + 20
        while not (store / "docker.sock").exists():
            assert server.poll() is None and time.monotonic() < deadline
            time.sleep(.05)

        def guest_processes():
            rows = run(["ps", "-ax", "-o", "ppid=,pid=,args="]).splitlines()
            return {int(pid) for parent, pid, cmd in (r.split(None, 2) for r in rows)
                    if int(parent) == server.pid and "codeyard-runtime" in cmd and "shared-guest" in cmd}

        check("asleep", 0, 0, 0)
        assert not guest_processes()
        shared = run(client + ["run", "-d", "--label", "io.codeyard.runtime=shared", "--network", "none", "alpine", "sleep", "300"])
        check("awake", 0, 1, 0)
        guests = guest_processes()
        assert len(guests) == 1, guests
        dedicated = run(client + ["run", "-d", "--label", "io.codeyard.runtime=dedicated", "--network", "none", "alpine", "sleep", "300"])
        check("awake", 1, 2, 0)
        sidecar = run(client + ["run", "--rm", "-d", "--network", f"container:{dedicated}", "alpine", "sleep", "300"])
        check("awake", 1, 3, 0)
        run(client + ["stop", sidecar])
        check("awake", 1, 2, 0)
        run(client + ["stop", dedicated])
        check("awake", 0, 1, 1)
        run(client + ["stop", shared])
        check("awake", 0, 0, 2)
        deadline = time.monotonic() + 80
        while guest_processes():
            assert time.monotonic() < deadline, "polling kept the idle VM alive"
            status()
            time.sleep(1)
        for _ in range(3):
            check("asleep", 0, 0, 2)
            assert not guest_processes()
        if args.native:
            native = run(client + ["run", "--rm", "-d", "--label", "io.codeyard.runtime=native",
                                   "--network", "none", "alpine", "sleep", "300"])
            check("asleep", 0, 1, 2)
            assert not guest_processes()
            run(client + ["stop", native])
        assert "Shared VM: asleep" in run([cli, "engine", "status"])
    finally:
        if server.poll() is None:
            server.terminate()
        server.wait(timeout=40)
    status(offline=True)
    assert not (store / "docker.sock").exists()
    print("Engine status preserved the offline store and the shared VM idle deadline; both VM backends passed.")
