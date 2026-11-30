#!/usr/bin/env python3
"""Bind a same-source SQLite restore test to the installed candidate's bytes."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile


TEST = "workbench::database_glue::tests::native_database_backs_up_and_restores_sqlite_into_a_new_file"
SAMPLE = "RECOVERY_SAMPLE "
TIMEOUT_SECONDS = 120
SAMPLE_FIELDS = {
    "engine", "server_version", "archive_bytes", "verified_backup_age_ms", "restore_complete_ms", "restore_verified_ms",
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def unique_object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "The SQLite recovery sample repeats a JSON field.")
    return result


def recovery_sample(stdout):
    lines = stdout.splitlines()
    summary = [line for line in lines if line.startswith("test result: ")]
    require(lines.count("running 1 test") == 1 and len(summary) == 1 and re.fullmatch(
        r"test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; [0-9]+ filtered out; finished in [0-9]+\.[0-9]+s",
        summary[0],
    ), "The exact SQLite recovery test did not report one success.")
    samples = [line for line in lines if SAMPLE in line]
    prefix = f"test {TEST} ... {SAMPLE}"
    require(stdout.count(SAMPLE) == 1 and len(samples) == 1 and samples[0].startswith(prefix),
            "Expected one recovery sample from the exact SQLite test.")
    sample = json.loads(samples[0][len(prefix):], object_pairs_hook=unique_object)
    require(type(sample) is dict and sample.keys() == SAMPLE_FIELDS and sample["engine"] == "sqlite"
            and type(sample["server_version"]) is str and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", sample["server_version"]),
            "Invalid SQLite recovery sample fields.")
    archive_bytes = sample["archive_bytes"]
    age, complete, verified = (sample[key] for key in (
        "verified_backup_age_ms", "restore_complete_ms", "restore_verified_ms",
    ))
    require(type(archive_bytes) is int and 0 < archive_bytes <= (1 << 64) - 1,
            "The SQLite recovery sample has an invalid archive size.")
    require(all(type(value) is int for value in (age, complete, verified))
            and 0 <= age <= TIMEOUT_SECONDS * 1000 and 0 <= complete <= verified <= TIMEOUT_SECONDS * 1000,
            "The SQLite recovery sample has invalid timing measurements.")
    return sample


def run_test(executable):
    with tempfile.TemporaryDirectory(prefix="codeyard-sqlite-restore-") as directory:
        root = Path(directory).resolve(strict=True)
        state, config = root / "test state", root / "test config"
        state.mkdir(mode=0o700)
        config.mkdir(mode=0o700)
        env = dict(os.environ, CODEYARD_STATE_DIR=str(state), CODEYARD_CONFIG_DIR=str(config),
                   CODEYARD_QA_TMP=str(root), CODEYARD_REQUIRE_TOOLS="1",
                   TMPDIR=str(root), TEMP=str(root), TMP=str(root))
        result = subprocess.run(
            [executable, "--exact", TEST, "--nocapture", "--test-threads=1", "--format=pretty", "--color=never"],
            cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=TIMEOUT_SECONDS,
        )
        require(result.returncode == 0, f"The SQLite recovery test failed (exit {result.returncode}).")
        return recovery_sample(result.stdout.decode("utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True, help="Installed candidate executable to hash")
    parser.add_argument("--app-tests", type=Path, required=True, help="Same-source app test executable to run")
    parser.add_argument("--output", type=Path, help="A new report file. Defaults to standard output.")
    args = parser.parse_args()
    try:
        revision = os.environ.get("GITHUB_SHA", "")
        require(re.fullmatch(r"[0-9a-f]{40}", revision), "Set GITHUB_SHA to the full lowercase source revision.")
        app = args.app.resolve(strict=True)
        tests = args.app_tests.resolve(strict=True)
        require(app.is_file() and tests.is_file() and not app.samefile(tests),
                "Provide distinct installed app and test executables.")
        if args.output is not None:
            require(not args.output.exists() and not args.output.is_symlink(), "Use a new SQLite recovery report path.")
        app_sha256, test_sha256 = sha256(app), sha256(tests)
        require(app_sha256 != test_sha256, "The installed app and test executable must have distinct bytes.")
        sample = run_test(tests)
        require(sha256(app) == app_sha256 and sha256(tests) == test_sha256, "An executable changed during the SQLite recovery test.")
        report = dict(version=1, source_revision=revision, app_sha256=app_sha256, test_executable_sha256=test_sha256, **sample)
        contents = json.dumps(report, separators=(",", ":")) + "\n"
        if args.output is None:
            print(contents, end="")
        else:
            with args.output.open("x", encoding="utf-8", newline="\n") as output:
                output.write(contents)
                output.flush()
                os.fsync(output.fileno())
    except subprocess.TimeoutExpired:
        parser.exit(1, "The SQLite recovery test timed out.\n")
    except RuntimeError as error:
        parser.exit(1, f"{error}\n")
    except (OSError, ValueError):
        parser.exit(1, "Could not produce the SQLite recovery report.\n")


if __name__ == "__main__":
    main()
