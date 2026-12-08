#!/usr/bin/env python3
"""Exercise SQL Server connection cancellation in the packaged macOS desktop."""

import argparse
import json
import os
from pathlib import Path
import runpy
import secrets
import socket
import subprocess
import sys
import tempfile
import time


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def receive_exact(peer, size):
    data = bytearray()
    while len(data) < size:
        chunk = peer.recv(size - len(data))
        require(chunk, "SQL Server PRELOGIN packet ended early.")
        data.extend(chunk)
    return bytes(data)


def verify_prelogin(peer):
    header = receive_exact(peer, 8)
    length = int.from_bytes(header[2:4], "big")
    require(header[0] == 0x12 and header[1] & 1 and 8 < length <= 4096, "Expected one complete TDS PRELOGIN packet.")
    payload = receive_exact(peer, length - 8)
    options = {}
    cursor = 0
    while cursor < len(payload) and payload[cursor] != 0xFF:
        require(cursor + 5 <= len(payload), "Malformed TDS PRELOGIN options.")
        token = payload[cursor]
        offset = int.from_bytes(payload[cursor + 1:cursor + 3], "big")
        width = int.from_bytes(payload[cursor + 3:cursor + 5], "big")
        require(token not in options and offset + width <= len(payload), "Malformed TDS PRELOGIN option range.")
        options[token] = (offset, width)
        cursor += 5
    require(cursor < len(payload) and all(offset > cursor for offset, _ in options.values()), "Incomplete TDS PRELOGIN options.")
    offset, width = options.get(1, (0, 0))
    require(width == 1 and payload[offset] == 1, "The SQL Server companion did not request encryption.")


def desktop_steps(port, password):
    # "New SQL Server connection…" opens the connection form. Fill it once, then connect and cancel twice: the second
    # attempt proves a cancelled connection leaves the form ready to try again.
    fill = [
        "ax-click:Database connections…", "ax-click:New SQL Server connection…", "ax-check:New database connection",
        # The form opens on the connection name; text fields take no click, so Tab walks to each one.
        "key:tab", "type:127.0.0.1", "ax-check:Host|127.0.0.1",
        "key:tab", "key:end backspace backspace backspace backspace", f"type:{port}", f"ax-check:Port|{port}",
        "key:tab", "type:fixture", "ax-check:Database|fixture",
        "key:tab", "type:reader", "ax-check:Username|reader",
        "ax-click:Enter password…", "ax-check:Database password", f"type:{password}", "key:enter",
    ]
    attempt = [
        "ax-click:Connect without saving", "ax-check:Connecting to the database…",
        "ax-click:Cancel database operation", "ax-check:Database operation cancelled.",
    ]
    close = ["ax-click:Cancel", "ax-check:Database connections…"]
    return ";".join(["Database Manager", *fill, *attempt, *attempt, *close, "ax-done"])


def observe_cancelled_attempt(listener):
    peer, address = listener.accept()
    with peer:
        require(address[0] == "127.0.0.1", "The fixture accepted a non-loopback connection.")
        peer.settimeout(2.5)
        verify_prelogin(peer)
        began = time.monotonic()
        # The fixture never answers PRELOGIN. Only a prompt EOF proves the
        # app interrupted the waiting companion before the driver's timeout.
        try:
            payload = peer.recv(1)
        except ConnectionResetError:
            payload = b""
        require(not payload, "The companion sent bytes beyond PRELOGIN after cancellation.")
        require(time.monotonic() - began < 2.5, "The waiting SQL Server connection did not close promptly.")


def run_desktop(app, work):
    for name in ("config", "state", "workspace"):
        (work / name).mkdir(mode=0o700)
    (work / "config/settings.jsonc").write_text(json.dumps({
        "modules.database.enabled": True, "ui.language": "en", "window.restoreSession": False,
        "update.check": "manual", "security.workspaceTrust.startupPrompt": "never",
    }), encoding="utf-8")
    environment = dict(os.environ, CODEYARD_STATE_DIR=str(work / "state"), CODEYARD_CONFIG_DIR=str(work / "config"),
                       CODEYARD_DEV="1", CODEYARD_DO_DELAY_MS="375")
    environment.pop("CODEYARD_NO_A11Y", None)
    password = secrets.token_hex(16)
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(2)
        listener.settimeout(20)
        actions = desktop_steps(listener.getsockname()[1], password)
        with (work / "desktop.log").open("xb") as log:
            app_process = subprocess.Popen([str(app), str(work / "workspace"), "--no-extensions", "--do", actions],
                                           cwd=work / "workspace", env=environment, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            try:
                for number in (1, 2):
                    try:
                        observe_cancelled_attempt(listener)
                    except (OSError, RuntimeError) as error:
                        raise RuntimeError(f"SQL Server desktop attempt {number} failed: {error}") from error
                require(app_process.wait(timeout=15) == 0, "The SQL Server desktop test did not close cleanly.")
            finally:
                if app_process.poll() is None:
                    app_process.kill()
                    app_process.wait(timeout=5)
    output = (work / "desktop.log").read_text(encoding="utf-8", errors="replace")
    require(password not in output, "The desktop log exposed a fixture credential.")
    require(output.splitlines().count("Developer accessibility steps verified.") == 1, "The desktop did not verify both cancellation states.")
    require(not list(work.rglob("profiles.json")), "Cancellation unexpectedly saved a database profile.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    args = parser.parse_args()
    app = args.app.absolute()
    require(sys.platform == "darwin" and app.name == "codeyard" and not app.is_symlink() and app.is_file() and os.access(app, os.X_OK),
            "Provide a packaged macOS Codeyard executable.")
    helpers = runpy.run_path(str(Path(__file__).with_name("test-native-database-client-connection.py")))
    identify = helpers["packaged_identity"]
    identity = identify(app)
    with tempfile.TemporaryDirectory(prefix="codeyard-sqlserver-connect-") as directory:
        run_desktop(app, Path(directory))
    require(identify(app) == identity, "The packaged application or companion changed during the test.")
    print(json.dumps(dict(version=1, **identity, encrypted_prelogin=True, cancelled_without_login=True, retry_reached_server=True)))


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(str(error))
