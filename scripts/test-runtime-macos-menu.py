"""Inspect the engine-owned macOS status item in a private store. Requires Accessibility access."""
import argparse
import os
import plistlib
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
    login_label = f"dev.codeyard.test.stopped-menu.{os.getpid()}"
    domain = f"gui/{os.getuid()}"
    login_loaded = False

    def menu_pids():
        processes = subprocess.check_output(["ps", "-ax", "-o", "pid=,args="], text=True)
        helper = helpers.parent / "Helpers/Codeyard Runtime.app/Contents/MacOS/codeyard-runtime-menu"
        matches = []
        for line in processes.splitlines():
            fields = line.split(None, 1)
            if len(fields) == 2:
                exe, separator, _ = fields[1].partition(" " + str(store / "docker.sock") + " ")
                if separator and Path(exe).name == helper.name and Path(exe).resolve() == helper:
                    matches.append(fields[0])
        return matches

    try:
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            menus = menu_pids()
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
        engine = helpers / "codeyard-runtime-engine"
        held = subprocess.check_output(client + ["run", "--restart=unless-stopped", "-d", "--network", "none",
                                                  "alpine", "sleep", "180"], env=env, text=True, timeout=60).strip()
        check("--press", "Stop runtime and keep menu…")
        check("--button", "Cancel")
        assert subprocess.check_output(client + ["inspect", "-f", "{{.State.Status}}", held], text=True).strip() == "running"
        check("--press", "Stop runtime and keep menu…")
        check("--button", "Stop runtime")
        server.wait(timeout=40)
        check("Runtime stopped", "Start runtime")
        assert not (store / "docker.sock").exists()
        check("--press", "Quit menu")
        deadline = time.monotonic() + 10
        while menu_pids() and time.monotonic() < deadline:
            time.sleep(.1)
        assert not menu_pids()
        # Use the generated LaunchAgent under a temporary label in this GUI session.
        subprocess.run([engine, "start-at-login", "enable"], env=dict(env, HOME=tmp), check=True)
        job = plistlib.loads((root / "Library/LaunchAgents/dev.codeyard.runtime.plist").read_bytes())
        job["Label"] = login_label
        job["EnvironmentVariables"]["CODEYARD_CONFIG_DIR"] = tmp
        plist = root / f"{login_label}.plist"
        plist.write_bytes(plistlib.dumps(job))
        subprocess.run(["launchctl", "bootstrap", domain, plist], check=True)
        login_loaded = True
        deadline = time.monotonic() + 15
        while not menu_pids() and time.monotonic() < deadline:
            time.sleep(.1)
        menus = menu_pids()
        assert len(menus) == 1
        check("Runtime stopped", "Start runtime")
        assert not (store / "docker.sock").exists()
        # A second login activation must return with both output pipes released.
        subprocess.run([engine, "serve"], env=env, capture_output=True, timeout=5, check=True)
        check("--press", "Start runtime")
        old = menus[0]
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            menus = menu_pids()
            if len(menus) == 1 and old not in menus:
                break
            time.sleep(.1)
        assert len(menus) == 1 and old not in menus, menus
        check("Shared VM awake", "1 running")
        assert subprocess.check_output(client + ["inspect", "-f", "{{.State.Status}}", held], text=True).strip() == "running"
    finally:
        if login_loaded:
            subprocess.run(["launchctl", "bootout", f"{domain}/{login_label}"], check=True)
        subprocess.run([helpers / "codeyard-runtime-engine", "shutdown"], env=env, timeout=40)
        if server.poll() is None:
            server.terminate()
        server.wait(timeout=40)
