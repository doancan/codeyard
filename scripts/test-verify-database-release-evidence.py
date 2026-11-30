#!/usr/bin/env python3
"""Regression tests for binding release archives to Database Manager receipts."""

import hashlib
from io import BytesIO
import json
from pathlib import Path
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
import warnings
import zipfile


VERIFIER = Path(__file__).resolve().with_name("verify-database-release-evidence.py")
REVISION = "0123456789abcdef0123456789abcdef01234567"
OTHER_REVISION = "a" * 40
PROTOCOL = 32
DATABASE = "macos-database-verification.json"
MANAGED_AUDIT = "macos-managed-audit-verification.json"
MACHINE_AUDIT = "macos-machine-audit-verification.json"
MACOS_UPGRADE = "macos-database-upgrade-verification.json"
MACOS_LAUNCHAGENT = "macos-database-launchagent-verification.json"
MACOS_SQLITE = "macos-sqlite-recovery-verification.json"
WINDOWS = "windows-database-verification.json"
APPLICATION_VERSION = "0.13.4"
MAC_PORTABLE_PAYLOADS = {"codeyard": b"portable app", "codeyard-database-driver": b"portable driver"}
MAC_AUDIT_COLLECTOR = b"macOS audit receiver"
WINDOWS_PAYLOADS = {"Codeyard.exe": b"windows app", "codeyard-database-driver.exe": b"windows driver",
                    "cyx.exe": b"Windows cyx", "codeyard-exthost.exe": b"Windows extension host"}


def sha(contents):
    return hashlib.sha256(contents).hexdigest()


def archive_bytes(name, files, *, windows, extra=()):
    storage = BytesIO()
    root = name.removesuffix(".zip" if windows else ".tar.gz")
    if windows:
        with zipfile.ZipFile(storage, "w") as archive:
            archive.writestr(root + "/", b"")
            for path, data in files.items():
                archive.writestr(f"{root}/{path}", data)
            with warnings.catch_warnings():
                warnings.filterwarnings("ignore", message="Duplicate name:", category=UserWarning)
                for member, data in extra:
                    archive.writestr(member, data)
    else:
        with tarfile.open(fileobj=storage, mode="w:gz") as archive:
            directory = tarfile.TarInfo(root)
            directory.type = tarfile.DIRTYPE
            archive.addfile(directory)
            for path, data in files.items():
                member = tarfile.TarInfo(f"{root}/{path}")
                member.size = len(data)
                archive.addfile(member, BytesIO(data))
            for member, data in extra:
                member.size = len(data)
                archive.addfile(member, BytesIO(data))
    return storage.getvalue()


def saved_profile_receipt(previous_app, candidate_app):
    return {
        "version": 1, "previous_app_sha256": previous_app, "candidate_app_sha256": candidate_app,
        "profile_preserved": True, "same_credential_reused": True, "verified_backups": 2,
        "credential_removed": True,
    }


def saved_sql_checks():
    return {
        "library_preserved": True, "query_reopened": True, "query_executed": True,
        "other_database_isolated": True, "unsaved_draft_excluded": True,
    }


def saved_sql_receipt(previous_app, candidate_app):
    return {
        "version": 1, "previous_app_sha256": previous_app, "candidate_app_sha256": candidate_app,
        **saved_sql_checks(),
    }


def recovery_timing():
    return {
        "archive_bytes": 1024, "verified_backup_age_ms": 110,
        "restore_complete_ms": 120, "restore_verified_ms": 210,
    }


def sqlite_recovery(app, test_binary):
    return {
        "version": 1, "source_revision": REVISION, "app_sha256": app,
        "test_executable_sha256": test_binary, "engine": "sqlite",
        "server_version": "3.54.0", **recovery_timing(),
    }


def tool_identity(engine, version):
    return {
        "version": 1, "engine": engine, "tool_version": version,
        "dump_sha256": sha(f"{engine} dump executable".encode()),
        "restore_sha256": sha(f"{engine} restore executable".encode()),
    }


def vendor_recovery(flavor, platform, driver, *, version=None):
    executable = ".exe" if platform == "win32" else ""
    if flavor == "mysql":
        version = version or "8.4.13"
        server = version
        tools = [
            f"mysql{executable}  Ver {version} for arm64 or x64",
            f"mysqldump{executable}  Ver {version} for arm64 or x64",
        ]
    else:
        version = version or "11.8.10"
        server = f"{version}-MariaDB"
        tools = [
            f"mariadb{executable} from {server}, client 15.2 for osx10.23 (arm64) using EditLine wrapper",
            f"mariadb-dump{executable}  Ver 10.20 Distrib {server}, for Win64 (AMD64)",
        ]
    return {
        "version": 1, "platform": platform, "flavor": flavor, "driver_sha256": driver, "protocol": PROTOCOL,
        "tool_identity": tool_identity(flavor, version), "server_version": server, "client_tools": tools,
        "outcome": "restored", "restored_tables": 2, "backup_ms": 40, **recovery_timing(),
        "verified": ["schema", "rows", "constraints", "temporal_values", "source_preserved", "adjacent_preserved"],
        "rejected": ["occupied", "truncated_archive", "policy_denied", "replay"],
    }


def mac_archive(data, app, driver):
    flavors = ("mysql", "mariadb")
    return {
        "archive_sha256": sha(data),
        "postgres_recovery": postgres_recovery(app, driver, "posix", "17.11 (Homebrew)", "18.7"),
        "sqlserver_connection_cancellation": {
            "version": 1, "app_sha256": app, "driver_sha256": driver, "protocol": PROTOCOL,
            "encrypted_prelogin": True, "cancelled_without_login": True, "retry_reached_server": True,
        },
        **{f"{flavor}_recovery": vendor_recovery(flavor, "darwin", driver) for flavor in flavors},
        **{f"{flavor}_client_tls": {
            "version": 1, "flavor": flavor, "app_sha256": app, "driver_sha256": driver, "protocol": PROTOCOL,
            "verified": True, "state_untouched": True,
            "rejected": ["wrong_ca", "wrong_server_name", "wrong_password", "wrong_private_key", "missing_private_key"],
        } for flavor in flavors},
    }


def mac_machine(dmg, app, driver):
    return {
        "version": 1, "source_revision": REVISION, "archive_sha256": sha(dmg), "app_sha256": app, "driver_sha256": driver,
        "collector_sha256": sha(MAC_AUDIT_COLLECTOR),
        "collector_audit_events": 0, "local_state_unchanged": True, "machine_cleaned": True, "keychain_restored": True,
        "statuses": {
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
        },
        "write_policy": {
            "statuses": {
                "empty_machine_policy": "not_configured",
                "installed_machine_policy": "managed",
                "after_stale_policy_replacement": "managed",
                "narrowed_machine_policy": "managed",
                "machine_policy_cleaned": "not_configured",
            },
            "initial_sha256": sha(b"initial policy"),
            "narrowed_sha256": sha(b"narrowed policy"),
            "stale_replacement": "rejected",
            "write_probe": {
                "version": 1, "driver_sha256": driver, "native_protocol": PROTOCOL, "postgres_version": "17.9 (Homebrew)",
                "source": "machine_policy", "transport": "postgresql_tls", "environment": "staging",
                "allowed_update": "applied", "narrowed_pending_update": "policy_denied",
                "narrowed_read_verified": True, "retained_endpoint_write_verified": True,
                "independent_rows_verified": True, "dml_dispatches": ["UPDATE ONLY"],
            },
        },
    }


def postgres_recovery(app, driver, platform, server, tool_version):
    signal = "Win32 event" if platform == "nt" else "SIGTERM"
    return {
        "platform": platform, "server_version": server, "protocol": PROTOCOL, "driver_sha256": driver,
        "tool_identity": tool_identity("postgres", tool_version),
        "backup_ms": 40, **recovery_timing(),
        "verified": ["schema", "data", "constraints", "index", "view", "sequence", "private_destination"],
        "rejected": ["occupied", "truncated_archive", "insufficient_privileges", "replay"],
        "cancellation": {"signal": signal, "acknowledged_ms": 45, "outcome": "unknown", "private_empty_destination": True},
        "client_tls": {
            "verified": True,
            "rejected": ["missing_private_key", "wrong_private_key", "wrong_password", "wrong_ca", "wrong_server_name"],
            "app_sha256": app,
        },
    }


def windows_machine(app, driver):
    return {
        "version": 1, "app_sha256": app, "driver_sha256": driver, "collector_sha256": sha(b"Windows audit receiver"),
        "collector_audit_events": 2, "local_state_unchanged": True, "machine_cleaned": True,
        "reviewed_write": {
            "execution_context": "same_source_app_test", "seed_test_sha256": sha(b"Windows tests"), "driver_sha256": driver,
            "offline_blocked": True, "online_applied": True, "independent_rows_verified": True, "dispatches": 1,
            "collector_ledger": {"version": 1, "installations": 1, "events": 2, "started": 1, "terminal": 1},
        },
        "enrollment": {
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
        },
        "write_policy": {
            "statuses": {
                "empty_machine_policy": "not_configured",
                "installed_machine_policy": "managed",
                "after_stale_policy_replacement": "managed",
                "narrowed_machine_policy": "managed",
                "machine_policy_cleaned": "not_configured",
            },
            "initial_sha256": sha(b"initial Windows policy"),
            "narrowed_sha256": sha(b"narrowed Windows policy"),
            "stale_replacement": "rejected",
            "write_probe": {
                "version": 1, "driver_sha256": driver, "native_protocol": PROTOCOL, "postgres_version": "16.9",
                "source": "machine_policy", "transport": "postgresql_tls", "environment": "staging",
                "allowed_update": "applied", "narrowed_pending_update": "policy_denied",
                "narrowed_read_verified": True, "retained_endpoint_write_verified": True,
                "independent_rows_verified": True, "dml_dispatches": ["UPDATE ONLY"],
            },
        },
        "standard_user": {
            "execution_context": "standard_local_user",
            "payload_verified": True,
            "machine_documents_read_only": True,
            "credential_isolation_verified": True,
            "credential_cleanup_verified": True,
            "profile_cleaned": True,
            "postgres_backup": {
                "archive_sha256": sha(b"scheduled PostgreSQL backup"),
                "seed_test_sha256": sha(b"Windows tests"),
                "archive_verified": True,
                "job_verified": True,
                "credential_cleanup_verified": True,
            },
        },
    }


class ReleaseEvidenceTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="codeyard-release-evidence-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.dist = self.root / "dist"
        self.reports = self.root / "reports"
        self.dist.mkdir()
        self.reports.mkdir()
        portable_name = f"codeyard-{APPLICATION_VERSION}-macos-arm64.tar.gz"
        windows_name = f"Codeyard-{APPLICATION_VERSION}-windows-x64.zip"
        self.archives = {
            f"Codeyard-{APPLICATION_VERSION}-macos-arm64.dmg": b"candidate dmg bytes",
            portable_name: archive_bytes(portable_name, {**MAC_PORTABLE_PAYLOADS, "licenses/notice.txt": b"notice"}, windows=False),
            windows_name: archive_bytes(windows_name, {**WINDOWS_PAYLOADS, "licenses/notice.txt": b"notice"}, windows=True),
            f"Codeyard-{APPLICATION_VERSION}-windows-x64-setup.exe": b"candidate windows installer bytes",
        }
        for name, data in self.archives.items():
            (self.dist / name).write_bytes(data)
        dmg, portable, windows_zip, windows_setup = self.archives.values()
        mac_app, mac_driver, portable_app, portable_driver, win_app, win_driver = map(sha, (
            b"mac app", b"mac driver", *MAC_PORTABLE_PAYLOADS.values(),
            WINDOWS_PAYLOADS["Codeyard.exe"], WINDOWS_PAYLOADS["codeyard-database-driver.exe"],
        ))
        self.documents = {
            DATABASE: {
                "version": 1, "source_revision": REVISION, "platform": "macos-arm64", "notarization_verified": True,
                "dmg": mac_archive(dmg, mac_app, mac_driver),
                "portable": mac_archive(portable, portable_app, portable_driver),
            },
            MANAGED_AUDIT: {
                "version": 1, "github_sha": REVISION, "app_sha256": mac_app, "driver_sha256": mac_driver, "native_protocol": PROTOCOL,
                "collector_sha256": sha(MAC_AUDIT_COLLECTOR), "test_binary_sha256": sha(b"live test binary"),
                "postgres_version": "17.11 (Homebrew)",
                "enrollment_document": {
                    "scope": "staged_public_document", "state_unchanged": True, "valid": "configuration_valid",
                    "inline_token": "configuration_invalid", "positional_array": "configuration_invalid",
                    "duplicate_version": "configuration_invalid",
                },
                "live_fixture": {
                    "enrollment": "test_process_fixture", "database_transport": "postgresql_tls", "collector_transport": "https",
                    "qualified_relation": "cmp_target.sql_write_rows", "verified_rows": 3,
                    "dml_dispatches": ["UPDATE ONLY", "UPDATE ONLY", "INSERT INTO"],
                    "lost_started": "write_not_dispatched", "lost_applied": "write_committed_and_receipt_reconciled",
                    "stale_backup": "rejected", "heartbeat": "verified", "token_rotation": "verified", "offboarding": "verified",
                    "untrusted_collector_ca_blocked": True, "untrusted_collector_handshakes_rejected": 2,
                    "first_backup_ledger": {"version": 1, "installations": 2, "events": 4, "started": 2, "terminal": 2},
                    "verified_final_ledger": {"version": 1, "installations": 2, "events": 12, "started": 6, "terminal": 6},
                    "retention_cutover": {
                        "erased_events": 12, "compacted_checkpoint_verified": True, "compacted_active_peer_head_verified": True,
                        "compacted_revoked_credentials_rejected": True, "pre_expiry_startup_rejected": True, "backup_and_checkpoint_preserved": True,
                    },
                    "fleet": {
                        "installations": 2, "native_installations": 2, "cross_credentials_rejected": True, "offboarded_device_sequence": 8,
                        "active_peer_initial_sequence": 2, "active_peer_final_sequence": 4, "active_peer_verified_writes": 2, "checkpoint_verified": True,
                        "restored_checkpoint_verified": True, "restored_active_peer_head_verified": True,
                        "restored_revoked_credential_rejected": True,
                        "history_and_revocation_verified": True,
                    },
                },
            },
            MACHINE_AUDIT: mac_machine(dmg, mac_app, mac_driver),
            MACOS_UPGRADE: {
                "version": 1, "source_revision": REVISION, "previous_version": "0.13.2",
                "previous_archive_sha256": "f28dc8ba6e150627d5c766cb578855e14a98f78fbaf00e4823bc66367e9fb48f",
                "application_version": APPLICATION_VERSION, "archive_sha256": sha(dmg), "app_sha256": mac_app, "driver_sha256": mac_driver,
                "checks": {
                    "profile_settings_preserved": True, "active_profile_preserved": True,
                    "recovery_catalog_preserved": True, "module_gate_verified": True, "companion_verified": True,
                },
            },
            MACOS_LAUNCHAGENT: {
                "version": 1, "source_revision": REVISION, "application_version": APPLICATION_VERSION,
                "app_sha256": mac_app, "driver_sha256": mac_driver,
                "checks": {
                    "registered": True, "idempotent": True, "timed_sqlite_backup": True,
                    "backup_integrity_verified": True, "repaired": True, "unregistered": True,
                },
            },
            MACOS_SQLITE: sqlite_recovery(mac_app, sha(b"live test binary")),
            WINDOWS: {
                "version": 1, "source_revision": REVISION, "application_version": APPLICATION_VERSION,
                "platform": "windows-x64", "publisher": "CN=Codeyard Test Publisher",
                "zip_sha256": sha(windows_zip), "installer_sha256": sha(windows_setup),
                "payload_sha256": {
                    "Codeyard.exe": win_app.upper(), "codeyard-database-driver.exe": win_driver.upper(),
                    "cyx.exe": sha(b"Windows cyx").upper(), "codeyard-exthost.exe": sha(b"Windows extension host").upper(),
                },
                "standard_user_setup": {
                    "version": 1, "installer_sha256": sha(windows_setup),
                    "payload_sha256": {name: sha(data) for name, data in WINDOWS_PAYLOADS.items()},
                    "standard_user": True, "per_user_registration_verified": True,
                    "installed_payload_verified": True, "uninstalled": True, "account_and_profile_removed": True,
                },
                "test_executable_sha256": sha(b"Windows tests"),
                "verified": [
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
                ],
                "previous_version": "0.13.3",
                "previous_installer_sha256": sha(b"older native installer"),
                "native_upgrade": {
                    "status": "verified", "version": 1,
                    "previous_app_sha256": sha(b"older native app"), "previous_driver_sha256": sha(b"older native driver"),
                    "candidate_app_sha256": win_app, "candidate_driver_sha256": win_driver,
                    "prior_history_preserved": True, "prior_backup_preserved": True,
                    "schedule_resumed_once": True, "active_profile_unchanged": True,
                    "scheduler": {
                        "version": 1, "previous_app_sha256": sha(b"older native app"), "candidate_app_sha256": win_app,
                        "registration_preserved": True, "prior_backup_preserved": True, "prior_history_preserved": True,
                        "timed_runs": 2,
                    },
                    "saved_profile": saved_profile_receipt(sha(b"older native app"), win_app),
                    "saved_sql": saved_sql_receipt(sha(b"older native app"), win_app),
                },
                "postgres_recovery": postgres_recovery(win_app, win_driver, "nt", "16.9", "16.9"),
                "sqlite_recovery": sqlite_recovery(win_app, sha(b"Windows tests")),
                "installed_saved_sql": {"version": 1, "app_sha256": win_app, **saved_sql_checks()},
                "sqlserver_export_cancellation": {
                    "version": 1, "driver_sha256": win_driver, "test_executable_sha256": sha(b"Windows tests"),
                    "csv": True, "jsonl": True,
                },
                **{f"{flavor}_recovery": vendor_recovery(flavor, "win32", win_driver) for flavor in ("mysql", "mariadb")},
                "machine_database": windows_machine(win_app, win_driver),
            },
        }
        self.documents[DATABASE]["portable"]["notarization"] = {
            "version": 1, "status": "accepted", "submission_id": "a11ce000-8717-48d4-b736-10d8e68266b5",
            "app_sha256": portable_app, "driver_sha256": portable_driver,
        }
        for name in self.documents:
            self.write_receipt(name)

    def write_receipt(self, name):
        (self.reports / name).write_text(json.dumps(self.documents[name]), encoding="utf-8")

    def rewrite_payload_archive(self, name, files, *, windows, extra=()):
        data = archive_bytes(name, files, windows=windows, extra=extra)
        (self.dist / name).write_bytes(data)
        if windows:
            self.documents[WINDOWS]["zip_sha256"] = sha(data)
            self.write_receipt(WINDOWS)
        else:
            self.documents[DATABASE]["portable"]["archive_sha256"] = sha(data)
            self.write_receipt(DATABASE)

    def run_verifier(self, *, macos=True, windows=True, revision=REVISION, predecessor_flags=(),
                     windows_publisher="CN=Codeyard Test Publisher", application_version=None, native_protocol=None,
                     pilot_devices=(), sqlserver_report=None):
        command = [sys.executable, "-I", "-B", str(VERIFIER), "--dist", str(self.dist), "--revision", revision]
        if application_version is not None:
            command.extend(("--application-version", application_version))
        if native_protocol is not None:
            command.extend(("--native-protocol", str(native_protocol)))
        if sqlserver_report is not None:
            command.extend(("--sqlserver-report", str(sqlserver_report)))
        for path in pilot_devices:
            command.extend(("--pilot-device", str(path)))
        if macos:
            command.extend(("--macos-reports", str(self.reports)))
        if windows:
            command.extend(("--windows-report", str(self.reports / WINDOWS)))
            if windows_publisher is not None:
                command.extend(("--windows-expected-publisher", windows_publisher))
        command.extend(predecessor_flags)
        return subprocess.run(command, capture_output=True, text=True, timeout=10)

    def reject(self, expected, **arguments):
        result = self.run_verifier(**arguments)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertIn(expected, result.stderr)

    def change_receipt_field(self, name, keys, replacement, error, **arguments):
        target = self.documents[name]
        for key in keys[:-1]:
            target = target[key]
        key = keys[-1]
        prior = target[key]
        target[key] = replacement
        self.write_receipt(name)
        try:
            self.reject(error, **arguments)
        finally:
            target[key] = prior
            self.write_receipt(name)

    def test_accepts_both_platforms(self):
        result = self.run_verifier(application_version=APPLICATION_VERSION, native_protocol=PROTOCOL)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertEqual(result.stdout, f"Signed Database Manager receipts match the release archives for {REVISION}.\n")

    def test_binds_live_sqlserver_acceptance_to_the_release(self):
        path = self.reports / "sqlserver-database-verification.json"
        arguments = dict(native_protocol=PROTOCOL, sqlserver_report=path)
        self.reject(path.name, **arguments)
        receipt = dict(version=2, source_revision=REVISION, native_protocol=PROTOCOL, sql_server_build="16.0.4000.1",
                       driver_sha256=sha(b"Linux companion"), desktop_tests_sha256=sha(b"Linux desktop tests"),
                       engine_read_cancellation=True, engine_export_cancellation=True, managed_desktop_edit=True,
                       atomic_same_row_edit=True, engine_encrypted_cancellation=True, desktop_saved_tls_rollover=True,
                       trigger_drift_refused=True,
                       select_checks={"range_predicate_cases": {"matching": 13, "rejected": 8},
                                      "offset_fetch_cases": {"matching": 11, "rejected": 8}})
        path.write_text(json.dumps(receipt), encoding="utf-8")
        result = self.run_verifier(**arguments)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Live SQL Server 2022 acceptance matches", result.stdout)
        for field, value, message in (
            ("version", 1, "Unsupported receipt version"),
            ("source_revision", "c" * 40, "different source revision"),
            ("native_protocol", PROTOCOL + 1, "different companion protocol"),
            ("sql_server_build", "15.0.4000.1", "SQL Server 2022 build"),
            ("desktop_tests_sha256", "wrong", "invalid executable digest"),
            ("engine_read_cancellation", False, "does not confirm every required check"),
            ("engine_export_cancellation", 1, "does not confirm every required check"),
            ("managed_desktop_edit", None, "does not confirm every required check"),
            ("atomic_same_row_edit", False, "does not confirm every required check"),
            ("engine_encrypted_cancellation", False, "does not confirm every required check"),
            ("desktop_saved_tls_rollover", 1, "does not confirm every required check"),
            ("trigger_drift_refused", False, "does not confirm every required check"),
            ("select_checks", {"range_predicate_cases": {"matching": 13, "rejected": 8}}, "missing required SELECT suites"),
            ("select_checks", {**receipt["select_checks"], "range_predicate_cases": {"matching": 12, "rejected": 8}},
             "incomplete SELECT coverage for range_predicate_cases"),
            ("select_checks", {**receipt["select_checks"], "offset_fetch_cases": {"matching": 11, "rejected": True}},
             "incomplete SELECT coverage for offset_fetch_cases"),
            ("request_sql", "", "fields are incomplete or unexpected"),
        ):
            with self.subTest(field=field):
                path.write_text(json.dumps({**receipt, field: value}), encoding="utf-8")
                self.reject(message, **arguments)
        for field in ("atomic_same_row_edit", "engine_encrypted_cancellation", "desktop_saved_tls_rollover",
                      "trigger_drift_refused", "select_checks"):
            with self.subTest(missing=field):
                incomplete = dict(receipt)
                del incomplete[field]
                path.write_text(json.dumps(incomplete), encoding="utf-8")
                self.reject("fields are incomplete or unexpected", **arguments)
        path.write_text(json.dumps(receipt)[:-1] + ', "engine_export_cancellation": true}', encoding="utf-8")
        self.reject("Duplicate receipt field", **arguments)

    def test_requires_windows_sqlserver_cancellation_for_both_formats_and_exact_payload(self):
        field = "sqlserver_export_cancellation"
        receipt = self.documents[WINDOWS].pop(field)
        self.write_receipt(WINDOWS)
        self.reject("Windows SQL Server export cancellation result", macos=False)
        for key, value in (
            ("version", True),
            ("driver_sha256", sha(b"different installed driver")),
            ("test_executable_sha256", sha(b"different Windows test executable")),
            ("csv", False),
            ("jsonl", 1),
            ("additional_field", True),
        ):
            with self.subTest(key=key):
                self.documents[WINDOWS][field] = {**receipt, key: value}
                self.write_receipt(WINDOWS)
                self.reject("Windows SQL Server export cancellation result", macos=False)

    def test_requires_windows_installed_saved_sql_bound_to_the_candidate(self):
        field = "installed_saved_sql"
        label = "Windows installed saved SQL result"
        receipt = self.documents[WINDOWS].pop(field)
        self.write_receipt(WINDOWS)
        self.reject(f"{label} has missing or unexpected fields", macos=False)
        self.documents[WINDOWS][field] = receipt
        for missing in receipt:
            with self.subTest(missing=missing):
                reduced = {key: value for key, value in receipt.items() if key != missing}
                self.change_receipt_field(WINDOWS, (field,), reduced, f"{label} has missing or unexpected fields", macos=False)
        self.change_receipt_field(WINDOWS, (field,), {**receipt, "unrelated": True},
                                  f"{label} has missing or unexpected fields", macos=False)
        wrong = {"version": True, "app_sha256": sha(b"different Codeyard app"),
                 **{check: 1 for check in saved_sql_checks()}}
        for key, value in wrong.items():
            with self.subTest(key=key):
                self.change_receipt_field(WINDOWS, (field, key), value, f"{label} did not verify {key}", macos=False)
        self.change_receipt_field(WINDOWS, (field, "query_executed"), False, f"{label} did not verify query_executed", macos=False)

    def test_requires_standard_user_setup_to_verify_the_signed_windows_packages(self):
        field = "standard_user_setup"
        label = "Windows standard-user Setup result"
        receipt = self.documents[WINDOWS].pop(field)
        self.write_receipt(WINDOWS)
        self.reject(f"{label} has missing or unexpected fields", macos=False)
        self.documents[WINDOWS][field] = receipt
        self.change_receipt_field(WINDOWS, (field,), {**receipt, "unexpected": True},
                                  f"{label} has missing or unexpected fields", macos=False)
        for check in ("standard_user", "per_user_registration_verified", "installed_payload_verified",
                      "uninstalled", "account_and_profile_removed"):
            with self.subTest(check=check):
                self.change_receipt_field(WINDOWS, (field, check), False, f"{label} did not verify {check}", macos=False)
        self.change_receipt_field(WINDOWS, (field, "version"), True, f"{label} did not verify version", macos=False)
        self.change_receipt_field(WINDOWS, (field, "uninstalled"), 1, f"{label} did not verify uninstalled", macos=False)
        self.change_receipt_field(WINDOWS, (field, "installer_sha256"), sha(b"different Setup"),
                                  f"{label} did not verify installer_sha256", macos=False)
        payloads = receipt["payload_sha256"]
        for payload in (
            {**payloads, "cyx.exe": sha(b"different installed executable")},
            {**payloads, "cyx.exe": payloads["cyx.exe"].upper()},
            {name: digest for name, digest in payloads.items() if name != "cyx.exe"},
            {**payloads, "unrecognized.exe": sha(b"unexpected installed executable")},
        ):
            self.change_receipt_field(WINDOWS, (field, "payload_sha256"), payload,
                                      f"{label} did not verify payload_sha256", macos=False)

    def pilot_device(self, device, platform):
        recovery = (self.documents[DATABASE]["dmg"] if platform == "macos-arm64" else self.documents[WINDOWS])["postgres_recovery"]
        return dict(version=1, device=device, platform=platform, application_version=APPLICATION_VERSION,
                    native_protocol=recovery["protocol"], app_sha256=recovery["client_tls"]["app_sha256"],
                    driver_sha256=recovery["driver_sha256"], source_revision=REVISION)

    def write_pilot_devices(self, *receipts):
        paths = []
        for index, receipt in enumerate(receipts):
            path = self.root / f"private-pilot-receipt-{index}.json"
            path.write_bytes(receipt if isinstance(receipt, bytes) else json.dumps(receipt).encode("utf-8"))
            paths.append(path)
        return paths

    def test_accepts_two_pilot_devices_from_verified_signed_platforms(self):
        macos = self.pilot_device("private-pilot-a", "macos-arm64")
        for platform in ("macos-arm64", "windows-x64"):
            with self.subTest(platform=platform):
                second = self.pilot_device("private-pilot-b", platform)
                files = self.write_pilot_devices(macos, second)
                result = self.run_verifier(windows=platform == "windows-x64", pilot_devices=files,
                                           application_version=APPLICATION_VERSION, native_protocol=PROTOCOL)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, f"Signed Database Manager receipts match the release archives for {REVISION}.\n"
                                 "Both pilot device payloads match the verified signed packages.\n")
                self.assertNotIn("private-pilot", result.stdout)
                self.assertEqual(result.stderr, "")

    def test_requires_two_distinct_pilot_aliases_and_verified_platforms(self):
        macos = self.pilot_device("private-pilot-a", "macos-arm64")
        windows = self.pilot_device("private-pilot-b", "windows-x64")
        files = self.write_pilot_devices(macos, windows)
        self.reject("pilot device platform has no verified signed release receipt", windows=False, pilot_devices=files)
        for paths in (files[:1], [*files, files[0]]):
            result = self.run_verifier(pilot_devices=paths)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("--pilot-device must be supplied exactly twice", result.stderr)
        files = self.write_pilot_devices(macos, {**windows, "device": macos["device"]})
        self.reject("Pilot device aliases must be distinct", pilot_devices=files)

    def test_rejects_stale_or_different_pilot_payloads(self):
        macos = self.pilot_device("private-pilot-a", "macos-arm64")
        windows = self.pilot_device("private-pilot-b", "windows-x64")
        for field, value in (("application_version", "0.13.5"), ("native_protocol", PROTOCOL + 1),
                             ("app_sha256", sha(MAC_PORTABLE_PAYLOADS["codeyard"])),
                             ("driver_sha256", sha(b"different driver")), ("source_revision", OTHER_REVISION)):
            with self.subTest(field=field):
                files = self.write_pilot_devices({**macos, field: value}, windows)
                expected = "belongs to a different source revision" if field == "source_revision" else "payload does not match its verified signed release"
                self.reject(expected, pilot_devices=files)
        self.documents[DATABASE]["notarization_verified"] = False
        self.write_receipt(DATABASE)
        self.reject("must cover a notarized Apple Silicon release", pilot_devices=self.write_pilot_devices(macos, windows))

    def test_rejects_malformed_pilot_device_receipts_without_disclosing_values(self):
        macos = self.pilot_device("private-pilot-a", "macos-arm64")
        windows = self.pilot_device("private-pilot-b", "windows-x64")
        for invalid, reason in (
            ({key: value for key, value in macos.items() if key != "device"}, "missing or unexpected fields"),
            ({**macos, "token": "private-pilot-token"}, "missing or unexpected fields"),
            ({**macos, "version": True}, "invalid identity or payload field"),
            ({**macos, "device": "-private-pilot"}, "invalid identity or payload field"),
            ({**macos, "platform": "unsupported"}, "invalid identity or payload field"),
            ({**macos, "native_protocol": True}, "invalid identity or payload field"),
            ({**macos, "app_sha256": macos["app_sha256"].upper()}, "invalid identity or payload field"),
            (b'{"private-pilot-token":1,"private-pilot-token":1}', "unreadable or invalid JSON"),
            (b" " * 4097, "unreadable or invalid JSON"),
        ):
            with self.subTest(reason=reason):
                result = self.run_verifier(pilot_devices=self.write_pilot_devices(invalid, windows))
                self.assertEqual(result.returncode, 1)
                self.assertEqual(result.stdout, "")
                self.assertIn(reason, result.stderr)
                self.assertNotIn("private-pilot", result.stderr)

    def test_requires_common_application_version_across_platforms(self):
        self.replace_windows_candidate_version("0.13.5")
        result = self.run_verifier(macos=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.reject("platform receipts cover different application versions")
        self.reject("Windows receipt does not match the expected application version", application_version=APPLICATION_VERSION)

    def test_requires_common_native_protocol_across_platforms(self):
        windows = self.documents[WINDOWS]
        for field in ("postgres_recovery", "mysql_recovery", "mariadb_recovery"):
            windows[field]["protocol"] = PROTOCOL + 1
        windows["machine_database"]["write_policy"]["write_probe"]["native_protocol"] = PROTOCOL + 1
        self.write_receipt(WINDOWS)
        result = self.run_verifier(macos=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.reject("platform receipts report different companion protocols")

    def test_pins_each_platform_to_the_requested_application_version(self):
        for platform in ("macOS", "Windows"):
            options = {"macos": platform == "macOS", "windows": platform == "Windows"}
            with self.subTest(platform=platform):
                result = self.run_verifier(application_version=APPLICATION_VERSION, **options)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.reject(f"{platform} receipt does not match the expected application version", application_version="0.13.5", **options)
        for version in ("", "v0.13.4", "0.13.04"):
            with self.subTest(version=version):
                result = self.run_verifier(application_version=version)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("--application-version must be a valid release version", result.stderr)

    def test_pins_each_platform_to_the_requested_native_protocol(self):
        self.reject("receipt does not match the expected native protocol", native_protocol=PROTOCOL + 1)
        for platform in ("macOS", "Windows"):
            options = {"macos": platform == "macOS", "windows": platform == "Windows"}
            with self.subTest(platform=platform):
                result = self.run_verifier(native_protocol=PROTOCOL, **options)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.reject(f"{platform} receipt does not match the expected native protocol", native_protocol=PROTOCOL + 1, **options)
        for protocol in (0, -1, "1.5"):
            with self.subTest(protocol=protocol):
                result = self.run_verifier(native_protocol=protocol)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("--native-protocol", result.stderr)

    def test_binds_windows_receipt_to_the_exact_configured_publisher(self):
        for subject in ("CN=Different Publisher", "cn=Codeyard Test Publisher", "CN=Codeyard  Test Publisher", None):
            with self.subTest(subject=subject):
                self.change_receipt_field(WINDOWS, ("publisher",), subject, "does not match the expected Authenticode publisher",
                                          macos=False)
        for subject in (None, "", " CN=Codeyard Test Publisher"):
            with self.subTest(configured_subject=subject):
                result = self.run_verifier(macos=False, windows_publisher=subject)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertEqual(result.stdout, "")
                self.assertIn("--windows-report requires --windows-expected-publisher", result.stderr)

    def test_accepts_one_platform_without_the_other_receipts_or_archives(self):
        for macos in (True, False):
            with self.subTest(macos=macos):
                missing_receipts = [WINDOWS] if macos else [name for name in self.documents if name != WINDOWS]
                missing_archives = [name for name in self.archives if ("windows" in name) == macos]
                for name in missing_receipts:
                    (self.reports / name).unlink()
                for name in missing_archives:
                    (self.dist / name).unlink()
                result = self.run_verifier(macos=macos, windows=not macos)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(REVISION, result.stdout)
                for name in missing_receipts:
                    self.write_receipt(name)
                for name in missing_archives:
                    (self.dist / name).write_bytes(self.archives[name])

    def test_rejects_missing_receipts(self):
        for name in self.documents:
            with self.subTest(receipt=name):
                (self.reports / name).unlink()
                self.reject(name)
                self.write_receipt(name)

    def test_rejects_other_source_revisions_on_every_receipt(self):
        for name in self.documents:
            with self.subTest(receipt=name):
                field = "github_sha" if name == MANAGED_AUDIT else "source_revision"
                self.change_receipt_field(name, (field,), OTHER_REVISION, "different source revision")

    def test_rejects_duplicate_fields_at_any_depth(self):
        for name, duplicate in (
            (DATABASE, lambda value: '{"version":1,' + value[1:]),
            (WINDOWS, lambda value: value.replace('"client_tls": {', '"client_tls": {"app_sha256": "shadow", ', 1)),
        ):
            with self.subTest(receipt=name):
                (self.reports / name).write_text(duplicate(json.dumps(self.documents[name])), encoding="utf-8")
                self.reject("Duplicate receipt field")
                self.write_receipt(name)

    def test_rejects_changed_archive_bytes_on_each_platform(self):
        for name, data in self.archives.items():
            with self.subTest(archive=name):
                changed = bytes([data[0] ^ 1]) + data[1:]
                (self.dist / name).write_bytes(changed)
                self.reject("release archive differs from the tested archive")
                (self.dist / name).write_bytes(data)

    def test_rejects_changed_executable_even_with_matching_archive_digest(self):
        for name, payloads, windows in (
            (f"codeyard-{APPLICATION_VERSION}-macos-arm64.tar.gz", MAC_PORTABLE_PAYLOADS, False),
            (f"Codeyard-{APPLICATION_VERSION}-windows-x64.zip", WINDOWS_PAYLOADS, True),
        ):
            for executable in payloads:
                with self.subTest(archive=name, executable=executable):
                    changed = {**payloads, executable: b"a different executable"}
                    self.rewrite_payload_archive(name, changed, windows=windows)
                    self.reject("archived executable differs from the tested payload", macos=not windows, windows=windows)

    def test_rejects_missing_duplicate_aliased_and_linked_executables(self):
        for root, payloads, windows in (
            (f"codeyard-{APPLICATION_VERSION}-macos-arm64", MAC_PORTABLE_PAYLOADS, False),
            (f"Codeyard-{APPLICATION_VERSION}-windows-x64", WINDOWS_PAYLOADS, True),
        ):
            name = root + (".zip" if windows else ".tar.gz")
            executable = next(iter(payloads))
            path = f"{root}/{executable}"
            remainder = {file: data for file, data in payloads.items() if file != executable}
            if windows:
                member = zipfile.ZipInfo
                link = member(path)
                link.create_system = 3
                link.external_attr = (stat.S_IFLNK | 0o777) << 16
                aliases = (path.lower(), path.replace("/", "\\"), path + ". ", f"{path}:alternate")
            else:
                member = tarfile.TarInfo
                link = member(path)
                link.type = tarfile.LNKTYPE
                link.linkname = f"{root}/other-file"
                aliases = ("./" + path, f"{root}/subdirectory/../{executable}", path.upper())
            cases = [
                ("missing executable", remainder, ()),
                ("duplicate executable", payloads, ((member(path), payloads[executable]),)),
                ("not a regular archive member", remainder, ((link, b""),)),
            ]
            cases.extend(("aliased executable path", remainder, ((member(alias), payloads[executable]),)) for alias in aliases)
            for error, files, extra in cases:
                with self.subTest(archive=name, error=error, members=[info.filename if windows else info.name for info, _ in extra]):
                    self.rewrite_payload_archive(name, files, windows=windows, extra=extra)
                    self.reject(error, macos=not windows, windows=windows)

    def test_rejects_missing_or_ambiguous_archives(self):
        name, data = next(iter(self.archives.items()))
        (self.dist / name).unlink()
        self.reject("exactly one regular release file")
        (self.dist / name).write_bytes(data)
        (self.dist / "extra.dmg").write_bytes(data)
        self.reject("exactly one regular release file")

    def test_macos_upgrade_requires_matching_candidate_and_pinned_predecessor(self):
        for field in ("archive_sha256", "app_sha256", "driver_sha256"):
            self.change_receipt_field(MACOS_UPGRADE, (field,), sha(b"other candidate"), "different release payload")
        self.change_receipt_field(MACOS_UPGRADE, ("previous_version",), "0.13.1", "pinned official predecessor")
        self.change_receipt_field(MACOS_UPGRADE, ("previous_archive_sha256",), sha(b"other predecessor"), "pinned official predecessor")
        self.change_receipt_field(MACOS_UPGRADE, ("application_version",), "0.13.3", "archive name does not match")
        self.change_receipt_field(MACOS_UPGRADE, ("application_version",), "../0.13.2", "invalid application version")

    def test_macos_upgrade_requires_all_continuity_checks(self):
        checks = self.documents[MACOS_UPGRADE]["checks"]
        for field in checks.copy():
            with self.subTest(check=field):
                self.change_receipt_field(MACOS_UPGRADE, ("checks", field), False, f"did not verify {field}")
                self.change_receipt_field(MACOS_UPGRADE, ("checks", field), 1, f"did not verify {field}")
                missing = {name: value for name, value in checks.items() if name != field}
                self.change_receipt_field(MACOS_UPGRADE, ("checks",), missing, "checks has missing or unexpected fields")

    def test_macos_upgrade_uses_newer_official_predecessor_for_later_candidate(self):
        original = self.dist / f"Codeyard-{APPLICATION_VERSION}-macos-arm64.dmg"
        original.rename(self.dist / "Codeyard-0.13.3-macos-arm64.dmg")
        upgrade = self.documents[MACOS_UPGRADE]
        upgrade.update(application_version="0.13.3", previous_version="0.13.1",
                       previous_archive_sha256="f4afd0699862b8245beb1dcc4f88d36c79aab5f3e2ebd5566fa68493bd0eb96e")
        self.write_receipt(MACOS_UPGRADE)
        self.reject("archive name does not match", windows=False)
        self.replace_macos_candidate_archive("0.13.3")
        self.reject("pinned official predecessor", windows=False)
        upgrade.update(previous_version="0.13.2", previous_archive_sha256="f28dc8ba6e150627d5c766cb578855e14a98f78fbaf00e4823bc66367e9fb48f")
        self.write_receipt(MACOS_UPGRADE)
        self.documents[MACOS_LAUNCHAGENT]["application_version"] = "0.13.3"
        self.write_receipt(MACOS_LAUNCHAGENT)
        result = self.run_verifier(windows=False)
        self.assertEqual(result.returncode, 0, result.stderr)

    def prepare_macos_native_predecessor(self):
        upgrade = self.documents[MACOS_UPGRADE]
        digest = sha(b"official native predecessor DMG")
        upgrade.update(previous_version="0.13.3", previous_archive_sha256=digest)
        upgrade["native_upgrade"] = {
            "version": 1,
            "previous_app_sha256": sha(b"native predecessor app"),
            "previous_driver_sha256": sha(b"native predecessor driver"),
            "candidate_app_sha256": upgrade["app_sha256"],
            "candidate_driver_sha256": upgrade["driver_sha256"],
            "prior_history_preserved": True,
            "prior_backup_preserved": True,
            "schedule_resumed_once": True,
            "active_profile_unchanged": True,
            "saved_profile": saved_profile_receipt(sha(b"native predecessor app"), upgrade["app_sha256"]),
            "saved_sql": saved_sql_receipt(sha(b"native predecessor app"), upgrade["app_sha256"]),
        }
        upgrade["native_upgrade"]["scheduler"] = {
            "version": 1,
            "previous_app_sha256": sha(b"native predecessor app"),
            "previous_driver_sha256": sha(b"native predecessor driver"),
            "candidate_app_sha256": upgrade["app_sha256"],
            "candidate_driver_sha256": upgrade["driver_sha256"],
            "registration_preserved": True,
            "prior_backup_preserved": True,
            "prior_history_preserved": True,
            "timed_runs": 2,
        }
        self.write_receipt(MACOS_UPGRADE)
        return ("--macos-previous-version", "0.13.3", "--macos-previous-sha256", digest)

    def replace_macos_candidate_archive(self, version):
        (self.dist / f"codeyard-{APPLICATION_VERSION}-macos-arm64.tar.gz").unlink()
        self.rewrite_payload_archive(f"codeyard-{version}-macos-arm64.tar.gz", MAC_PORTABLE_PAYLOADS, windows=False)

    def test_macos_native_upgrade_requires_matching_requested_predecessor(self):
        flags = self.prepare_macos_native_predecessor()
        result = self.run_verifier(windows=False, predecessor_flags=flags)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.reject("pinned official predecessor", windows=False)
        for wrong in ((flags[0], "0.13.2", *flags[2:]), (*flags[:3], sha(b"wrong predecessor"))):
            self.reject("does not match the requested predecessor", windows=False, predecessor_flags=wrong)

        upgrade = self.documents[MACOS_UPGRADE]
        for version, digest, reason in (
            ("0.13.4", flags[3], "predecessor older than"),
            ("0.13.3", upgrade["archive_sha256"], "distinct predecessor archive"),
            ("0.13.3", "f28dc8ba6e150627d5c766cb578855e14a98f78fbaf00e4823bc66367e9fb48f", "distinct pinned native predecessor"),
        ):
            with self.subTest(version=version, digest=digest):
                upgrade.update(previous_version=version, previous_archive_sha256=digest)
                self.write_receipt(MACOS_UPGRADE)
                self.reject(reason, windows=False, predecessor_flags=(flags[0], version, flags[2], digest))

    def test_macos_native_upgrade_requires_exact_continuity_and_payload_facts(self):
        flags = self.prepare_macos_native_predecessor()
        options = dict(windows=False, predecessor_flags=flags)
        upgrade = self.documents[MACOS_UPGRADE]
        evidence = upgrade.pop("native_upgrade")
        self.write_receipt(MACOS_UPGRADE)
        self.reject("upgrade result has missing or unexpected fields", **options)
        upgrade["native_upgrade"] = evidence
        for wrong in (None, {**evidence, "status": "verified"}):
            self.change_receipt_field(MACOS_UPGRADE, ("native_upgrade",), wrong, "native upgrade result has missing or unexpected fields", **options)
        for field, value in evidence.items():
            with self.subTest(missing=field):
                incomplete = {key: item for key, item in evidence.items() if key != field}
                self.change_receipt_field(
                    MACOS_UPGRADE, ("native_upgrade",), incomplete, "native upgrade result has missing or unexpected fields", **options,
                )
            if type(value) is bool:
                for wrong in (False, 1):
                    self.change_receipt_field(MACOS_UPGRADE, ("native_upgrade", field), wrong, f"did not verify {field}", **options)
        for field in ("candidate_app_sha256", "candidate_driver_sha256"):
            self.change_receipt_field(
                MACOS_UPGRADE, ("native_upgrade", field), sha(b"wrong payload"), "different candidate payload", **options,
            )
        self.change_receipt_field(
            MACOS_UPGRADE, ("native_upgrade", "previous_app_sha256"), evidence["candidate_app_sha256"], "distinct predecessor app", **options,
        )
        self.change_receipt_field(
            MACOS_UPGRADE, ("native_upgrade", "previous_driver_sha256"), "A" * 64, "invalid previous_driver_sha256", **options,
        )

    def test_macos_native_upgrade_requires_scheduler_continuity_bound_to_both_payloads(self):
        flags = self.prepare_macos_native_predecessor()
        options = dict(windows=False, predecessor_flags=flags)
        location = ("native_upgrade", "scheduler")
        scheduler = self.documents[MACOS_UPGRADE]["native_upgrade"]["scheduler"]
        shape_error = "scheduler result has missing or unexpected fields"
        for field in scheduler:
            with self.subTest(missing=field):
                incomplete = {key: value for key, value in scheduler.items() if key != field}
                self.change_receipt_field(MACOS_UPGRADE, location, incomplete, shape_error, **options)
        for replacement in (None, True, [], {**scheduler, "extra": True}):
            self.change_receipt_field(MACOS_UPGRADE, location, replacement, shape_error, **options)
        for field, expected in scheduler.items():
            if type(expected) is bool:
                invalid = (False, 1)
            elif type(expected) is int:
                invalid = (True, expected + 1, float(expected))
            else:
                invalid = (sha(b"wrong payload"), None)
            for value in invalid:
                with self.subTest(field=field, value=value):
                    self.change_receipt_field(
                        MACOS_UPGRADE, (*location, field), value, f"scheduler result did not verify {field}", **options,
                    )

    def test_macos_bootstrap_rejects_native_claim_and_keeps_pinned_pair(self):
        upgrade = self.documents[MACOS_UPGRADE]
        flags = ("--macos-previous-version", upgrade["previous_version"], "--macos-previous-sha256", upgrade["previous_archive_sha256"])
        result = self.run_verifier(windows=False, predecessor_flags=flags)
        self.assertEqual(result.returncode, 0, result.stderr)
        upgrade["native_upgrade"] = {}
        self.write_receipt(MACOS_UPGRADE)
        self.reject("upgrade result has missing or unexpected fields", windows=False, predecessor_flags=flags)

    def test_requires_valid_macos_predecessor_pair_and_receipt(self):
        version = ("--macos-previous-version", "0.13.3")
        digest = ("--macos-previous-sha256", sha(b"native predecessor"))
        for flags in (version, digest, (version[0], "00.13.3", *digest), (version[0], "0.13.3-rc.1", *digest), (*version, digest[0], "A" * 64)):
            with self.subTest(flags=flags):
                result = self.run_verifier(windows=False, predecessor_flags=flags)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("provide both macOS predecessor flags", result.stderr)
        result = self.run_verifier(macos=False, predecessor_flags=(*version, *digest))
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("macOS predecessor flags require --macos-reports", result.stderr)

    def test_requires_macos_launchagent_lifecycle_on_the_installed_candidate(self):
        for field in ("app_sha256", "driver_sha256", "application_version"):
            self.change_receipt_field(MACOS_LAUNCHAGENT, (field,), "wrong version or digest", "different installed candidate")
        checks = self.documents[MACOS_LAUNCHAGENT]["checks"]
        for field in checks.copy():
            with self.subTest(field=field):
                self.change_receipt_field(MACOS_LAUNCHAGENT, ("checks", field), False, f"did not verify {field}")
                self.change_receipt_field(MACOS_LAUNCHAGENT, ("checks", field), 1, f"did not verify {field}")
                missing = {name: value for name, value in checks.items() if name != field}
                self.change_receipt_field(MACOS_LAUNCHAGENT, ("checks",), missing, "checks has missing or unexpected fields")

    def test_rejects_stitching_receipts_from_other_payloads(self):
        for name, keys, value in (
            (MANAGED_AUDIT, ("app_sha256",), sha(b"different app")),
            (MANAGED_AUDIT, ("driver_sha256",), sha(b"different driver")),
            (MANAGED_AUDIT, ("native_protocol",), PROTOCOL - 1),
            (MACHINE_AUDIT, ("archive_sha256",), sha(b"different image")),
            (WINDOWS, ("postgres_recovery", "client_tls", "app_sha256"), sha(b"different app")),
            (WINDOWS, ("machine_database", "driver_sha256"), sha(b"different driver")),
            (WINDOWS, ("machine_database", "write_policy", "write_probe", "native_protocol"), PROTOCOL - 1),
        ):
            with self.subTest(receipt=name, fields=keys):
                self.change_receipt_field(name, keys, value, "different payloads")
        self.change_receipt_field(MACHINE_AUDIT, ("write_policy", "write_probe", "native_protocol"), PROTOCOL - 1, "did not verify native_protocol")

    def test_requires_sqlite_recovery_bound_to_the_app_and_app_tests(self):
        for report, prefix in ((MACOS_SQLITE, ()), (WINDOWS, ("sqlite_recovery",))):
            for field, value, reason in (
                ("app_sha256", sha(b"different app"), "did not verify app_sha256"),
                ("test_executable_sha256", sha(b"different tests"), "did not verify test_executable_sha256"),
                ("engine", "postgres", "did not verify engine"),
                ("server_version", "3.54", "invalid SQLite version"),
                ("archive_bytes", 0, "invalid archive_bytes"),
                ("verified_backup_age_ms", -1, "invalid verified_backup_age_ms"),
                ("restore_complete_ms", True, "invalid restore_complete_ms"),
                ("restore_verified_ms", 119, "before the restore completed"),
            ):
                with self.subTest(platform=report, field=field):
                    self.change_receipt_field(report, (*prefix, field), value, reason)
        self.change_receipt_field(WINDOWS, ("sqlite_recovery",), None, "SQLite recovery result has missing or unexpected fields")

    def test_requires_measured_recovery_on_every_server_engine_and_archive(self):
        for engine in ("postgres", "mysql", "mariadb"):
            key = f"{engine}_recovery"
            for report, prefix in ((DATABASE, ("dmg", key)), (DATABASE, ("portable", key)), (WINDOWS, (key,))):
                with self.subTest(report=report, path=prefix):
                    self.change_receipt_field(report, (*prefix, "verified_backup_age_ms"), None, "invalid verified_backup_age_ms")
                    self.change_receipt_field(report, (*prefix, "restore_complete_ms"), 211, "before the restore completed")

    def test_requires_matching_mysql_family_recovery_on_both_mac_archives(self):
        for archive in ("dmg", "portable"):
            for flavor in ("mysql", "mariadb"):
                key = f"{flavor}_recovery"
                with self.subTest(archive=archive, flavor=flavor):
                    record = self.documents[DATABASE][archive].pop(key)
                    self.write_receipt(DATABASE)
                    self.reject("Database release evidence verification failed")
                    self.documents[DATABASE][archive][key] = record
                    self.write_receipt(DATABASE)
                    for field, value in (("flavor", "postgres"), ("driver_sha256", sha(b"wrong companion")),
                                         ("protocol", PROTOCOL - 1), ("outcome", "unknown")):
                        self.change_receipt_field(DATABASE, (archive, key, field), value, "Database release evidence verification failed")

    def test_requires_matching_mysql_family_recovery_on_windows(self):
        for flavor in ("mysql", "mariadb"):
            key = f"{flavor}_recovery"
            reason = f"Windows {flavor} recovery result"
            with self.subTest(flavor=flavor):
                record = self.documents[WINDOWS].pop(key)
                self.write_receipt(WINDOWS)
                self.reject(reason)
                self.documents[WINDOWS][key] = record
                self.write_receipt(WINDOWS)
                for field, value in (("platform", "darwin"), ("version", True), ("driver_sha256", sha(b"wrong companion")),
                                     ("protocol", PROTOCOL - 1), ("outcome", "unknown"), ("restored_tables", 2.0),
                                     ("verified", ["rows"]), ("rejected", ["occupied"])):
                    self.change_receipt_field(WINDOWS, (key, field), value, reason)

    def test_requires_v1_tool_identity_for_all_server_recovery_receipts(self):
        for engine in ("postgres", "mysql", "mariadb"):
            key = f"{engine}_recovery"
            for report, prefix in ((DATABASE, ("dmg", key)), (DATABASE, ("portable", key)), (WINDOWS, (key,))):
                with self.subTest(report=report, path=prefix):
                    identity = (*prefix, "tool_identity")
                    self.change_receipt_field(report, identity, None, "tool identity has missing or unexpected fields")
                    self.change_receipt_field(report, (*identity, "engine"), "sqlite", "tool identity did not verify engine")
                    self.change_receipt_field(report, (*identity, "version"), True, "tool identity did not verify version")
                    self.change_receipt_field(report, (*identity, "tool_version"), "018.7\n", "invalid tool_version")
                    self.change_receipt_field(report, (*identity, "tool_version"), "18.7 (Homebrew)", "invalid tool_version")
                    self.change_receipt_field(report, (*identity, "dump_sha256"), "F" * 64, "invalid dump_sha256")
                    self.change_receipt_field(report, (*identity, "restore_sha256"), None, "invalid restore_sha256")

    def test_macos_requires_complete_postgres_verification_for_both_packages(self):
        for archive in ("dmg", "portable"):
            key = (archive, "postgres_recovery")
            with self.subTest(archive=archive):
                self.change_receipt_field(DATABASE, (*key, "verified"), [], "did not verify verified")
                self.change_receipt_field(DATABASE, (*key, "rejected"), [], "did not verify rejected")
                self.change_receipt_field(DATABASE, (*key, "server_version"), "unavailable", "invalid server_version")
                self.change_receipt_field(DATABASE, (*key, "cancellation", "signal"), "Win32 event", "did not verify signal")
                self.change_receipt_field(DATABASE, (*key, "cancellation", "acknowledged_ms"), -1, "invalid acknowledged_ms")
                self.change_receipt_field(DATABASE, (*key, "cancellation", "private_empty_destination"), 1,
                                          "did not verify private_empty_destination")
                self.change_receipt_field(DATABASE, (*key, "client_tls", "verified"), False, "did not verify verified")
                self.change_receipt_field(DATABASE, (*key, "client_tls", "rejected"), [], "did not verify rejected")
        self.change_receipt_field(DATABASE, ("portable", "postgres_recovery", "protocol"), PROTOCOL + 1,
                                  "different companion protocols")

    def test_release_requires_both_postgres_server_identity_rejections(self):
        common = ["missing_private_key", "wrong_private_key", "wrong_password"]
        for report, prefix in ((DATABASE, ("dmg",)), (DATABASE, ("portable",)), (WINDOWS, ())):
            for sole_server_check in ("wrong_ca", "wrong_server_name"):
                with self.subTest(report=report, prefix=prefix, sole_server_check=sole_server_check):
                    self.change_receipt_field(report, (*prefix, "postgres_recovery", "client_tls", "rejected"),
                                              [*common, sole_server_check], "did not verify rejected")

    def test_macos_requires_mysql_family_client_tls_for_both_packages(self):
        for archive, other in (("dmg", "portable"), ("portable", "dmg")):
            for flavor, other_flavor in (("mysql", "mariadb"), ("mariadb", "mysql")):
                field = f"{flavor}_client_tls"
                path = (archive, field)
                with self.subTest(archive=archive, flavor=flavor):
                    self.change_receipt_field(DATABASE, path, None, f"{flavor} client TLS result has missing or unexpected fields")
                    self.change_receipt_field(DATABASE, (*path, "flavor"), other_flavor, "client TLS result did not verify flavor")
                    self.change_receipt_field(DATABASE, (*path, "protocol"), PROTOCOL + 1, "client TLS result did not verify protocol")
                    other_receipt = self.documents[DATABASE][other][field]
                    for digest in ("app_sha256", "driver_sha256"):
                        self.change_receipt_field(DATABASE, (*path, digest), other_receipt[digest], f"client TLS result did not verify {digest}")
                    self.change_receipt_field(DATABASE, (*path, "rejected"), other_receipt["rejected"][:-1], "client TLS result did not verify rejected")
                    self.change_receipt_field(DATABASE, (*path, "verified"), False, "client TLS result did not verify verified")
                    self.change_receipt_field(DATABASE, (*path, "state_untouched"), 1, "client TLS result did not verify state_untouched")

    def test_macos_requires_sqlserver_connection_cancellation_for_both_packages(self):
        field = "sqlserver_connection_cancellation"
        label = "SQL Server connection cancellation result"
        for archive, other in (("dmg", "portable"), ("portable", "dmg")):
            package = self.documents[DATABASE][archive]
            with self.subTest(archive=archive):
                receipt = package.pop(field)
                self.write_receipt(DATABASE)
                self.reject(f"{label} has missing or unexpected fields")
                package[field] = receipt
                self.write_receipt(DATABASE)
                path = (archive, field)
                for malformed in (None, [receipt], {**receipt, "extra": True}):
                    self.change_receipt_field(DATABASE, path, malformed, f"{label} has missing or unexpected fields")
                other_receipt = self.documents[DATABASE][other][field]
                for key in ("app_sha256", "driver_sha256"):
                    self.change_receipt_field(DATABASE, (*path, key), other_receipt[key], f"{label} did not verify {key}")
                for key, value in (
                    ("version", True), ("protocol", PROTOCOL + 1), ("protocol", float(PROTOCOL)),
                    ("encrypted_prelogin", False), ("cancelled_without_login", False), ("retry_reached_server", 1),
                ):
                    self.change_receipt_field(DATABASE, (*path, key), value, f"{label} did not verify {key}")

    def test_macos_portable_requires_an_accepted_submission_for_the_tested_executables(self):
        key = ("portable", "notarization")
        self.change_receipt_field(DATABASE, key, None, "notarization result has missing or unexpected fields")
        for field, value, reason in (
            ("version", True, "did not verify version"),
            ("status", "invalid", "did not verify status"),
            ("submission_id", "not-a-uuid", "invalid submission_id"),
            ("app_sha256", sha(b"other portable app"), "did not verify app_sha256"),
            ("driver_sha256", sha(b"other portable driver"), "did not verify driver_sha256"),
        ):
            with self.subTest(field=field):
                self.change_receipt_field(DATABASE, (*key, field), value, reason)

    def test_release_requires_temporal_recovery_for_each_mysql_family_package(self):
        for report, prefix in ((DATABASE, ("dmg",)), (DATABASE, ("portable",)), (WINDOWS, ())):
            for engine in ("mysql", "mariadb"):
                with self.subTest(report=report, prefix=prefix, engine=engine):
                    self.change_receipt_field(report, (*prefix, f"{engine}_recovery", "verified"),
                                              ["schema", "rows", "constraints", "source_preserved", "adjacent_preserved"],
                                              "recovery result did not verify verified")

    def test_vendor_receipt_binds_server_and_both_banners_to_selected_tools(self):
        for report, prefix in ((DATABASE, ("dmg",)), (DATABASE, ("portable",)), (WINDOWS, ())):
            key = (*prefix, "mysql_recovery")
            with self.subTest(report=report, path=key):
                self.change_receipt_field(report, (*key, "server_version"), "8.4.12", "server_version inconsistent")
                self.change_receipt_field(report, (*key, "server_version"), "11.8.10-MariaDB", "server_version inconsistent")
                self.change_receipt_field(report, (*key, "server_version"), "8.4.13-MariaDB", "server_version inconsistent")
                self.change_receipt_field(report, (*key, "client_tools"), ["mysql Ver 8.4.13"], "must report the client and dump")
                self.change_receipt_field(report, (*key, "client_tools"), ["mysql Ver 8.4.13", "mysqldump Ver 8.4.12"],
                                          "invalid mysqldump client_tools banner")
                self.change_receipt_field(report, (*key, "client_tools"), ["dir/mysql Ver 8.4.13", "mysqldump Ver 8.4.13"],
                                          "invalid mysql client_tools banner")
                self.change_receipt_field(report, (*key, "rejected"), [], "did not verify rejected")
                vendor = self.documents[report]
                for section in key:
                    vendor = vendor[section]
                vendor["unexpected"] = True
                self.write_receipt(report)
                self.reject("recovery result has missing or unexpected fields")
                del vendor["unexpected"]
                self.write_receipt(report)

        driver = self.documents[WINDOWS]["mariadb_recovery"]["driver_sha256"]
        self.documents[WINDOWS]["mariadb_recovery"] = vendor_recovery("mariadb", "win32", driver, version="11.8.11")
        self.write_receipt(WINDOWS)
        self.reject("did not verify the pinned Windows MariaDB version")

    def test_requires_retained_endpoint_write_after_policy_narrowing(self):
        field = "retained_endpoint_write_verified"
        for report, path in (
            (MACHINE_AUDIT, ("write_policy", "write_probe")),
            (WINDOWS, ("machine_database", "write_policy", "write_probe")),
        ):
            probe = self.documents[report]
            for key in path:
                probe = probe[key]
            with self.subTest(report=report, missing=field):
                missing = {key: value for key, value in probe.items() if key != field}
                self.change_receipt_field(report, path, missing, "machine write probe has missing or unexpected fields")
            for value in (False, 1, "true", None):
                with self.subTest(report=report, invalid=value):
                    self.change_receipt_field(report, (*path, field), value, f"did not verify {field}")

    def test_requires_complete_mac_machine_audit_receipt(self):
        machine = self.documents[MACHINE_AUDIT]
        policy = machine["write_policy"]
        self.documents[MACHINE_AUDIT] = {
            field: machine[field] for field in ("version", "source_revision", "archive_sha256", "app_sha256", "driver_sha256")
        }
        self.documents[MACHINE_AUDIT]["write_policy"] = {"write_probe": {"native_protocol": PROTOCOL}}
        self.write_receipt(MACHINE_AUDIT)
        self.reject("machine audit result has missing or unexpected fields")
        self.documents[MACHINE_AUDIT] = machine
        self.write_receipt(MACHINE_AUDIT)
        for path, section, field, reason in (
            (("statuses",), machine["statuses"], "collector_offline", "machine audit enrollment result"),
            (("write_policy", "statuses"), policy["statuses"], "installed_machine_policy", "machine policy status result"),
            (("write_policy", "write_probe"), policy["write_probe"], "narrowed_read_verified", "machine write probe"),
        ):
            with self.subTest(path=path):
                missing = {key: value for key, value in section.items() if key != field}
                self.change_receipt_field(MACHINE_AUDIT, path, missing, f"{reason} has missing or unexpected fields")

    def test_rejects_unsuccessful_mac_machine_audit_results(self):
        policy = self.documents[MACHINE_AUDIT]["write_policy"]
        for path, replacement, reason in (
            (("collector_sha256",), "different", "invalid collector_sha256"),
            (("collector_audit_events",), False, "did not verify collector_audit_events"),
            (("keychain_restored",), 1, "did not verify keychain_restored"),
            (("machine_cleaned",), False, "did not verify machine_cleaned"),
            (("local_state_unchanged",), False, "did not verify local_state_unchanged"),
            (("statuses", "offboarded"), "verified", "did not verify offboarded"),
            (("statuses", "unreadable_public_document"), "credential_unavailable", "did not verify unreadable_public_document"),
            (("write_policy", "statuses", "narrowed_machine_policy"), "not_configured", "did not verify narrowed_machine_policy"),
            (("write_policy", "stale_replacement"), "installed", "stale replacement rejection"),
            (("write_policy", "narrowed_sha256"), "unknown", "invalid narrowed_sha256"),
            (("write_policy", "narrowed_sha256"), policy["initial_sha256"], "policy narrowing"),
            (("write_policy", "write_probe", "driver_sha256"), sha(b"different driver"), "did not verify driver_sha256"),
            (("write_policy", "write_probe", "native_protocol"), float(PROTOCOL), "did not verify native_protocol"),
            (("write_policy", "write_probe", "allowed_update"), "rejected", "did not verify allowed_update"),
            (("write_policy", "write_probe", "narrowed_pending_update"), "applied", "did not verify narrowed_pending_update"),
            (("write_policy", "write_probe", "narrowed_read_verified"), False, "did not verify narrowed_read_verified"),
            (("write_policy", "write_probe", "independent_rows_verified"), 1, "did not verify independent_rows_verified"),
            (("write_policy", "write_probe", "dml_dispatches"), ["UPDATE ONLY", "UPDATE ONLY"], "did not verify dml_dispatches"),
        ):
            with self.subTest(path=path):
                self.change_receipt_field(MACHINE_AUDIT, path, replacement, reason)

    def test_requires_complete_mac_fleet_result(self):
        self.change_receipt_field(MANAGED_AUDIT, ("live_fixture",), {}, "missing a fleet result object")
        self.change_receipt_field(MANAGED_AUDIT, ("live_fixture", "fleet"), [], "missing a fleet result object")
        fleet = self.documents[MANAGED_AUDIT]["live_fixture"]["fleet"]
        for field in tuple(fleet):
            with self.subTest(field=field):
                value = fleet.pop(field)
                self.write_receipt(MANAGED_AUDIT)
                self.reject(f"fleet result is missing {field}")
                fleet[field] = value
                self.write_receipt(MANAGED_AUDIT)
        self.change_receipt_field(MANAGED_AUDIT, ("live_fixture", "fleet"), {**fleet, "extra": True}, "unexpected fields")

    def test_rejects_different_mac_audit_collectors(self):
        for receipt in (MACHINE_AUDIT, MANAGED_AUDIT):
            with self.subTest(receipt=receipt):
                self.change_receipt_field(receipt, ("collector_sha256",), sha(b"different collector"),
                                          "macOS audit receipts cover different collector binaries")

    def test_rejects_wrong_mac_fleet_values_and_types(self):
        fleet = self.documents[MANAGED_AUDIT]["live_fixture"]["fleet"]
        for field, expected in fleet.items():
            wrong, lookalike = (False, 1) if type(expected) is bool else (expected + 1, float(expected))
            for value in (wrong, lookalike):
                with self.subTest(field=field, value=value):
                    self.change_receipt_field(MANAGED_AUDIT, ("live_fixture", "fleet", field), value, f"fleet result has invalid {field}")

    def test_requires_mac_managed_audit_outages_typed_ledgers_and_enrollment_results(self):
        for path, value, reason in (
            (("collector_sha256",), None, "invalid collector_sha256"),
            (("enrollment_document", "inline_token"), "configuration_valid", "did not verify inline_token"),
            (("live_fixture", "untrusted_collector_handshakes_rejected"), 1, "did not verify both untrusted collector handshakes"),
            (("live_fixture", "lost_started"), "write_dispatched", "did not verify lost_started"),
            (("live_fixture", "lost_applied"), "unresolved", "did not verify lost_applied"),
            (("live_fixture", "stale_backup"), "accepted", "did not verify stale_backup"),
            (("live_fixture", "first_backup_ledger", "version"), True, "did not verify version"),
            (("live_fixture", "verified_final_ledger", "events"), 10, "did not verify events"),
            (("live_fixture", "retention_cutover", "erased_events"), 10, "did not verify erased_events"),
            (("live_fixture", "retention_cutover", "compacted_revoked_credentials_rejected"), 1,
             "did not verify compacted_revoked_credentials_rejected"),
            (("live_fixture", "retention_cutover", "pre_expiry_startup_rejected"), False, "did not verify pre_expiry_startup_rejected"),
        ):
            with self.subTest(path=path):
                self.change_receipt_field(MANAGED_AUDIT, path, value, reason)

    def test_requires_windows_installation_checks_and_all_payload_digests(self):
        windows = self.documents[WINDOWS]
        verified = windows["verified"]
        for missing in (
            "clean_per_user_install_and_uninstall", "per_user_upgrade_preserves_module_setting",
            "task_scheduler_install_repair_remove", "task_scheduler_after_in_place_upgrade",
        ):
            with self.subTest(missing=missing):
                incomplete = [check for check in verified if check != missing]
                self.change_receipt_field(WINDOWS, ("verified",), incomplete, "missing required installation and runtime checks")
        for invalid in (None, verified[:-1] + [verified[0]], verified[:-1] + ["rollback_verified"]):
            self.change_receipt_field(WINDOWS, ("verified",), invalid, "missing required installation and runtime checks")
        for field in ("cyx.exe", "codeyard-exthost.exe"):
            with self.subTest(field=field):
                payload = {key: value for key, value in windows["payload_sha256"].items() if key != field}
                self.change_receipt_field(WINDOWS, ("payload_sha256",), payload, "Windows signed payload has missing or unexpected fields")
                self.change_receipt_field(WINDOWS, ("payload_sha256", field), "123", f"invalid {field} digest")
        self.change_receipt_field(WINDOWS, ("test_executable_sha256",), None, "invalid test_executable_sha256")

    def test_requires_windows_recovery_and_live_machine_facts(self):
        windows = self.documents[WINDOWS]
        machine = windows["machine_database"]
        truncated = {field: machine[field] for field in ("app_sha256", "driver_sha256", "standard_user")}
        truncated["write_policy"] = {"write_probe": {"native_protocol": PROTOCOL}}
        self.change_receipt_field(WINDOWS, ("machine_database",), truncated, "machine audit result has missing or unexpected fields")
        for path, value, reason in (
            (("postgres_recovery", "cancellation"), {}, "cancellation result has missing or unexpected fields"),
            (("postgres_recovery", "cancellation", "outcome"), "restored", "did not verify outcome"),
            (("postgres_recovery", "client_tls", "verified"), 1, "did not verify verified"),
            (("machine_database", "machine_cleaned"), False, "did not verify machine_cleaned"),
            (("machine_database", "collector_audit_events"), False, "did not verify collector_audit_events"),
            (("machine_database", "reviewed_write", "offline_blocked"), False, "did not verify offline_blocked"),
            (("machine_database", "reviewed_write", "dispatches"), True, "did not verify dispatches"),
            (("machine_database", "reviewed_write", "seed_test_sha256"), sha(b"other"), "did not verify seed_test_sha256"),
            (("machine_database", "reviewed_write", "driver_sha256"), sha(b"other"), "did not verify driver_sha256"),
            (("machine_database", "reviewed_write", "collector_ledger", "terminal"), 0, "did not verify terminal"),
            (("machine_database", "enrollment", "collector_offline"), "verified", "did not verify collector_offline"),
            (("machine_database", "enrollment", "offboarded"), "verified", "did not verify offboarded"),
            (("machine_database", "write_policy", "stale_replacement"), "installed", "stale replacement rejection"),
            (("machine_database", "write_policy", "narrowed_sha256"), machine["write_policy"]["initial_sha256"], "policy narrowing"),
            (("machine_database", "write_policy", "write_probe", "driver_sha256"), sha(b"wrong driver"), "did not verify driver_sha256"),
            (("machine_database", "write_policy", "write_probe", "dml_dispatches"), [], "did not verify dml_dispatches"),
            (("machine_database", "write_policy", "write_probe", "narrowed_pending_update"), "applied", "did not verify narrowed_pending_update"),
            (("machine_database", "write_policy", "write_probe", "narrowed_read_verified"), 1, "did not verify narrowed_read_verified"),
        ):
            with self.subTest(path=path):
                self.change_receipt_field(WINDOWS, path, value, reason)

    def test_requires_complete_windows_standard_user_result(self):
        machine = self.documents[WINDOWS]["machine_database"]
        standard_user = machine["standard_user"]
        self.change_receipt_field(
            WINDOWS, ("machine_database",), {key: value for key, value in machine.items() if key != "standard_user"},
            "missing a standard-user result object",
        )
        for field in standard_user:
            with self.subTest(missing=field):
                missing = {key: value for key, value in standard_user.items() if key != field}
                self.change_receipt_field(
                    WINDOWS, ("machine_database", "standard_user"), missing, f"standard-user result is missing {field}",
                )
        for value, error in (
            (None, "missing a standard-user result object"),
            ([], "missing a standard-user result object"),
            ({**standard_user, "extra": True}, "standard-user result has unexpected fields"),
        ):
            with self.subTest(value=value):
                self.change_receipt_field(WINDOWS, ("machine_database", "standard_user"), value, error)

    def test_rejects_wrong_windows_standard_user_values_and_types(self):
        standard_user = self.documents[WINDOWS]["machine_database"]["standard_user"]
        for field, expected in standard_user.items():
            if field == "postgres_backup":
                continue
            invalid = (False, 1, "true") if type(expected) is bool else ("administrator", True)
            for value in invalid:
                with self.subTest(field=field, value=value):
                    self.change_receipt_field(
                        WINDOWS, ("machine_database", "standard_user", field), value, f"standard-user result has invalid {field}",
                    )

    def test_requires_standard_user_postgres_backup_bound_to_same_source_seed(self):
        location = ("machine_database", "standard_user", "postgres_backup")
        missing = "standard-user PostgreSQL backup result has missing or unexpected fields"
        backup = self.documents[WINDOWS]["machine_database"]["standard_user"]["postgres_backup"]
        for field in backup:
            with self.subTest(missing=field):
                self.change_receipt_field(WINDOWS, location, {key: value for key, value in backup.items() if key != field}, missing)
        for value in (True, [], {**backup, "extra": True}):
            with self.subTest(replacement=value):
                self.change_receipt_field(WINDOWS, location, value, missing)
        for field in ("archive_verified", "job_verified", "credential_cleanup_verified"):
            for value in (False, 1, "true"):
                with self.subTest(field=field, value=value):
                    self.change_receipt_field(WINDOWS, (*location, field), value, f"backup result did not verify {field}")
        for field, value, error in (
            ("archive_sha256", "F" * 64, "invalid archive_sha256"),
            ("archive_sha256", "a" * 63, "invalid archive_sha256"),
            ("seed_test_sha256", sha(b"a different seeding test binary"), "did not verify seed_test_sha256"),
            ("seed_test_sha256", 1, "did not verify seed_test_sha256"),
        ):
            with self.subTest(field=field, value=value):
                self.change_receipt_field(WINDOWS, (*location, field), value, error)

    def test_requires_complete_windows_native_upgrade_result(self):
        windows = self.documents[WINDOWS]
        upgrade = windows.pop("native_upgrade")
        self.write_receipt(WINDOWS)
        self.reject("missing a native upgrade result object")
        windows["native_upgrade"] = upgrade
        for value, reason in (
            (None, "missing a native upgrade result object"),
            ([], "missing a native upgrade result object"),
            ({**upgrade, "extra": True}, "missing or unexpected fields"),
        ):
            self.change_receipt_field(WINDOWS, ("native_upgrade",), value, reason)
        for field in upgrade:
            with self.subTest(missing=field):
                fields = {key: value for key, value in upgrade.items() if key != field}
                reason = "invalid status or version" if field in ("status", "version") else "missing or unexpected fields"
                self.change_receipt_field(WINDOWS, ("native_upgrade",), fields, reason)

    def test_rejects_invalid_windows_native_upgrade_results(self):
        for field, value in (("status", "skipped"), ("version", True), ("version", 2)):
            self.change_receipt_field(WINDOWS, ("native_upgrade", field), value, "invalid status or version")
        upgrade = self.documents[WINDOWS]["native_upgrade"]
        for field, digest in upgrade.items():
            if field.endswith("_sha256"):
                with self.subTest(field=field):
                    for value in (digest.upper(), digest[:-1], 1):
                        self.change_receipt_field(WINDOWS, ("native_upgrade", field), value, f"invalid {field}")
            elif digest is True:
                for value in (False, 1):
                    with self.subTest(field=field, value=value):
                        self.change_receipt_field(WINDOWS, ("native_upgrade", field), value, f"did not verify {field}")
        for field in ("candidate_app_sha256", "candidate_driver_sha256"):
            self.change_receipt_field(WINDOWS, ("native_upgrade", field), sha(b"different candidate"), "different candidate payload")
        self.change_receipt_field(
            WINDOWS, ("native_upgrade", "previous_app_sha256"), upgrade["candidate_app_sha256"], "distinct predecessor app",
        )

    def test_requires_windows_native_scheduler_continuity_bound_to_both_apps(self):
        location = ("native_upgrade", "scheduler")
        scheduler = self.documents[WINDOWS]["native_upgrade"]["scheduler"]
        for field in scheduler:
            with self.subTest(missing=field):
                fields = {key: value for key, value in scheduler.items() if key != field}
                self.change_receipt_field(WINDOWS, location, fields, "scheduler result has missing or unexpected fields")
        for field, value in (
            ("version", True),
            ("previous_app_sha256", sha(b"other predecessor")),
            ("candidate_app_sha256", sha(b"other candidate")),
            ("registration_preserved", False),
            ("prior_backup_preserved", 1),
            ("prior_history_preserved", False),
            ("timed_runs", 1),
            ("timed_runs", 2.0),
        ):
            with self.subTest(field=field, value=value):
                self.change_receipt_field(WINDOWS, (*location, field), value, f"scheduler result did not verify {field}")

    def test_requires_native_saved_profile_continuity_bound_to_both_apps(self):
        self.assert_saved_profile_receipt_rejects_invalid_fields(WINDOWS, macos=False)
        flags = self.prepare_macos_native_predecessor()
        self.assert_saved_profile_receipt_rejects_invalid_fields(MACOS_UPGRADE, windows=False, predecessor_flags=flags)

    def assert_saved_profile_receipt_rejects_invalid_fields(self, name, **options):
        location = ("native_upgrade", "saved_profile")
        saved_profile = self.documents[name]["native_upgrade"]["saved_profile"]
        for field in saved_profile:
            with self.subTest(missing=field):
                fields = {key: value for key, value in saved_profile.items() if key != field}
                self.change_receipt_field(name, location, fields, "saved profile result has missing or unexpected fields", **options)
        for replacement in (None, [], {**saved_profile, "extra": True}):
            self.change_receipt_field(name, location, replacement, "saved profile result has missing or unexpected fields", **options)
        for field, values in (
            ("version", (True, 2)),
            ("previous_app_sha256", (sha(b"other predecessor"), None)),
            ("candidate_app_sha256", (sha(b"other candidate"), None)),
            ("profile_preserved", (False, 1)),
            ("same_credential_reused", (False, 1)),
            ("verified_backups", (True, 1, 2.0)),
            ("credential_removed", (False, 1)),
        ):
            for value in values:
                with self.subTest(field=field, value=value):
                    self.change_receipt_field(name, (*location, field), value, f"saved profile result did not verify {field}", **options)

    def test_requires_native_saved_sql_continuity_bound_to_both_apps(self):
        self.assert_saved_sql_receipt_rejects_invalid_fields(WINDOWS, macos=False)
        flags = self.prepare_macos_native_predecessor()
        self.assert_saved_sql_receipt_rejects_invalid_fields(MACOS_UPGRADE, windows=False, predecessor_flags=flags)

    def assert_saved_sql_receipt_rejects_invalid_fields(self, name, **options):
        location = ("native_upgrade", "saved_sql")
        saved_sql = self.documents[name]["native_upgrade"]["saved_sql"]
        for field in saved_sql:
            with self.subTest(missing=field):
                fields = {key: value for key, value in saved_sql.items() if key != field}
                self.change_receipt_field(name, location, fields, "saved SQL result has missing or unexpected fields", **options)
        for replacement in (None, [], {**saved_sql, "extra": True}):
            self.change_receipt_field(name, location, replacement, "saved SQL result has missing or unexpected fields", **options)
        invalid = {
            "version": (True, 2, 1.0),
            "previous_app_sha256": (sha(b"other predecessor"), None),
            "candidate_app_sha256": (sha(b"other candidate"), None),
        }
        for field in saved_sql:
            for value in invalid.get(field, (False, 1)):
                with self.subTest(field=field, value=value):
                    self.change_receipt_field(name, (*location, field), value, f"saved SQL result did not verify {field}", **options)

    def test_binds_windows_application_version_to_both_archive_names(self):
        for version in (None, True, "0.13", "0.13.04", "0.13.4..", "0.13.4-rc.01"):
            with self.subTest(version=version):
                self.change_receipt_field(WINDOWS, ("application_version",), version, "invalid application version")
        self.change_receipt_field(WINDOWS, ("application_version",), "0.13.5", "archive name does not match")
        for suffix in (".zip", "-setup.exe"):
            with self.subTest(suffix=suffix):
                original = self.dist / f"Codeyard-{APPLICATION_VERSION}-windows-x64{suffix}"
                renamed = self.dist / f"Codeyard-0.13.5-windows-x64{suffix}"
                original.rename(renamed)
                try:
                    self.reject("archive name does not match", macos=False)
                finally:
                    renamed.rename(original)

    def test_windows_native_predecessor_version_and_installer_pin(self):
        windows = self.documents[WINDOWS]
        for previous in (None, [], "0.13.1", "0.13.2", "0.13.3-rc.1", "0.13.3+build"):
            with self.subTest(previous=previous):
                self.change_receipt_field(WINDOWS, ("previous_version",), previous, "published native predecessor version")
        for previous in (APPLICATION_VERSION, "0.13.5"):
            with self.subTest(previous=previous):
                self.change_receipt_field(WINDOWS, ("previous_version",), previous, "predecessor older than")
        for digest in (None, "0" * 63, "A" * 64, windows["installer_sha256"],
                       "af7320a886cb185301863850e8a45e815b1a38b1754765b5a9ce243cd723911e",
                       "fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7"):
            with self.subTest(digest=digest):
                self.change_receipt_field(WINDOWS, ("previous_installer_sha256",), digest, "predecessor installer")

    def test_binds_windows_receipt_to_requested_predecessor(self):
        windows = self.documents[WINDOWS]
        for version, digest, status in (
            (windows["previous_version"], windows["previous_installer_sha256"], windows["native_upgrade"]),
            ("0.13.2", "fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7",
             {"status": "pre_native_predecessor"}),
        ):
            with self.subTest(version=version):
                windows.update(previous_version=version, previous_installer_sha256=digest, native_upgrade=status)
                self.write_receipt(WINDOWS)
                flags = ("--windows-previous-version", version, "--windows-previous-sha256", digest)
                result = self.run_verifier(macos=False, predecessor_flags=flags)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.reject("does not match the requested predecessor", macos=False,
                            predecessor_flags=(flags[0], "0.13.1", *flags[2:]))
                self.reject("does not match the requested predecessor", macos=False,
                            predecessor_flags=(*flags[:3], sha(b"different installer")))

    def test_requires_a_valid_windows_predecessor_pair_and_receipt(self):
        version = ("--windows-previous-version", "0.13.3")
        digest = ("--windows-previous-sha256", sha(b"installer"))
        for flags in (version, digest, (version[0], "00.13.3", *digest),
                      (version[0], "0.13.3-rc.1", *digest), (*version, digest[0], "A" * 64)):
            with self.subTest(flags=flags):
                result = self.run_verifier(macos=False, predecessor_flags=flags)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("provide both Windows predecessor flags", result.stderr)
        result = self.run_verifier(windows=False, predecessor_flags=(*version, *digest))
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("Windows predecessor flags require --windows-report", result.stderr)

    def replace_windows_candidate_version(self, version):
        (self.dist / f"Codeyard-{APPLICATION_VERSION}-windows-x64.zip").unlink()
        self.rewrite_payload_archive(f"Codeyard-{version}-windows-x64.zip", WINDOWS_PAYLOADS, windows=True)
        original = self.dist / f"Codeyard-{APPLICATION_VERSION}-windows-x64-setup.exe"
        original.rename(self.dist / f"Codeyard-{version}-windows-x64-setup.exe")
        self.documents[WINDOWS]["application_version"] = version
        self.write_receipt(WINDOWS)

    def test_accepts_windows_prerelease_when_core_is_newer(self):
        self.replace_windows_candidate_version("0.13.4-preview.1+build.01")
        result = self.run_verifier(macos=False)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_windows_pre_native_exception_requires_a_strictly_newer_candidate(self):
        self.replace_windows_candidate_version("0.13.2-preview.1")
        windows = self.documents[WINDOWS]
        windows.update(previous_version="0.13.2",
                       previous_installer_sha256="fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7",
                       native_upgrade={"status": "pre_native_predecessor"})
        self.write_receipt(WINDOWS)
        self.reject("predecessor older than", macos=False)

    def test_allows_only_exact_pinned_windows_pre_native_predecessors(self):
        windows = self.documents[WINDOWS]
        windows["native_upgrade"] = {"status": "pre_native_predecessor"}
        for version, digest in (
            ("0.13.1", "af7320a886cb185301863850e8a45e815b1a38b1754765b5a9ce243cd723911e"),
            ("0.13.2", "fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7"),
        ):
            with self.subTest(previous_version=version):
                windows.update(previous_version=version, previous_installer_sha256=digest)
                self.write_receipt(WINDOWS)
                result = self.run_verifier(macos=False)
                self.assertEqual(result.returncode, 0, result.stderr)
                error = "requires an exact pinned pre-native predecessor"
                other_version = "0.13.2" if version == "0.13.1" else "0.13.1"
                for field, value in (
                    ("previous_installer_sha256", sha(b"other installer")),
                    ("previous_version", other_version),
                    ("previous_version", []),
                    ("native_upgrade", {"status": "pre_native_predecessor", "version": 1}),
                ):
                    self.change_receipt_field(WINDOWS, (field,), value, error)


if __name__ == "__main__":
    unittest.main()
