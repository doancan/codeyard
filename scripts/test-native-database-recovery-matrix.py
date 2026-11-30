#!/usr/bin/env python3
"""Run the four desktop restore fixtures and record an Apple Silicon package receipt."""

import argparse
from contextlib import contextmanager, suppress
import errno
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ROOT / "scripts"
PREFIX = "RECOVERY_SAMPLE "
SQLITE = "workbench::database_glue::tests::native_database_backs_up_and_restores_sqlite_into_a_new_file"
SERVER_TESTS = "workbench::database_glue::postgres::restore::tests::"
POSTGRES = SERVER_TESTS + "native_workspace_reviews_and_restores_a_trusted_postgres_archive"
MYSQL = SERVER_TESTS + "native_workspace_backs_up_and_restores_mysql_family"


def capture(command, *, env=None):
    return subprocess.check_output(command, cwd=ROOT, env=env, text=True, timeout=20).strip()


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


@contextmanager
def mounted_dmg(path, mount):
    subprocess.run(["hdiutil", "attach", path, "-readonly", "-nobrowse", "-noautoopen", "-mountpoint", mount, "-quiet"],
                   check=True, timeout=60)
    try:
        yield mount / "Codeyard.app"
    finally:
        subprocess.run(["hdiutil", "detach", mount, "-quiet"], check=True, timeout=30)


def fixture(engine, command, temp, args):
    env = dict(os.environ, CODEYARD_REQUIRE_TOOLS="1")
    if args.scratch is not None:
        env["TMPDIR"] = str(args.scratch)
    if engine == "sqlite":
        for key, directory in (("CODEYARD_STATE_DIR", "sqlite-state"), ("CODEYARD_CONFIG_DIR", "sqlite-config")):
            path = temp / directory
            path.mkdir(mode=0o700)
            env[key] = str(path)
        return command, env
    if engine == "postgres":
        env["CODEYARD_TEST_PG_BIN"] = str(args.postgres_bin)
        return ["bash", SCRIPTS / "test-native-postgres-recovery.sh", *command], env
    env["CODEYARD_TEST_MYSQL_BIN"] = str(args.mysql_bin if engine == "mysql" else args.mariadb_bin)
    # Derive the fixture base from its selected vendor instead of inheriting a different vendor's root.
    env.pop("CODEYARD_TEST_MYSQL_BASEDIR", None)
    return ["bash", SCRIPTS / "test-native-mysql-recovery.sh", engine, *command], env


def run_restore(engine, binary, test_name, output, temp, args):
    log_path = output / f"{engine}.log"
    command, env = fixture(engine, [binary, "--exact", test_name, "--nocapture", "--test-threads=1"], temp, args)
    with log_path.open("w", encoding="utf-8") as log:
        with subprocess.Popen(command, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True) as process:
            try:
                status = process.wait(timeout=240)
            except subprocess.TimeoutExpired as error:
                # Let the disposable server runner's shutdown trap run even when a test stalls.
                with suppress(ProcessLookupError):
                    os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    with suppress(ProcessLookupError):
                        os.killpg(process.pid, signal.SIGKILL)
                raise RuntimeError(f"{engine} restore acceptance timed out. See {log_path}") from error
    lines = log_path.read_text(encoding="utf-8", errors="replace").splitlines()
    receipts = [line.split(PREFIX, 1)[1] for line in lines if PREFIX in line]
    if status != 0 or len(receipts) != 1 or not any(line.startswith("test result: ok. 1 passed;") for line in lines):
        raise RuntimeError(f"{engine} restore acceptance failed. See {log_path}")
    sample = json.loads(receipts[0])
    if (sample.get("engine") != engine or not sample.get("server_version") or sample["archive_bytes"] <= 0
            or sample["verified_backup_age_ms"] < 0 or not 0 <= sample["restore_complete_ms"] <= sample["restore_verified_ms"]):
        raise RuntimeError(f"Invalid {engine} recovery sample in {log_path}")
    return sample


