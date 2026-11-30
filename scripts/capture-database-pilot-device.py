#!/usr/bin/env python3
"""Capture installed Database Manager executable identities for a managed pilot."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import queue
import re
import runpy
import stat
import subprocess
import sys
import tempfile
import threading
import time


SCRIPTS = Path(__file__).resolve().parent
OUTPUT_LIMIT = 1024
DIAGNOSTIC_TIMEOUT = 5


def file_identity(info):
    if not stat.S_ISREG(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError("Expected ordinary installed executable files.")
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def fingerprint(path):
    identity = file_identity(path.lstat())
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0)
    digest = hashlib.sha256()
    with os.fdopen(os.open(path, flags), "rb") as binary:
        if file_identity(os.fstat(binary.fileno())) != identity:
            raise ValueError("An installed executable changed during the capture.")
        for block in iter(lambda: binary.read(1 << 20), b""):
            digest.update(block)
        if file_identity(os.fstat(binary.fileno())) != identity:
            raise ValueError("An installed executable changed during the capture.")
    if file_identity(path.lstat()) != identity:
        raise ValueError("An installed executable changed during the capture.")
    return identity, digest.hexdigest()


def diagnostic_environment(scratch, platform_name):
    home = scratch / "home"
    home.mkdir()
    env = {
        "LC_ALL": "C",
        "HOME": str(home),
        "TMPDIR": str(scratch),
        "TMP": str(scratch),
        "TEMP": str(scratch),
        "CODEYARD_STATE_DIR": str(scratch / "state"),
        "CODEYARD_CONFIG_DIR": str(scratch / "config"),
    }
    if platform_name == "windows-x64":
        root = Path(os.environ["SystemRoot"])
        env.update({
            "SystemRoot": str(root),
            "PATH": os.pathsep.join(map(str, (root / "System32", root))),
            "USERPROFILE": str(home),
            "APPDATA": str(home / "AppData" / "Roaming"),
            "LOCALAPPDATA": str(home / "AppData" / "Local"),
            "HOMEDRIVE": home.drive,
            "HOMEPATH": str(home)[len(home.drive):],
        })
    return env


def diagnostic(path, option, scratch, env):
    deadline = time.monotonic() + DIAGNOSTIC_TIMEOUT
    result = queue.Queue(maxsize=1)
    with subprocess.Popen([str(path), option], cwd=scratch, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0) as process:
        # A raw pipe and daemon reader work on both platforms and bound the reply
        # even if the process fails to exit or emits more bytes than expected.
        def read():
            try:
                output = bytearray()
                while len(output) <= OUTPUT_LIMIT:
                    chunk = process.stdout.read(OUTPUT_LIMIT + 1 - len(output))
                    if not chunk:
                        break
                    output.extend(chunk)
                result.put(output)
            except (OSError, ValueError):
                result.put(None)

        threading.Thread(target=read, daemon=True).start()
        try:
            output = result.get(timeout=max(0, deadline - time.monotonic()))
            if output is None or len(output) > OUTPUT_LIMIT:
                raise ValueError("An installed executable returned an invalid diagnostic.")
            if process.wait(timeout=max(0, deadline - time.monotonic())) != 0:
                raise ValueError("An installed executable diagnostic failed.")
            return output.decode("ascii")
        except (queue.Empty, subprocess.TimeoutExpired):
            raise ValueError("An installed executable diagnostic timed out.") from None
        finally:
            if process.poll() is None:
                process.kill()


def unique_object(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("The installed companion diagnostic contains duplicate fields.")
    return result


def capture(app, driver, device, revision):
    machine = platform.machine().lower()
    if sys.platform == "darwin" and machine == "arm64":
        platform_name, names = "macos-arm64", ("codeyard", "codeyard-database-driver")
    elif sys.platform == "win32" and machine in ("amd64", "x86_64"):
        platform_name, names = "windows-x64", ("Codeyard.exe", "codeyard-database-driver.exe")
    else:
        raise ValueError("Capture requires an installed macOS arm64 or Windows x64 application.")
    directory = app.parent.resolve(strict=True)
    if (app.name, driver.name) != names or directory != driver.parent.resolve(strict=True):
        raise ValueError("Choose the installed app and companion from the same directory.")
    app, driver = directory / app.name, directory / driver.name
    before_app = fingerprint(app)
    before_driver = fingerprint(driver)
    # The application opens startup diagnostics before handling --version.
    with tempfile.TemporaryDirectory(prefix="codeyard-pilot-device-") as temporary:
        scratch = Path(temporary).resolve(strict=True)
        env = diagnostic_environment(scratch, platform_name)
        version_output = diagnostic(app, "--version", scratch, env)
        capabilities_output = diagnostic(driver, "--capabilities", scratch, env)
    version = re.fullmatch(r"codeyard ([0-9A-Za-z.+-]+)\r?\n", version_output)
    parse_version = runpy.run_path(str(SCRIPTS / "verify-database-release-evidence.py"))["release_version"]
    if version is None or parse_version(version[1]) is None:
        raise ValueError("The installed application returned an invalid version.")
    try:
        capabilities = json.loads(capabilities_output, object_pairs_hook=unique_object)
    except (ValueError, RecursionError):
        raise ValueError("The installed companion returned an invalid diagnostic.") from None
    if (not isinstance(capabilities, dict) or capabilities.keys() != {"component", "native_protocol"}
            or capabilities["component"] != "codeyard-database-driver"
            or type(capabilities["native_protocol"]) is not int or capabilities["native_protocol"] <= 0):
        raise ValueError("The installed companion returned an invalid native protocol.")
    if fingerprint(app) != before_app or fingerprint(driver) != before_driver:
        raise ValueError("An installed executable changed during the capture.")
    return dict(version=1, device=device, platform=platform_name, application_version=version[1],
                native_protocol=capabilities["native_protocol"], app_sha256=before_app[1],
                driver_sha256=before_driver[1], source_revision=revision)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--driver", type=Path, required=True)
    parser.add_argument("--device", required=True, help="redacted device alias")
    parser.add_argument("--revision", required=True, help="full release commit SHA")
    args, unknown = parser.parse_known_args()
    if unknown:
        parser.error("unexpected arguments")
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,31}", args.device):
        parser.error("--device must be a lowercase redacted alias of at most 32 characters")
    if not re.fullmatch(r"[0-9a-f]{40}", args.revision):
        parser.error("--revision must be a full lowercase Git commit SHA")
    try:
        receipt = capture(args.app, args.driver, args.device, args.revision)
    except (OSError, KeyError, RuntimeError, ValueError):
        print("Could not capture the installed Database Manager candidate.", file=sys.stderr)
        return 1
    print(json.dumps(receipt, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main())
