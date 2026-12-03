"""Click Start runtime after a persistent stop. Pass the editor with its matching runtime helpers."""
import argparse
import csv
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def linux_click(editor, project, env, socket):
    import gi
    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk, GdkPixbuf

    wm = subprocess.Popen(["openbox", "--sm-disable"])
    app = subprocess.Popen([editor, project, "--no-extensions", "--do", "View: Containers"], env=env)
    try:
        screen = Gdk.get_default_root_window()
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            assert app.poll() is None
            # The engine controls are in the lower sidebar. Enlarge their text
            # before OCR so the white label on the blue button can be read.
            width, height = 300, 200
            left, top = screen.get_width() // 16, screen.get_height() * 68 // 100
            image = Gdk.pixbuf_get_from_window(screen, left, top, width, height)
            image = image.scale_simple(width * 3, height * 3, GdkPixbuf.InterpType.BILINEAR)
            capture = project.parent / "screen.png"
            image.savev(str(capture), "png", [], [])
            text = subprocess.check_output(["tesseract", capture, "stdout", "--psm", "6", "tsv"],
                                           stderr=subprocess.DEVNULL, text=True)
            lines = {}
            for word in csv.DictReader(text.splitlines(), delimiter="\t"):
                if word["level"] == "5":
                    lines.setdefault((word["block_num"], word["par_num"], word["line_num"]), []).append(word)
            button = next((line[0] for line in lines.values() if [w["text"].lower() for w in line] == ["start", "runtime"]), None)
            if button:
                assert not socket.exists(), "viewing the dashboard woke the engine"
                subprocess.run(["xdotool", "mousemove", str(left + int(button["left"]) // 3 + 3), str(top + int(button["top"]) // 3 + 3), "click", "1"], check=True)
                break
            time.sleep(.2)
        else:
            raise AssertionError("Start runtime button did not appear")
        while not socket.exists():
            assert app.poll() is None and time.monotonic() < deadline, "Start runtime did not launch the engine"
            time.sleep(.1)
        subprocess.run(["xdotool", "key", "alt+F4"], check=True)
        app.wait(timeout=20)
    finally:
        if app.poll() is None:
            app.terminate()
            app.wait(timeout=15)
        wm.terminate()
        wm.wait(timeout=10)


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("editor", type=Path)
parser.add_argument("--inside-xvfb", action="store_true", help=argparse.SUPPRESS)
args = parser.parse_args()
editor = args.editor.resolve()
if sys.platform.startswith("linux") and not args.inside_xvfb:
    sys.exit(subprocess.call(["xvfb-run", "-a", "-s", "-screen 0 1440x1000x24", sys.executable, __file__, editor, "--inside-xvfb"]))
cli = editor.with_name("codeyard-runtime")
with tempfile.TemporaryDirectory(dir="/tmp", prefix="cy-editor-start-") as tmp:
    root = Path(tmp)
    project = root / "project"
    project.mkdir()
    config = root / "config"
    config.mkdir()
    (config / "settings.jsonc").write_text(json.dumps({"modules.containers.enabled": True, "ui.language": "en",
                                                       "update.check": "manual", "security.workspaceTrust.startupPrompt": "never"}))
    store = root / "store"
    env = dict(os.environ, CODEYARD_CONFIG_DIR=str(config), CODEYARD_STATE_DIR=str(root / "state"), CODEYARD_RUNTIME_STORE=str(store))
    subprocess.run([cli, "engine", "stop"], env=env, check=True)
    try:
        if sys.platform == "darwin":
            steps = "View: Containers;ax-check:Start runtime;ax-click:Start runtime;ax-check:VM resources;ax-done"
            out = subprocess.check_output([editor, project, "--no-extensions", "--do", steps],
                                          env=dict(env, CODEYARD_PERF=str(root / "perf")), timeout=60, text=True)
            assert "Developer accessibility steps verified." in out, out
        else:
            linux_click(editor, project, env, store / "docker.sock")
        data = json.loads(subprocess.check_output([cli, "engine", "status", "--json"], env=env))
        assert data["engine"] == "online" and data["sharedVM"] == "awake", data
        print("The dashboard preserved the stopped engine until Start runtime was clicked and the shared VM woke.")
    finally:
        subprocess.run([cli, "shutdown"], env=env, check=True, timeout=60)
