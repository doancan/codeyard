#!/usr/bin/env python3
"""Verify the archived driver and run it from an isolated workspace."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
import shutil
import sqlite3
import struct
import subprocess
import tarfile
import tempfile
import threading
import time


MACOS_DEPLOYMENT_TARGET = 13 << 16  # Mach-O packed major.minor.patch
NATIVE_PROTOCOL = 32
NATIVE_BANNER = f"codeyard-database-driver native-protocol={NATIVE_PROTOCOL}\n".encode()
NATIVE_SMOKE_TIMEOUT = 20
NATIVE_SMOKE_REPLY_LIMIT = 64 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(stream):
    sha = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1 << 20), b""):
        sha.update(chunk)
    return sha.hexdigest()


def verify_binary(data, target):
    arm = target.startswith("aarch64-")
    if target.endswith("-apple-darwin"):
        cpu, _, kind = struct.unpack_from("<III", data, 4)
        require(data[:4] == b"\xcf\xfa\xed\xfe" and kind == 2, "Expected a Mach-O executable")
        require(cpu == (0x0100000C if arm else 0x01000007), "Mach-O architecture does not match TARGET")
        count, size = struct.unpack_from("<II", data, 16)
        offset, end = 32, 32 + size
        require(end <= len(data) and count <= size // 8, "Invalid Mach-O load commands")
        macos_versions = []
        for _ in range(count):
            require(offset + 8 <= end, "Truncated Mach-O load command")
            command, length = struct.unpack_from("<II", data, offset)
            require(8 <= length <= end - offset, "Invalid Mach-O load command size")
            if command == 0x32:  # LC_BUILD_VERSION
                require(length >= 24, "Truncated Mach-O build version")
                platform, minimum = struct.unpack_from("<II", data, offset + 8)
                if platform == 1:  # PLATFORM_MACOS
                    macos_versions.append(minimum)
            elif command == 0x24:  # LC_VERSION_MIN_MACOSX
                require(length >= 16, "Truncated Mach-O minimum version")
                macos_versions.append(struct.unpack_from("<I", data, offset + 8)[0])
            offset += length
        require(offset == end and macos_versions == [MACOS_DEPLOYMENT_TARGET], "Expected a macOS 13.0 deployment target")
    elif target.endswith("-linux-musl"):
        require(data[:6] == b"\x7fELF\x02\x01", "Expected a 64-bit little-endian ELF executable")
        kind, machine = struct.unpack_from("<HH", data, 16)
        require(kind in (2, 3) and machine == (183 if arm else 62), "ELF architecture does not match TARGET")
        start = struct.unpack_from("<Q", data, 32)[0]
        size, count = struct.unpack_from("<HH", data, 54)
        require(start >= 64 and size == 56 and count > 0 and start + size * count <= len(data), "Invalid ELF program table")
        for header in range(start, start + size * count, size):
            segment, _, offset, _, _, length = struct.unpack_from("<IIQQQQ", data, header)
            require(segment != 3, "ELF driver requires a dynamic loader")
            if segment == 2:
                require(offset + length <= len(data) and length % 16 == 0, "Invalid ELF dynamic section")
                for tag in range(offset, offset + length, 16):
                    entry = struct.unpack_from("<q", data, tag)[0]
                    if entry == 0:
                        break
                    require(entry != 1, "ELF driver depends on a shared library")
    elif target == "x86_64-pc-windows-msvc":
        require(data[:2] == b"MZ", "Expected a Windows PE executable")
        pe = struct.unpack_from("<I", data, 60)[0]
        require(data[pe:pe + 4] == b"PE\x00\x00", "Missing PE signature")
        machine = struct.unpack_from("<H", data, pe + 4)[0]
        flags, optional = struct.unpack_from("<HH", data, pe + 22)
        require(machine == 0x8664 and optional == 0x20B, "Expected a 64-bit Windows x86-64 executable")
        require(flags & 2 and not flags & 0x2000, "PE driver is not an executable program")
    else:
        raise ValueError(f"Unknown driver target {target}")


def verify_archive(archive, target, driver):
    name = "bin/database-driver" + (".exe" if "-windows-" in target else "")
    with tarfile.open(archive, "r:gz") as package:
        files = {}
        for entry in package:
            require(entry.isfile() and entry.name not in files, f"Unexpected archive entry {entry.name}")
            require(not entry.name.endswith(".cyx.sha256"), "Package includes a previous release checksum")
            files[entry.name] = entry
        require(
            {"TARGET", "CONTENTS.sha256", "codeyard-extension.toml", "extension.wasm", name} <= files.keys(),
            "Package is missing a required file",
        )
        require(package.extractfile("TARGET").read() == (target + "\n").encode(), "Package TARGET mismatch")
        require(files[name].mode & 0o111, "Packaged driver must be executable")
        hashes = {}
        for entry in sorted(files):
            if entry != "CONTENTS.sha256":
                with package.extractfile(entry) as contents:
                    hashes[entry] = digest(contents)
        expected = "".join(f"{sha}  {entry}\n" for entry, sha in hashes.items())
        require(package.extractfile("CONTENTS.sha256").read() == expected.encode(), "Package content hashes do not match")
        with driver.open("rb") as compiled:
            require(hashes[name] == digest(compiled), "Package contains a different driver from the build")
        binary = package.extractfile(name).read()
        verify_binary(binary, target)
        return binary


def smoke_driver(driver_name, binary):
    with tempfile.TemporaryDirectory(prefix="codeyard-db-smoke-") as scratch:
        work = Path(scratch, "workspace # path").resolve()
        work.mkdir()
        executable = work / driver_name
        executable.write_bytes(binary)
        executable.chmod(0o700)
        smoke_installed_driver(executable, work)


def smoke_native_query(executable, work, env, source, sql):
    request = json.dumps({"source": source, "operation": "query", "sql": sql}).encode()
    deadline = time.monotonic() + NATIVE_SMOKE_TIMEOUT
    completed = queue.Queue(maxsize=1)
    with subprocess.Popen(
        [str(executable), f"--native-protocol={NATIVE_PROTOCOL}", "query"], cwd=work, env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=0,
    ) as driver:
        # A worker bounds both pipe reads and writes on Windows as well as
        # POSIX. Unbuffered pipes also let cleanup close handles while a worker
        # is blocked on an unresponsive child.
        def exchange():
            try:
                with driver.stdin:
                    banner = driver.stdout.readline(len(NATIVE_BANNER) + 1)
                    require(banner == NATIVE_BANNER, "Packaged companion returned an invalid native protocol banner")
                    require(driver.stdin.write(request) == len(request), "Packaged companion did not receive the native query")
                reply = bytearray()
                while len(reply) <= NATIVE_SMOKE_REPLY_LIMIT:
                    chunk = driver.stdout.read(min(8192, NATIVE_SMOKE_REPLY_LIMIT + 1 - len(reply)))
                    if not chunk:
                        break
                    reply.extend(chunk)
                require(len(reply) <= NATIVE_SMOKE_REPLY_LIMIT, "Packaged companion exceeded the native smoke reply budget")
                completed.put(reply)
            except (OSError, ValueError) as error:
                completed.put(error)

        threading.Thread(target=exchange, daemon=True).start()
        try:
            reply = completed.get(timeout=max(0, deadline - time.monotonic()))
            if isinstance(reply, Exception):
                raise reply
            require(driver.wait(timeout=max(0, deadline - time.monotonic())) == 0, "Packaged companion native query failed")
        except (queue.Empty, subprocess.TimeoutExpired) as error:
            raise ValueError("Packaged companion native query timed out") from error
        finally:
            if driver.poll() is None:
                driver.kill()

    body = json.loads(reply)
    require(isinstance(body, dict) and "error" not in body, "Packaged companion rejected the native query")
    return body.get("grid")


def installed_driver_environment():
    env = os.environ.copy()
    if os.name == "nt":
        # The runner's GCC directory must not hide a missing runtime DLL. `os.environ` ignores the case of a name on Windows, its
        # copy does not (the variable is `SYSTEMROOT` there), so the root is read from `os.environ`.
        root = Path(os.environ["SystemRoot"])
        env["PATH"] = os.pathsep.join(map(str, (root / "System32", root)))
    return env


def smoke_installed_driver(executable, work):
    database = work / "smoke # data.sqlite"
    with sqlite3.connect(database) as connection:
        connection.executescript(
            "CREATE TABLE smoke (id INTEGER PRIMARY KEY, amount INTEGER, CONSTRAINT positive_amount CHECK (amount > 0)); "
            "CREATE INDEX smoke_amount ON smoke(amount); "
            "INSERT INTO smoke(amount) VALUES (42), (19), (75); "
            "CREATE TRIGGER smoke_after_update AFTER UPDATE ON smoke BEGIN SELECT NEW.amount; END;"
        )
    connection.close()
    source = {"engine": "sqlite", "path": str(database)}
    env = installed_driver_environment()

    capabilities = subprocess.run(
        [str(executable), "--capabilities"], cwd=work, stdin=subprocess.DEVNULL, env=env,
        capture_output=True, check=True, text=True, timeout=10,
    )
    require(json.loads(capabilities.stdout) == {"component": "codeyard-database-driver", "native_protocol": NATIVE_PROTOCOL},
            "Packaged companion does not advertise the expected native database protocol")

    def call(operation, **payload):
        request = {"source": source, "operation": operation, **payload}
        run = subprocess.run(
            [str(executable), operation], cwd=work, input=json.dumps(request), env=env,
            capture_output=True, check=True, text=True, timeout=20,
        )
        reply = json.loads(run.stdout)
        require("error" not in reply, f"Packaged driver {operation} failed: {reply.get('error')}")
        return reply

    table = {"schema": "", "name": "smoke", "kind": "table"}
    draft = call(
        "build-select-draft", object=table,
        select_columns=["amount"], filters=[{"column": "amount", "operator": "greater_or_equal", "term": "42"}],
        sorts=[{"column": "amount", "direction": "desc"}],
    )
    statement = draft.get("select_draft", "")
    require(set(draft) == {"select_draft"} and statement.endswith("LIMIT 50;"), "Expected an unexecuted preview draft")
    query = call("query", sql=statement).get("grid", {})
    require(query.get("columns") == ["amount"], "Unexpected columns from the generated preview query")
    require(query.get("rows") == [[{"kind": "text", "text": amount}] for amount in ("75", "42")], "Unexpected rows from the generated preview query")
    require(smoke_native_query(executable, work, env, {**source, "read_only": True}, statement) == query,
            "The native query did not match the successful legacy preview")
    usage = call("storage-usage").get("grid", {}).get("rows", [])
    require(len(usage) == 1 and [cell.get("text") for cell in usage[0][:2]] == ["main", "smoke"], "Expected SQLite storage usage for smoke")
    data, indexes, total = (int(cell["text"]) for cell in usage[0][2:])
    require(data > 0 and indexes > 0 and total == data + indexes, "Unexpected SQLite storage usage measurements")
    constraints = call("constraints", object=table).get("grid", {})
    require(constraints.get("columns") == ["Constraint", "Type", "Definition"], "Unexpected SQLite constraint metadata headers")
    summaries = {row[1]["text"]: (row[0]["text"], row[2]["text"]) for row in constraints.get("rows", [])}
    require(set(summaries) == {"Primary key", "Check"}, "Expected SQLite primary key and check constraint metadata")
    require(summaries["Check"] == ("positive_amount", "CHECK (amount > 0)"), "Unexpected SQLite check definition")
    triggers = call("triggers", object=table).get("grid", {})
    require(triggers.get("columns") == ["Trigger", "Timing", "Events", "Status"], "Unexpected SQLite trigger metadata headers")
    names = [[cell.get("text", "") for cell in row[:3]] for row in triggers.get("rows", [])]
    require(names == [["smoke_after_update", "AFTER", "UPDATE"]], "Expected SQLite trigger metadata for smoke")
    trigger = call("trigger-definition", object=table, trigger_name="smoke_after_update")
    require(trigger.get("definition") == "CREATE TRIGGER smoke_after_update AFTER UPDATE ON smoke BEGIN SELECT NEW.amount; END", "Unexpected SQLite trigger SQL")


def smoke_write_policy_checker(executable, work, expect_unmanaged):
    """Exercise the production parser without reading or writing machine policy."""
    env = installed_driver_environment()
    env["CODEYARD_DATABASE_POLICY"] = "deliberately-relative-policy.json"
    path = [str(executable), "--check-database-write-policy"]
    endpoint = {
        "engine": "postgres", "host": "inventory.example", "database": "pilot_review_database",
        "port": 5432, "ssh_bastion": "pilot-bastion", "environment": "staging",
    }
    managed = {"version": 2, "allowed_write_environments": ["staging"], "endpoints": [endpoint]}
    duplicate = {**managed, "endpoints": [endpoint, {**endpoint, "host": "INVENTORY.EXAMPLE"}]}
    for document, valid in (
        (b'{"version":1,"allowed_write_environments":[]}', True),
        (json.dumps(managed).encode(), True),
        (json.dumps(duplicate).encode(), False),
        (b'{"version":1,"allowed_write_environments":["production"]}', False),
        (b'{"version":1,"allowed_write_environments":[{"staging":null}]}', False),
        (json.dumps({**managed, "endpoints": [{**endpoint, "engine": {"postgres": None}}]}).encode(), False),
        (b'{"version":2,"allowed_write_environments":[],"endpoints":null}', False),
        (b'[2,["staging"],[]]', False),
        (json.dumps({**managed, "endpoints": [list(endpoint.values())]}).encode(), False),
        (b'{"version":1,"version":1,"allowed_write_environments":[]}', False),
        (b" " * (16 * 1024 + 1), False),
    ):
        result = subprocess.run(
            [*path, "--validate-stdin"], cwd=work, env=env, input=document, capture_output=True, timeout=10,
        )
        expected = {"version": 1, "status": "policy_valid" if valid else "policy_invalid"}
        require(result.returncode == (0 if valid else 1) and json.loads(result.stdout) == expected,
                f"{executable.name} returned an unexpected offline database policy status")
        require(not result.stderr, f"{executable.name} wrote diagnostics during database policy validation")
    result = subprocess.run(path, cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
    require(result.returncode == 1 and json.loads(result.stdout) == {"version": 1, "status": "policy_invalid"} and not result.stderr,
            f"{executable.name} accepted a relative supplemental policy path")
    result = subprocess.run([*path, "--unexpected"], cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
    require(result.returncode == 2 and not result.stdout, f"{executable.name} accepted unknown database policy check options")
    if expect_unmanaged:
        del env["CODEYARD_DATABASE_POLICY"]
        result = subprocess.run(path, cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
        require(result.returncode == 0 and not result.stderr and json.loads(result.stdout) == {"version": 1, "status": "not_configured"},
                f"{executable.name} could not read the clean runner's machine policy path")
        supplemental = work / "package-supplemental-policy.json"
        supplemental.write_text('{"version":1,"allowed_write_environments":[]}', encoding="utf-8")
        env["CODEYARD_DATABASE_POLICY"] = str(supplemental)
        result = subprocess.run(path, cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
        require(result.returncode == 0 and not result.stderr and json.loads(result.stdout) == {"version": 1, "status": "managed"},
                f"{executable.name} could not read a valid supplemental policy on the clean runner")


def smoke_recovery_tools_checker(executable, work, required_tools):
    env = installed_driver_environment()
    args = [str(executable), "--check-database-recovery-tools"]
    result = subprocess.run(args, cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=12)
    require(result.returncode == 0 and not result.stderr, "Database recovery tools check failed")
    report = json.loads(result.stdout)
    engines = {"postgres", "mysql", "mariadb"}
    require(isinstance(report, dict) and report.keys() == engines | {"version"} and type(report["version"]) is int
            and report["version"] == 1 and all(type(report[engine]) is bool for engine in engines),
            "Unexpected database recovery tools report")
    for engine in required_tools:
        require(report[engine], f"The driver could not launch the runner's installed {engine} recovery tools")
    result = subprocess.run([*args, "--unexpected"], cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=12)
    require(result.returncode == 2 and not result.stdout and not result.stderr, "Database recovery tools check accepted an unknown option")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inspect-only", action="store_true", help="Verify archive, checksums and binary format without executing the driver")
    parser.add_argument("--installed", type=Path, help="Inspect and execute the companion at its installed path")
    parser.add_argument("--app", type=Path, help="Also verify the installed application's database policy checker")
    parser.add_argument("--expect-unmanaged-policy", action="store_true", help="Verify that a clean runner has no machine policy and accepts supplemental policy")
    parser.add_argument("--expect-recovery-tools", action="append", default=[], choices=("postgres", "mysql", "mariadb"),
                        help="Require the selected engine's installed recovery tools on this runner")
    parser.add_argument("target")
    parser.add_argument("archive", type=Path, nargs="?")
    parser.add_argument("driver", type=Path, nargs="?")
    parser.add_argument("output", type=Path, nargs="?")
    args = parser.parse_args()
    target, archive, driver, output = args.target, args.archive, args.driver, args.output
    if args.installed is not None:
        if args.inspect_only or any(path is not None for path in (archive, driver, output)):
            parser.error("--installed accepts only a target and an installed path")
        executable = args.installed.absolute()
        require(executable.is_file() and not executable.is_symlink(), "Expected a regular installed companion executable")
        verify_binary(executable.read_bytes(), target)
        with tempfile.TemporaryDirectory(prefix="codeyard-installed-db-") as scratch:
            work = Path(scratch).resolve()
            smoke_installed_driver(executable, work)
            smoke_write_policy_checker(executable, work, args.expect_unmanaged_policy)
            smoke_recovery_tools_checker(executable, work, args.expect_recovery_tools)
            if args.app is not None:
                app = args.app.absolute()
                require(app.is_file() and not app.is_symlink(), "Expected a regular installed application executable")
                smoke_write_policy_checker(app, work, args.expect_unmanaged_policy)
        print(f"Verified installed {executable.name} ({target})")
        return
    if args.app is not None or args.expect_unmanaged_policy or args.expect_recovery_tools:
        parser.error("Application, policy and recovery tools checks require --installed")
    if any(path is None for path in (archive, driver, output)):
        parser.error("archive, driver and output are required without --installed")
    require(archive.name.endswith(f"-{target}.cyx"), "Package filename does not match TARGET")
    binary = verify_archive(archive, target, driver)
    if not args.inspect_only:
        smoke_driver(driver.name, binary)
    finished = output / archive.name
    shutil.copyfile(archive, finished)
    with archive.open("rb") as stream:
        wanted = digest(stream)
    with finished.open("rb") as stream:
        require(digest(stream) == wanted, "Copied archive differs from verified archive")
    checksum = finished.with_suffix(".cyx.sha256")
    checksum.write_bytes(f"{wanted}  {finished.name}\n".encode())
    if args.inspect_only:
        print(f"Inspected {finished.name} with SHA-256 {wanted} (driver runtime not tested)")
    else:
        print(f"Verified {finished.name} with SHA-256 {wanted}")


if __name__ == "__main__":
    main()
