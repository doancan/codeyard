#!/usr/bin/env python3
"""Bind signed Database Manager test receipts to the archives selected for release."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import posixpath
import re
import stat
import tarfile
import zipfile


MACOS_PREDECESSORS = {
    "0.13.1": "f4afd0699862b8245beb1dcc4f88d36c79aab5f3e2ebd5566fa68493bd0eb96e",
    "0.13.2": "f28dc8ba6e150627d5c766cb578855e14a98f78fbaf00e4823bc66367e9fb48f",
}

PRE_NATIVE_WINDOWS_PREDECESSORS = {
    "0.13.1": "af7320a886cb185301863850e8a45e815b1a38b1754765b5a9ce243cd723911e",
    "0.13.2": "fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7",
}

PILOT_DEVICE_MAX_BYTES = 4096
PILOT_PAYLOAD_FIELDS = {"application_version", "native_protocol", "app_sha256", "driver_sha256"}
PLATFORM_LABELS = {"macos-arm64": "macOS", "windows-x64": "Windows"}
SAVED_SQL_CHECKS = {
    "library_preserved": True,
    "query_reopened": True,
    "query_executed": True,
    "other_database_isolated": True,
    "unsaved_draft_excluded": True,
}
SQLSERVER_REQUIRED_CHECKS = ("engine_read_cancellation", "engine_export_cancellation", "managed_desktop_edit",
                             "atomic_same_row_edit", "engine_encrypted_cancellation", "desktop_saved_tls_rollover",
                             "trigger_drift_refused")
SQLSERVER_SELECT_MINIMUM_CASES = {
    "range_predicate_cases": {"matching": 13, "rejected": 8},
    "offset_fetch_cases": {"matching": 11, "rejected": 8},
}


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate receipt field {key!r}.")
        result[key] = value
    return result


def load_receipt(path, revision, revision_field="source_revision", *, version=1):
    try:
        with path.open(encoding="utf-8") as stream:
            receipt = json.load(stream, object_pairs_hook=unique_fields)
        if type(receipt["version"]) is not int or receipt["version"] != version:
            raise ValueError("Unsupported receipt version.")
        if receipt[revision_field] != revision:
            raise ValueError("Receipt belongs to a different source revision.")
        return receipt
    except (OSError, TypeError, KeyError, ValueError) as error:
        raise ValueError(f"{path.name}: {error}") from error


def verify_sqlserver(path, revision, expected_protocol):
    if path.stat().st_size > 4096:
        raise ValueError("The live SQL Server receipt exceeds the size limit.")
    receipt = load_receipt(path, revision, version=2)
    digests = ("driver_sha256", "desktop_tests_sha256")
    expected_fields = {"version", "source_revision", "native_protocol", "sql_server_build", "select_checks",
                       *digests, *SQLSERVER_REQUIRED_CHECKS}
    if receipt.keys() != expected_fields:
        raise ValueError("The live SQL Server receipt fields are incomplete or unexpected.")
    protocol = receipt["native_protocol"]
    if type(protocol) is not int or protocol != expected_protocol:
        raise ValueError("The live SQL Server receipt reports a different companion protocol.")
    build = receipt["sql_server_build"]
    if not isinstance(build, str) or not re.fullmatch(r"16\.0\.[0-9]{1,5}\.[0-9]{1,5}", build):
        raise ValueError("The live SQL Server receipt does not report a SQL Server 2022 build.")
    if any(not isinstance(receipt[field], str) or not re.fullmatch(r"[0-9a-f]{64}", receipt[field]) for field in digests):
        raise ValueError("The live SQL Server receipt has an invalid executable digest.")
    if any(receipt[field] is not True for field in SQLSERVER_REQUIRED_CHECKS):
        raise ValueError("The live SQL Server receipt does not confirm every required check.")
    select_checks = receipt["select_checks"]
    if not isinstance(select_checks, dict) or select_checks.keys() != SQLSERVER_SELECT_MINIMUM_CASES.keys():
        raise ValueError("The live SQL Server receipt is missing required SELECT suites.")
    for suite, minimum in SQLSERVER_SELECT_MINIMUM_CASES.items():
        counts = select_checks[suite]
        if (not isinstance(counts, dict) or counts.keys() != minimum.keys()
                or any(type(counts[kind]) is not int or counts[kind] < count for kind, count in minimum.items())):
            raise ValueError(f"The live SQL Server receipt has incomplete SELECT coverage for {suite}.")


def stream_digest(stream):
    digest = hashlib.sha256()
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(block)
    return digest.hexdigest()


def archive_member_key(name, windows):
    name = name.split("\0", 1)[0].replace("\\", "/")
    if windows:
        name = re.sub(r"^[A-Za-z]:", "", name)
        parts = (part.split(":", 1)[0].rstrip(" ") for part in name.split("/"))
        name = "/".join(part if part in (".", "..") else part.rstrip(" .") for part in parts)
    return posixpath.normpath("/" + name).lstrip("/").casefold()


def verify_archive_payload(stream, name, hashes):
    windows = name.endswith(".zip")
    root = name.removesuffix(".zip" if windows else ".tar.gz")
    paths = {archive_member_key(f"{root}/{file}", windows): (f"{root}/{file}", digest)
             for file, digest in hashes.items()}
    root_key = archive_member_key(root, windows)
    seen = set()
    try:
        with (zipfile.ZipFile(stream) if windows else tarfile.open(fileobj=stream, mode="r|gz")) as archive:
            for member in archive.infolist() if windows else archive:
                path = member.orig_filename if windows else member.name
                key = archive_member_key(path, windows)
                if key != root_key and key not in paths:
                    continue
                if key in seen:
                    raise ValueError(f"{name}: duplicate executable or package directory in the archive.")
                seen.add(key)
                if windows:
                    mode = stat.S_IFMT(member.external_attr >> 16)
                    # Windows ZIPs can omit the Unix mode. DOS volume labels
                    # and reparse points are unsafe for the root or an executable.
                    redirected = bool(member.external_attr & 0x408)
                if key == root_key:
                    directory = member.is_dir() if windows else member.isdir()
                    if windows:
                        directory = directory and mode in (0, stat.S_IFDIR) and not redirected
                    if path not in (root, root + "/") or not directory:
                        raise ValueError(f"{name}: aliased or non-directory package root in the archive.")
                    continue
                exact_path, expected = paths[key]
                if path != exact_path:
                    raise ValueError(f"{name}: aliased executable path in the archive.")
                if windows:
                    regular = mode in (0, stat.S_IFREG) and not redirected and not member.external_attr & 0x10
                else:
                    regular = member.type in (tarfile.REGTYPE, tarfile.AREGTYPE)
                if not regular:
                    raise ValueError(f"{name}: executable is not a regular archive member.")
                with (archive.open(member) if windows else archive.extractfile(member)) as binary:
                    if stream_digest(binary) != expected:
                        raise ValueError(f"{name}: archived executable differs from the tested payload.")
    except (EOFError, RuntimeError, tarfile.TarError, zipfile.BadZipFile) as error:
        raise ValueError(f"{name}: could not read the executable archive members.") from error
    if paths.keys() - seen:
        raise ValueError(f"{name}: missing executable archive members.")


def archive_digest(directory, pattern, expected, *, name=None, payload_hashes=None):
    matches = list(directory.glob(pattern))
    if len(matches) != 1 or matches[0].is_symlink() or not matches[0].is_file():
        raise ValueError(f"Expected exactly one regular release file matching {pattern}.")
    archive = matches[0]
    if name is not None and archive.name != name:
        raise ValueError(f"{archive.name}: release archive name does not match the application version.")
    if not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
        raise ValueError(f"{archive.name}: invalid SHA-256 in the receipt.")
    with archive.open("rb") as stream:
        digest = stream_digest(stream)
        if digest != expected:
            raise ValueError(f"{archive.name}: release archive differs from the tested archive.")
        if payload_hashes is not None:
            stream.seek(0)
            verify_archive_payload(stream, archive.name, payload_hashes)
    return digest


def require_fields(record, fields, label):
    if not isinstance(record, dict) or record.keys() != set(fields):
        raise ValueError(f"The {label} has missing or unexpected fields.")


def require_results(record, expected, label):
    require_fields(record, expected, label)
    for field, result in expected.items():
        if type(record[field]) is not type(result) or record[field] != result:
            raise ValueError(f"The {label} did not verify {field}.")


def verify_macos_machine_audit(machine, driver, protocol):
    label = "macOS machine audit result"
    facts = {
        "collector_audit_events": 0,
        "local_state_unchanged": True,
        "machine_cleaned": True,
        "keychain_restored": True,
    }
    require_fields(machine, {
        "version", "source_revision", "archive_sha256", "app_sha256", "driver_sha256",
        "collector_sha256", "statuses", "write_policy", *facts,
    }, label)
    require_results({field: machine[field] for field in facts}, facts, label)
    for field in ("app_sha256", "driver_sha256", "collector_sha256"):
        if not isinstance(machine[field], str) or not re.fullmatch(r"[0-9a-f]{64}", machine[field]):
            raise ValueError(f"The {label} has an invalid {field}.")
    require_results(machine["statuses"], {
        "empty_machine": "not_configured",
        "public_document_only": "credential_unavailable",
        "unreadable_public_document": "configuration_invalid",
        "repaired_public_document": "credential_unavailable",
        "wrong_account": "credential_unavailable",
        "wrong_token": "collector_unverified",
        "enrolled": "verified",
        "collector_offline": "collector_unverified",
        "collector_restarted": "verified",
        "offboarded": "collector_unverified",
        "credential_removed": "credential_unavailable",
        "machine_cleaned": "not_configured",
    }, "macOS machine audit enrollment result")

    verify_machine_policy(machine["write_policy"], driver, protocol, "macOS")


def verify_machine_policy(policy, driver, protocol, platform):
    label = f"{platform} machine write policy result"
    require_fields(policy, {"statuses", "initial_sha256", "narrowed_sha256", "stale_replacement", "write_probe"}, label)
    require_results(policy["statuses"], {
        "empty_machine_policy": "not_configured",
        "installed_machine_policy": "managed",
        "after_stale_policy_replacement": "managed",
        "narrowed_machine_policy": "managed",
        "machine_policy_cleaned": "not_configured",
    }, f"{platform} machine policy status result")
    for field in ("initial_sha256", "narrowed_sha256"):
        if not isinstance(policy[field], str) or not re.fullmatch(r"[0-9a-f]{64}", policy[field]):
            raise ValueError(f"The {label} has an invalid {field}.")
    if policy["initial_sha256"] == policy["narrowed_sha256"] or policy["stale_replacement"] != "rejected":
        raise ValueError(f"The {label} did not verify policy narrowing and stale replacement rejection.")

    write = policy["write_probe"]
    label = f"{platform} machine write probe"
    if type(protocol) is not int or protocol <= 0:
        raise ValueError(f"The {label} has an invalid native protocol.")
    facts = {
        "version": 1,
        "driver_sha256": driver,
        "native_protocol": protocol,
        "source": "machine_policy",
        "transport": "postgresql_tls",
        "environment": "staging",
        "allowed_update": "applied",
        "narrowed_pending_update": "policy_denied",
        "narrowed_read_verified": True,
        "retained_endpoint_write_verified": True,
        "independent_rows_verified": True,
        "dml_dispatches": ["UPDATE ONLY"],
    }
    require_fields(write, {"postgres_version", *facts}, label)
    require_results({field: write[field] for field in facts}, facts, label)
    version = write["postgres_version"]
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+(?:[ -][ -~]{1,100})?", version):
        raise ValueError(f"The {label} has an invalid postgres_version.")


def verify_native_upgrade_saved_profile(upgrade, platform):
    require_results(upgrade["saved_profile"], {
        "version": 1,
        "previous_app_sha256": upgrade["previous_app_sha256"],
        "candidate_app_sha256": upgrade["candidate_app_sha256"],
        "profile_preserved": True,
        "same_credential_reused": True,
        "verified_backups": 2,
        "credential_removed": True,
    }, f"{platform} native upgrade saved profile result")


def verify_native_upgrade_saved_sql(upgrade, platform):
    require_results(upgrade["saved_sql"], {
        "version": 1,
        "previous_app_sha256": upgrade["previous_app_sha256"],
        "candidate_app_sha256": upgrade["candidate_app_sha256"],
        **SAVED_SQL_CHECKS,
    }, f"{platform} native upgrade saved SQL result")


def verify_macos_native_upgrade(upgrade, app, driver):
    label = "macOS native upgrade result"
    digests = ("previous_app_sha256", "previous_driver_sha256", "candidate_app_sha256", "candidate_driver_sha256")
    facts = {
        "version": 1,
        "prior_history_preserved": True,
        "prior_backup_preserved": True,
        "schedule_resumed_once": True,
        "active_profile_unchanged": True,
    }
    require_fields(upgrade, {"scheduler", "saved_profile", "saved_sql", *digests, *facts}, label)
    require_results({field: upgrade[field] for field in facts}, facts, label)
    for field in digests:
        if not isinstance(upgrade[field], str) or not re.fullmatch(r"[0-9a-f]{64}", upgrade[field]):
            raise ValueError(f"The {label} has an invalid {field}.")
    if upgrade["candidate_app_sha256"] != app or upgrade["candidate_driver_sha256"] != driver:
        raise ValueError(f"The {label} covers a different candidate payload.")
    if upgrade["previous_app_sha256"] == app:
        raise ValueError(f"The {label} requires a distinct predecessor app.")
    require_results(upgrade["scheduler"], {
        "version": 1,
        **{field: upgrade[field] for field in digests},
        "registration_preserved": True,
        "prior_backup_preserved": True,
        "prior_history_preserved": True,
        "timed_runs": 2,
    }, "macOS native upgrade scheduler result")
    verify_native_upgrade_saved_profile(upgrade, "macOS")
    verify_native_upgrade_saved_sql(upgrade, "macOS")


def verify_macos_upgrade(upgrade, app, driver, archive, expected_predecessor=None):
    label = "macOS database upgrade result"
    candidate = release_version(upgrade.get("application_version"))
    if candidate is None or candidate <= (0, 13, 1):
        raise ValueError(f"The {label} has an invalid application version.")
    previous = "0.13.2" if candidate > (0, 13, 2) else "0.13.1"
    pinned = (previous, MACOS_PREDECESSORS[previous])
    supplied = (upgrade.get("previous_version"), upgrade.get("previous_archive_sha256"))
    if expected_predecessor is not None and supplied != expected_predecessor:
        raise ValueError(f"The {label} does not match the requested predecessor.")
    chosen = release_version(supplied[0], stable=True)
    native = expected_predecessor is not None and chosen is not None and chosen > (0, 13, 2)
    if native:
        if chosen >= candidate:
            raise ValueError(f"The {label} requires a predecessor older than the application version.")
        if supplied[1] in MACOS_PREDECESSORS.values():
            raise ValueError(f"The {label} requires a distinct pinned native predecessor archive.")
    elif supplied != pinned:
        raise ValueError(f"The {label} requires the pinned official predecessor for this candidate.")

    fields = {
        "version", "source_revision", "previous_version", "previous_archive_sha256", "application_version",
        "archive_sha256", "app_sha256", "driver_sha256", "checks",
    }
    if native:
        fields.add("native_upgrade")
    require_fields(upgrade, fields, label)
    if upgrade["archive_sha256"] != archive or upgrade["app_sha256"] != app or upgrade["driver_sha256"] != driver:
        raise ValueError(f"The {label} covers a different release payload.")
    if supplied[1] == archive:
        raise ValueError(f"The {label} requires a distinct predecessor archive.")
    if native:
        verify_macos_native_upgrade(upgrade["native_upgrade"], app, driver)
    require_results(upgrade["checks"], {
        "profile_settings_preserved": True,
        "active_profile_preserved": True,
        "recovery_catalog_preserved": True,
        "module_gate_verified": True,
        "companion_verified": True,
    }, f"{label} checks")


def verify_macos_launchagent(report, application_version, app, driver):
    label = "macOS LaunchAgent report"
    require_fields(report, {"version", "source_revision", "application_version", "app_sha256", "driver_sha256", "checks"}, label)
    if (report["application_version"] != application_version or report["app_sha256"] != app
            or report["driver_sha256"] != driver):
        raise ValueError(f"The {label} covers a different installed candidate.")
    require_results(report["checks"], {
        "registered": True,
        "idempotent": True,
        "timed_sqlite_backup": True,
        "backup_integrity_verified": True,
        "repaired": True,
        "unregistered": True,
    }, f"{label} checks")


def verify_recovery_timing(sample, label, *, server=False):
    fields = {"archive_bytes": 1, "verified_backup_age_ms": 0, "restore_complete_ms": 0, "restore_verified_ms": 0}
    if server:
        fields["backup_ms"] = 0
    for field, minimum in fields.items():
        value = sample.get(field)
        if type(value) is not int or value < minimum:
            raise ValueError(f"The {label} has an invalid {field}.")
    if sample["restore_complete_ms"] > sample["restore_verified_ms"]:
        raise ValueError(f"The {label} verified the destination before the restore completed.")


def verify_recovery_tool_identity(identity, engine, label):
    label = f"{label} tool identity"
    facts = {"version": 1, "engine": engine}
    require_fields(identity, {*facts, "tool_version", "dump_sha256", "restore_sha256"}, label)
    require_results({field: identity[field] for field in facts}, facts, label)
    for field in ("dump_sha256", "restore_sha256"):
        if not isinstance(identity[field], str) or not re.fullmatch(r"[0-9a-f]{64}", identity[field]):
            raise ValueError(f"The {label} has an invalid {field}.")
    version = identity["tool_version"]
    pattern = (r"[1-9][0-9]*\.(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*))?"
               if engine == "postgres" else r"[1-9][0-9]*\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)")
    if not isinstance(version, str) or len(version) > 128 or not re.fullmatch(pattern, version):
        raise ValueError(f"The {label} has an invalid tool_version.")
    return version


def verify_mysql_recovery(vendor, engine, platform, driver, protocol, label):
    facts = {
        "version": 1, "platform": platform, "flavor": engine, "driver_sha256": driver, "protocol": protocol,
        "outcome": "restored", "restored_tables": 2,
        "verified": ["schema", "rows", "constraints", "temporal_values", "source_preserved", "adjacent_preserved"],
        "rejected": ["occupied", "truncated_archive", "policy_denied", "replay"],
    }
    if type(protocol) is not int or protocol <= 0:
        raise ValueError(f"The {label} has an invalid protocol.")
    require_fields(vendor, {
        *facts, "tool_identity", "server_version", "client_tools", "archive_bytes", "backup_ms",
        "verified_backup_age_ms", "restore_complete_ms", "restore_verified_ms",
    }, label)
    require_results({field: vendor[field] for field in facts}, facts, label)
    verify_recovery_timing(vendor, label, server=True)
    version = verify_recovery_tool_identity(vendor["tool_identity"], engine, label)
    mysql = engine == "mysql"
    server = vendor["server_version"]
    family = r"8\.4" if mysql else r"11\.8"
    suffix = "" if mysql else "-MariaDB"
    server_pattern = rf"({family}\.(?:0|[1-9][0-9]*)){suffix}(?:[-+][-. A-Za-z0-9]+)?"
    observed = re.fullmatch(server_pattern, server) if isinstance(server, str) else None
    if not observed or observed[1] != version or (mysql and "mariadb" in server.lower()):
        raise ValueError(f"The {label} has a server_version inconsistent with its tool identity.")
    if platform == "win32" and not mysql and version != "11.8.10":
        raise ValueError(f"The {label} did not verify the pinned Windows MariaDB version.")
    tools = vendor["client_tools"]
    if not isinstance(tools, list) or len(tools) != 2:
        raise ValueError(f"The {label} must report the client and dump tool banners.")
    names = ("mysql", "mysqldump") if mysql else ("mariadb", "mariadb-dump")
    executable = r"(?:\.exe)?" if platform == "win32" else ""
    banner_version = (rf"Ver +{re.escape(version)}" if mysql else
                      rf"(?:from +|Ver +[0-9]+(?:\.[0-9]+)+ +Distrib +){re.escape(version)}-MariaDB")
    tail = r"(?:[ ,][ -~]*)?"
    for name, banner in zip(names, tools):
        pattern = rf"{name}{executable} +{banner_version}{tail}"
        if (not isinstance(banner, str) or len(banner) > 240 or not re.fullmatch(pattern, banner)
                or (mysql and "mariadb" in banner.lower())):
            raise ValueError(f"The {label} has an invalid {name} client_tools banner.")


def verify_sqlite_recovery(receipt, revision, app, test_executable):
    label = "SQLite recovery result"
    facts = {
        "version": 1, "source_revision": revision, "app_sha256": app,
        "test_executable_sha256": test_executable, "engine": "sqlite",
    }
    require_fields(receipt, {*facts, "server_version", "archive_bytes", "verified_backup_age_ms", "restore_complete_ms", "restore_verified_ms"}, label)
    require_results({field: receipt[field] for field in facts}, facts, label)
    if not isinstance(receipt["server_version"], str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", receipt["server_version"]):
        raise ValueError(f"The {label} has an invalid SQLite version.")
    verify_recovery_timing(receipt, label)


def verify_macos_portable_notarization(witness, postgres):
    label = "macOS portable notarization result"
    facts = {
        "version": 1, "status": "accepted",
        "app_sha256": postgres["client_tls"]["app_sha256"], "driver_sha256": postgres["driver_sha256"],
    }
    require_fields(witness, {*facts, "submission_id"}, label)
    require_results({field: witness[field] for field in facts}, facts, label)
    submission = witness["submission_id"]
    if not isinstance(submission, str) or not re.fullmatch(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", submission):
        raise ValueError(f"The {label} has an invalid submission_id.")


def verify_macos_mysql_client_tls(receipt, flavor, app, driver, protocol, label):
    require_results(receipt, {
        "version": 1, "flavor": flavor, "app_sha256": app, "driver_sha256": driver, "protocol": protocol,
        "verified": True, "state_untouched": True,
        "rejected": ["wrong_ca", "wrong_server_name", "wrong_password", "wrong_private_key", "missing_private_key"],
    }, label)


def verify_macos_sqlserver_connection_cancellation(receipt, app, driver, protocol, label):
    require_results(receipt, {
        "version": 1, "app_sha256": app, "driver_sha256": driver, "protocol": protocol,
        "encrypted_prelogin": True, "cancelled_without_login": True, "retry_reached_server": True,
    }, label)


def verify_macos(directory, reports, revision, *, expected_predecessor=None):
    database = load_receipt(reports / "macos-database-verification.json", revision)
    audit = load_receipt(reports / "macos-managed-audit-verification.json", revision, "github_sha")
    machine = load_receipt(reports / "macos-machine-audit-verification.json", revision)
    upgrade = load_receipt(reports / "macos-database-upgrade-verification.json", revision)
    scheduler = load_receipt(reports / "macos-database-launchagent-verification.json", revision)
    sqlite = load_receipt(reports / "macos-sqlite-recovery-verification.json", revision)
    if database["platform"] != "macos-arm64" or database["notarization_verified"] is not True:
        raise ValueError("The macOS receipt must cover a notarized Apple Silicon release.")
    dmg = database["dmg"]
    recovery = dmg["postgres_recovery"]
    application_version = upgrade.get("application_version")
    if release_version(application_version) is None:
        raise ValueError("The macOS database upgrade result has an invalid application version.")
    archive = archive_digest(directory, "*.dmg", dmg["archive_sha256"], name=f"Codeyard-{application_version}-macos-arm64.dmg")
    portable = database["portable"]
    portable_postgres = portable["postgres_recovery"]
    archive_digest(directory, "*.tar.gz", portable["archive_sha256"], name=f"codeyard-{application_version}-macos-arm64.tar.gz",
                   payload_hashes={"codeyard": portable_postgres["client_tls"]["app_sha256"],
                                   "codeyard-database-driver": portable_postgres["driver_sha256"]})
    for label, package in (("DMG", dmg), ("portable archive", portable)):
        postgres = package["postgres_recovery"]
        verify_postgres_recovery(postgres, "posix", f"macOS {label}")
        if postgres["protocol"] != recovery["protocol"]:
            raise ValueError("The macOS package receipts report different companion protocols.")
        verify_macos_sqlserver_connection_cancellation(
            package.get("sqlserver_connection_cancellation"), postgres["client_tls"]["app_sha256"],
            postgres["driver_sha256"], postgres["protocol"], f"macOS {label} SQL Server connection cancellation result",
        )
        for engine in ("mysql", "mariadb"):
            verify_mysql_recovery(package.get(f"{engine}_recovery"), engine, "darwin", postgres["driver_sha256"],
                                  postgres["protocol"], f"macOS {label} {engine} recovery result")
            verify_macos_mysql_client_tls(package.get(f"{engine}_client_tls"), engine, postgres["client_tls"]["app_sha256"],
                                          postgres["driver_sha256"], postgres["protocol"], f"macOS {label} {engine} client TLS result")
    verify_macos_portable_notarization(portable.get("notarization"), portable["postgres_recovery"])
    app = recovery["client_tls"]["app_sha256"]
    driver = recovery["driver_sha256"]
    if (machine["archive_sha256"] != archive or machine["app_sha256"] != app
            or audit["app_sha256"] != app or machine["driver_sha256"] != driver
            or audit["driver_sha256"] != driver or audit["native_protocol"] != recovery["protocol"]):
        raise ValueError("The macOS database and audit receipts cover different payloads.")
    verify_macos_machine_audit(machine, driver, recovery["protocol"])
    verify_macos_upgrade(upgrade, app, driver, archive, expected_predecessor)
    verify_macos_launchagent(scheduler, application_version, app, driver)
    verify_macos_managed_audit(audit)
    if machine["collector_sha256"] != audit["collector_sha256"]:
        raise ValueError("The macOS audit receipts cover different collector binaries.")
    verify_sqlite_recovery(sqlite, revision, app, audit["test_binary_sha256"])
    return dict(application_version=application_version, native_protocol=recovery["protocol"], app_sha256=app, driver_sha256=driver)


def verify_macos_managed_audit(audit):
    label = "macOS managed audit receipt"
    require_fields(audit, {
        "version", "github_sha", "app_sha256", "driver_sha256", "collector_sha256", "test_binary_sha256",
        "native_protocol", "postgres_version", "enrollment_document", "live_fixture",
    }, label)
    for field in ("collector_sha256", "test_binary_sha256"):
        if not isinstance(audit[field], str) or not re.fullmatch(r"[0-9a-f]{64}", audit[field]):
            raise ValueError(f"The {label} has an invalid {field}.")
    version = audit["postgres_version"]
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+(?:[ -][ -~]{1,100})?", version):
        raise ValueError(f"The {label} has an invalid postgres_version.")
    require_results(audit["enrollment_document"], {
        "scope": "staged_public_document",
        "state_unchanged": True,
        "valid": "configuration_valid",
        "inline_token": "configuration_invalid",
        "positional_array": "configuration_invalid",
        "duplicate_version": "configuration_invalid",
    }, "macOS managed audit enrollment document")
    live = audit.get("live_fixture")
    fleet = live.get("fleet") if isinstance(live, dict) else None
    if not isinstance(fleet, dict):
        raise ValueError("The macOS managed audit receipt is missing a fleet result object.")
    expected_fleet = {
        "installations": 2,
        "native_installations": 2,
        "cross_credentials_rejected": True,
        "offboarded_device_sequence": 8,
        "active_peer_initial_sequence": 2,
        "active_peer_final_sequence": 4,
        "active_peer_verified_writes": 2,
        "checkpoint_verified": True,
        "restored_checkpoint_verified": True,
        "restored_active_peer_head_verified": True,
        "restored_revoked_credential_rejected": True,
        "history_and_revocation_verified": True,
    }
    for field, expected in expected_fleet.items():
        if field not in fleet:
            raise ValueError(f"The macOS managed audit fleet result is missing {field}.")
        if type(fleet[field]) is not type(expected) or fleet[field] != expected:
            raise ValueError(f"The macOS managed audit fleet result has invalid {field}.")
    if fleet.keys() != expected_fleet.keys():
        raise ValueError("The macOS managed audit fleet result has unexpected fields.")
    facts = {
        "enrollment": "test_process_fixture", "database_transport": "postgresql_tls", "collector_transport": "https",
        "qualified_relation": "cmp_target.sql_write_rows", "verified_rows": 3,
        "dml_dispatches": ["UPDATE ONLY", "UPDATE ONLY", "INSERT INTO"],
        "lost_started": "write_not_dispatched", "lost_applied": "write_committed_and_receipt_reconciled",
        "stale_backup": "rejected", "heartbeat": "verified", "token_rotation": "verified", "offboarding": "verified",
        "untrusted_collector_ca_blocked": True,
    }
    label = "macOS managed audit live result"
    require_fields(live, {
        "fleet", "first_backup_ledger", "verified_final_ledger", "retention_cutover", "untrusted_collector_handshakes_rejected", *facts,
    }, label)
    require_results({field: live[field] for field in facts}, facts, label)
    rejected = live["untrusted_collector_handshakes_rejected"]
    if type(rejected) is not int or rejected < 2:
        raise ValueError(f"The {label} did not verify both untrusted collector handshakes.")
    for field, events in (("first_backup_ledger", 4), ("verified_final_ledger", 12)):
        require_results(live[field], {
            "version": 1, "installations": 2, "events": events, "started": events // 2, "terminal": events // 2,
        }, f"macOS managed audit {field}")
    require_results(live["retention_cutover"], {
        "erased_events": 12, "compacted_checkpoint_verified": True, "compacted_active_peer_head_verified": True,
        "compacted_revoked_credentials_rejected": True, "pre_expiry_startup_rejected": True, "backup_and_checkpoint_preserved": True,
    }, "macOS managed audit retention cutover")


def release_version(value, *, stable=False):
    if not isinstance(value, str):
        return None
    number = r"(?:0|[1-9][0-9]{0,9})"
    component = r"[0-9A-Za-z-]+"
    identifiers = rf"{component}(?:\.{component})*"
    match = re.fullmatch(rf"({number})\.({number})\.({number})(?:-({identifiers}))?(?:\+({identifiers}))?", value)
    if match is None or (stable and (match[4] is not None or match[5] is not None)):
        return None
    if match[4] is not None and any(part.isdecimal() and len(part) > 1 and part.startswith("0") for part in match[4].split(".")):
        return None
    version = tuple(int(match[index]) for index in range(1, 4))
    return version if all(part <= 2_147_483_647 for part in version) else None


def verify_windows_native_upgrade(windows, candidate, app, driver):
    upgrade = windows.get("native_upgrade")
    if not isinstance(upgrade, dict):
        raise ValueError("The Windows receipt is missing a native upgrade result object.")
    previous = windows.get("previous_version")
    previous_version = release_version(previous, stable=True)
    previous_digest = windows.get("previous_installer_sha256")
    if upgrade.get("status") == "pre_native_predecessor":
        if (upgrade.keys() != {"status"} or previous_version is None
                or previous not in PRE_NATIVE_WINDOWS_PREDECESSORS
                or previous_digest != PRE_NATIVE_WINDOWS_PREDECESSORS[previous]):
            raise ValueError("The Windows native upgrade exception requires an exact pinned pre-native predecessor.")
    elif upgrade.get("status") != "verified" or type(upgrade.get("version")) is not int or upgrade["version"] != 1:
        raise ValueError("The Windows native upgrade result has an invalid status or version.")
    elif previous_version is None or previous_version <= (0, 13, 2):
        raise ValueError("The Windows native upgrade requires a published native predecessor version.")
    elif (not isinstance(previous_digest, str) or not re.fullmatch(r"[0-9a-f]{64}", previous_digest)
          or previous_digest in PRE_NATIVE_WINDOWS_PREDECESSORS.values()):
        raise ValueError("The Windows native upgrade requires a distinct pinned native predecessor installer digest.")
    # The predecessor is a stable publication. An equal-core candidate is either
    # the same release (possibly with build metadata) or an earlier prerelease.
    if previous_version >= candidate:
        raise ValueError("The Windows upgrade requires a predecessor older than the application version.")
    if previous_digest == windows["installer_sha256"]:
        raise ValueError("The Windows upgrade requires a predecessor installer different from the candidate.")
    if upgrade["status"] == "pre_native_predecessor":
        return

    digests = ("previous_app_sha256", "previous_driver_sha256", "candidate_app_sha256", "candidate_driver_sha256")
    checks = ("prior_history_preserved", "prior_backup_preserved", "schedule_resumed_once", "active_profile_unchanged")
    if upgrade.keys() != {"status", "version", "scheduler", "saved_profile", "saved_sql", *digests, *checks}:
        raise ValueError("The Windows native upgrade result has missing or unexpected fields.")
    for field in digests:
        if not isinstance(upgrade[field], str) or not re.fullmatch(r"[0-9a-f]{64}", upgrade[field]):
            raise ValueError(f"The Windows native upgrade result has an invalid {field}.")
    if upgrade["candidate_app_sha256"] != app or upgrade["candidate_driver_sha256"] != driver:
        raise ValueError("The Windows native upgrade result covers a different candidate payload.")
    if upgrade["previous_app_sha256"] == app:
        raise ValueError("The Windows native upgrade requires a distinct predecessor app.")
    for field in checks:
        if upgrade[field] is not True:
            raise ValueError(f"The Windows native upgrade result did not verify {field}.")
    require_results(upgrade["scheduler"], {
        "version": 1,
        "previous_app_sha256": upgrade["previous_app_sha256"],
        "candidate_app_sha256": app,
        "registration_preserved": True,
        "prior_backup_preserved": True,
        "prior_history_preserved": True,
        "timed_runs": 2,
    }, "Windows native upgrade scheduler result")
    verify_native_upgrade_saved_profile(upgrade, "Windows")
    verify_native_upgrade_saved_sql(upgrade, "Windows")


WINDOWS_PAYLOADS = {"Codeyard.exe", "cyx.exe", "codeyard-exthost.exe", "codeyard-database-driver.exe"}
WINDOWS_VERIFIED = {
    "signed_portable_and_installed_payloads_match",
    "clean_per_user_install_and_uninstall",
    "per_user_upgrade_preserves_module_setting",
    "scheduled_sqlite_backup",
    "task_scheduler_install_repair_remove",
    "task_scheduler_after_in_place_upgrade",
    "managed_write_policy",
    "private_recovery_event",
    "installed_driver_cooperative_cancellation",
    "installed_app_postgres_client_tls",
    "windows_client_identity_credential_store",
    "saved_profile_credential_process_recovery",
    "managed_document_stability",
    "windows_machine_audit_and_write_policy",
    "windows_standard_user_machine_database",
    "mysql_family_recovery",
}


def verify_windows_receipt_digests(windows):
    digest = windows.get("test_executable_sha256")
    if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError("The Windows receipt has an invalid test_executable_sha256.")
    payload = windows.get("payload_sha256")
    require_fields(payload, WINDOWS_PAYLOADS, "Windows signed payload")
    for name, digest in payload.items():
        if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
            raise ValueError(f"The Windows signed payload has an invalid {name} digest.")
    return payload


def verify_postgres_recovery(recovery, platform, package):
    label = f"{package} PostgreSQL recovery result"
    facts = {
        "platform": platform,
        "verified": ["schema", "data", "constraints", "index", "view", "sequence", "private_destination"],
        "rejected": ["occupied", "truncated_archive", "insufficient_privileges", "replay"],
    }
    require_fields(recovery, {
        "server_version", "protocol", "driver_sha256", "archive_bytes", "backup_ms",
        "verified_backup_age_ms", "restore_complete_ms", "restore_verified_ms", "cancellation", "client_tls", "tool_identity", *facts,
    }, label)
    require_results({field: recovery[field] for field in facts}, facts, label)
    verify_recovery_timing(recovery, label, server=True)
    verify_recovery_tool_identity(recovery["tool_identity"], "postgres", label)
    if not isinstance(recovery["driver_sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", recovery["driver_sha256"]):
        raise ValueError(f"The {label} has an invalid driver_sha256.")
    if type(recovery["protocol"]) is not int or recovery["protocol"] <= 0:
        raise ValueError(f"The {label} has an invalid protocol.")
    version = recovery["server_version"]
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+(?:[ -][ -~]{1,100})?", version):
        raise ValueError(f"The {label} has an invalid server_version.")
    cancellation = recovery["cancellation"]
    signal = "Win32 event" if platform == "nt" else "SIGTERM"
    facts = {"signal": signal, "outcome": "unknown", "private_empty_destination": True}
    label = f"{package} PostgreSQL cancellation result"
    require_fields(cancellation, {"acknowledged_ms", *facts}, label)
    require_results({field: cancellation[field] for field in facts}, facts, label)
    if type(cancellation["acknowledged_ms"]) is not int or cancellation["acknowledged_ms"] < 0:
        raise ValueError(f"The {label} has an invalid acknowledged_ms.")
    client_tls = recovery["client_tls"]
    label = f"{package} app PostgreSQL client TLS result"
    facts = {
        "verified": True,
        "rejected": ["missing_private_key", "wrong_private_key", "wrong_password", "wrong_ca", "wrong_server_name"],
    }
    require_fields(client_tls, {*facts, "app_sha256"}, label)
    require_results({field: client_tls[field] for field in facts}, facts, label)
    if not isinstance(client_tls["app_sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", client_tls["app_sha256"]):
        raise ValueError(f"The {label} has an invalid app_sha256.")


def verify_windows_machine(machine, driver, protocol, test_executable):
    label = "Windows machine audit result"
    facts = {"version": 1, "collector_audit_events": 2, "machine_cleaned": True, "local_state_unchanged": True}
    require_fields(machine, {
        "app_sha256", "driver_sha256", "collector_sha256", "enrollment", "reviewed_write", "standard_user", "write_policy", *facts,
    }, label)
    require_results({field: machine[field] for field in facts}, facts, label)
    digest = machine["collector_sha256"]
    if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError(f"The {label} has an invalid collector_sha256.")
    require_results(machine["enrollment"], {
        "empty_machine": "not_configured",
        "public_document_only": "credential_unavailable",
        "wrong_account": "credential_unavailable",
        "wrong_token": "collector_unverified",
        "enrolled": "verified",
        "collector_offline": "collector_unverified",
        "collector_restarted": "verified",
        "offboarded": "collector_unverified",
        "credential_removed": "credential_unavailable",
        "machine_cleaned": "not_configured",
    }, "Windows machine audit enrollment result")

    reviewed = machine["reviewed_write"]
    label = "Windows reviewed SQL audit result"
    facts = {
        "execution_context": "same_source_app_test", "seed_test_sha256": test_executable, "driver_sha256": driver,
        "offline_blocked": True, "online_applied": True, "independent_rows_verified": True, "dispatches": 1,
    }
    require_fields(reviewed, {*facts, "collector_ledger"}, label)
    require_results({field: reviewed[field] for field in facts}, facts, label)
    require_results(reviewed["collector_ledger"], {
        "version": 1, "installations": 1, "events": 2, "started": 1, "terminal": 1,
    }, "Windows reviewed SQL audit ledger")
    verify_machine_policy(machine["write_policy"], driver, protocol, "Windows")


def verify_windows(directory, report, revision, *, expected_publisher, expected_predecessor=None):
    windows = load_receipt(report, revision)
    if windows["platform"] != "windows-x64":
        raise ValueError("The Windows receipt must cover an Authenticode-signed x64 release.")
    if windows.get("publisher") != expected_publisher:
        raise ValueError("The Windows receipt does not match the expected Authenticode publisher.")
    if expected_predecessor is not None and expected_predecessor != (
        windows.get("previous_version"), windows.get("previous_installer_sha256"),
    ):
        raise ValueError("The Windows receipt does not match the requested predecessor version and installer digest.")
    application_version = windows.get("application_version")
    candidate = release_version(application_version)
    if candidate is None:
        raise ValueError("The Windows receipt has an invalid application version.")
    name = f"Codeyard-{application_version}-windows-x64"
    payload = {file: digest.lower() for file, digest in verify_windows_receipt_digests(windows).items()}
    archive_digest(directory, "*.zip", windows["zip_sha256"], name=f"{name}.zip", payload_hashes=payload)
    installer = archive_digest(directory, "*-setup.exe", windows["installer_sha256"], name=f"{name}-setup.exe")
    require_results(windows.get("standard_user_setup"), {
        "version": 1,
        "installer_sha256": installer,
        "payload_sha256": payload,
        "standard_user": True,
        "per_user_registration_verified": True,
        "installed_payload_verified": True,
        "uninstalled": True,
        "account_and_profile_removed": True,
    }, "Windows standard-user Setup result")
    verified = windows.get("verified")
    if (not isinstance(verified, list) or len(verified) != len(WINDOWS_VERIFIED)
            or any(not isinstance(fact, str) for fact in verified) or set(verified) != WINDOWS_VERIFIED):
        raise ValueError("The Windows receipt is missing required installation and runtime checks or lists unexpected checks.")
    recovery = windows["postgres_recovery"]
    verify_postgres_recovery(recovery, "nt", "Windows")
    machine = windows["machine_database"]
    app = payload["Codeyard.exe"]
    driver = payload["codeyard-database-driver.exe"]
    if (recovery["client_tls"]["app_sha256"] != app or machine["app_sha256"] != app
            or recovery["driver_sha256"] != driver or machine["driver_sha256"] != driver
            or machine["write_policy"]["write_probe"]["native_protocol"] != recovery["protocol"]):
        raise ValueError("The Windows database and machine receipts cover different payloads.")
    for engine in ("mysql", "mariadb"):
        verify_mysql_recovery(windows.get(f"{engine}_recovery"), engine, "win32", driver, recovery["protocol"],
                              f"Windows {engine} recovery result")
    standard = machine.get("standard_user")
    if not isinstance(standard, dict):
        raise ValueError("The Windows machine receipt is missing a standard-user result object.")
    expected_standard = {
        "execution_context": "standard_local_user",
        "payload_verified": True,
        "machine_documents_read_only": True,
        "credential_isolation_verified": True,
        "credential_cleanup_verified": True,
        "profile_cleaned": True,
    }
    for field, expected in expected_standard.items():
        if field not in standard:
            raise ValueError(f"The Windows standard-user result is missing {field}.")
        if type(standard[field]) is not type(expected) or standard[field] != expected:
            raise ValueError(f"The Windows standard-user result has invalid {field}.")
    if "postgres_backup" not in standard:
        raise ValueError("The Windows standard-user result is missing postgres_backup.")
    if standard.keys() != {*expected_standard, "postgres_backup"}:
        raise ValueError("The Windows standard-user result has unexpected fields.")
    verify_windows_standard_user_postgres_backup(standard["postgres_backup"], windows["test_executable_sha256"])
    verify_sqlite_recovery(windows.get("sqlite_recovery"), revision, app, windows["test_executable_sha256"])
    require_results(windows.get("installed_saved_sql"), {
        "version": 1, "app_sha256": app, **SAVED_SQL_CHECKS,
    }, "Windows installed saved SQL result")
    require_results(windows.get("sqlserver_export_cancellation"), {
        "version": 1, "driver_sha256": driver, "test_executable_sha256": windows["test_executable_sha256"],
        "csv": True, "jsonl": True,
    }, "Windows SQL Server export cancellation result")
    verify_windows_machine(machine, driver, recovery["protocol"], windows["test_executable_sha256"])
    verify_windows_native_upgrade(windows, candidate, app, driver)
    return dict(application_version=application_version, native_protocol=recovery["protocol"], app_sha256=app, driver_sha256=driver)


def verify_windows_standard_user_postgres_backup(backup, test_executable):
    label = "Windows standard-user PostgreSQL backup result"
    facts = {
        "seed_test_sha256": test_executable,
        "archive_verified": True,
        "job_verified": True,
        "credential_cleanup_verified": True,
    }
    require_fields(backup, {*facts, "archive_sha256"}, label)
    require_results({field: backup[field] for field in facts}, facts, label)
    digest = backup["archive_sha256"]
    if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError(f"The {label} has an invalid archive_sha256.")


def load_pilot_device(path):
    try:
        flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0)
        with os.fdopen(os.open(path, flags), "rb") as source:
            if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
                raise ValueError("Expected a regular file.")
            data = source.read(PILOT_DEVICE_MAX_BYTES + 1)
        if len(data) > PILOT_DEVICE_MAX_BYTES:
            raise ValueError("Pilot device receipt exceeds the size bound.")
        receipt = json.loads(data.decode("utf-8"), object_pairs_hook=unique_fields)
    except (OSError, ValueError, RecursionError):
        raise ValueError("A pilot device receipt is unreadable or invalid JSON.") from None
    require_fields(receipt, {"version", "device", "platform", "source_revision", *PILOT_PAYLOAD_FIELDS}, "pilot device receipt")
    if (type(receipt["version"]) is not int or receipt["version"] != 1
            or not isinstance(receipt["device"], str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,31}", receipt["device"])
            or not isinstance(receipt["platform"], str) or receipt["platform"] not in PLATFORM_LABELS
            or release_version(receipt["application_version"]) is None
            or type(receipt["native_protocol"]) is not int or receipt["native_protocol"] <= 0
            or any(not isinstance(receipt[field], str) or not re.fullmatch(r"[0-9a-f]{64}", receipt[field])
                   for field in ("app_sha256", "driver_sha256"))
            or not isinstance(receipt["source_revision"], str) or not re.fullmatch(r"[0-9a-f]{40}", receipt["source_revision"])):
        raise ValueError("A pilot device receipt has an invalid identity or payload field.")
    return receipt


def verify_pilot_devices(paths, revision, platforms):
    aliases = set()
    for path in paths:
        receipt = load_pilot_device(path)
        alias = receipt["device"]
        if alias in aliases:
            raise ValueError("Pilot device aliases must be distinct.")
        aliases.add(alias)
        if receipt["source_revision"] != revision:
            raise ValueError("A pilot device receipt belongs to a different source revision.")
        verified = platforms.get(receipt["platform"])
        if verified is None:
            raise ValueError("A pilot device platform has no verified signed release receipt.")
        if any(receipt[field] != verified[field] for field in PILOT_PAYLOAD_FIELDS):
            raise ValueError("A pilot device payload does not match its verified signed release.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist", type=Path, required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--application-version", help="expected application version for every supplied platform")
    parser.add_argument("--native-protocol", type=int, help="expected companion protocol for every supplied platform")
    parser.add_argument("--macos-reports", type=Path)
    parser.add_argument("--macos-previous-version", help="expected stable macOS predecessor version")
    parser.add_argument("--macos-previous-sha256", help="expected macOS predecessor DMG SHA-256")
    parser.add_argument("--windows-report", type=Path)
    parser.add_argument("--sqlserver-report", type=Path, help="live SQL Server 2022 acceptance receipt from the candidate run")
    parser.add_argument("--windows-expected-publisher", help="exact configured Authenticode certificate subject")
    parser.add_argument("--windows-previous-version", help="expected stable Windows predecessor version")
    parser.add_argument("--windows-previous-sha256", help="expected Windows predecessor installer SHA-256")
    parser.add_argument("--pilot-device", action="append", type=Path, default=[], help="pilot device receipt, supplied twice when checking deployment")
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9a-f]{40}", args.revision):
        parser.error("--revision must be a full Git commit SHA")
    if args.application_version is not None and release_version(args.application_version) is None:
        parser.error("--application-version must be a valid release version")
    if args.native_protocol is not None and args.native_protocol <= 0:
        parser.error("--native-protocol must be a positive integer")
    if args.sqlserver_report is not None and args.native_protocol is None:
        parser.error("--sqlserver-report requires --native-protocol")
    if args.macos_reports is None and args.windows_report is None:
        parser.error("provide at least one signed platform receipt")
    if len(args.pilot_device) not in (0, 2):
        parser.error("--pilot-device must be supplied exactly twice when checking deployment")
    publisher = args.windows_expected_publisher
    if args.windows_report is not None:
        if not publisher or publisher != publisher.strip():
            parser.error("--windows-report requires --windows-expected-publisher with the exact configured subject")
    elif publisher is not None:
        parser.error("--windows-expected-publisher requires --windows-report")
    macos_predecessor = None
    if args.macos_previous_version is not None or args.macos_previous_sha256 is not None:
        if (release_version(args.macos_previous_version, stable=True) is None or args.macos_previous_sha256 is None
                or not re.fullmatch(r"[0-9a-f]{64}", args.macos_previous_sha256)):
            parser.error("provide both macOS predecessor flags with a stable version and a lowercase SHA-256 digest")
        if args.macos_reports is None:
            parser.error("macOS predecessor flags require --macos-reports")
        macos_predecessor = (args.macos_previous_version, args.macos_previous_sha256)
    previous_version = args.windows_previous_version
    previous_digest = args.windows_previous_sha256
    expected_predecessor = None
    if previous_version is not None or previous_digest is not None:
        if (release_version(previous_version, stable=True) is None or previous_digest is None
                or not re.fullmatch(r"[0-9a-f]{64}", previous_digest)):
            parser.error("provide both Windows predecessor flags with a stable version and a lowercase SHA-256 digest")
        if args.windows_report is None:
            parser.error("Windows predecessor flags require --windows-report")
        expected_predecessor = (previous_version, previous_digest)
    try:
        if args.sqlserver_report is not None:
            verify_sqlserver(args.sqlserver_report, args.revision, args.native_protocol)
        platforms = {}
        if args.macos_reports is not None:
            platforms["macos-arm64"] = verify_macos(args.dist, args.macos_reports, args.revision, expected_predecessor=macos_predecessor)
        if args.windows_report is not None:
            platforms["windows-x64"] = verify_windows(args.dist, args.windows_report, args.revision,
                                                      expected_publisher=publisher, expected_predecessor=expected_predecessor)
        for platform, payload in platforms.items():
            label = PLATFORM_LABELS[platform]
            if args.application_version is not None and payload["application_version"] != args.application_version:
                raise ValueError(f"The {label} receipt does not match the expected application version.")
            if args.native_protocol is not None and payload["native_protocol"] != args.native_protocol:
                raise ValueError(f"The {label} receipt does not match the expected native protocol.")
        if len(platforms) == 2:
            macos, windows = platforms["macos-arm64"], platforms["windows-x64"]
            if macos["application_version"] != windows["application_version"]:
                raise ValueError("The platform receipts cover different application versions.")
            if macos["native_protocol"] != windows["native_protocol"]:
                raise ValueError("The platform receipts report different companion protocols.")
        verify_pilot_devices(args.pilot_device, args.revision, platforms)
    except (OSError, AttributeError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"Database release evidence verification failed: {error}\n")
    print(f"Signed Database Manager receipts match the release archives for {args.revision}.")
    if args.sqlserver_report is not None:
        print(f"Live SQL Server 2022 acceptance matches the revision and companion protocol for {args.revision}.")
    if args.pilot_device:
        print("Both pilot device payloads match the verified signed packages.")


if __name__ == "__main__":
    main()
