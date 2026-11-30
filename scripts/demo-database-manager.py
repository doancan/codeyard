#!/usr/bin/env python3
"""Open Database Manager in an isolated four-engine demonstration."""
import argparse
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid

SCRIPTS = Path(__file__).resolve().parent
ENGINES = ("postgres", "mysql", "mariadb")
LABEL = {"postgres": "PostgreSQL", "mysql": "MySQL", "mariadb": "MariaDB"}
SMOKE_SQL = "SELECT COUNT(*) FROM demo_orders WHERE status = 'paid';"


def seed_sql():
    return """
CREATE TABLE demo_customers (id INTEGER PRIMARY KEY, name VARCHAR(100) NOT NULL);
CREATE TABLE demo_orders (
    id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL,
    status VARCHAR(12) NOT NULL, amount_cents INTEGER NOT NULL,
    FOREIGN KEY (customer_id) REFERENCES demo_customers(id)
);
INSERT INTO demo_customers VALUES (1, 'Ada'), (2, 'Deniz'), (3, 'Robin');
""" + "\n".join(
        f"INSERT INTO demo_orders VALUES ({row}, {1 + row % 3}, "
        f"'{('paid', 'pending', 'shipped')[row % 3]}', {125 + 25 * row});"
        for row in range(1, 121)
    )


def fixture(engine, seed, manifest):
    """Run inside a repository fixture callback, while its disposable TLS server is alive."""
    if engine == "postgres":
        prefix = "CODEYARD_TEST_NATIVE_PG_RECOVERY_"
        work = Path(os.environ[prefix + "SOCKET"])
        port = os.environ[prefix + "PORT"]
        state = work / "state"
        if not work.name.startswith("cydbr.") or not (work / f".s.PGSQL.{port}").is_socket():
            raise RuntimeError("Expected a disposable PostgreSQL socket.")
        command = [Path(os.environ[prefix + "BIN"]) / "psql", "-h", work, "-p", port,
                   "-U", "recovery_fixture_admin", "-d", "recovery_source",
                   "-Xq", "-v", "ON_ERROR_STOP=1"]
        grants = ("\nALTER TABLE demo_orders ADD COLUMN reviewer_rank INTEGER NOT NULL DEFAULT 0;"
                  "\nGRANT SELECT ON demo_customers, demo_orders TO recovery_reader;\n")
    else:
        prefix = "CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_"
        socket = Path(os.environ[prefix + "SOCKET"])
        state = socket.parent / "state"
        if not socket.parent.name.startswith("cydbrm.") or not socket.is_socket():
            raise RuntimeError("Expected a disposable MySQL-family socket.")
        command = [Path(os.environ[prefix + "BIN"]) / engine, "--no-defaults",
                   "--protocol=SOCKET", f"--socket={socket}", "-uroot", "recoverysource"]
        reader = "'recovery_reader'@'127.0.0.1'"
        grants = (f"\nREVOKE ALL PRIVILEGES, GRANT OPTION FROM {reader};"
                  f"\nGRANT SELECT ON recoverysource.* TO {reader};\n")
    if Path(os.environ["CODEYARD_STATE_DIR"]) != state:
        raise RuntimeError("Expected isolated server state.")
    contents = seed.read_text()
    env = {"LC_ALL": "C"} if engine == "postgres" else {**os.environ, "LC_ALL": "C"}
    env.pop("MYSQL_PWD", None)
    subprocess.run(command, env=env, input=contents + grants, text=True, check=True)
    if engine == "postgres":
        target = ["recovery_target" if argument == "recovery_source" else argument for argument in command]
        subprocess.run(target, env=env, input="SET ROLE recovery_writer;\n" + contents, text=True, check=True)
    ca = manifest.with_suffix(".pem")
    shutil.copyfile(os.environ[prefix + "CA"], ca)
    temporary = manifest.with_suffix(".tmp")
    connection = {
        "address": os.environ[prefix + "SOURCE"],
        "password": os.environ[prefix + "SOURCE_PASSWORD"],
        "ca": str(ca),
    }
    if engine == "postgres":
        connection["target"] = {
            "address": os.environ[prefix + "TARGET"],
            "password": os.environ[prefix + "TARGET_PASSWORD"],
            "ca": str(ca),
        }
    temporary.write_text(json.dumps(connection))
    temporary.replace(manifest)
    sys.stdin.buffer.read()


def stop_fixture(process):
    process.stdin.close()  # EOF returns through the fixture's server shutdown and cleanup trap.
    try:
        process.wait(timeout=25)
    except subprocess.TimeoutExpired:
        process.terminate()
        process.wait(timeout=25)


