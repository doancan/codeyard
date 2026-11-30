#!/usr/bin/env python3
"""Verify the installed application's Saved SQL across restart or replacement."""

import argparse
from contextlib import closing
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import re
import runpy
import sqlite3
import stat
import subprocess
import sys


BACKGROUND = runpy.run_path(str(Path(__file__).resolve().with_name("verify-database-background.py")))
require = BACKGROUND["require"]
sha256 = BACKGROUND["sha256"]
LIBRARY = Path("state/database-saved-queries/queries.json")
SOURCE = Path("workspace/primary # inventory.sqlite")
OTHER = Path("workspace/other inventory.sqlite")
SETTINGS = Path("config/settings.jsonc")
WITNESS = Path("predecessor.json")
FILES = {"library": LIBRARY, "source": SOURCE, "other": OTHER, "settings": SETTINGS}
SQL = "SELECT value AS result FROM evidence"
QUERY_NAME = "Upgrade fixture"
UNSAVED = "SELECT 999 AS unsaved"
DIGEST = re.compile("[0-9a-f]{64}")
ID = re.compile("[0-9a-f]{32}")


def ordinary(metadata):
    return not getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT


def ordinary_file(path):
    metadata = path.lstat()
    return stat.S_ISREG(metadata.st_mode) and ordinary(metadata)


def ordinary_directory(path):
    metadata = path.lstat()
    return stat.S_ISDIR(metadata.st_mode) and ordinary(metadata)


def digest(path):
    require(ordinary_file(path), "Expected a regular file in the saved SQL fixture")
    return sha256(path).hex()


def request_app_close(process):
    """Close windows owned by our retained child process only."""
    user = ctypes.WinDLL("user32", use_last_error=True)
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user.EnumWindows.argtypes = (callback_type, wintypes.LPARAM)
    user.EnumWindows.restype = wintypes.BOOL
    user.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
    user.GetWindowThreadProcessId.restype = wintypes.DWORD
    user.IsWindowVisible.argtypes = (wintypes.HWND,)
    user.IsWindowVisible.restype = wintypes.BOOL
    user.PostMessageW.argtypes = (wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)
    user.PostMessageW.restype = wintypes.BOOL
    posted = False

    @callback_type
    def close_owned_window(window, _unused):
        nonlocal posted
        owner = wintypes.DWORD()
        user.GetWindowThreadProcessId(window, ctypes.byref(owner))
        if owner.value == process.pid and user.IsWindowVisible(window):
            posted |= bool(user.PostMessageW(window, 0x0010, 0, 0))  # WM_CLOSE
        return True

    if not user.EnumWindows(close_owned_window, 0):
        raise ctypes.WinError(ctypes.get_last_error())
    require(posted, "Could not close the window of the tested Codeyard process")


