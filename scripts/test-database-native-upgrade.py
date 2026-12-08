#!/usr/bin/env python3
"""Check real recovery-state continuity on both sides of a package upgrade."""

import argparse
import json
import os
from pathlib import Path
import re
import runpy
import sqlite3
import subprocess
import time


BACKGROUND = runpy.run_path(str(Path(__file__).with_name("verify-database-background.py")))
require = BACKGROUND["require"]
sha256 = BACKGROUND["sha256"]
run_app = BACKGROUND["run_app"]
run_backup = BACKGROUND["run_backup"]
verified_backup = BACKGROUND["verified_backup"]
catalog_path = BACKGROUND["catalog_path"]
ACTIVE = "0" * 31 + "1"
PAUSED = "0" * 31 + "2"
ROWS = [(1, "çağrı", b"\x00\xff"), (2, "東京", b"")]
NEW_ROW = (3, "after upgrade", b"\x00\x07")
DIGEST = re.compile(r"[0-9a-f]{64}")
WITNESS = Path("predecessor.json")
RECOVERY = Path("state/database-recovery/recovery.json")
SOURCE = Path("source # upgrade.sqlite")
FILES = {
    "recovery": RECOVERY,
    "settings": Path("config/settings.jsonc"),
    "active_profile": Path("config/active-profile"),
    "profile_settings": Path("config/profiles/Recovery/settings.jsonc"),
}


def identity(app, work):
    name = "codeyard-database-driver" + (".exe" if os.name == "nt" else "")
    driver = app.with_name(name)
    require(app.is_file() and driver.is_file(), "The native package must have its adjacent companion")
    result = dict(app_sha256=sha256(app).hex(), driver_sha256=sha256(driver).hex())
    run_app(app, work / "state", work / "config", work, ("--check-database-driver",))
    require(sha256(app).hex() == result["app_sha256"] and sha256(driver).hex() == result["driver_sha256"],
            "The native package changed during its compatibility check")
    return result


def catalog(work):
    return json.loads((work / RECOVERY).read_text(encoding="utf-8"))


def file_evidence(work):
    return {label: sha256(work / file).hex() for label, file in FILES.items()}


def backup(work, snapshot, rows):
    require(re.fullmatch(r"[0-9a-f]{32}", snapshot["runs"][0]["id"]), "Invalid fixture backup run ID")
    return verified_backup(snapshot, ACTIVE, work / "verified backups", rows)


def prepare(app, work):
    work.mkdir(mode=0o700)
    previous = identity(app, work)
    require(not (work / "config").exists() and not (work / "state").exists(),
            "The predecessor diagnostics created state")
    (work / RECOVERY).parent.mkdir(parents=True, mode=0o700)
    (work / FILES["profile_settings"]).parent.mkdir(parents=True, mode=0o700)
    folder = work / "verified backups"
    folder.mkdir(mode=0o700)
    (work / FILES["settings"]).write_text('{"modules.database.enabled":false}', encoding="utf-8")
    (work / FILES["active_profile"]).write_text("Recovery\n", encoding="utf-8")
    (work / FILES["profile_settings"]).write_text('{"modules.database.enabled":true}', encoding="utf-8")
    settings_before = {label: sha256(work / FILES[label]).hex() for label in FILES if label != "recovery"}

    connection = sqlite3.connect(work / SOURCE)
    try:
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("CREATE TABLE evidence(id INTEGER PRIMARY KEY,note TEXT NOT NULL,payload BLOB NOT NULL)")
        connection.executemany("INSERT INTO evidence VALUES (?,?,?)", ROWS)
        connection.commit()
        due = int(time.time()) - 60
        spec = dict(source={"sqlite": catalog_path(work / SOURCE)}, folder=catalog_path(folder), cadence="daily")
        job = dict(id=ACTIVE, spec=dict(spec, enabled=True), next_due=due, revision=1)
        paused = dict(id=PAUSED, spec=dict(spec, enabled=False), next_due=due, revision=1)
        (work / RECOVERY).write_text(json.dumps(dict(version=1, jobs=[job, paused], runs=[])), encoding="utf-8")
        (work / RECOVERY).chmod(0o600)
        run_backup(app, work / "state", work / "config", work)
        snapshot = catalog(work)
        completed = snapshot["jobs"][0]
        require(len(snapshot["runs"]) == 1 and snapshot["jobs"][1:] == [paused]
                and completed == {**job, "revision": 2, "next_due": completed["next_due"]}
                and completed["next_due"] > int(time.time()), "The predecessor did not advance exactly one scheduled job")
        artifact = backup(work, snapshot, ROWS)
        require(set(folder.iterdir()) == {artifact}, "The predecessor did not publish exactly one backup")
        connection.execute("INSERT INTO evidence VALUES (?,?,?)", NEW_ROW)
        connection.commit()
    finally:
        connection.close()
    evidence = file_evidence(work)
    require(all(evidence[label] == digest for label, digest in settings_before.items()), "The predecessor changed its settings")
    witness = dict(version=1, previous=previous, files=evidence, backup_sha256=sha256(artifact).hex())
    with (work / WITNESS).open("x", encoding="utf-8") as stream:
        json.dump(witness, stream)
    return {"version": 1, "status": "prepared"}


