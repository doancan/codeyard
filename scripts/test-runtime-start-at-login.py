"""Exercise the installed login entry with launchd or a Linux desktop entry launcher."""
import argparse
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("runtime", type=Path, help="installed codeyard-runtime executable")
cli = parser.parse_args().runtime.resolve()
mac = sys.platform == "darwin"

with tempfile.TemporaryDirectory(prefix="cy-login-", dir="/tmp") as tmp:
    home = Path(tmp)
    store = home / 'store $five "100%" & data'
    config = home / "config"
    env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=str(config), CODEYARD_RUNTIME_STORE=str(store))
    path = (home / "Library/LaunchAgents/dev.codeyard.runtime.plist" if mac else
            config / "autostart/dev.codeyard.runtime.desktop")

    def runtime(*args):
        return subprocess.check_output([cli, *args], text=True, env=env, timeout=30).strip()

    def ping():
        return subprocess.run(["curl", "-fsS", "--max-time", "1", "--unix-socket", store / "docker.sock",
                               "http://localhost/_ping"], stderr=subprocess.DEVNULL,
                              stdout=subprocess.PIPE).stdout.strip() == b"OK"

    domain = f"gui/{os.getuid()}"
    label = f"dev.codeyard.test.login.{os.getpid()}"
    loaded = False
    try:
        assert runtime("start-at-login") == "disabled"
        runtime("start-at-login", "enable")
        first = path.read_bytes()
        runtime("start-at-login", "enable")
        assert path.read_bytes() == first and runtime("start-at-login") == "enabled"
        assert not store.exists()
        if mac:
            # Bootstrap the generated entry under a disposable label in the current GUI domain.
            job = plistlib.loads(first)
            assert job["Label"] == "dev.codeyard.runtime"
            job["Label"] = label
            test_path = home / f"{label}.plist"
            test_path.write_bytes(plistlib.dumps(job))
            subprocess.run(["launchctl", "bootstrap", domain, test_path], check=True)
            loaded = True
        else:
            subprocess.run(["gio", "launch", path], check=True, env=env,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.monotonic() + 15
        while not ping():
            if time.monotonic() > deadline:
                raise AssertionError("login entry did not start the engine in the selected store")
            time.sleep(.1)
        runtime("start-at-login", "disable")
        runtime("start-at-login", "disable")
        assert not path.exists() and runtime("start-at-login") == "disabled"
        assert ping(), "changing the next login must preserve the running engine"
        runtime("shutdown")
        assert not ping()
        print("Login entry started the runtime, disabling it preserved the live engine, and shutdown passed.")
    finally:
        if ping():
            runtime("shutdown")
        if loaded:
            subprocess.run(["launchctl", "bootout", f"{domain}/{label}"], check=True)
