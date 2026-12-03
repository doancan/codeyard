"""Inspect the engine-owned macOS status item in a private store. Requires Accessibility access."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("app", type=Path)
helpers = parser.parse_args().app.resolve() / "Contents/MacOS"

with tempfile.TemporaryDirectory(dir="/tmp", prefix="cy-menu-") as tmp:
    root = Path(tmp)
    store = root / "runtime"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), CODEYARD_CONFIG_DIR=tmp, DOCKER_CONFIG=tmp)
    (root / "settings.jsonc").write_text('{"ui.language":"en"}')
    probe = root / "probe"
    source = Path(__file__).parent / "a11y-probe/runtime-menu.swift"
    subprocess.run(["xcrun", "swiftc", source, "-o", probe], check=True)
    server = subprocess.Popen([helpers / "codeyard-runtime-engine", "serve"], env=env)
    client = [helpers / "docker", "--host", f"unix://{store}/docker.sock"]
    try:
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            processes = subprocess.check_output(["ps", "-ax", "-o", "ppid=,pid=,comm="], text=True)
            menus = [pid for parent, pid, path in (line.split(None, 2) for line in processes.splitlines())
                     if int(parent) == server.pid and Path(path).name == "codeyard-runtime-menu"]
            if menus:
                break
            assert server.poll() is None
            time.sleep(.1)
        assert len(menus) == 1, "expected one menu owned by the test engine"

        def check(*labels):
            for _ in range(3):
                result = subprocess.run([probe, menus[0], *labels], timeout=15)
                if result.returncode == 0:
                    return
                time.sleep(.3)
            result.check_returncode()

        check("Runtime idle", "Shared VM asleep")
        for kind in ("shared", "dedicated"):
            subprocess.run(client + ["run", "--rm", "-d", "--network", "none", "--name", kind, "--label",
                                     "io.codeyard.runtime=" + kind, "alpine", "sleep", "120"], env=env, timeout=60, check=True)
        check("2 running", "Shared VM awake", "Dedicated VMs: 1")
        subprocess.run(client + ["stop", "dedicated", "shared"], env=env, timeout=60, check=True)
        check("Runtime idle", "Shared VM awake")
    finally:
        if server.poll() is None:
            server.terminate()
        server.wait(timeout=40)
