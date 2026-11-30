#!/usr/bin/env python3
"""Check Codeyard mutual TLS or run a command against a disposable read-only sample."""

import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import time


SCRIPT = Path(__file__).resolve()
POSTGRES_RECOVERY = SCRIPT.with_name("test-native-postgres-recovery.sh")
MYSQL_RECOVERY = SCRIPT.with_name("test-native-mysql-recovery.sh")
COMMAND = "--check-database-client-connection"
VALIDATE = "--validate-stdin"
ROLE = "codeyard_connection_fixture"
DATABASE = "recovery_target"
POSTGRES_PREFIX = "CODEYARD_TEST_NATIVE_PG_RECOVERY_"
MYSQL_PREFIX = "CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_"
CLIENT_TLS_PREFIX = "CODEYARD_TEST_CLIENT_TLS_"
ENGINES = ("postgres", "mysql", "mariadb")
CLIENT_CERT_NAME = "connection-client.pem"
CLIENT_KEY_NAME = "connection-client-key.pem"


def checked_postgres_fixture():
    directory = Path(os.environ[POSTGRES_PREFIX + "SOCKET"])
    port = os.environ[POSTGRES_PREFIX + "PORT"]
    if (
        not directory.is_absolute()
        or not directory.name.startswith("cydbr.")
        or not port.isdecimal()
        or not (directory / f".s.PGSQL.{port}").is_socket()
        or Path(os.environ["CODEYARD_STATE_DIR"]) != directory / "state"
        or Path(os.environ[POSTGRES_PREFIX + "CA"]) != directory / "ca.pem"
    ):
        raise SystemExit("A disposable PostgreSQL recovery fixture is required.")
    return directory, port


def checked_mysql_fixture(flavor):
    socket = Path(os.environ[MYSQL_PREFIX + "SOCKET"])
    directory = socket.parent
    endpoint = os.environ[MYSQL_PREFIX + "SOURCE"]
    address = re.fullmatch(r"recovery_reader@127\.0\.0\.1:([0-9]+) recoverysource", endpoint)
    if (
        os.environ[MYSQL_PREFIX + "FLAVOR"] != flavor
        or not directory.is_absolute()
        or not directory.name.startswith("cydbrm.")
        or socket.name != "mysql.sock"
        or not socket.is_socket()
        or Path(os.environ["CODEYARD_STATE_DIR"]) != directory / "state"
        or Path(os.environ[MYSQL_PREFIX + "CA"]) != directory / "ca.pem"
        or address is None
    ):
        raise SystemExit("A disposable MySQL-family recovery fixture is required.")
    return directory, address[1]


def psql(directory, port, sql):
    result = subprocess.run(
        [
            str(Path(os.environ[POSTGRES_PREFIX + "BIN"]) / "psql"),
            "-h", str(directory), "-p", port, "-U", "recovery_fixture_admin", "-d", DATABASE,
            "-XqAt", "-v", "ON_ERROR_STOP=1",
        ],
        input=sql,
        text=True,
        env={"LC_ALL": "C"},
        capture_output=True,
        timeout=8,
    )
    if result.returncode:
        raise SystemExit("Could not prepare the disposable PostgreSQL verification role.")
    return result.stdout.strip()


def openssl(*args):
    result = subprocess.run(["openssl", *args], capture_output=True, timeout=15)
    if result.returncode:
        raise SystemExit("Could not create disposable client-certificate fixtures.")


def create_client_identity(directory):
    client_key = directory / CLIENT_KEY_NAME
    client_csr = directory / "connection-client.csr"
    client_cert = directory / CLIENT_CERT_NAME
    client_extensions = directory / "connection-client.ext"
    client_extensions.write_text("extendedKeyUsage=clientAuth\nkeyUsage=digitalSignature\n", encoding="ascii")
    openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", f"/CN={ROLE}", "-keyout", client_key, "-out", client_csr)
    openssl(
        "x509", "-req", "-days", "1", "-sha256", "-extfile", client_extensions, "-in", client_csr,
        "-CA", directory / "ca.pem", "-CAkey", directory / "ca.key", "-set_serial", "2", "-out", client_cert,
    )


