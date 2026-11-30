#!/usr/bin/env python3
"""Verify packaged machine audit enrollment on a disposable GitHub macOS runner."""

from contextlib import contextmanager
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import runpy
import secrets
import select
import shlex
import subprocess
import sys
import tempfile


SCRIPTS = Path(__file__).resolve().parent
MACHINE_HELPER = SCRIPTS / "test-macos-managed-audit-install.py"
KEYCHAIN = "/usr/bin/security"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(command, label, *, data=None, env=None):
    result = subprocess.run(command, input=data, env=env, capture_output=True, timeout=20)
    require(result.returncode == 0, f"{label} failed (exit {result.returncode})")
    return result.stdout


@contextmanager
def machine_installation():
    process = subprocess.Popen(["/usr/bin/sudo", "-n", "/usr/bin/python3", "-I", MACHINE_HELPER],
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)

    def receive(status):
        require(select.select([process.stdout], [], [], 20)[0], "The machine fixture did not respond")
        expected = {"status": status}
        line = process.stdout.readline(512)
        require(line and json.loads(line) == expected, f"The machine fixture did not report {status}")

    def send(action, *, expected="ok", **fields):
        line = (json.dumps(dict(action=action, **fields)) + "\n").encode("utf-8")
        require(process.stdin.write(line) == len(line), "The machine fixture request was incomplete")
        receive(expected)

    try:
        receive("ready")
        yield send
    finally:
        process.stdin.close()
        try:
            status = process.wait(timeout=20)
        except subprocess.TimeoutExpired:
            process.terminate()
            process.wait(timeout=10)
            raise RuntimeError("The machine fixture did not finish cleanup") from None
        finally:
            process.stdout.close()
        require(status == 0, "The machine fixture could not complete or clean up")


def search_list():
    result = run([KEYCHAIN, "list-keychains", "-d", "user"], "Read the disposable user's Keychain search list")
    return shlex.split(os.fsdecode(result))


@contextmanager
def scoped_keychain(helper, directory, app, service):
    original = search_list()
    with tempfile.TemporaryDirectory(prefix="codeyard-audit-keychain.", dir=directory) as path:
        file = Path(path) / "codeyard-audit-fixture.keychain"
        password = secrets.token_hex(24)

        def item(action, account, token=None):
            if action == "add":
                data = json.dumps(dict(password=password, token=token)).encode("ascii")
                run([helper, "add", file, app, service, account], "Provision the disposable audit credential", data=data)
            else:
                run([helper, "remove", file, service, account], "Remove the disposable audit credential")

        try:
            run([helper, "create", file], "Create the disposable Keychain", data=password.encode("ascii"))
            run([KEYCHAIN, "list-keychains", "-d", "user", "-s", file, *original], "Activate the disposable Keychain")
            require(search_list() == [str(file), *original], "The disposable Keychain is not first in the search list")
            yield item
        finally:
            try:
                if search_list() != original:
                    run([KEYCHAIN, "list-keychains", "-d", "user", "-s", *original], "Restore the original Keychain search list")
            finally:
                if file.exists():
                    run([helper, "delete", file], "Remove the disposable Keychain")
            require(search_list() == original, "The original Keychain search list changed")


def check_status(executable, option, label, status, code, env, scope):
    result = subprocess.run([executable, option], env=env, cwd=scope, capture_output=True, timeout=15)
    expected = (json.dumps({"version": 1, "status": status}, separators=(",", ":")) + "\n").encode("ascii")
    require(result.returncode == code and result.stdout == expected and not result.stderr and not any(scope.iterdir()),
            f"Packaged configuration failed the {label} assertion")