def start_fixture(engine, bin_dir, scratch, stack):
    env = os.environ.copy()
    if not shutil.which("openssl"):
        return None, "OpenSSL is unavailable."
    if engine == "postgres":
        if bin_dir:
            env["CODEYARD_TEST_PG_BIN"] = str(bin_dir)
        elif not (env.get("CODEYARD_TEST_PG_BIN") or shutil.which("pg_config")):
            return None, "PostgreSQL tools are unavailable. Set --postgres-bin."
        runner = ["bash", SCRIPTS / "test-native-postgres-recovery.sh"]
    else:
        server = "mysqld" if engine == "mysql" else "mariadbd"
        if bin_dir:
            env["CODEYARD_TEST_MYSQL_BIN"] = str(bin_dir)
        elif not (shutil.which(server) and shutil.which(engine)):
            return None, f"Matching tools are unavailable. Set --{engine}-bin."
        else:
            # A global setting for one family member must not select the other member's binaries.
            env.pop("CODEYARD_TEST_MYSQL_BIN", None)
        runner = ["bash", SCRIPTS / "test-native-mysql-recovery.sh", engine]
    manifest = scratch / f"{engine}.json"
    if engine == "mysql":
        # MySQL clients still read the login-path file with --no-defaults.
        env["MYSQL_TEST_LOGIN_FILE"] = str(scratch / "mysql-demo-login.cnf")
    log = stack.enter_context((scratch / f"{engine}.log").open("wb"))
    hook = (
        "import runpy,sys; from pathlib import Path; "
        "runpy.run_path(sys.argv[1])['fixture'](sys.argv[2], *map(Path,sys.argv[3:]))"
    )
    process = subprocess.Popen(
        [*runner, sys.executable, "-c", hook, __file__, engine, scratch / "seed.sql", manifest],
        env=env, stdin=subprocess.PIPE, stdout=log, stderr=log, start_new_session=True,
    )
    stack.callback(stop_fixture, process)
    deadline = time.monotonic() + 60
    while not manifest.exists():
        if process.poll() is not None or time.monotonic() >= deadline:
            return None, "The disposable fixture could not start or seed its sample tables."
        time.sleep(0.1)
    return json.loads(manifest.read_text()), None


def endpoint(engine, connection):
    account, database = connection["address"].split(" ", 1)
    user, destination = account.split("@", 1)
    host, port = destination.split(":")
    return {"engine": "postgres" if engine == "postgres" else "mysql",
            "user": user, "host": host, "port": int(port), "database": database}


def seed_postgres_profiles(state, postgres):
    # Native V3 profile catalog. Deliberately store only metadata, never passwords or credential entries.
    profiles = []
    for name, environment, connection in (
        ("Demo desired", "unclassified", postgres),
        ("Demo current", "staging", postgres["target"]),
    ):
        profiles.append({"id": uuid.uuid4().hex, "name": name, "environment": environment,
                         "endpoint": endpoint("postgres", connection), "ca": Path(connection["ca"]).read_text()})
    catalog = state / "database-postgres"
    catalog.mkdir(mode=0o700)
    (catalog / "profiles.json").write_text(json.dumps({"version": 3, "profiles": profiles}))
    return [{**{key: value for key, value in item["endpoint"].items() if key != "user"},
             "environment": item["environment"]} for item in profiles]


def check_fixture(app, engines, env):
    driver = app.with_name(f"codeyard-database-driver{app.suffix}")
    caps = subprocess.check_output([driver, "--capabilities"], env=env, timeout=10)
    version = json.loads(caps)["native_protocol"]
    for engine, connection in engines.items():
        request = {
            "operation": "query", "sql": SMOKE_SQL,
            "source": {**endpoint(engine, connection),
                       "password": connection["password"], "read_only": True,
                       "ca_certificate_pem": Path(connection["ca"]).read_text()},
        }
        result = subprocess.run([driver, f"--native-protocol={version}", "query"],
                                input=json.dumps(request), text=True, capture_output=True,
                                env=env, timeout=30, check=True)
        banner, result_json = result.stdout.split("\n", 1)
        if banner != f"codeyard-database-driver native-protocol={version}":
            raise RuntimeError("Unexpected database companion greeting.")
        grid = json.loads(result_json).get("grid")
        if not grid or not grid.get("rows") or grid["rows"][0][0].get("text") != "40":
            raise RuntimeError(f"{LABEL[engine]} demo query did not return 40 paid orders.")
        print(f"{LABEL[engine]}: verified TLS query returned 40 paid orders.", flush=True)