def wrong_client_identity(directory, issuer):
    wrong_key = directory / "connection-wrong-key.pem"
    wrong_ca = directory / "connection-wrong-ca.pem"
    wrong_config = directory / "connection-wrong-ca.cnf"
    wrong_config.write_text(
        "[req]\ndistinguished_name = name\nx509_extensions = authority\nprompt = no\n"
        f"[name]\nCN = {issuer}\n"
        "[authority]\nbasicConstraints = critical,CA:TRUE\nkeyUsage = critical,keyCertSign,cRLSign\n",
        encoding="ascii",
    )
    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-sha256",
            "-config", wrong_config, "-keyout", wrong_key, "-out", wrong_ca)
    return wrong_ca.read_text(encoding="ascii"), wrong_key.read_text(encoding="ascii")


def configure_postgres(directory, port, password, seed_sample):
    (directory / "data" / "connection-client-ca.pem").write_bytes((directory / "ca.pem").read_bytes())
    hba = directory / "data" / "pg_hba.conf"
    hba.write_text(
        f"hostssl {DATABASE} {ROLE} 127.0.0.1/32 scram-sha-256 clientcert=verify-full\n"
        + hba.read_text(encoding="utf-8"),
        encoding="utf-8",
    )
    psql(directory, port, f"""
        CREATE ROLE {ROLE} LOGIN PASSWORD '{password}' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
        GRANT CONNECT ON DATABASE {DATABASE} TO {ROLE};
        ALTER SYSTEM SET ssl_ca_file = 'connection-client-ca.pem';
        SELECT pg_reload_conf();
    """)
    if seed_sample:
        psql(directory, port, f"""
            REVOKE TEMPORARY ON DATABASE {DATABASE} FROM PUBLIC;
            CREATE SCHEMA client_identity_lab;
            CREATE TABLE client_identity_lab.items(id INTEGER PRIMARY KEY, label TEXT NOT NULL);
            INSERT INTO client_identity_lab.items VALUES (7, 'verified client identity');
            GRANT USAGE ON SCHEMA client_identity_lab TO {ROLE};
            GRANT SELECT ON client_identity_lab.items TO {ROLE};
        """)
    deadline = time.monotonic() + 5
    while psql(directory, port, "SHOW ssl_ca_file;") != "connection-client-ca.pem":
        if time.monotonic() >= deadline:
            raise SystemExit("The disposable PostgreSQL server did not load its client CA.")
        time.sleep(0.05)


def configure_mysql(flavor, directory, password, seed_sample):
    environment = dict(os.environ, LC_ALL="C")
    environment.pop("MYSQL_PWD", None)
    grants = f"GRANT SELECT ON recoverysource.* TO '{ROLE}'@'127.0.0.1';"
    if seed_sample:
        grants = f"""
            CREATE TABLE recoverysource.client_connection_items(id INTEGER PRIMARY KEY, label VARCHAR(100) NOT NULL);
            INSERT INTO recoverysource.client_connection_items VALUES (7, 'verified client identity');
            GRANT SELECT ON recoverysource.client_connection_items TO '{ROLE}'@'127.0.0.1';
        """
    result = subprocess.run(
        [
            str(Path(os.environ[MYSQL_PREFIX + "BIN"]) / flavor),
            "--no-defaults", "--protocol=SOCKET", f"--socket={directory / 'mysql.sock'}", "-uroot", "--batch",
        ],
        input=f"""
            CREATE USER '{ROLE}'@'127.0.0.1' IDENTIFIED BY '{password}' REQUIRE SUBJECT '/CN={ROLE}';
            {grants}
        """,
        text=True,
        env=environment,
        capture_output=True,
        timeout=8,
    )
    if result.returncode:
        raise SystemExit("Could not prepare the disposable MySQL-family verification role.")


