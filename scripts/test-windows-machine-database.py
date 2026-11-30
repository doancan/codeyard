#!/usr/bin/env python3
"""Exercise the installed Windows app and companion under a disposable machine policy."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import argparse
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import shutil
import subprocess
import sys
import tempfile


SCRIPTS = Path(__file__).resolve().parent
REVIEWED_WRITE_TEST = "workbench::database_glue::postgres::audit_tests::native_windows_machine_audit_gates_reviewed_sql"
EMPTY_LEDGER = dict(version=1, installations=0, events=0, started=0, terminal=0)
REVIEWED_LEDGER = dict(version=1, installations=1, events=2, started=1, terminal=1)
STANDARD_USER_EVIDENCE = {
    "execution_context": "standard_local_user",
    "payload_verified": True,
    "machine_documents_read_only": True,
    "credential_isolation_verified": True,
    "credential_cleanup_verified": True,
    "profile_cleaned": True,
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


@contextmanager
def machine_worker(app, app_sha, driver, publisher, driver_sha, seed_test, seed_test_sha, scratch):
    pwsh = shutil.which("pwsh")
    require(pwsh, "The Windows machine test requires PowerShell")
    command = [pwsh, "-NoLogo", "-NoProfile", "-NonInteractive", "-File", SCRIPTS / "test-windows-machine-database-worker.ps1",
               "-App", app, "-ExpectedAppSha256", app_sha,
               "-Driver", driver, "-ExpectedPublisher", publisher, "-ExpectedDriverSha256", driver_sha,
               "-SeedTest", seed_test, "-ExpectedSeedTestSha256", seed_test_sha, "-Scratch", scratch]
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child, ThreadPoolExecutor(max_workers=1) as worker:
        def receive(expected, digest=False, timeout=45):
            line = worker.submit(child.stdout.readline, 513).result(timeout=timeout)
            require(line and len(line) <= 512, "The Windows machine fixture returned no valid reply")
            reply = json.loads(line)
            fields = {"status", "sha256"} if digest else {"status"}
            require(isinstance(reply, dict) and set(reply) == fields and reply["status"] == expected,
                    "The Windows machine fixture did not return the expected status")
            if digest:
                require(isinstance(reply["sha256"], str) and re.fullmatch(r"[0-9a-f]{64}", reply["sha256"]),
                        "The Windows machine fixture returned an invalid digest")
                return reply["sha256"]

        def send(action, expected, *, digest=False, timeout=45, **fields):
            child.stdin.write((json.dumps(dict(action=action, **fields)) + "\n").encode("ascii"))
            child.stdin.flush()
            return receive(expected, digest, timeout)

        try:
            receive("ready")
            yield send
        finally:
            child.stdin.close()
            try:
                status = child.wait(timeout=35)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=10)
                raise RuntimeError("The Windows machine fixture did not finish cleanup") from None
            require(status == 0, "The Windows machine fixture could not complete or clean up")


def check_status(executable, option, status, code, env, scope):
    result = subprocess.run([executable, option], env=env, cwd=scope, stdin=subprocess.DEVNULL, capture_output=True, timeout=15)
    lines = result.stdout.splitlines()
    require(result.returncode == code and len(lines) == 1 and json.loads(lines[0]) == {"version": 1, "status": status}
            and not result.stderr and not any(scope.iterdir()), f"The installed package did not report {status} for {option}")


def verify_standard_user_backup(send, scratch, seed_test_sha, profile, postgres_bin, sql, **request):
    archive = scratch / "standard-user-postgres.dump"
    require(not os.path.lexists(archive), "The standard-user backup handoff must be a new file")
    digest = send("probe_standard_user", "verified", digest=True, timeout=180, **request)
    metadata = archive.lstat()
    require(profile["regular"](metadata) and 0 < metadata.st_size <= 8 * 1024 * 1024
            and profile["sha256"](archive) == digest, "The standard-user backup did not match the handed-off archive")
    profile["verify_archive"](postgres_bin, sql, archive, "standard_user_restore", profile["EXPECTED_ROWS"][:1])
    require(profile["sha256"](archive) == digest, "The standard-user backup changed during independent verification")
    return dict(STANDARD_USER_EVIDENCE, postgres_backup={
        "archive_sha256": digest,
        "seed_test_sha256": seed_test_sha,
        "archive_verified": True,
        "job_verified": True,
        "credential_cleanup_verified": True,
    })


def verify_reviewed_write(collector, seed_test, seed_test_sha, driver, driver_sha, fingerprint,
                          scratch, env, endpoint, password, ca, sql, server_log):
    fixture = scratch / "reviewed-write"
    fixture.mkdir()
    staged_test = fixture / seed_test.name
    staged_driver = fixture / driver.name
    for source, destination, expected in ((seed_test, staged_test, seed_test_sha), (driver, staged_driver, driver_sha)):
        shutil.copyfile(source, destination)
        require(fingerprint(destination) == expected, "The staged reviewed-write executable did not match its verified input")
    state = fixture / "state"
    state.mkdir()
    app_env = dict(env, CODEYARD_CONFIG_DIR=str(fixture / "config"), CODEYARD_STATE_DIR=str(state),
                   CODEYARD_TEST_WINDOWS_AUDIT_ADDRESS=f"recovery_writer@127.0.0.1:{endpoint['port']} recovery_target",
                   CODEYARD_TEST_WINDOWS_AUDIT_PASSWORD=password, CODEYARD_TEST_WINDOWS_AUDIT_CA=str(ca))

    def run_phase(phase):
        completed = subprocess.run([staged_test, "--exact", REVIEWED_WRITE_TEST, "--ignored", "--nocapture", "--test-threads=1"],
                                   env=dict(app_env, CODEYARD_TEST_WINDOWS_AUDIT_PHASE=phase), cwd=fixture,
                                   stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
        require(completed.returncode == 0 and re.search(r"^test result: ok\. 1 passed;", completed.stdout, re.MULTILINE),
                f"The app's reviewed-write fixture failed in the {phase} phase")

    sql("""
        CREATE SCHEMA managed_audit_probe AUTHORIZATION recovery_writer;
        SET ROLE recovery_writer;
        CREATE TABLE managed_audit_probe.items (id integer PRIMARY KEY, label text NOT NULL);
        INSERT INTO managed_audit_probe.items VALUES (1, 'before');
    """)
    require(collector.verify() == EMPTY_LEDGER, "The collector ledger was not empty before the reviewed-write fixture")
    collector.stop()
    run_phase("offline")
    require(sql("SELECT label FROM managed_audit_probe.items WHERE id=1;") == ["before"] and collector.verify() == EMPTY_LEDGER,
            "The reviewed write changed the row or collector history during an outage")
    collector.start()
    run_phase("online")
    require(sql("SELECT label FROM managed_audit_probe.items WHERE id=1;") == ["collector-online"]
            and collector.verify() == REVIEWED_LEDGER, "The reviewed write did not produce its row and matching audit pair")
    dispatches = re.findall(
        r'LOG:\s+(?:statement|execute [^:\n]+):\s+UPDATE ONLY "managed_audit_probe"\."items" ',
        server_log.read_text(encoding="utf-8"),
    )
    require(len(dispatches) == 1, "PostgreSQL did not observe exactly one reviewed-write dispatch")
    require(fingerprint(staged_test) == seed_test_sha and fingerprint(staged_driver) == driver_sha,
            "A staged reviewed-write executable changed during the fixture")
    return dict(execution_context="same_source_app_test", seed_test_sha256=seed_test_sha, driver_sha256=driver_sha,
                offline_blocked=True, online_applied=True, independent_rows_verified=True, dispatches=1,
                collector_ledger=REVIEWED_LEDGER)


def verify(app, app_sha, driver, driver_sha, publisher, postgres_bin, openssl, receiver, seed_test, seed_test_sha, scratch):
    support = runpy.run_path(str(SCRIPTS / "test-native-database-audit.py"))
    cluster = runpy.run_path(str(SCRIPTS / "test-packaged-postgres-recovery.py"))
    profile = runpy.run_path(str(SCRIPTS / "test-windows-database-profile-upgrade.py"))
    write_support = runpy.run_path(str(SCRIPTS / "test-managed-write-policy-dml.py"))
    write_probe = write_support["verify_write_policy"]
    retained_database = write_support["RETAINED_DATABASE"]
    collector_root = scratch / "collector"
    collector_root.mkdir()
    support["make_authority"](collector_root, openssl)
    config, _, fixture = support["make_collector_config"](collector_root)
    collector = support["Collector"](receiver, config, fixture)
    reference, wrong_account = secrets.token_hex(16), secrets.token_hex(16)
    account, token = fixture["installation"], fixture["token"]
    public = dict(version=1, url=fixture["url"], installation=account, credential=reference, ca_pem=fixture["ca_pem"])
    scope = scratch / "app-scope"
    scope.mkdir()
    # Preserve the runner's Windows logon context for Credential Manager and Known Folders.
    # Machine policy is the sole policy input and Codeyard may write only into disposable state.
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("CODEYARD_")}
    env.update(LC_ALL="C", CODEYARD_CONFIG_DIR=str(scope / "config"), CODEYARD_STATE_DIR=str(scope / "state"))
    enrollment, policy_statuses, policy_hashes = {}, {}, []
    reviewed_write = None

    def audit(label, status):
        check_status(app, "--check-database-audit-enrollment", status, int(status != "verified"), env, scope)
        enrollment[label] = status

    def policy(label, status):
        for executable in (app, driver):
            check_status(executable, "--check-database-write-policy", status, 0, env, scope)
        policy_statuses[label] = status

    try:
        collector.start()
        with machine_worker(app, app_sha, driver, publisher, driver_sha, seed_test, seed_test_sha, scratch) as send:
            audit("empty_machine", "not_configured")
            policy("empty_machine_policy", "not_configured")
            send("install_enrollment", "installed", document=public)
            audit("public_document_only", "credential_unavailable")
            send("add_credential", "added", reference=reference, account=wrong_account, token=token)
            audit("wrong_account", "credential_unavailable")
            send("remove_credential", "removed", reference=reference, account=wrong_account)
            send("add_credential", "added", reference=reference, account=account, token=secrets.token_hex(32))
            audit("wrong_token", "collector_unverified")
            send("remove_credential", "removed", reference=reference, account=account)
            send("add_credential", "added", reference=reference, account=account, token=token)
            audit("enrolled", "verified")
            collector.stop()
            audit("collector_offline", "collector_unverified")
            collector.start()
            audit("collector_restarted", "verified")
            fleet = [(entry["state"], entry["sequence"]) for entry in collector.status()]
            require(fleet == [("never_seen", 0)], "Enrollment checks changed the collector heartbeat or audit sequence")

            def set_policy(document):
                if not policy_hashes:
                    new = send("install_policy", "installed", digest=True, document=document)
                    policy("installed_machine_policy", "managed")
                else:
                    require(len(policy_hashes) == 1, "The fixture attempted an unexpected policy replacement")
                    previous = policy_hashes[-1]
                    stale = ("0" if previous[0] != "0" else "1") + previous[1:]
                    send("replace_policy", "rejected", document=document, expected_sha256=stale)
                    policy("after_stale_policy_replacement", "managed")
                    new = send("replace_policy", "installed", digest=True, document=document, expected_sha256=previous)
                    policy("narrowed_machine_policy", "managed")
                policy_hashes.append(new)

            pg = scratch / "postgres"
            pg.mkdir()
            with cluster["cluster"](postgres_bin, openssl, pg) as (port, ca, query):
                password = secrets.token_hex(24)
                query("postgres", f"""
                    CREATE ROLE recovery_writer LOGIN PASSWORD '{password}' NOSUPERUSER NOCREATEDB NOCREATEROLE;
                    CREATE DATABASE recovery_target;
                    CREATE DATABASE {retained_database} OWNER recovery_writer;
                    REVOKE CONNECT ON DATABASE recovery_target FROM PUBLIC;
                    REVOKE CONNECT ON DATABASE {retained_database} FROM PUBLIC;
                    GRANT CONNECT ON DATABASE recovery_target TO recovery_writer;
                """)
                endpoint = dict(engine="postgres", host="127.0.0.1", port=port, database="recovery_target")
                def sql(statement):
                    return query("recovery_target", statement).splitlines()

                def retained_sql(statement):
                    return query(retained_database, statement).splitlines()

                def reviewed_write_before_narrow():
                    nonlocal reviewed_write
                    reviewed_write = verify_reviewed_write(collector, seed_test, seed_test_sha, driver, driver_sha, support["file_sha256"],
                                                            scratch, env, endpoint, password, ca, sql, pg / "server.log")

                writes = write_probe(driver, set_policy, endpoint, password, ca, sql, pg / "server.log", env, retained_sql=retained_sql,
                                     before_narrow=reviewed_write_before_narrow)
                require(len(policy_hashes) == 2 and policy_hashes[0] != policy_hashes[1], "The fixture did not narrow the installed policy")
                # Keep the administrator's audit credential present while the
                # standard user independently provisions its own credentials.
                backup_password = secrets.token_hex(24)
                profile["initialize_database"](query, backup_password)
                standard_user = verify_standard_user_backup(
                    send, scratch, seed_test_sha, profile, postgres_bin, query,
                    reference=reference, account=account, token=token,
                    backup_port=port, backup_ca_pem=ca.read_text(encoding="ascii"), backup_password=backup_password,
                )
                check_status(app, "--check-database-audit-enrollment", "verified", 0, env, scope)
            collector.stop()
            support["replace_private_json"](config, dict(json.loads(config.read_bytes()), installations=[]))
            collector.start(expected=401)
            audit("offboarded", "collector_unverified")
            send("remove_credential", "removed", reference=reference, account=account)
            audit("credential_removed", "credential_unavailable")
        audit("machine_cleaned", "not_configured")
        policy("machine_policy_cleaned", "not_configured")
    finally:
        collector.stop()
    require(reviewed_write and collector.verify() == REVIEWED_LEDGER, "The collector ledger did not retain only the reviewed write")
    return dict(enrollment=enrollment, standard_user=standard_user, collector_audit_events=2, reviewed_write=reviewed_write,
                machine_cleaned=True, local_state_unchanged=True,
                write_policy=dict(statuses=policy_statuses, initial_sha256=policy_hashes[0], narrowed_sha256=policy_hashes[1],
                                  stale_replacement="rejected", write_probe=writes))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--driver-sha256", required=True)
    parser.add_argument("--app-sha256", required=True)
    parser.add_argument("--publisher", required=True)
    parser.add_argument("--postgres-bin", type=Path, required=True)
    parser.add_argument("--collector", type=Path, required=True)
    parser.add_argument("--seed-test", type=Path, required=True)
    args = parser.parse_args()
    if os.name != "nt" or os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        parser.error("Run the Windows machine fixture only on a disposable GitHub-hosted Windows runner")
    try:
        digest = runpy.run_path(str(SCRIPTS / "test-native-database-audit.py"))["file_sha256"]
        app, postgres_bin, receiver, seed_test = (path.resolve(strict=True) for path in
                                                  (args.app, args.postgres_bin, args.collector, args.seed_test))
        driver = app.with_name("codeyard-database-driver.exe")
        app_sha, driver_sha, collector_sha, seed_test_sha = (digest(path) for path in (app, driver, receiver, seed_test))
        require(app.name == "Codeyard.exe" and app_sha == args.app_sha256.lower() and driver_sha == args.driver_sha256.lower(),
                "The Windows machine test did not receive the verified installed payload")
        openssl = shutil.which("openssl")
        require(openssl, "The Windows machine test requires OpenSSL")
        with tempfile.TemporaryDirectory(prefix="cy-machine-") as directory:
            evidence = verify(app, app_sha, driver, driver_sha, args.publisher, postgres_bin, openssl, receiver,
                              seed_test, seed_test_sha, Path(directory).resolve())
        require(digest(app) == app_sha and digest(driver) == driver_sha and digest(receiver) == collector_sha and digest(seed_test) == seed_test_sha
                and evidence["write_policy"]["write_probe"]["driver_sha256"] == driver_sha,
                "An executable changed during the Windows machine fixture")
        print(json.dumps(dict(version=1, app_sha256=app_sha, driver_sha256=driver_sha, collector_sha256=collector_sha, **evidence)))
    except RuntimeError as error:
        raise SystemExit(str(error)) from None
    except (KeyError, OSError, ValueError, subprocess.SubprocessError, TimeoutError):
        raise SystemExit("The disposable Windows machine fixture failed") from None


if __name__ == "__main__":
    main()
