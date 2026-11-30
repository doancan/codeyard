#!/usr/bin/env python3
"""Probe packaged PostgreSQL writes under a caller-owned machine policy fixture."""

from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import runpy
import subprocess


SCRIPTS = Path(__file__).resolve().parent
PREFIX = "CODEYARD_TEST_NATIVE_PG_RECOVERY_"
RETAINED_DATABASE = "recovery_policy_retained"
RETAINED_SCHEMA = "managed_policy_retained"
STATEMENT = "UPDATE managed_policy_probe.items SET note={{note}} WHERE id={{id}}"
READ_SENTINEL = "SELECT id, note FROM managed_policy_probe.items ORDER BY id"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def send_native(driver, protocol, operation, request, env):
    args = [driver, f"--native-protocol={protocol}", operation]
    banner = f"codeyard-database-driver native-protocol={protocol}\n".encode("ascii")
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=env, bufsize=0) as child, ThreadPoolExecutor(max_workers=1) as worker:
        try:
            actual = worker.submit(child.stdout.readline, len(banner) + 1).result(timeout=5)
            require(actual == banner, "The packaged companion did not negotiate the native protocol")
            output, error = child.communicate(json.dumps(request).encode("utf-8"), timeout=20)
            require(child.returncode == 0 and not error and len(output) <= 16 * 1024,
                    "The packaged companion did not return a native policy result")
            response = json.loads(output)
            require(isinstance(response, dict), "The packaged companion returned an invalid policy result")
            return response
        finally:
            if child.poll() is None:
                child.kill()


def verify_managed_write(driver, install_policy):
    """Run inside test-native-postgres-recovery.sh with a disposable machine policy callback."""
    support = runpy.run_path(str(SCRIPTS / "test-native-database-audit.py"))
    directory = support["socket_directory"]()
    require(directory.stat().st_uid == os.geteuid() and directory.stat().st_mode & 0o077 == 0,
            "The PostgreSQL fixture directory must be private")
    sql = support["psql"]
    port = os.environ[PREFIX + "PORT"]
    require(1024 <= int(port) <= 65535
            and os.environ[PREFIX + "TARGET"] == f"recovery_writer@127.0.0.1:{port} recovery_target",
            "Refusing to write outside the disposable PostgreSQL target")
    ca = Path(os.environ[PREFIX + "CA"])
    password = os.environ[PREFIX + "TARGET_PASSWORD"]
    require(ca == directory / "ca.pem" and ca.is_file() and 0 < ca.stat().st_size <= 16 * 1024
            and re.fullmatch(r"[0-9a-f]{48}", password), "Invalid disposable PostgreSQL authentication")
    endpoint = dict(engine="postgres", host="127.0.0.1", port=int(port), database="recovery_target")
    sql(f"CREATE DATABASE {RETAINED_DATABASE} OWNER recovery_writer;")
    sql(f"REVOKE CONNECT ON DATABASE {RETAINED_DATABASE} FROM PUBLIC;")

    def retained_sql(text):
        return subprocess.check_output(
            [str(Path(os.environ[PREFIX + "BIN"]) / "psql"), "-h", str(directory), "-p", port,
             "-U", "recovery_fixture_admin", "-d", RETAINED_DATABASE, "-XqAt", "-v", "ON_ERROR_STOP=1"],
            input=text, text=True, env={"LC_ALL": "C"}, timeout=20,
        ).splitlines()

    return verify_write_policy(driver, install_policy, endpoint, password, ca, sql, directory / "server.log",
                               {"LC_ALL": "C"}, retained_sql=retained_sql)


