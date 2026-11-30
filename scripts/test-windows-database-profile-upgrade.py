#!/usr/bin/env python3
"""Check a saved PostgreSQL connection and real Windows vault entry across Setup."""

import argparse
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
import hmac
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import shutil
import stat
import subprocess
import tempfile
import time


SCRIPTS = Path(__file__).resolve().parent
POSTGRES = runpy.run_path(str(SCRIPTS / "test-packaged-postgres-recovery.py"))
BACKGROUND = runpy.run_path(str(SCRIPTS / "verify-database-background.py"))
require = BACKGROUND["require"]
sha256 = POSTGRES["file_sha256"]
ACCOUNT = "upgrade_reader"
DATABASE = "upgrade_saved_profile"
SEED_SELECTOR = "workbench::database_glue::postgres::saved::credential_recovery_tests::saved_profile_upgrade_fixture_seed"
ID = re.compile("[0-9a-f]{32}")
CREDENTIAL_KEY = re.compile(r"codeyard-native-postgres@[0-9a-f]{16}:[0-9a-f]{32}")
EXPECTED_ROWS = [[1, "çağrı", "00ff"], [2, "東京", "0080"]]
ROWS_SQL = """
SELECT json_agg(json_build_array(id, caption, encode(payload, 'hex')) ORDER BY id)
FROM public.evidence;
"""


@contextmanager
def fixture_credential(key, password):
    """Own a single freshly selected generic credential in this runner session."""
    class Credential(ctypes.Structure):
        _fields_ = [
            ("flags", wintypes.DWORD), ("kind", wintypes.DWORD), ("target", wintypes.LPWSTR),
            ("comment", wintypes.LPWSTR), ("updated", wintypes.FILETIME), ("size", wintypes.DWORD),
            ("blob", ctypes.c_void_p), ("persist", wintypes.DWORD), ("attributes_count", wintypes.DWORD),
            ("attributes", ctypes.c_void_p), ("alias", wintypes.LPWSTR), ("account", wintypes.LPWSTR),
        ]

    require(CREDENTIAL_KEY.fullmatch(key), "Invalid saved-profile fixture credential key")
    target = "zed:url=" + key
    advapi = ctypes.WinDLL("advapi32", use_last_error=True)
    generic, session, not_found = 1, 1, 1168
    read, write, delete, free = advapi.CredReadW, advapi.CredWriteW, advapi.CredDeleteW, advapi.CredFree
    read.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.POINTER(ctypes.POINTER(Credential)))
    write.argtypes = (ctypes.POINTER(Credential), wintypes.DWORD)
    delete.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD)
    read.restype = write.restype = delete.restype = wintypes.BOOL
    free.argtypes, free.restype = (ctypes.c_void_p,), None
    secret = password.encode("ascii")
    blob = ctypes.create_string_buffer(secret)
    record = Credential(kind=generic, target=target, account=ACCOUNT, persist=session,
                        size=len(secret), blob=ctypes.addressof(blob))

    def matches():
        found = ctypes.POINTER(Credential)()
        if not read(target, generic, 0, ctypes.byref(found)):
            error = ctypes.get_last_error()
            if error == not_found:
                return None
            raise ctypes.WinError(error)
        try:
            current = found.contents
            return (current.target == target and current.kind == generic and current.account == ACCOUNT
                    and current.size == len(secret) and current.blob is not None
                    and hmac.compare_digest(ctypes.string_at(current.blob, current.size), secret))
        finally:
            free(found)

    require(matches() is None, "The disposable vault slot is occupied")
    if not write(ctypes.byref(record), 0):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        require(matches() is True, "Could not verify the initial Windows vault record")
        yield matches
    finally:
        require(matches() is True, "The fixture vault record changed before cleanup")
        if not delete(target, generic, 0):
            raise ctypes.WinError(ctypes.get_last_error())
        require(matches() is None, "The fixture vault record remained after deletion")