def verify_live(app, driver, driver_sha, helper, collector, fixture, config, directory, replace_private_json, verify_managed_write):
    public = {"version": 1, "url": fixture["url"], "installation": fixture["installation"],
              "credential": secrets.token_hex(16), "ca_pem": fixture["ca_pem"]}
    installation, token = fixture["installation"], fixture["token"]
    service = "codeyard-database-audit-delivery-v1:" + public["credential"]
    scope = directory / "app-scope"
    scope.mkdir(mode=0o700)
    env = {"LC_ALL": "C", "HOME": str(Path.home()), "CODEYARD_CONFIG_DIR": str(scope / "config"), "CODEYARD_STATE_DIR": str(scope / "state")}
    statuses = {}
    policy_statuses = {}
    policy_hashes = []

    def check(label, status):
        check_status(app, "--check-database-audit-enrollment", label, status, int(status != "verified"), env, scope)
        statuses[label] = status

    def check_policy(label, status):
        for path in (app, driver):
            check_status(path, "--check-database-write-policy", label, status, 0, env, scope)
        policy_statuses[label] = status

    with machine_installation() as machine:
        check("empty_machine", "not_configured")
        check_policy("empty_machine_policy", "not_configured")
        machine("install", document=public)
        check("public_document_only", "credential_unavailable")
        machine("invalidate_access")
        check("unreadable_public_document", "configuration_invalid")
        machine("repair_access")
        check("repaired_public_document", "credential_unavailable")
        with scoped_keychain(helper, directory, app, service) as item:
            wrong_account = secrets.token_hex(16)
            item("add", wrong_account, token)
            check("wrong_account", "credential_unavailable")
            item("remove", wrong_account)
            item("add", installation, secrets.token_hex(32))
            check("wrong_token", "collector_unverified")
            item("remove", installation)
            item("add", installation, token)
            check("enrolled", "verified")
            collector.stop()
            check("collector_offline", "collector_unverified")
            collector.start()
            check("collector_restarted", "verified")
            fleet = [(entry["state"], entry["sequence"]) for entry in collector.status()]
            require(fleet == [("never_seen", 0)], "Enrollment checks changed the collector heartbeat or audit sequence")
            replace_private_json(config, dict(json.loads(config.read_bytes()), installations=[]))
            collector.reload([(token, 401)])
            check("offboarded", "collector_unverified")
            item("remove", installation)
            check("credential_removed", "credential_unavailable")

        def set_policy(document):
            if not policy_hashes:
                machine("install_policy", document=document, driver=str(driver), driver_sha256=driver_sha)
                check_policy("installed_machine_policy", "managed")
            else:
                require(len(policy_hashes) == 1, "The fixture attempted an unexpected policy replacement")
                previous = policy_hashes[-1]
                incorrect = ("0" if previous[0] != "0" else "1") + previous[1:]
                machine("replace_policy", expected="rejected", document=document, expected_sha256=incorrect)
                check_policy("after_stale_policy_replacement", "managed")
                machine("replace_policy", document=document, expected_sha256=previous)
                check_policy("narrowed_machine_policy", "managed")
            data = json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
            policy_hashes.append(hashlib.sha256(data).hexdigest())

        writes = verify_managed_write(driver, set_policy)
        require(len(policy_hashes) == 2 and policy_hashes[0] != policy_hashes[1], "The fixture did not narrow the installed policy")
    check("machine_cleaned", "not_configured")
    check_policy("machine_policy_cleaned", "not_configured")
    expected = dict(version=1, installations=0, events=0, started=0, terminal=0)
    collector.stop()
    require(collector.verify() == expected, "Enrollment checks changed the collector ledger")
    return statuses, dict(statuses=policy_statuses, initial_sha256=policy_hashes[0], narrowed_sha256=policy_hashes[1],
                          stale_replacement="rejected", write_probe=writes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--collector", type=Path, required=True)
    parser.add_argument("--keychain-helper", type=Path, required=True)
    parser.add_argument("--database-report", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    if (sys.platform != "darwin" or platform.machine() != "arm64" or os.geteuid() == 0
            or os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"):
        parser.error("Run this fixture as the unprivileged user of a disposable GitHub-hosted Apple Silicon runner")
    if os.path.lexists(args.report):
        parser.error("--report must be a new file")
    os.umask(0o077)
    try:
        support = runpy.run_path(str(SCRIPTS / "test-native-database-audit.py"))
        write_probe = runpy.run_path(str(SCRIPTS / "test-managed-write-policy-dml.py"))["verify_managed_write"]
        digest = support["file_sha256"]
        app, helper, collector_binary = (path.resolve(strict=True) for path in (args.app, args.keychain_helper, args.collector))
        driver = app.with_name("codeyard-database-driver")
        revision = os.environ.get("GITHUB_SHA", "")
        database = json.loads(args.database_report.read_bytes())
        image_sha, app_sha, driver_sha, collector_sha = (digest(path) for path in (args.image, app, driver, collector_binary))
        packaged = database["dmg"]["postgres_recovery"]
        require(re.fullmatch(r"[0-9a-f]{40}", revision) and database["source_revision"] == revision
                and database["notarization_verified"] is True and database["dmg"]["archive_sha256"] == image_sha
                and packaged["client_tls"]["app_sha256"] == app_sha and packaged["driver_sha256"] == driver_sha,
                "The machine fixture did not receive the previously verified notarized payload")
        with tempfile.TemporaryDirectory(prefix="codeyard-machine-audit-") as path:
            directory = Path(path).resolve()
            support["make_authority"](directory, "/usr/bin/openssl")
            config, _, fixture = support["make_collector_config"](directory)
            collector = support["Collector"](collector_binary, config, fixture)
            try:
                collector.start()
                statuses, write_policy = verify_live(app, driver, driver_sha, helper, collector, fixture, config, directory,
                                                     support["replace_private_json"], write_probe)
            finally:
                collector.stop()
        require(digest(app) == app_sha and digest(driver) == driver_sha and digest(collector_binary) == collector_sha,
                "An executable changed during the machine enrollment fixture")
        writes = write_policy["write_probe"]
        require(writes["driver_sha256"] == driver_sha and writes["native_protocol"] == packaged["protocol"]
                and writes["source"] == "machine_policy" and writes["dml_dispatches"] == ["UPDATE ONLY"],
                "The write-policy result does not belong to this machine policy and package")
        report = dict(version=1, source_revision=revision, archive_sha256=image_sha, app_sha256=app_sha, driver_sha256=driver_sha,
                      collector_sha256=collector_sha, statuses=statuses, collector_audit_events=0, write_policy=write_policy,
                      local_state_unchanged=True, machine_cleaned=True, keychain_restored=True)
        with args.report.open("x", encoding="utf-8") as output:
            output.write(json.dumps(report, indent=2) + "\n")
    except RuntimeError as error:
        raise SystemExit(str(error)) from None
    except (KeyError, OSError, ValueError, subprocess.SubprocessError):
        raise SystemExit("The disposable macOS machine enrollment fixture failed") from None


if __name__ == "__main__":
    main()