def verify_write_policy(driver, install_policy, endpoint, password, ca, sql, server_log, env, *, retained_sql, before_narrow=None):
    support = runpy.run_path(str(SCRIPTS / "test-native-database-audit.py"))
    fingerprint = support["file_sha256"]
    driver = Path(driver).resolve(strict=True)
    name = "codeyard-database-driver.exe" if os.name == "nt" else "codeyard-database-driver"
    require(driver.name == name and os.access(driver, os.X_OK), "Supply the executable companion from the package")
    require(all(key.upper() != "CODEYARD_DATABASE_POLICY" for key in env), "A machine policy probe cannot use a supplemental policy")
    driver_sha = fingerprint(driver)
    source = dict(endpoint, user="recovery_writer", password=password, ca_certificate_pem=ca.read_text(encoding="ascii"))
    retained_endpoint = dict(endpoint, database=RETAINED_DATABASE)

    def diagnostic(flag):
        result = subprocess.run([driver, flag], stdin=subprocess.DEVNULL, capture_output=True, env=env, timeout=10)
        require(result.returncode == 0 and not result.stderr, "Packaged companion diagnostic failed")
        return json.loads(result.stdout)

    capabilities = diagnostic("--capabilities")
    protocol = capabilities.get("native_protocol")
    require(capabilities.get("component") == "codeyard-database-driver" and type(protocol) is int and protocol > 0,
            "The packaged companion reported an invalid native protocol")

    def managed():
        require(diagnostic("--check-database-write-policy") == {"version": 1, "status": "managed"},
                "The packaged companion did not load the machine policy")

    def invoke(operation, read_only, *, retained=False, **fields):
        connection = dict(source, read_only=read_only)
        if retained:
            connection["database"] = RETAINED_DATABASE
        request = dict(operation=operation, source=connection, **fields)
        return send_native(driver, protocol, operation, request, env)

    def change(operation, value, digest=None, *, retained=False):
        review = digest is None
        control = {"environment": "staging"} if review else {"environment": "staging", "digest": digest}
        statement = STATEMENT.replace("managed_policy_probe", RETAINED_SCHEMA, 1) if retained else STATEMENT
        return invoke(operation, review, retained=retained, sql=statement, native_sql_write=control,
                      parameters={"note": {"kind": "text", "text": value}, "id": {"kind": "integer", "text": "1"}})

    def review(value, *, retained=False):
        response = change("native-sql-write-review", value, retained=retained)
        receipt = response.get("native_sql_write")
        require(set(response) == {"native_sql_write"} and isinstance(receipt, dict)
                and receipt.get("action") == "update"
                and type(receipt.get("matched_rows")) is int and receipt["matched_rows"] == 1
                and isinstance(receipt.get("digest"), str) and re.fullmatch(r"[0-9a-f]{64}", receipt["digest"]),
                "The machine policy did not permit the reviewed update")
        return receipt["digest"]

    def apply(value, *, retained=False):
        applied = change("native-sql-write-apply", value, review(value, retained=retained), retained=retained)
        receipt = applied.get("native_sql_write")
        require(set(applied) == {"native_sql_write"} and isinstance(receipt, dict)
                and type(receipt.get("rows")) is int and receipt["rows"] == 1,
                "The machine policy did not permit exactly one row to be updated")

    def expect_row(value, *, retained=False):
        sent = READ_SENTINEL.replace("managed_policy_probe", RETAINED_SCHEMA, 1) if retained else READ_SENTINEL
        read = retained_sql if retained else sql
        require(read(sent + ";") == [f"1|{value}"],
                "Independent PostgreSQL verification found an unexpected target row")

    require(sql("SELECT current_database();") == ["recovery_target"]
            and retained_sql("SELECT current_database();") == [RETAINED_DATABASE],
            "The machine policy probe did not receive two independent disposable databases")
    for database, schema, run_sql in (("recovery_target", "managed_policy_probe", sql),
                                     (RETAINED_DATABASE, RETAINED_SCHEMA, retained_sql)):
        run_sql(f"""
            ALTER ROLE recovery_writer IN DATABASE {database} SET log_statement = 'mod';
            CREATE SCHEMA {schema} AUTHORIZATION recovery_writer;
            SET ROLE recovery_writer;
            CREATE TABLE {schema}.items (id integer PRIMARY KEY, note text NOT NULL);
            INSERT INTO {schema}.items VALUES (1, 'before');
        """)
    expect_row("before")
    expect_row("before", retained=True)
    retained_rule = dict(retained_endpoint, environment="staging")
    allow = {"version": 2, "allowed_write_environments": ["staging"],
             "endpoints": [dict(endpoint, environment="staging"), retained_rule]}
    install_policy(allow)
    managed()
    for retained in (False, True):
        tls = invoke("query", True, retained=retained, sql="SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid()")
        require(tls.get("grid", {}).get("rows") == [[{"kind": "text", "text": "true"}]],
                "The native PostgreSQL connection did not verify TLS")
    apply("approved")
    expect_row("approved")
    if before_narrow is not None:
        before_narrow()
    pending = review("revoked")
    install_policy(dict(allow, endpoints=[retained_rule]))
    managed()
    denied = change("native-sql-write-apply", "revoked", pending)
    require(denied.get("policy_denied") is True and denied in (
                {"policy_denied": True},
                {"policy_denied": True, "error": "This database write is disabled by the managed database policy."}),
            "The narrowed machine policy did not block the pending update")
    expect_row("approved")
    read = invoke("query", True, sql=READ_SENTINEL)
    grid = read.get("grid")
    require(set(read) <= {"grid", "query_elapsed_ms"} and isinstance(grid, dict)
            and grid.get("columns") == ["id", "note"] and grid.get("more_rows") is False
            and type(grid.get("hidden_columns")) is int and grid["hidden_columns"] == 0
            and grid.get("rows") == [[{"kind": "text", "text": "1"}, {"kind": "text", "text": "approved"}]],
            "The packaged companion could not read the unchanged row after policy denial")
    expect_row("before", retained=True)
    apply("retained", retained=True)
    expect_row("retained", retained=True)
    expect_row("approved")
    dispatches = re.findall(
        r'LOG:\s+(?:statement|execute [^:\n]+):\s+'
        r'(INSERT INTO|UPDATE(?: ONLY)?|DELETE FROM(?: ONLY)?) "(managed_policy_probe|managed_policy_retained)"\."items" ',
        server_log.read_text(encoding="utf-8"),
    )
    require(dispatches == [("UPDATE ONLY", "managed_policy_probe"), ("UPDATE ONLY", RETAINED_SCHEMA)],
            "PostgreSQL did not observe exactly one approved update on each endpoint")
    require(fingerprint(driver) == driver_sha, "The packaged companion changed during the machine policy test")
    (version,) = sql("SHOW server_version;")
    return dict(version=1, driver_sha256=driver_sha, native_protocol=protocol, postgres_version=version,
                transport="postgresql_tls", environment="staging", source="machine_policy",
                allowed_update="applied", narrowed_pending_update="policy_denied",
                narrowed_read_verified=True, retained_endpoint_write_verified=True, independent_rows_verified=True,
                dml_dispatches=[action for action, schema in dispatches if schema == "managed_policy_probe"])