def regular(metadata):
    return (stat.S_ISREG(metadata.st_mode)
            and not getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def marker(control, name):
    try:
        metadata = (control / name).lstat()
    except FileNotFoundError:
        return False
    require(regular(metadata) and metadata.st_size == 0, "Invalid Setup rendezvous marker")
    return True


def wait_for_setup(control):
    deadline = time.monotonic() + 360
    while time.monotonic() < deadline:
        require(not marker(control, "abort"), "Setup aborted the saved-profile continuity test")
        if marker(control, "installed"):
            return
        time.sleep(0.1)
    raise RuntimeError("Timed out waiting for the signed Setup replacement")


def seed_profile(seed_test, root, port, ca, *, root_variable="CODEYARD_TEST_WINDOWS_PROFILE_UPGRADE_ROOT"):
    (root / "connection.json").write_text(json.dumps(dict(port=port, ca_pem=ca.read_text(encoding="ascii"))),
                                          encoding="utf-8")
    env = dict(os.environ, CODEYARD_STATE_DIR=str(root / "state"), CODEYARD_CONFIG_DIR=str(root / "config"))
    env[root_variable] = str(root)
    result = subprocess.run(
        [str(seed_test), "--exact", SEED_SELECTOR, "--ignored", "--nocapture", "--test-threads=1"],
        cwd=root, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=45,
    )
    require(result.returncode == 0 and re.search(r"(?m)^test result: ok\. 1 passed;", result.stdout),
            f"The saved-profile fixture seed failed: {result.stdout.strip()} {result.stderr.strip()}")
    seed = json.loads((root / "seed.json").read_bytes())
    require(set(seed) == {"version", "credential_key", "job_id"} and type(seed["version"]) is int
            and seed["version"] == 1 and CREDENTIAL_KEY.fullmatch(seed["credential_key"])
            and ID.fullmatch(seed["job_id"]), "Invalid saved-profile fixture seed")
    return seed


def initialize_database(sql, password):
    # Password is a disposable hex value. Use stdin and keep it out of argv and receipts.
    sql("postgres", f"CREATE ROLE {ACCOUNT} LOGIN PASSWORD '{password}';")
    sql("postgres", f"CREATE DATABASE {DATABASE};")
    sql("postgres", f"REVOKE CONNECT ON DATABASE {DATABASE} FROM PUBLIC; GRANT CONNECT ON DATABASE {DATABASE} TO {ACCOUNT};")
    sql(DATABASE, f"""
        CREATE TABLE public.evidence (id integer PRIMARY KEY, caption text NOT NULL, payload bytea NOT NULL);
        INSERT INTO public.evidence VALUES (1, 'çağrı', decode('00ff', 'hex'));
        GRANT USAGE ON SCHEMA public TO {ACCOUNT};
        GRANT SELECT ON public.evidence TO {ACCOUNT};
    """)


def verify_archive(directory, sql, backup, database, rows):
    metadata = backup.lstat()
    require(regular(metadata) and 0 < metadata.st_size <= 8 * 1024 * 1024, "Invalid PostgreSQL fixture backup")
    with backup.open("rb") as file:
        require(file.read(5) == b"PGDMP", "The saved profile did not produce a PostgreSQL dump")
    dump = POSTGRES["run"](
        [POSTGRES["executable"](directory, "pg_restore"), "--no-owner", "--no-privileges", "--file=-", backup],
        "Read PostgreSQL dump with pg_restore", env=POSTGRES["fixture_environment"](directory),
    ).decode("utf-8")
    sql("postgres", f"CREATE DATABASE {database};")
    sql(database, dump)
    require(json.loads(sql(database, ROWS_SQL)) == rows, "The restored backup does not match the witnessed rows")


def run_and_verify_backup(app, root, catalog, before, job_id):
    BACKGROUND["run_backup"](app, root / "state", root / "config", root)
    result = json.loads(catalog.read_bytes())
    job, = result["jobs"]
    run, *history = result["runs"]
    previous, = before["jobs"]
    require(job == {**previous, "revision": previous["revision"] + 1, "next_due": job["next_due"]}
            and job["id"] == job_id and job["next_due"] > int(time.time()) and history == before["runs"]
            and run["job_id"] == job_id and run["source"] == {"server": "postgres"}
            and run["operation"] == "backup" and run["outcome"] == "succeeded" and run["finished_at"] is not None
            and ID.fullmatch(run["id"]), "The installed app did not finish exactly one saved-profile backup")
    backup = root / "verified backups" / f"codeyard-backup-{job_id}-{run['id']}.dump"
    return result, backup


def exercise_upgrade(app, control, root, directory, seed, sql, password, vault=fixture_credential, *, expected_candidate=None):
    profile = root / "state/database-postgres/profiles.json"
    catalog = root / "state/database-recovery/recovery.json"
    profile_hash = sha256(profile)
    previous_hash = sha256(app)
    seed_catalog = json.loads(catalog.read_bytes())
    require(not seed_catalog["runs"], "The saved profile fixture already has a backup run")
    with vault(seed["credential_key"], password) as matches:
        first, first_backup = run_and_verify_backup(app, root, catalog, seed_catalog, seed["job_id"])
        require(sha256(app) == previous_hash, "The predecessor executable changed during the initial backup")
        verify_archive(directory, sql, first_backup, "upgrade_restore_before", EXPECTED_ROWS[:1])
        first_backup_hash = sha256(first_backup)
        require(set(first_backup.parent.iterdir()) == {first_backup}, "Unexpected initial backup artifacts")
        require(sha256(profile) == profile_hash and matches() is True, "The predecessor changed the saved connection")
        require(not marker(control, "installed") and not marker(control, "abort"),
                "Setup cannot replace the predecessor before its backup completes")
        with (control / "ready").open("xb"):
            pass
        wait_for_setup(control)
        candidate_hash = sha256(app)
        require(candidate_hash != previous_hash, "Expected a different installed candidate executable")
        require(expected_candidate is None or candidate_hash == expected_candidate, "The installed candidate was not authorized for the fixture")
        require(sha256(profile) == profile_hash and matches() is True and json.loads(catalog.read_bytes()) == first,
                "Setup changed the saved connection, credential or recovery history")
        sql(DATABASE, "INSERT INTO public.evidence VALUES (2, '東京', decode('0080', 'hex'));")
        due = {**first, "jobs": [{**first["jobs"][0], "next_due": int(time.time()) - 1}]}
        catalog.write_text(json.dumps(due), encoding="utf-8")
        _, second_backup = run_and_verify_backup(app, root, catalog, due, seed["job_id"])
        verify_archive(directory, sql, second_backup, "upgrade_restore_after", EXPECTED_ROWS)
        require(sha256(first_backup) == first_backup_hash and second_backup != first_backup
                and set(first_backup.parent.iterdir()) == {first_backup, second_backup},
                "The candidate overwrote a verified previous backup")
        require(sha256(profile) == profile_hash and sha256(app) == candidate_hash and matches() is True,
                "The candidate changed the installed executable, saved profile or credential")
    return dict(version=1, previous_app_sha256=previous_hash, candidate_app_sha256=candidate_hash,
                profile_preserved=True, same_credential_reused=True, verified_backups=2, credential_removed=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--control", type=Path, required=True)
    parser.add_argument("--postgres-bin", type=Path, required=True)
    parser.add_argument("--seed-test", type=Path, required=True)
    args = parser.parse_args()
    try:
        require(os.name == "nt" and os.environ.get("GITHUB_ACTIONS") == "true",
                "Run the saved-profile upgrade fixture on a disposable Windows GitHub Actions runner")
        control = args.control
        metadata = control.lstat()
        require(control.is_absolute() and stat.S_ISDIR(metadata.st_mode)
                and not metadata.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT
                and not any(control.iterdir()), "The Setup rendezvous must be a fresh private directory")
        app = args.app
        require(app.is_absolute() and app.name.casefold() == "codeyard.exe" and regular(app.lstat()),
                "Expected a stable installed Windows Codeyard executable path")
        directory = args.postgres_bin.resolve(strict=True)
        seed_test = args.seed_test.resolve(strict=True)
        openssl = shutil.which("openssl")
        require(openssl is not None, "The saved-profile upgrade fixture requires OpenSSL")
        with tempfile.TemporaryDirectory(prefix="codeyard-profile-upgrade-", dir=control) as temp:
            root = Path(temp)
            config = root / "config"
            config.mkdir()
            (config / "settings.jsonc").write_text('{"modules.database.enabled":true}', encoding="utf-8")
            pg = root / "postgres"
            pg.mkdir()
            password = secrets.token_hex(24)
            with POSTGRES["cluster"](directory, openssl, pg) as (port, ca, sql):
                require(not marker(control, "abort"), "Setup aborted the saved-profile continuity test")
                initialize_database(sql, password)
                seed = seed_profile(seed_test, root, port, ca)
                result = exercise_upgrade(app, control, root, directory, seed, sql, password)
        require(not marker(control, "abort"), "Setup aborted the saved-profile continuity test")
        with (control / "receipt.json").open("x", encoding="utf-8") as file:
            json.dump(result, file)
            file.write("\n")
    except (RuntimeError, OSError, TypeError, KeyError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Saved PostgreSQL profile upgrade failed: {error}\n")


if __name__ == "__main__":
    main()
