#!/usr/bin/env python3
"""Run the native session monitor and history-to-plan flow against a disposable TLS database."""

import argparse
import os
from pathlib import Path
import select
import subprocess
import sys
import time

TEST = "workbench::database_glue::postgres::session_activity::tests::native_session_activity_preserves_sql_and_retries_errors"


def check_fixture(engine, binary):
    prefix = "CODEYARD_TEST_NATIVE_" + ("PG" if engine == "postgres" else "MYSQL") + "_RECOVERY_"
    address = os.environ[prefix + "SOURCE"]
    login, database = address.split()
    user, server = login.rsplit("@", 1)
    host, port = server.rsplit(":", 1)
    if host != "127.0.0.1" or user != "recovery_reader":
        raise RuntimeError("Expected a disposable loopback reader connection")
    ca = os.environ[prefix + "CA"]
    password = os.environ[prefix + "SOURCE_PASSWORD"]
    env = dict(os.environ, CODEYARD_TEST_NATIVE_SESSION_ACTIVITY=address, CODEYARD_TEST_NATIVE_SESSION_ENGINE=engine,
               CODEYARD_TEST_NATIVE_SESSION_PASSWORD=password, CODEYARD_TEST_NATIVE_SESSION_CA=ca,
               CODEYARD_CONFIG_DIR=str(Path(os.environ["CODEYARD_STATE_DIR"]).parent / "config"))
    Path(env["CODEYARD_CONFIG_DIR"]).mkdir(exist_ok=True)

    def check(count, **extra_env):
        print(f"{engine}: {count} other session(s)", flush=True)
        subprocess.run([binary, "--exact", TEST, "--nocapture"], env=dict(env, CODEYARD_TEST_NATIVE_SESSION_COUNT=str(count), **extra_env), check=True)

    check(0)
    tools = Path(os.environ[prefix + "BIN"])
    if engine == "postgres":
        command = [tools / "psql", "-XqAtw", "-h", host, "-p", port, "-U", user, "-d", database, "-v", "ON_ERROR_STOP=1"]
        client_env = dict(env, PGPASSWORD=password, PGSSLMODE="verify-full", PGSSLROOTCERT=ca)
        wait_query = "BEGIN READ ONLY"
    else:
        verify = "--ssl-mode=VERIFY_IDENTITY" if engine == "mysql" else "--ssl-verify-server-cert"
        command = [tools / engine, "--no-defaults", "--protocol=TCP", "--batch", "--unbuffered", "--skip-column-names",
                   verify, "--ssl-ca=" + ca, "--host=" + host, "--port=" + port, "--user=" + user, database]
        client_env = dict(env, MYSQL_PWD=password)
        wait_query = "SELECT SLEEP(60)"

    # The first result proves the peer is connected before GPUI requests the next snapshot.
    peer = subprocess.Popen(command, env=client_env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        peer.stdin.write(f"SELECT 1;\n{wait_query};\n")
        peer.stdin.flush()
        if not select.select([peer.stdout], [], [], 10)[0] or peer.stdout.readline().strip() != "1":
            raise RuntimeError("Could not observe the second database session")
        check(1)
    finally:
        peer.terminate()
        peer.wait(timeout=10)
        peer.stdin.close()
        peer.stdout.close()

    if engine == "postgres":
        check_lock_wait(command, command, client_env, check, visible=True)
        admin = [tools / "psql", "-XqAtw", "-h", os.environ[prefix + "SOCKET"], "-p", port,
                 "-U", "recovery_fixture_admin", "-d", database, "-v", "ON_ERROR_STOP=1"]
        check_lock_wait(command, admin, client_env, check, visible=False)


def check_lock_wait(command, holder_command, client_env, check, visible):
    def open_peer(args):
        return subprocess.Popen(args, env=client_env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def submit(peer, sql):
        peer.stdin.write(sql + "\n")
        peer.stdin.flush()

    def read_pid(peer):
        if not select.select([peer.stdout], [], [], 10)[0]:
            raise RuntimeError("PostgreSQL fixture did not report its session ID")
        return int(peer.stdout.readline().strip())

    with open_peer(holder_command) as holder, open_peer(command) as waiter:
        try:
            submit(holder, "SELECT pg_backend_pid() FROM pg_advisory_lock(763929);")
            holder_pid = read_pid(holder)
            submit(waiter, "SELECT pg_backend_pid(); SELECT pg_advisory_lock(763929);")
            waiter_pid = read_pid(waiter)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                blocked = subprocess.check_output(
                    [*command, "-c", f"SELECT {holder_pid} = ANY(pg_blocking_pids({waiter_pid}))"],
                    env=client_env, text=True,
                ).strip()
                if blocked == "t":
                    break
                time.sleep(0.05)
            else:
                raise RuntimeError("PostgreSQL did not observe the disposable lock wait")
            expected_holder = str(holder_pid) if visible else "hidden"
            check(2 if visible else 1, CODEYARD_TEST_NATIVE_SESSION_LOCK=f"{waiter_pid}:{expected_holder}")
        finally:
            holder.terminate()
            waiter.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", choices=["postgres", "mysql", "mariadb"])
    parser.add_argument("app_tests", type=Path)
    parser.add_argument("--inside-fixture", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.app_tests.resolve(strict=True)
    if args.inside_fixture:
        check_fixture(args.engine, binary)
        return
    if TEST + ": test" not in subprocess.check_output([binary, "--list", "--exact", TEST], text=True).splitlines():
        parser.error("The app test executable must contain the session activity test")
    if not os.access(binary.with_name("codeyard-database-driver"), os.X_OK):
        parser.error("Build the matching codeyard-database-driver beside the app test executable")
    scripts = Path(__file__).resolve().parent
    fixture = [scripts / "test-native-postgres-recovery.sh"] if args.engine == "postgres" else [scripts / "test-native-mysql-recovery.sh", args.engine]
    subprocess.run([*fixture, sys.executable, __file__, "--inside-fixture", args.engine, binary], check=True)


if __name__ == "__main__":
    main()
