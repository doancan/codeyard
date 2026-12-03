"""Check the editor's quit preference against an isolated local engine and workload."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("editor", type=Path)
parser.add_argument("helpers", type=Path)
args = parser.parse_args()
editor = args.editor.resolve()
helpers = args.helpers.resolve()

with tempfile.TemporaryDirectory(prefix="cy-quit-", dir="/tmp") as tmp:
    root = Path(tmp)
    config = root / "config"
    config.mkdir()
    project = root / "project"
    project.mkdir()
    store = root / "runtime"
    sock = store / "docker.sock"
    env = dict(os.environ, CODEYARD_CONFIG_DIR=str(config), CODEYARD_STATE_DIR=str(root / "state"),
               CODEYARD_RUNTIME_STORE=str(store), DOCKER_CONFIG=tmp)
    engine = helpers / "codeyard-runtime-engine"
    docker = helpers / "docker"
    client = [docker if docker.exists() else shutil.which("docker"), "--host", f"unix://{sock}"]

    def run(cmd):
        return subprocess.check_output(cmd, env=env, text=True, timeout=60).strip()

    def quit_editor(setting=None):
        settings = {"update.check": "manual", "security.workspaceTrust.startupPrompt": "never"}
        if setting is not None:
            settings["window.stopRuntimeOnQuit"] = setting
        (config / "settings.jsonc").write_text(json.dumps(settings))
        trace = root / "perf"
        trace.unlink(missing_ok=True)
        subprocess.run([editor, project, "--no-extensions", "--do", "App: Quit"], check=True, timeout=60,
                       env=dict(env, CODEYARD_PERF=str(trace), CODEYARD_DO_DELAY_MS="600"))
        assert trace.stat().st_size > 0

    try:
        quit_editor(True)
        assert not sock.exists()
        run([engine, "start"])
        worker = run(client + ["run", "-d", "--network", "none", "alpine", "sleep", "300"])
        inspect = client + ["inspect", "--format", "{{.State.Running}}", worker]
        quit_editor()
        assert run(inspect) == "true"
        quit_editor(True)
        deadline = time.monotonic() + 30
        while sock.exists() and time.monotonic() < deadline:
            time.sleep(.1)
        assert not sock.exists(), "engine socket survived editor exit"
        # Closing the listening socket precedes guest teardown and state persistence.
        with (store / "engine.lock").open() as lock:
            while True:
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise AssertionError("engine did not finish shutdown")
                    time.sleep(.1)
        run([engine, "start"])
        assert run(inspect) == "false"
        print("Editor quit preserved the default workload and stopped it when enabled.")
    finally:
        if sock.exists():
            subprocess.run([helpers / "codeyard-runtime", "shutdown"], env=env, timeout=45)