def verify(app, work):
    witness = json.loads((work / WITNESS).read_text(encoding="utf-8"))
    previous = witness["previous"]
    require(witness["version"] == 1 and set(previous) == {"app_sha256", "driver_sha256"}
            and all(DIGEST.fullmatch(value) for value in previous.values()), "Invalid native predecessor witness")
    require(file_evidence(work) == witness["files"], "The upgrade changed the previous recovery catalog or settings profile")
    snapshot = catalog(work)
    artifact = backup(work, snapshot, ROWS)
    folder = artifact.parent
    require(sha256(artifact).hex() == witness["backup_sha256"] and set(folder.iterdir()) == {artifact},
            "The upgrade changed the previous backup artifact")
    candidate = identity(app, work)
    require(candidate["app_sha256"] != previous["app_sha256"], "Expected a distinct native candidate build")

    state, config = work / "state", work / "config"
    run_backup(app, state, config, work)
    require(catalog(work) == snapshot and set(folder.iterdir()) == {artifact},
            "The upgraded app ran a backup that was not due")
    due = int(time.time()) - 60
    active, *other_jobs = snapshot["jobs"]
    scheduled = {**snapshot, "jobs": [{**active, "next_due": due}, *other_jobs]}
    (work / RECOVERY).write_text(json.dumps(scheduled), encoding="utf-8")
    run_backup(app, state, config, work)
    updated = catalog(work)
    completed = updated["jobs"][0]
    require(completed == {**active, "revision": active["revision"] + 1, "next_due": completed["next_due"]}
            and completed["next_due"] > int(time.time()) and updated["jobs"][1:] == other_jobs
            and updated["runs"][1:] == snapshot["runs"], "The upgraded job changed the previous schedule or history")
    newer = backup(work, updated, ROWS + [NEW_ROW])
    require(newer != artifact and set(folder.iterdir()) == {artifact, newer},
            "The upgraded job did not publish one distinct backup")
    run_backup(app, state, config, work)
    require(catalog(work) == updated and set(folder.iterdir()) == {artifact, newer},
            "The upgraded job executed twice")
    require(sha256(artifact).hex() == witness["backup_sha256"], "The upgraded job overwrote the previous backup")
    evidence = file_evidence(work)
    require(all(evidence[label] == witness["files"][label] for label in FILES if label != "recovery"),
            "The upgraded job changed the active settings profile")
    return dict(version=1, previous_app_sha256=previous["app_sha256"], previous_driver_sha256=previous["driver_sha256"],
                candidate_app_sha256=candidate["app_sha256"], candidate_driver_sha256=candidate["driver_sha256"],
                prior_history_preserved=True, prior_backup_preserved=True, schedule_resumed_once=True, active_profile_unchanged=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("prepare", "verify"))
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--fixture", type=Path, required=True)
    args = parser.parse_args()
    try:
        work = args.fixture.resolve(strict=args.phase == "verify")
        require(args.fixture.is_absolute() and not args.fixture.is_symlink() and work.parent.is_dir(),
                "Use an ordinary, absolute fixture path")
        app = args.app.resolve(strict=True)
        result = prepare(app, work) if args.phase == "prepare" else verify(app, work)
        print(json.dumps(result))
    except RuntimeError as error:
        parser.exit(1, f"{error}\n")
    except (OSError, TypeError, KeyError, ValueError, subprocess.SubprocessError):
        parser.exit(1, "Native database upgrade verification failed.\n")


if __name__ == "__main__":
    main()
