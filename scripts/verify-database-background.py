#!/usr/bin/env python3
"""Exercise the packaged app's one-shot SQLite backup in disposable state."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def catalog_path(path):
    """Match std::fs::canonicalize, including the Windows verbatim prefix."""
    resolved = str(path.resolve(strict=True))
    if os.name != "nt" or resolved.startswith("\\\\?\\"):
        return resolved
    if resolved.startswith("\\\\"):
        return "\\\\?\\UNC\\" + resolved[2:]
    return "\\\\?\\" + resolved


def run_app(app, state, config, work, args, expected=0, *, input_text=None):
    env = os.environ.copy()
    env.update(CODEYARD_STATE_DIR=str(state), CODEYARD_CONFIG_DIR=str(config))
    if os.name == "nt":
        # `os.environ` ignores the case of a name on Windows; its copy does not (the variable is `SYSTEMROOT` there).
        root = Path(os.environ["SystemRoot"])
        # A development DLL on the runner's PATH must not hide a broken package.
        env["PATH"] = os.pathsep.join((str(root / "System32"), str(root)))
    result = subprocess.run(
        [str(app), *args],
        cwd=work,
        env=env,
        capture_output=True,
        input=input_text,
        encoding="utf-8",
        errors="replace",
        timeout=45,
    )
    require(
        result.returncode == expected,
        f"{args[0]} exited {result.returncode}, expected {expected}: {result.stderr.strip()}",
    )
    return result


def run_backup(app, state, config, work, args=(), expected=0):
    run_app(app, state, config, work, ("--run-database-backups", *args), expected)


def verify_enrollment_parser(app, state, config, work):
    args = ("--check-database-audit-enrollment", "--validate-stdin")
    ca = Path(__file__).resolve().parents[1] / "crates/ext-net/testdata/ca.pem"
    public = dict(version=1, url="https://audit.example.test", installation="a" * 32,
                  credential="device-test", ca_pem=ca.read_text(encoding="utf-8"))
    for document, code, status in [
        (public, 0, "configuration_valid"),
        (dict(public, token="must-not-appear"), 1, "configuration_invalid"),
    ]:
        result = run_app(app, state, config, work, args, code, input_text=json.dumps(document))
        require(json.loads(result.stdout) == dict(version=1, status=status) and not result.stderr,
                "Packaged enrollment check returned unexpected output")
    result = run_app(app, state, config, work, (*args, "unexpected"), 2)
    require(not result.stdout and not result.stderr, "Invalid enrollment arguments produced output")


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.digest()


def verified_backup(snapshot, job_id, folder, rows):
    run = snapshot["runs"][0]
    require(
        run["job_id"] == job_id and run["source"] == "sqlite" and run["operation"] == "backup"
        and run["outcome"] == "succeeded" and run["finished_at"] >= run["started_at"],
        "Scheduled SQLite backup did not durably succeed",
    )
    artifact = folder / f"codeyard-backup-{job_id}-{run['id']}.sqlite"
    restored = sqlite3.connect(artifact.as_uri() + "?mode=ro&immutable=1", uri=True)
    try:
        require(restored.execute("PRAGMA quick_check").fetchall() == [("ok",)], "SQLite backup integrity check failed")
        require(restored.execute("SELECT id,note,payload FROM evidence ORDER BY id").fetchall() == rows, "Backup lost SQLite contents")
    finally:
        restored.close()
    return artifact


def verify_success_retention(app, state, config, work, recovery, snapshot, source, active_id, missing_id, artifacts):
    history_limit = 256
    last_success = next(run for run in snapshot["runs"] if run["job_id"] == active_id and run["outcome"] == "succeeded")
    last_other_attempt = next(run for run in snapshot["runs"] if run["job_id"] == missing_id)
    backup_folder = next(iter(artifacts)).parent
    published = {path: sha256(path) for path in artifacts}

    # Seed a full V1 catalog with the real, verified backup at the oldest position.
    fillers = [
        dict(id="f" * 24 + f"{index + 1:08x}", job_id=None, source="sqlite", operation="backup",
             started_at=last_success["finished_at"], finished_at=last_success["finished_at"], outcome="failed")
        for index in reversed(range(history_limit - 2))
    ]
    snapshot["runs"] = [last_other_attempt, *fillers, last_success]
    next(job for job in snapshot["jobs"] if job["id"] == active_id)["next_due"] = int(time.time()) - 60
    recovery.write_text(json.dumps(snapshot), encoding="utf-8")

    held_source = source.with_suffix(".held")
    source.rename(held_source)
    try:
        run_backup(app, state, config, work, expected=1)
    finally:
        held_source.rename(source)

    history = json.loads(recovery.read_text(encoding="utf-8"))["runs"]
    require(len(history) == history_limit, "Recovery run history did not stay bounded")
    require(history[0]["job_id"] == active_id and history[0]["outcome"] == "failed",
            "Expected a newer failed attempt for the same job")
    require(history[1] == last_other_attempt and history[-1] == last_success,
            "History rotation lost the last verified backup or another job's last attempt")
    require(fillers[-1] not in history, "History rotation did not remove the oldest unprotected run")
    require(set(backup_folder.iterdir()) == artifacts and all(sha256(path) == digest for path, digest in published.items()),
            "History rotation or a failed attempt changed published backups")


def without_companion(app, directory):
    """A copy of the packaged app that lacks only its database companion.

    The executable of a signed macOS bundle is bound to the bundle's Info.plist: copied out on its own, its hardened-runtime
    signature no longer holds and macOS kills it before it starts. So a bundle is copied whole and the companion removed
    from the copy; a portable executable is copied alone.
    """
    bundle = next((parent for parent in app.parents if parent.suffix == ".app"), None)
    if sys.platform == "darwin" and bundle is not None:
        copy = directory / bundle.name
        shutil.copytree(bundle, copy, symlinks=True)
        bare_app = copy / app.relative_to(bundle)
        (bare_app.parent / "codeyard-database-driver").unlink(missing_ok=True)
        return bare_app
    return Path(shutil.copy2(app, directory))


def verify(app, parent, previous_app=None):
    with tempfile.TemporaryDirectory(prefix="backup fixture ", dir=parent) as scratch:
        work = Path(scratch).resolve(strict=True)
        state, config, backups = (work / name for name in ("state", "config", "verified backups"))
        run_app(app, state, config, work, ("--check-database-driver",))
        run_app(app, state, config, work, ("--check-database-driver", "unexpected"), expected=2)
        verify_enrollment_parser(app, state, config, work)
        bare_directory = work / "app without companion"
        bare_directory.mkdir()
        bare_app = without_companion(app, bare_directory)
        missing = run_app(bare_app, state, config, work, ("--check-database-driver",), expected=1)
        require("database driver is unavailable" in missing.stderr, "Missing companion lacked an actionable diagnostic")
        require(not state.exists() and not config.exists(), "Package diagnostics created application state")
        catalog = state / "database-recovery"
        catalog.mkdir(parents=True, mode=0o700)
        for directory in (config, backups):
            directory.mkdir(mode=0o700)
        source = work / "source # data.sqlite"
        rows = [(1, "çağrı 🌊", bytes.fromhex("00FF80")), (2, "東京", b"")]

        # Keep a writer open so the backup must include committed WAL data.
        connection = sqlite3.connect(source)
        try:
            connection.execute("PRAGMA journal_mode=WAL")
            connection.execute("CREATE TABLE evidence(id INTEGER PRIMARY KEY, note TEXT NOT NULL, payload BLOB NOT NULL)")
            connection.executemany("INSERT INTO evidence VALUES (?,?,?)", rows)
            connection.commit()

            due = int(time.time()) - 60
            spec = dict(source={"sqlite": catalog_path(source)}, folder=catalog_path(backups), cadence="daily")
            active_id, paused_id = "0" * 31 + "1", "0" * 31 + "2"
            job = dict(id=active_id, spec=dict(spec, enabled=True), next_due=due, revision=1)
            paused = dict(id=paused_id, spec=dict(spec, enabled=False), next_due=due, revision=1)
            recovery = catalog / "recovery.json"
            initial = dict(version=1, jobs=[job, paused], runs=[])
            recovery.write_text(json.dumps(initial), encoding="utf-8")
            recovery.chmod(0o600)

            run_backup(app, state, config, work, args=("--state-dir", "relative"), expected=2)
            settings = config / "settings.jsonc"
            settings.write_text('{"modules.database.enabled":false}', encoding="utf-8")
            run_backup(app, state, config, work)
            require(json.loads(recovery.read_text(encoding="utf-8")) == initial, "Disabled Database Manager changed the recovery catalog")
            require(not list(backups.iterdir()), "Disabled Database Manager published a backup")
            settings.unlink()

            named = config / "profiles" / "Recovery"
            named.mkdir(parents=True)
            (named / "settings.jsonc").write_text('{"modules.database.enabled":false}', encoding="utf-8")
            active_profile = config / "active-profile"
            active_profile.write_text("Recovery\n", encoding="utf-8")
            run_backup(app, state, config, work)
            require(json.loads(recovery.read_text(encoding="utf-8")) == initial, "Disabled active profile changed the recovery catalog")
            require(not list(backups.iterdir()), "Disabled active profile published a backup")
            active_profile.unlink()

            if previous_app is not None:
                named_settings = named / "settings.jsonc"
                named_settings.write_text('{"modules.database.enabled":true}', encoding="utf-8")
                active_profile.write_text("Recovery\n", encoding="utf-8")
                retained_settings = {path: path.read_bytes() for path in (named_settings, active_profile)}

            run_backup(previous_app or app, state, config, work)
            snapshot = json.loads(recovery.read_text(encoding="utf-8"))
            require(len(snapshot["runs"]) == 1, "Expected one completed run and no paused run")
            require(snapshot["jobs"][0]["next_due"] > int(time.time()), "Completed job is still due")
            require(snapshot["jobs"][1] == paused, "The command modified a paused job")

            artifact = verified_backup(snapshot, active_id, backups, rows)
            artifacts = {artifact}
            require(set(backups.iterdir()) == artifacts, "Expected exactly one published backup")

            other_state, other_config = work / "other state", work / "other config"
            run_backup(
                app, other_state, other_config, work,
                args=("--state-dir", str(state), "--config-dir", str(config)),
            )
            require(json.loads(recovery.read_text(encoding="utf-8")) == snapshot, "A no-due invocation changed the run history")
            require(set(backups.iterdir()) == artifacts, "A no-due invocation published another artifact")
            require(not other_state.exists(), "Explicit state directory override was ignored")

            if previous_app is not None:
                old_digest = sha256(artifact)
                old_runs = snapshot["runs"]
                old_job = snapshot["jobs"][0].copy()
                updated_rows = [*rows, (3, "new after upgrade", b"\x00\x07")]
                connection.execute("INSERT INTO evidence(id,note,payload) VALUES (?,?,?)", updated_rows[-1])
                connection.commit()

                # Make the existing schedule due without changing its ID, scope or history.
                snapshot["jobs"][0]["next_due"] = due
                recovery.write_text(json.dumps(snapshot), encoding="utf-8")
                run_backup(app, state, config, work)
                snapshot = json.loads(recovery.read_text(encoding="utf-8"))
                current_job = snapshot["jobs"][0]
                expected_job = {**old_job, "next_due": current_job["next_due"], "revision": old_job["revision"] + 1}
                require(
                    current_job == expected_job and current_job["next_due"] > int(time.time())
                    and snapshot["jobs"][1:] == [paused], "Upgrade changed an existing recovery job",
                )
                require(snapshot["runs"][1:] == old_runs, "Upgrade changed the previous run history")
                new_artifact = verified_backup(snapshot, active_id, backups, updated_rows)
                require(new_artifact != artifact and sha256(artifact) == old_digest, "Upgrade overwrote the previous backup")
                artifacts.add(new_artifact)
                require(set(backups.iterdir()) == artifacts, "Upgrade published an unexpected backup")
                require(all(path.read_bytes() == data for path, data in retained_settings.items()), "Upgrade changed the active settings profile")
                run_backup(app, state, config, work)
                require(json.loads(recovery.read_text(encoding="utf-8")) == snapshot and set(backups.iterdir()) == artifacts,
                        "An already completed upgraded schedule ran twice")

            missing_id = "0" * 31 + "3"
            missing = os.path.join(catalog_path(work), "missing.sqlite")
            missing_job = dict(id=missing_id, spec=dict(spec, enabled=True, source={"sqlite": missing}), next_due=due, revision=1)
            snapshot["jobs"].append(missing_job)
            recovery.write_text(json.dumps(snapshot), encoding="utf-8")
            run_backup(app, state, config, work, expected=1)
            failed_snapshot = json.loads(recovery.read_text(encoding="utf-8"))
            failed = failed_snapshot["runs"]
            require(
                len(failed) == len(snapshot["runs"]) + 1 and failed[0]["job_id"] == missing_id and failed[0]["outcome"] == "failed",
                "A missing source did not leave a failed run",
            )
            require(failed[1:] == snapshot["runs"] and set(backups.iterdir()) == artifacts, "Failed run changed prior backups")
            connection.close()
            verify_success_retention(app, state, config, work, recovery, failed_snapshot, source, active_id, missing_id, artifacts)
        finally:
            connection.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path, help="Installed or portable Codeyard executable")
    parser.add_argument("--scratch", type=Path, help="Directory for a disposable fixture")
    parser.add_argument("--previous-app", type=Path, help="Earlier native Database Manager binary with background backup support")
    args = parser.parse_args()
    app = args.app.resolve(strict=True)
    require(app.is_file(), "Expected the packaged Codeyard executable")
    previous_app = args.previous_app.resolve(strict=True) if args.previous_app is not None else None
    if previous_app is not None:
        require(previous_app.is_file() and sha256(previous_app) != sha256(app), "Expected a distinct earlier Codeyard build")
    verify(app, args.scratch, previous_app)
    print(f"Verified installed driver compatibility and scheduled SQLite backup using {app.name}")
    print("Verified bounded history keeps the last successful backup after a later failed attempt")
    if previous_app is not None:
        print("Verified scheduled job, run history, backup artifacts and active settings across two native builds")


if __name__ == "__main__":
    main()
