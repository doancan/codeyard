#!/usr/bin/python3
"""Exercise the shipped Linux tray on an isolated Xfce panel and D-Bus session."""
import contextlib
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

import dbus


def wait(probe, label, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            value = probe()
            if value:
                return value
        except dbus.DBusException:
            pass
        time.sleep(.15)
    raise RuntimeError(f"Timed out waiting for {label}")


def test(bundle, stage):
    def run(*args):
        return subprocess.check_output(args, text=True, timeout=90).strip()

    settings = stage / "settings"
    settings.mkdir()
    (settings / "settings.jsonc").write_text('{"modules.containers.enabled":true}')
    config = stage / "config/xfce4/xfconf/xfce-perchannel-xml"
    config.mkdir(parents=True)
    (config / "xfce4-panel.xml").write_text(
        '<channel name="xfce4-panel" version="1.0"><property name="configver" type="int" value="2"/>'
        '<property name="panels" type="array"><value type="int" value="1"/><property name="panel-1" type="empty">'
        '<property name="position" type="string" value="p=6;x=0;y=0"/><property name="plugin-ids" type="array">'
        '<value type="int" value="1"/></property></property></property><property name="plugins" type="empty">'
        '<property name="plugin-1" type="string" value="systray"/></property></channel>')
    bus = dbus.SessionBus()
    watcher = "org.kde.StatusNotifierWatcher"
    def items():
        obj = bus.get_object(watcher, "/StatusNotifierWatcher")
        return dbus.Interface(obj, dbus.PROPERTIES_IFACE).Get(watcher, "RegisteredStatusNotifierItems")

    engine = bundle / "codeyard-runtime-engine"
    wm = subprocess.Popen(["openbox", "--sm-disable"])
    panel = subprocess.Popen(["xfce4-panel", "--disable-wm-check"])
    editor_pid = None
    try:
        run(engine, "start")
        def current_menu():
            addresses = items()
            if len(addresses) != 1:
                return None
            service, _, path = addresses[0].partition("/")
            item = bus.get_object(service, "/" + path)
            menu_path = dbus.Interface(item, dbus.PROPERTIES_IFACE).Get("org.kde.StatusNotifierItem", "Menu")
            return dbus.Interface(bus.get_object(service, menu_path), "com.canonical.dbusmenu")

        def labels():
            menu = current_menu()
            if menu is None:
                return {}
            _, root = menu.GetLayout(0, -1, ["label"])
            result = {}
            def visit(node, parent):
                entry, props, children = node
                label = props.get("label", "")
                prefix = parent + (str(label),) if label else parent
                result[prefix] = int(entry)
                for child in children:
                    visit(child, prefix)
            for child in root[2]:
                visit(child, ())
            return result

        def click(*path):
            entry = wait(lambda: labels().get(path), str(path))
            current_menu().Event(dbus.Int32(entry), "clicked", dbus.Int32(0, variant_level=1), dbus.UInt32(0))

        wait(lambda: ("Runtime idle",) in labels(), "idle status")
        wait(lambda: ("Shared VM asleep",) in labels(), "cold shared VM")
        run(engine, "engine", "stop")
        wait(lambda: ("Runtime stopped",) in labels(), "stopped engine in tray")
        assert not Path(os.environ["DOCKER_HOST"][7:]).exists()
        click("Quit menu")
        wait(lambda: not items(), "offline menu closed")
        run(engine, "start-at-login", "enable")
        entry = stage / "config/autostart/dev.codeyard.runtime.desktop"
        run("gio", "launch", entry)
        wait(lambda: ("Runtime stopped",) in labels(), "login entry restored only the tray")
        run("gio", "launch", entry)
        assert not Path(os.environ["DOCKER_HOST"][7:]).exists()
        run(engine, "start-at-login", "disable")
        click("Start runtime")
        wait(lambda: ("Shared VM awake",) in labels(), "single tray after restarting the engine", 90)
        cid = run("docker", "run", "-d", "--name", "tray-worker", "--label", "com.docker.compose.project=tray-project",
                  "--label", "io.codeyard.runtime=shared", "--network", "none", "alpine", "sleep", "180")
        wait(lambda: ("Shared VM awake",) in labels(), "shared VM in use")
        dedicated = run("docker", "run", "--rm", "-d", "--label", "io.codeyard.runtime=dedicated",
                        "--network", "none", "alpine", "sleep", "120")
        wait(lambda: ("Dedicated VMs: 1",) in labels(), "dedicated VM in use")
        run("docker", "stop", dedicated)
        wait(lambda: ("Dedicated VMs: 1",) not in labels(), "dedicated VM stopped")
        click("tray-project", "tray-worker", "Open in Codeyard")
        uri = "codeyard://containers/" + cid
        def editor():
            for path in Path("/proc").glob("[0-9]*/cmdline"):
                try:
                    args = path.read_bytes().split(b"\0")
                    if len(args) > 1 and Path(os.fsdecode(args[0])).name == "codeyard" and os.fsdecode(args[1]) == uri:
                        return int(path.parent.name)
                except (FileNotFoundError, PermissionError, ProcessLookupError):
                    pass
        editor_pid = wait(editor, "the editor process with the container URI")
        def window():
            cmd = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(editor_pid)],
                                 capture_output=True, text=True)
            return cmd.stdout.strip()
        wid = wait(window, "visible Codeyard editor window", 60).splitlines()[-1]
        run("xdotool", "windowsize", wid, "1160", "850", "windowmove", wid, "20", "50", "windowactivate", wid)
        import gi
        gi.require_version("Gdk", "3.0")
        from gi.repository import Gdk
        def detail_screen():
            screen = Gdk.get_default_root_window()
            _, _, w, h = screen.get_geometry()
            pixels = Gdk.pixbuf_get_from_window(screen, 0, 0, w, h)
            screenshot = stage / "editor.png"
            pixels.savev(str(screenshot), "png", [], [])
            text = subprocess.check_output(["tesseract", screenshot, "stdout", "--psm", "11"],
                                           stderr=subprocess.DEVNULL, text=True, timeout=10).lower()
            return all(label in text for label in ("tray-worker", "overview", "logs"))
        wait(detail_screen, "tray-worker detail screen", 45)
        run("xdotool", "windowactivate", "--sync", wid, "key", "alt+F4")
        wait(lambda: not window(), "editor window to close")
        assert not list((stage / "state/crashes").glob("crash-*.txt")), "editor crashed during window close"
        click("tray-project", "tray-worker", "Stop container")
        wait(lambda: run("docker", "inspect", "-f", "{{.State.Running}}", cid) == "false", "container stop")
        wait(lambda: ("Runtime idle",) in labels(), "idle after closing editor and stopping workload")
        import pyatspi
        desktop = pyatspi.Registry.getDesktop(0)
        def dialog_button(label):
            for app in desktop:
                if app.name == "codeyard-runtime-menu":
                    return pyatspi.findDescendant(app, lambda node: node.getRoleName() == "push button" and node.name == label)
            return None
        held = run("docker", "run", "-d", "--restart=unless-stopped", "--label", "io.codeyard.runtime=shared",
                   "--network", "none", "alpine", "sleep", "180")
        click("Stop runtime and keep menu…")
        wait(lambda: dialog_button("Cancel"), "stop cancel button").queryAction().doAction(0)
        wait(lambda: not dialog_button("Cancel"), "cancelled stop")
        assert run("docker", "inspect", "-f", "{{.State.Status}}", held) == "running"
        click("Stop runtime and keep menu…")
        wait(lambda: dialog_button("Stop runtime"), "confirm stop").queryAction().doAction(0)
        wait(lambda: ("Runtime stopped",) in labels(), "menu retained on confirmed stop")
        click("Start runtime")
        wait(lambda: ("1 running",) in labels(), "held workload resumed", 90)
        assert run("docker", "inspect", "-f", "{{.State.Status}}", held) == "running"
        click("Shut down runtime…")
        wait(lambda: dialog_button("Cancel"), "shutdown cancel button").queryAction().doAction(0)
        wait(lambda: not dialog_button("Cancel"), "cancelled confirmation")
        run("docker", "info")
        click("Shut down runtime…")
        wait(lambda: dialog_button("Shut down"), "shutdown button").queryAction().doAction(0)
        wait(lambda: not items(), "status item removal on engine shutdown")
        print("Xfce tray registered, grouped running workloads, opened the editor, stopped the container and confirmed shutdown.")
    finally:
        if editor_pid and editor() == editor_pid:
            with contextlib.suppress(ProcessLookupError):
                os.kill(editor_pid, signal.SIGTERM)
        subprocess.run([engine, "shutdown"], timeout=40)
        panel.terminate()
        panel.wait(timeout=15)
        wm.terminate()
        wm.wait(timeout=15)


if __name__ == "__main__":
    bundle = Path(sys.argv[1]).resolve()
    if len(sys.argv) == 3:
        test(bundle, Path(sys.argv[2]))
    else:
        with tempfile.TemporaryDirectory(prefix="cy-tray-", dir="/tmp") as temp:
            stage = Path(temp)
            (stage / "xdg").mkdir(mode=0o700)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(stage / "xdg"), XDG_CONFIG_HOME=str(stage / "config"),
                       CODEYARD_RUNTIME_STORE=str(stage / "runtime"), CODEYARD_CONFIG_DIR=str(stage / "settings"),
                       CODEYARD_STATE_DIR=str(stage / "state"), DOCKER_HOST=f"unix://{stage}/runtime/docker.sock",
                       LC_ALL="C.UTF-8", GDK_BACKEND="x11")
            for name in ("DOCKER_CONTEXT", "WAYLAND_DISPLAY", "SESSION_MANAGER"):
                env.pop(name, None)
            subprocess.run(["dbus-run-session", "--", "xvfb-run", "-a", sys.executable, __file__, bundle, temp],
                           env=env, check=True)