def require_result(executable, args, document, expected, code):
    body = json.dumps(document, separators=(",", ":")).encode("utf-8") if document is not None else b""
    result = subprocess.run([executable, *args], input=body, capture_output=True, timeout=25)
    wanted = b""
    if expected is not None:
        wanted = (f'{{"version":1,"status":"{expected}"}}\n').encode("ascii")
    if result.returncode != code or result.stdout != wanted or result.stderr:
        # Never echo stdout/stderr on a mismatch. This command receives actual
        # fixture credentials, and verifying their absence is part of the check.
        raise SystemExit(f"Expected status {expected or 'usage'} and exit {code}; result was not exact or redacted.")


def file_sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def packaged_identity(executable):
    suffix = ".exe" if os.name == "nt" else ""
    driver = executable.with_name("codeyard-database-driver" + suffix)
    if driver.is_symlink() or not driver.is_file() or not os.access(driver, os.X_OK):
        raise SystemExit("The packaged Codeyard executable requires an adjacent regular companion.")
    app_sha256, driver_sha256 = file_sha256(executable), file_sha256(driver)
    result = subprocess.run([driver, "--capabilities"], stdin=subprocess.DEVNULL, capture_output=True, timeout=15)
    capabilities = re.fullmatch(rb'\{"component":"codeyard-database-driver","native_protocol":([1-9][0-9]{0,8})\}\n', result.stdout)
    if result.returncode != 0 or result.stderr or capabilities is None:
        raise SystemExit("The packaged companion could not report its native protocol.")
    return dict(app_sha256=app_sha256, driver_sha256=driver_sha256, protocol=int(capabilities[1]))


def run_fixture(flavor, arguments, command_mode, output_path=None):
    os.umask(0o077)
    password = secrets.token_hex(24)
    if flavor == "postgres":
        directory, port = checked_postgres_fixture()
        configure_postgres(directory, port, password, command_mode)
        issuer, database, engine = "Codeyard disposable recovery CA", DATABASE, flavor
        relation = "client_identity_lab.items"
    else:
        directory, port = checked_mysql_fixture(flavor)
        configure_mysql(flavor, directory, password, command_mode)
        issuer, database, engine = "Codeyard disposable MySQL fixture CA", "recoverysource", "mysql"
        relation = "recoverysource.client_connection_items"
    environment_dir = directory / "client-connection-config"
    state_dir = directory / "state"
    if output_path is not None and any(output_path.resolve().is_relative_to(path) for path in (environment_dir, state_dir)):
        raise SystemExit("The receipt must be outside the disposable application state and settings.")
    environment_dir.mkdir()
    os.environ["CODEYARD_CONFIG_DIR"] = str(environment_dir)
    create_client_identity(directory)
    address = f"{ROLE}@127.0.0.1:{port} {database}"
    ca_file = directory / "ca.pem"
    certificate_file = directory / CLIENT_CERT_NAME
    key_file = directory / CLIENT_KEY_NAME
    if command_mode:
        password_file = directory / "connection-password"
        with password_file.open("x", encoding="ascii") as output:
            output.write(password + "\n")
        child_env = {
            key: value for key, value in os.environ.items()
            if not key.startswith((POSTGRES_PREFIX, MYSQL_PREFIX, CLIENT_TLS_PREFIX))
        }
        child_env.update({CLIENT_TLS_PREFIX + key: str(value) for key, value in {
            "ENGINE": engine, "FLAVOR": flavor, "ADDRESS": address, "RELATION": relation,
            "PASSWORD_FILE": password_file, "CA_FILE": ca_file, "CERT_FILE": certificate_file, "KEY_FILE": key_file,
        }.items()})
        os.execvpe(arguments[0], arguments, child_env)

    executable = app_binary(arguments[0]).resolve(strict=True)
    identity = packaged_identity(executable) if output_path is not None else None
    wrong_ca, wrong_key = wrong_client_identity(directory, issuer)
    document = {
        "version": 1,
        "engine": engine,
        "address": address,
        "password": password,
        "ca_certificate_pem": ca_file.read_text(encoding="ascii"),
        "client_certificate_pem": certificate_file.read_text(encoding="ascii"),
        "client_private_key_pem": key_file.read_text(encoding="ascii"),
    }
    command = [COMMAND, VALIDATE]
    require_result(executable, command, document, "verified", 0)
    rejected = []
    for name, fields, expected in (
        ("wrong_ca", {"ca_certificate_pem": wrong_ca}, "tls_failed"),
        ("wrong_server_name", {"address": f"{ROLE}@localhost:{port} {database}"}, "tls_failed"),
        ("wrong_password", {"password": secrets.token_hex(24)}, "authentication_failed"),
        ("wrong_private_key", {"client_private_key_pem": wrong_key}, "tls_failed"),
    ):
        require_result(executable, command, dict(document, **fields), expected, 1)
        rejected.append(name)
    require_result(executable, command, document, "verified", 0)
    require_result(executable, command, {key: value for key, value in document.items() if key != "client_private_key_pem"}, "invalid_request", 1)
    rejected.append("missing_private_key")
    require_result(executable, [*command, "--unexpected"], None, None, 2)
    if output_path is not None and identity != packaged_identity(executable):
        raise SystemExit("The packaged app or companion changed during mutual TLS verification.")
    if any(environment_dir.iterdir()) or any(state_dir.iterdir()):
        raise SystemExit("The headless verification persisted files in the disposable Codeyard state or settings.")
    if output_path is not None:
        receipt = dict(version=1, flavor=flavor, **identity, verified=True, rejected=rejected, state_untouched=True)
        try:
            with output_path.open("x", encoding="utf-8") as stream:
                stream.write(json.dumps(receipt, separators=(",", ":")) + "\n")
        except OSError:
            raise SystemExit("Could not create a new mutual TLS receipt.") from None
    print(f"Verified {flavor} mutual TLS and redacted rejection of the wrong CA, server name, password and client key.")
    return 0