def run_windows_ui(app, work, phase):
    script = Path(__file__).resolve().with_name("test-windows-database-saved-sql-ui.ps1")
    desktop_shell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    env = dict(os.environ, CODEYARD_STATE_DIR=str(work / "state"), CODEYARD_CONFIG_DIR=str(work / "config"),
               CODEYARD_DEV="1", CODEYARD_DO_DELAY_MS="650")
    env.pop("CODEYARD_NO_A11Y", None)
    with (work / f"{phase}.log").open("xb") as log:
        process = subprocess.Popen([str(app), str(work / "workspace"), "--no-extensions", "--do", "Database Manager"],
                                   cwd=work / "workspace", env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        closed = False
        try:
            result = subprocess.run(
                [str(desktop_shell), "-NoProfile", "-NonInteractive", "-MTA", "-ExecutionPolicy", "Bypass",
                 "-File", str(script), "-Phase", phase, "-ProcessId", str(process.pid),
                 "-Source", str(work / SOURCE), "-Other", str(work / OTHER)],
                cwd=work, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=150,
            )
            expected = "Saved SQL predecessor verified." if phase == "prepare" else "Saved SQL candidate verified."
            require(result.returncode == 0 and result.stdout.strip() == expected,
                    f"The installed app did not pass the {phase} desktop check: {result.stdout.strip()} {result.stderr.strip()}")
            require(process.poll() is None, "Codeyard exited before its desktop check completed")
            request_app_close(process)
            require(process.wait(timeout=20) == 0, "Codeyard did not close cleanly after its desktop check")
            closed = True
        finally:
            if not closed and process.poll() is None:
                process.kill()
                process.wait(timeout=15)


def run_macos_ui(app, work, phase):
    source, other = work / SOURCE, work / OTHER
    require(all(";" not in str(path) for path in (source, other)), "Use SQLite fixture paths without semicolons")

    def open_sqlite(path):
        return [f"sqlite:{path}", f"ax-check:{path.name} · SQLite · Read-only"]

    menu = "ax-click:Saved queries…"
    steps = open_sqlite(source)
    if phase == "prepare":
        steps += [
            "ax-click:New SQL tab", "ax-check:SQL statement|", f"type:{SQL}", f"ax-check:SQL statement|{SQL}",
            menu, "ax-click:Save SQL draft…", "ax-check:Name saved query", f"type:{QUERY_NAME}",
            "key:enter", "ax-check:Saved SQL query.", "ax-click:New SQL tab", "ax-check:SQL statement|",
            f"type:{UNSAVED}", f"ax-check:SQL statement|{UNSAVED}",
        ]
    else:
        steps += [
            menu, "ax-click:Open saved query…", f"ax-click:{QUERY_NAME}", f"ax-check:SQL statement|{SQL}",
            "ax-click:Run selection", "ax-check:Row 1, result|47",
        ] + open_sqlite(other) + [menu, "ax-check:No saved queries for this database."]
    steps += ["ax-done"]
    env = dict(os.environ, CODEYARD_STATE_DIR=str(work / "state"), CODEYARD_CONFIG_DIR=str(work / "config"),
               CODEYARD_DEV="1", CODEYARD_DO_DELAY_MS="250")
    result = subprocess.run(
        [str(app), str(work / "workspace"), "--no-extensions", "--do", ";".join(steps)],
        cwd=work / "workspace", env=env, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=150,
    )
    token = "Developer accessibility steps verified."
    require(result.returncode == 0 and result.stdout.splitlines().count(token) == 1,
            f"The installed app did not pass the {phase} Saved SQL check: {result.stderr[-3000:].strip()}")


def run_ui(app, work, phase):
    adapter = run_macos_ui if sys.platform == "darwin" else run_windows_ui
    adapter(app, work, phase)


def read_object(path, *, maximum=1024 * 1024):
    metadata = path.lstat()
    require(stat.S_ISREG(metadata.st_mode) and ordinary(metadata) and 0 < metadata.st_size <= maximum,
            "Invalid saved SQL fixture document")
    result = json.loads(path.read_bytes())
    require(isinstance(result, dict), "Expected a saved SQL fixture JSON object")
    return result


def saved_entry(work):
    library = read_object(work / LIBRARY)
    require(set(library) == {"version", "entries"} and type(library["version"]) is int and library["version"] == 1
            and isinstance(library["entries"], list) and len(library["entries"]) == 1,
            "The fixture must contain exactly one explicitly saved SQL query")
    entry, = library["entries"]
    require(set(entry) == {"scope", "query"} and DIGEST.fullmatch(entry["scope"]), "Invalid saved SQL connection scope")
    query = entry["query"]
    require(set(query) == {"id", "name", "sql", "revision"} and ID.fullmatch(query["id"])
            and query["name"] == QUERY_NAME and query["sql"] == SQL
            and type(query["revision"]) is int and query["revision"] == 1,
            "The library did not retain exactly the explicitly saved draft")
    return query["id"]


def evidence(work):
    return {name: digest(work / file) for name, file in FILES.items()}


def make_database(path, value):
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("CREATE TABLE evidence (value INTEGER NOT NULL)")
        db.execute("INSERT INTO evidence VALUES (?)", (value,))


def prepare(app, work, ui=run_ui):
    work.mkdir(mode=0o700)
    for name in ("config", "state", "workspace"):
        (work / name).mkdir()
    (work / SETTINGS).write_text(json.dumps({
        "modules.database.enabled": True, "update.check": "manual", "security.workspaceTrust.startupPrompt": "never",
        "ui.language": "en", "window.restoreSession": False,
    }), encoding="utf-8")
    make_database(work / SOURCE, 47)
    make_database(work / OTHER, 89)
    previous_hash = digest(app)
    files = {name: digest(work / file) for name, file in FILES.items() if name != "library"}
    ui(app, work, "prepare")
    saved_id = saved_entry(work)
    completed = evidence(work)
    require(digest(app) == previous_hash and all(completed[name] == value for name, value in files.items()),
            "The predecessor changed the installed executable or the SQL fixtures")
    witness = dict(version=1, app=str(app), previous_app_sha256=previous_hash, files=completed, saved_id=saved_id)
    with (work / WITNESS).open("x", encoding="utf-8") as file:
        json.dump(witness, file)
    return dict(version=1, status="prepared")


def verify(app, work, ui=run_ui, *, same_binary=False):
    require(ordinary_directory(work), "Use the original ordinary saved SQL fixture directory")
    witness = read_object(work / WITNESS)
    require(set(witness) == {"version", "app", "previous_app_sha256", "files", "saved_id"}
            and type(witness["version"]) is int and witness["version"] == 1
            and Path(witness["app"]) == app and DIGEST.fullmatch(witness["previous_app_sha256"]),
            "The upgrade must use the same installed executable path as the predecessor")
    require(evidence(work) == witness["files"] and saved_entry(work) == witness["saved_id"],
            "The saved SQL library or its fixtures changed between launches")
    candidate = digest(app)
    if same_binary:
        require(candidate == witness["previous_app_sha256"], "The executable changed between Saved SQL smoke launches")
    else:
        require(candidate != witness["previous_app_sha256"], "Expected a different candidate executable after Setup")
    ui(app, work, "verify")
    require(evidence(work) == witness["files"] and saved_entry(work) == witness["saved_id"] and digest(app) == candidate,
            "Opening and running saved SQL changed the library, installed executable, or source fixtures")
    identity = dict(app_sha256=candidate) if same_binary else dict(previous_app_sha256=witness["previous_app_sha256"], candidate_app_sha256=candidate)
    return dict(version=1, **identity, library_preserved=True, query_reopened=True, query_executed=True,
                other_database_isolated=True, unsaved_draft_excluded=True)


def smoke(app, work, ui=run_ui):
    original = digest(app)
    prepare(app, work, ui)
    result = verify(app, work, ui, same_binary=True)
    require(result["app_sha256"] == original, "The executable changed during the Saved SQL smoke test")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("prepare", "verify", "smoke"))
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--fixture", type=Path, required=True)
    args = parser.parse_args()
    try:
        macos = sys.platform == "darwin"
        require(macos or (os.name == "nt" and os.environ.get("GITHUB_ACTIONS") == "true"),
                "Run the Saved SQL desktop fixture on macOS or a disposable Windows GitHub Actions runner")
        require(args.fixture.is_absolute() and ordinary_directory(args.fixture.parent),
                "Use an absolute saved SQL fixture path in an ordinary private directory")
        app = args.app
        filename = "codeyard" if macos else "codeyard.exe"
        require(app.is_absolute() and app.name.casefold() == filename and ordinary_file(app),
                "Use the absolute installed Codeyard executable path")
        phase = {"prepare": prepare, "verify": verify, "smoke": smoke}[args.phase]
        result = phase(app, args.fixture)
        print(json.dumps(result))
    except (OSError, RuntimeError, TypeError, KeyError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Saved SQL upgrade verification failed: {error}\n")


if __name__ == "__main__":
    main()
