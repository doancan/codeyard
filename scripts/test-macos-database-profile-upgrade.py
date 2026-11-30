#!/usr/bin/env python3
"""Check a saved PostgreSQL connection across a notarized macOS package upgrade."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import runpy
import secrets
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile


SCRIPTS = Path(__file__).resolve().parent
PROFILE = runpy.run_path(str(SCRIPTS / "test-windows-database-profile-upgrade.py"))
KEYCHAIN = "/usr/bin/security"
POSTGRES = PROFILE["POSTGRES"]
require = PROFILE["require"]


@contextmanager
def scoped_keychain(helper, work, previous, candidate, service, token):
    """Keep a random file-backed Keychain ahead of an ephemeral runner's search list."""
    account = PROFILE["ACCOUNT"]
    file = work / "codeyard-audit-fixture.keychain"
    password = secrets.token_hex(24)

    def run(command, label, *, data=None):
        result = subprocess.run(command, capture_output=True, timeout=20, input=data)
        require(result.returncode == 0, f"{label} failed (exit {result.returncode}): {result.stderr.decode(errors='replace').strip()}")
        return result.stdout

    def search_list():
        return shlex.split(os.fsdecode(run([KEYCHAIN, "list-keychains", "-d", "user"], "Read the runner Keychain search list")))

    def exists(command):
        result = subprocess.run(command, capture_output=True, timeout=20)
        require(result.returncode in (0, 1), f"Could not inspect the fixture credential (exit {result.returncode})")
        return result.returncode == 0

    original = search_list()
    active = [str(file), *original]
    visible = [helper, "visible", service, account]
    contained = [helper, "contains", file, service, account]
    require(not exists(visible), "The disposable profile credential key already exists")
    try:
        run([helper, "create", file], "Create the disposable profile Keychain", data=password.encode("ascii"))
        run([KEYCHAIN, "list-keychains", "-d", "user", "-s", *active], "Activate the disposable profile Keychain")
        require(search_list() == active, "Could not verify the profile Keychain search order")
        data = json.dumps(dict(password=password, token=token)).encode("ascii")
        run([helper, "add-profile", file, previous, candidate, service, account], "Provision the same profile credential for both packages", data=data)

        def matches():
            return search_list() == active and exists(contained) and exists(visible)

        require(matches(), "Could not verify the initial profile credential")
        yield matches
    finally:
        try:
            if file.exists():
                run([helper, "remove", file, service, account], "Remove the profile credential")
                require(not exists(contained), "The credential remained in the disposable Keychain")
        finally:
            try:
                if search_list() != original:
                    run([KEYCHAIN, "list-keychains", "-d", "user", "-s", *original], "Restore the runner Keychain search list")
            finally:
                if file.exists():
                    run([helper, "delete", file], "Remove the disposable profile Keychain")
            require(search_list() == original and not exists(visible), "The runner Keychain search list or credential changed")


def interrupted(_signal, _frame):
    raise RuntimeError("The profile upgrade worker was interrupted")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--control", type=Path, required=True)
    parser.add_argument("--postgres-bin", type=Path, required=True)
    parser.add_argument("--seed-test", type=Path, required=True)
    parser.add_argument("--keychain-helper", type=Path, required=True)
    parser.add_argument("--trusted-candidate", type=Path, required=True)
    args = parser.parse_args()
    try:
        require(sys.platform == "darwin" and os.environ.get("GITHUB_ACTIONS") == "true"
                and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
                "Use a disposable GitHub-hosted macOS runner for this Keychain fixture")
        signal.signal(signal.SIGTERM, interrupted)
        control = args.control.resolve(strict=True)
        require(args.control.is_absolute() and not args.control.is_symlink() and control.is_dir()
                and control.stat().st_uid == os.getuid() and control.stat().st_mode & 0o077 == 0
                and not any(control.iterdir()), "Expected a fresh private profile upgrade control directory")
        app, candidate = (path.resolve(strict=True) for path in (args.app, args.trusted_candidate))
        for executable in (app, candidate):
            require(executable.parts[-4:] == ("Codeyard.app", "Contents", "MacOS", "codeyard")
                    and executable.is_file(), "Use the packaged Codeyard executables")
        hashes = PROFILE["sha256"]
        candidate_hash = hashes(candidate)
        require(app != candidate and hashes(app) != candidate_hash, "Expected two distinct native packages")
        helper = args.keychain_helper.resolve(strict=True)
        openssl = shutil.which("openssl")
        require(openssl, "The profile upgrade fixture requires OpenSSL")
        pg_bin = args.postgres_bin.resolve(strict=True)
        seed_test = args.seed_test.resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix="codeyard-profile-upgrade-", dir=control) as temp:
            root = Path(temp)
            config = root / "config"
            config.mkdir()
            (config / "settings.jsonc").write_text('{"modules.database.enabled":true}', encoding="utf-8")
            pg = root / "postgres"
            pg.mkdir()
            password = secrets.token_hex(24)
            with POSTGRES["cluster"](pg_bin, openssl, pg) as (port, ca, sql):
                require(not PROFILE["marker"](control, "abort"), "The profile upgrade was aborted")
                PROFILE["initialize_database"](sql, password)
                seed = PROFILE["seed_profile"](seed_test, root, port, ca, root_variable="CODEYARD_TEST_MACOS_PROFILE_UPGRADE_ROOT")

                def vault(service, token):
                    return scoped_keychain(helper, root, app, candidate, service, token)

                result = PROFILE["exercise_upgrade"](
                    app, control, root, pg_bin, seed, sql, password, vault=vault, expected_candidate=candidate_hash,
                )
        require(result["candidate_app_sha256"] == candidate_hash == hashes(candidate),
                "The installed app differs from the package authorized in the fixture Keychain")
        require(not PROFILE["marker"](control, "abort"), "The profile upgrade was aborted")
        with (control / "receipt.json").open("x", encoding="utf-8") as report:
            json.dump(result, report)
            report.write("\n")
    except (RuntimeError, OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Saved PostgreSQL profile upgrade failed: {error}\n")


if __name__ == "__main__":
    main()
