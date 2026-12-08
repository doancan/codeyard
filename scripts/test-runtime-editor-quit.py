"""Check the editor's quit preference against an isolated local engine and workload."""
import argparse
from concurrent.futures import ThreadPoolExecutor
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
        worker = run(client + ["run", "-d", "--network", "none", "alpine", "sh", "-c",
                               "trap 'sleep 2; exit 42' TERM; echo ready; while :; do sleep .1; done"])
        deadline = time.monotonic() + 20
        while run(client + ["logs", worker]) != "ready":
            if time.monotonic() >= deadline:
                raise AssertionError("workload did not install its signal handler")
            time.sleep(.1)
        inspect = client + ["inspect", "--format", "{{.State.Running}}", worker]
        quit_editor()
        assert run(inspect) == "true"
        quit_editor(True)
        with ThreadPoolExecutor(max_workers=3) as callers:
            list(callers.map(lambda _: run([engine, "start"]), range(3)))
        assert run(inspect) == "false"
        assert run(client + ["inspect", "--format", "{{.State.ExitCode}}", worker]) == "42"
        assert (store / "engine.log").read_text().count("listening on") == 2
        print("Editor quit preserved the default workload; concurrent starts waited for its clean exit when shutdown was enabled.")
    finally:
        if sock.exists():
            subprocess.run([helpers / "codeyard-runtime", "shutdown"], env=env, timeout=45)