def run_window(app, workspace, sqlite_path, env):
    steps = "Database Manager"
    if sys.platform == "darwin":
        steps += f";sqlite:{sqlite_path}"
    command = [app, workspace, "--no-extensions", "--do", steps]
    window = subprocess.Popen(command, cwd=workspace, env=env, start_new_session=True)
    try:
        return window.wait()
    finally:
        if window.poll() is None:
            window.terminate()
            try:
                window.wait(timeout=5)
            except subprocess.TimeoutExpired:
                window.kill()
                window.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path, help="packaged codeyard executable or macOS Codeyard.app")
    parser.add_argument("--check", action="store_true", help="start and verify fixtures, then clean up without opening the app")
    parser.add_argument("--require-all", action="store_true", help="fail unless all four engines are available")
    for engine in ENGINES:
        parser.add_argument(f"--{engine}-bin", type=Path, help=f"directory containing matching {LABEL[engine]} tools")
    args = parser.parse_args()
    app = args.app.resolve()
    if app.suffix == ".app":
        app = app / "Contents/MacOS/codeyard"
    if not app.is_file() or not os.access(app, os.X_OK):
        parser.error("--app must identify a packaged Codeyard executable or app bundle")
    with tempfile.TemporaryDirectory(prefix="codeyard-demo.") as path, ExitStack() as stack:
        scratch = Path(path).resolve()
        workspace, config, state = (scratch / name for name in ("workspace", "config", "state"))
        for directory in (workspace, config, state):
            directory.mkdir(mode=0o700)
        sqlite_path = workspace / "Database Manager Demo.sqlite3"
        seed = seed_sql()
        (scratch / "seed.sql").write_text(seed)
        with closing(sqlite3.connect(sqlite_path)) as database:
            database.executescript(seed)
            if database.execute(SMOKE_SQL).fetchone() != (40,):
                raise RuntimeError("The SQLite demo query did not return 40 paid orders.")
        (config / "settings.jsonc").write_text(
            json.dumps({
                "modules.database.enabled": True, "update.check": "manual",
                "security.workspaceTrust.startupPrompt": "never", "ui.language": "en",
                "window.restoreSession": False,
            }) + "\n"
        )
        app_env = {
            **os.environ, "CODEYARD_CONFIG_DIR": str(config), "CODEYARD_STATE_DIR": str(state),
            "CODEYARD_DEV": "1",
        }
        subprocess.run([app, "--check-database-driver"], env=app_env, timeout=10, check=True)
        engines = {}
        for engine in ENGINES:
            connection, error = start_fixture(engine, getattr(args, f"{engine}_bin"), scratch, stack)
            if error:
                print(f"{LABEL[engine]} unavailable — {error}", flush=True)
            else:
                engines[engine] = connection
        if args.require_all and len(engines) != len(ENGINES):
            return 1
        policy_path = scratch / "database-policy.json"
        endpoints = seed_postgres_profiles(state, engines["postgres"]) if "postgres" in engines else []
        policy_path.write_text(json.dumps({"version": 2, "allowed_write_environments": ["staging"], "endpoints": endpoints}))
        app_env["CODEYARD_DATABASE_POLICY"] = str(policy_path)
        if args.check:
            print("SQLite: sample query returned 40 paid orders.", flush=True)
            check_fixture(app, engines, app_env)
            return 0
        print(f"SQLite • Open local SQLite… → {sqlite_path}", flush=True)
        for engine, connection in engines.items():
            print(f"\n{LABEL[engine]} • Database connections…\n"
                  f"  Address: {connection['address']}\n"
                  f"  PEM CA:  {connection['ca']}\n"
                  f"  Password: {connection['password']}", flush=True)
        if "postgres" in engines:
            postgres = engines["postgres"]
            print(f"\nPostgreSQL schema review • prefilled profiles\n"
                  f"  Demo desired password: {postgres['password']}\n"
                  f"  Demo current password: {postgres['target']['password']}\n"
                  "  Open Demo desired and compare public with Demo current's public.", flush=True)
        print("\nOpen demo_orders, filter status by paid, then try a SQL tab. "
              "Use the ad-hoc connections without saving. Quit the demo app to clean up.", flush=True)
        return run_window(app, workspace, sqlite_path, app_env)


def request_shutdown(signum, _frame):
    # Let cleanup finish even if the terminal sends a second interrupt.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    sys.exit(128 + signum)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, request_shutdown)
    signal.signal(signal.SIGINT, request_shutdown)
    try:
        sys.exit(main())
    except (OSError, subprocess.SubprocessError, RuntimeError):
        sys.exit("The Database Manager demo could not start or verify.")