def app_binary(argument):
    executable = Path(argument).resolve(strict=True)
    if executable.suffix == ".app":
        executable /= "Contents/MacOS/codeyard"
    if not executable.is_file() or not os.access(executable, os.X_OK):
        raise SystemExit("Supply an executable Codeyard binary or a macOS Codeyard.app bundle.")
    return executable


def receipt_option(args):
    if args[:1] != ["--output"]:
        return None, args
    if len(args) != 3 or args[2].startswith("-"):
        raise SystemExit("--output requires an absolute new receipt path and a Codeyard executable.")
    path = Path(args[1])
    if not path.is_absolute() or path.exists() or path.is_symlink() or not path.parent.is_dir():
        raise SystemExit("--output requires an absolute new receipt path in an existing directory.")
    return path, args[2:]


def main(args):
    if len(args) >= 3 and args[0] == "--fixture" and args[1] in ENGINES:
        flavor, args = args[1], args[2:]
        output_path, args = receipt_option(args)
        if args[0] == "--command" and len(args) >= 2:
            return run_fixture(flavor, args[1:], command_mode=True)
        if len(args) == 1 and args[0] != "--command":
            return run_fixture(flavor, args, command_mode=False, output_path=output_path)
        raise SystemExit("Invalid internal fixture arguments.")
    flavor = "postgres"
    if len(args) >= 2 and args[0] == "--engine":
        flavor = args[1]
        args = args[2:]
    output_path, args = receipt_option(args)
    if not args or flavor not in ENGINES or (args[0] == "--command" and len(args) == 1) or (args[0] != "--command" and len(args) != 1):
        raise SystemExit(f"usage: {SCRIPT.name} [--engine postgres|mysql|mariadb] ([--output /absolute/new.json] /path/to/codeyard | --command executable [args...])")
    if args[0] != "--command":
        args = [str(app_binary(args[0]))]
    fixture = [str(POSTGRES_RECOVERY)] if flavor == "postgres" else [str(MYSQL_RECOVERY), flavor]
    output_args = ["--output", str(output_path)] if output_path is not None else []
    os.execv("/bin/bash", ["/bin/bash", *fixture, sys.executable, str(SCRIPT), "--fixture", flavor, *output_args, *args])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