def tool_versions(engine, args):
    if engine == "sqlite":
        return ["bundled SQLite online backup"]
    if engine == "postgres":
        tools, names = args.postgres_tools_bin, ("pg_dump", "pg_restore")
    else:
        tools, names = (args.mysql_bin, ("mysqldump", "mysql")) if engine == "mysql" else (args.mariadb_bin, ("mariadb-dump", "mariadb"))
    env = dict(os.environ, LC_ALL="C")
    if vendor_libraries := env.get("CODEYARD_TEST_MYSQL_DYLIB_PATH"):
        env["DYLD_LIBRARY_PATH"] = vendor_libraries
    versions = []
    for name in names:
        tool = tools / name
        version = capture([tool, "--version"], env=env).splitlines()[0]
        versions.append(version.replace(f"{tool} ", f"{name} ", 1))
    return versions


def stage_test_binary(source, destination):
    try:
        os.link(source, destination)
    except OSError as error:
        if error.errno != errno.EXDEV:
            raise
        shutil.copy2(source, destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("dmg", "app-tests", "output", "postgres-bin", "mysql-bin", "mariadb-bin"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--postgres-tools-bin", type=Path, help="Directory of the driver-selected PostgreSQL client tools, if different from --postgres-bin")
    parser.add_argument("--mysql-fixture-driver", type=Path, help="Driver built with disposable vendor tool paths, reported separately from the packaged driver")
    parser.add_argument("--scratch", type=Path, help="Existing directory for disposable fixtures and test binaries")
    args = parser.parse_args()
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("this DMG acceptance runner requires Apple Silicon macOS")
    for name, value in vars(args).items():
        if isinstance(value, Path):
            setattr(args, name, value.resolve())
    if args.scratch is not None and not args.scratch.is_dir():
        parser.error("--scratch must be an existing directory")
    args.postgres_tools_bin = args.postgres_tools_bin or args.postgres_bin
    output = args.output
    output.mkdir(mode=0o700)
    report = {
        "version": 1,
        "platform": {"os": platform.system(), "version": capture(["sw_vers", "-productVersion"]), "arch": platform.machine()},
        "checkout": {"revision": capture(["git", "rev-parse", "HEAD"]), "dirty": bool(capture(["git", "status", "--porcelain"]))},
        "dmg_sha256": sha256(args.dmg),
        "test_binary_sha256": sha256(args.app_tests),
        "results": [],
    }
    with tempfile.TemporaryDirectory(prefix="fixture-", dir=args.scratch or output) as directory, \
            tempfile.TemporaryDirectory(prefix="codeyard-recovery-mount-", dir="/tmp") as mount:
        temp = Path(directory)
        with mounted_dmg(args.dmg, Path(mount)) as bundle:
            subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=30)
            app = bundle / "Contents/MacOS/codeyard"
            packaged = app.with_name("codeyard-database-driver")
            report["application"] = capture([app, "--version"])
            report["application_sha256"] = sha256(app)
            report["package_driver"] = {**json.loads(capture([packaged, "--capabilities"])), "sha256": sha256(packaged)}

            for engine, test in (("sqlite", SQLITE), ("postgres", POSTGRES), ("mysql", MYSQL), ("mariadb", MYSQL)):
                sandbox = temp / engine
                sandbox.mkdir()
                executable = sandbox / "codeyard-tests"
                stage_test_binary(args.app_tests, executable)
                override = args.mysql_fixture_driver if engine in ("mysql", "mariadb") else None
                selected = override or packaged
                driver = sandbox / "codeyard-database-driver"
                shutil.copy2(selected, driver)
                if json.loads(capture([driver, "--capabilities"]))["native_protocol"] != report["package_driver"]["native_protocol"]:
                    raise RuntimeError(f"{engine} companion protocol differs from the package")
                sample = run_restore(engine, executable, test, output, temp, args)
                sample.update(companion="fixture" if override else "packaged", companion_sha256=sha256(driver),
                              client_tools=tool_versions(engine, args), log=f"{engine}.log")
                report["results"].append(sample)
                print(f"{engine}: verified restore in {sample['restore_verified_ms']} ms", flush=True)
    (output / "recovery-matrix.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
