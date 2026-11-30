#!/usr/bin/env python3
"""Exercise reviewed SQL, the PostgreSQL driver and the audit collector together."""

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import socketserver
import ssl
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request


SCRIPT = Path(__file__).resolve()
TEST = "workbench::database_glue::postgres::audit_tests::native_reviewed_sql_requires_managed_collector_before_live_write"
PEER_TEST = "workbench::database_glue::postgres::audit_tests::native_managed_audit_peer_can_apply_reviewed_sql"
AUDIT_EVENTS = "/v1/audit/events"
AUDIT_HEAD = "/v1/audit/head"
AUDIT_HEARTBEAT = "/v1/audit/heartbeat"
MAX_RELAY_BODY = 16 * 1024


def socket_directory():
    directory = Path(os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"])
    port = os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"]
    if (
        not directory.is_absolute()
        or not directory.name.startswith("cydbr.")
        or not port.isdecimal()
        or not (directory / f".s.PGSQL.{port}").is_socket()
        or Path(os.environ["CODEYARD_STATE_DIR"]) != directory / "state"
    ):
        raise SystemExit("a disposable PostgreSQL recovery fixture is required")
    return directory


def psql(sql):
    return subprocess.check_output(
        [
            str(Path(os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN"]) / "psql"),
            "-h", str(socket_directory()), "-p", os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"],
            "-U", "recovery_fixture_admin", "-d", "recovery_target",
            "-XqAt", "-v", "ON_ERROR_STOP=1",
        ],
        input=sql,
        text=True,
        env={"LC_ALL": "C"},
    ).splitlines()


def make_authority(directory, openssl):
    config = directory / "ca.cnf"
    config.write_text("[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=ca\n"
                      "[dn]\nCN=Codeyard disposable machine audit CA\n"
                      "[ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n",
                      encoding="ascii")
    subprocess.run([openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-sha256",
                    "-config", config, "-keyout", directory / "ca.key", "-out", directory / "ca.pem"],
                   capture_output=True, check=True, timeout=20)


def loopback_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def make_collector_config(directory):
    ca = directory / "ca.pem"
    key = directory / "audit-server.key"
    csr = directory / "audit-server.csr"
    cert = directory / "audit-server.pem"
    extensions = directory / "audit-server.ext"
    extensions.write_text("subjectAltName = DNS:localhost\nextendedKeyUsage = serverAuth\nauthorityKeyIdentifier = keyid:always\n",
                          encoding="ascii")
    subprocess.run(
        ["openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost", "-keyout", key, "-out", csr],
        check=True, capture_output=True,
    )
    subprocess.run(
        [
            "openssl", "x509", "-req", "-days", "2", "-sha256", "-extfile", extensions, "-in", csr,
            "-CA", ca, "-CAkey", directory / "ca.key", "-CAserial", directory / "audit-ca.srl", "-CAcreateserial", "-out", cert,
        ],
        check=True, capture_output=True,
    )
    port = loopback_port()
    installation, token = secrets.token_hex(16), secrets.token_hex(32)
    fixture = {
        "url": f"https://localhost:{port}", "installation": installation,
        "ca_pem": ca.read_text(), "token": token, "head_before": 0,
    }
    database_dir = directory / "audit-ledger"
    database_dir.mkdir(mode=0o700)
    config = directory / "audit-receiver.json"
    config.write_text(json.dumps({
        "version": 1, "listen": f"127.0.0.1:{port}", "database": str(database_dir / "audit.sqlite"),
        "tls_certificate": str(cert), "tls_private_key": str(key),
        "installations": [{"id": installation, "token_sha256": hashlib.sha256(token.encode("ascii")).hexdigest()}],
    }))
    client = directory / "audit-client.json"
    client.write_text(json.dumps(fixture))
    return config, client, fixture


def unrelated_collector_ca(directory):
    certificate = directory / "untrusted-audit-ca.pem"
    key = directory / "untrusted-audit-ca.key"
    subprocess.run(
        ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-sha256",
         "-config", directory / "ca.cnf", "-keyout", key, "-out", certificate],
        check=True, capture_output=True, timeout=10,
    )
    key.unlink()
    authorities = (directory / "ca.pem", certificate)
    subjects = [subprocess.check_output(["openssl", "x509", "-in", authority, "-noout", "-subject"], timeout=5)
                for authority in authorities]
    unrelated = certificate.read_text()
    if subjects[0] != subjects[1] or unrelated == authorities[0].read_text():
        raise RuntimeError("the untrusted collector certificate must use the same subject and an independent key")
    return unrelated


class Collector:
    def __init__(self, executable, config, fixture):
        self.command = [str(executable), "--config", str(config)]
        self.process = None
        self.fixture = fixture
        self.http = urllib.request.build_opener(
            urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=ssl.create_default_context(cadata=fixture["ca_pem"])),
        )

    def request(self, installation, token, route, body=None):
        headers = {"Authorization": "Bearer " + token, "X-Codeyard-Installation": installation}
        if body is not None:
            headers["Content-Type"] = "application/json"
        return urllib.request.Request(self.fixture["url"] + route, headers=headers, data=body)

    def start(self, expected=200):
        if self.process is not None:
            raise RuntimeError("audit fixture collector is already running")
        self.process = subprocess.Popen(self.command, stdin=subprocess.DEVNULL)
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                break
            if self.head_status(self.fixture["token"]) == expected:
                return
            time.sleep(0.05)
        self.stop()
        raise RuntimeError("audit fixture collector did not become ready")

    def stop(self):
        if self.process is None:
            return
        if self.process.poll() is None:
            self.process.terminate()
        try:
            self.process.wait(timeout=17)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)
        finally:
            self.process = None

    def verify(self, *options):
        return json.loads(subprocess.check_output([*self.command, "--verify", *options], text=True))

    def backup(self, destination, *options):
        return json.loads(subprocess.check_output([*self.command, "--backup-ledger", destination, *options], text=True))

    def status(self, *options):
        report = json.loads(subprocess.check_output([*self.command, "--status", *options], text=True))
        if report["version"] != 1:
            raise RuntimeError("invalid fleet status version")
        return report["installations"]

    def reload(self, expected):
        if self.process is None or self.process.poll() is not None:
            raise RuntimeError("audit fixture collector is not running")
        self.process.send_signal(signal.SIGHUP)
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline and self.process.poll() is None:
            if all(self.head_status(token) == status for token, status in expected):
                return
            time.sleep(0.05)
        raise RuntimeError("audit fixture collector did not reload the expected credentials")

    def head_status(self, token, *, installation=None):
        try:
            request = self.request(installation or self.fixture["installation"], token, AUDIT_HEAD)
            with self.http.open(request, timeout=0.4) as response:
                return response.status
        except urllib.error.HTTPError as error:
            error.close()
            return error.code
        except OSError:
            return None

    def read_head(self, token):
        request = self.request(self.fixture["installation"], token, AUDIT_HEAD)
        with self.http.open(request, timeout=3) as response:
            return json.load(response)


class FleetPeer:
    """Observe the native peer's chain and probe cross-installation credentials."""

    def __init__(self, collector):
        self.collector = collector
        self.installation = secrets.token_hex(16)
        self.token = secrets.token_hex(32)
        self.head = dict(version=1, installation=self.installation, sequence=0, digest="0" * 64)

    def check(self, route, expected, *, body=None, installation=None, token=None):
        request = self.collector.request(installation or self.installation, token or self.token, route, body)
        try:
            response = self.collector.http.open(request, timeout=3)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            if response.status != expected:
                raise RuntimeError(f"fleet peer expected HTTP {expected} for {route}, got {response.status}")
            if expected == 200:
                return json.load(response)

    def verify_head(self):
        if self.check(AUDIT_HEAD, 200) != self.head:
            raise RuntimeError("fleet peer returned an unexpected receipt")

    def observe_head(self, sequence):
        head = self.check(AUDIT_HEAD, 200)
        if (not isinstance(head, dict) or head.keys() != self.head.keys()
                or type(head["version"]) is not int or head["version"] != 1
                or head["installation"] != self.installation
                or type(head["sequence"]) is not int or head["sequence"] != sequence
                or not isinstance(head["digest"], str) or not re.fullmatch(r"[0-9a-f]{64}", head["digest"])
                or head["digest"] == self.head["digest"]):
            raise RuntimeError("the native peer did not advance to the expected receipt")
        self.head = head


class LostAcknowledgement:
    def __init__(self, collector):
        self.collector = collector
        self.lock = threading.Lock()
        self.armed = None
        self.dropped = None
        self.verified = []
        self.terminal_head = None

    def arm(self, outcome, sequence):
        with self.lock:
            if self.armed is not None:
                raise RuntimeError("another receipt is already selected for loss")
            self.armed = outcome, sequence

    def matches(self, payload, reply, headers):
        with self.lock:
            if self.armed is None or self.dropped is not None:
                return False
            outcome, sequence = self.armed
            envelope = json.loads(payload)
            if (envelope["installation"] != self.collector.fixture["installation"]
                    or envelope["event"]["outcome"] != outcome or envelope["sequence"] != sequence):
                return False
            expected = {key: envelope[key] for key in ("version", "installation", "sequence", "digest")}
            if json.loads(reply) != expected:
                raise RuntimeError("collector did not acknowledge the exact selected event")
            # Check the persisted head directly with a fresh HTTPS request.
            # The app never receives either upstream reply for this exchange.
            request = urllib.request.Request(self.collector.fixture["url"] + AUDIT_HEAD, headers=headers)
            with self.collector.http.open(request, timeout=3) as response:
                if response.status != 200 or json.load(response) != expected:
                    raise RuntimeError("collector did not commit the selected event")
            if outcome == "applied":
                self.terminal_head = expected
            self.dropped = self.armed
            return True

    def reopen(self):
        with self.lock:
            if self.dropped is None:
                raise RuntimeError("the selected acknowledgement was never lost")
            self.verified.append(self.dropped)
            outcome, sequence = self.dropped
            self.armed = self.dropped = None
        print(f"Suppressed the committed {outcome} acknowledgement at sequence {sequence}.", flush=True)

    def assert_verified(self):
        with self.lock:
            if self.armed is not None or self.verified != [("started", 5), ("applied", 8)]:
                raise RuntimeError("fixture did not lose both real committed audit acknowledgements")


@contextmanager
def audit_relay(collector, certificate, private_key, loss):
    failures = 0
    failures_lock = threading.Lock()

    def handshake_failures():
        with failures_lock:
            return failures

    class RelayServer(http.server.ThreadingHTTPServer):
        def handle_error(self, request, client_address):
            nonlocal failures
            if isinstance(sys.exc_info()[1], ssl.SSLError):
                with failures_lock:
                    failures += 1
                return
            super().handle_error(request, client_address)

    class Relay(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_):
            pass  # Do not emit per-request fixture headers, identities, or data.

        def do_GET(self):
            self.forward((AUDIT_HEAD,))

        def do_POST(self):
            self.forward((AUDIT_EVENTS, AUDIT_HEARTBEAT))

        def forward(self, routes):
            self.close_connection = True
            self.connection.settimeout(5)
            if self.path not in routes or self.headers.get("Transfer-Encoding") is not None:
                self.send_error(400)
                return
            length = self.headers.get("Content-Length", "0")
            if not length.isascii() or not length.isdecimal() or len(length) > 5 or int(length) > MAX_RELAY_BODY:
                self.send_error(400)
                return
            auth = {key: self.headers[key] for key in ("Authorization", "X-Codeyard-Installation") if key in self.headers}
            try:
                payload = self.rfile.read(int(length))
                if len(payload) != int(length):
                    return
                headers = dict(auth)
                if self.headers.get("Content-Type"):
                    headers["Content-Type"] = self.headers["Content-Type"]
                request = urllib.request.Request(
                    collector.fixture["url"] + self.path,
                    data=payload if self.command == "POST" else None,
                    headers=headers,
                    method=self.command,
                )
                try:
                    response = collector.http.open(request, timeout=4)
                except urllib.error.HTTPError as error:
                    response = error
                with response:
                    status = response.code
                    content_type = response.headers.get("Content-Type")
                    body = response.read(MAX_RELAY_BODY + 1)
                if len(body) > MAX_RELAY_BODY:
                    raise RuntimeError("unexpected collector reply size")
                if self.path == AUDIT_EVENTS and status == 200 and loss.matches(payload, body, auth):
                    # Do not send response headers or body. The connection
                    # closes after the real collector has committed the ACK.
                    self.connection.shutdown(socket.SHUT_RDWR)
                    return
                self.send_response(status)
                if content_type:
                    self.send_header("Content-Type", content_type)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (OSError, RuntimeError, ValueError, KeyError):
                # A disconnected backend or client is an expected test fault.
                # A failed proof cannot be accepted by the reopen control.
                return

    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(certificate, private_key)
    with RelayServer(("127.0.0.1", 0), Relay) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        thread.start()
        try:
            yield f"https://localhost:{server.server_port}", handshake_failures
        finally:
            server.shutdown()
            thread.join()


def replace_private_json(path, content):
    temporary = path.with_name("." + path.name + "-" + secrets.token_hex(8))
    try:
        with temporary.open("x") as file:
            json.dump(content, file)
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


@contextmanager
def controls(path, collector, actions):
    class Control(socketserver.StreamRequestHandler):
        def handle(self):
            self.connection.settimeout(3)
            try:
                actions[self.rfile.readline(48)]()
            except (OSError, RuntimeError, KeyError, subprocess.SubprocessError, ValueError):
                self.wfile.write(b"error\n")
            else:
                self.wfile.write(b"ok\n")

    with socketserver.UnixStreamServer(str(path), Control) as server:
        worker = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        worker.start()
        try:
            yield
        finally:
            server.shutdown()
            worker.join()
            collector.stop()


def control(action):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(25)
        connection.connect(str(socket_directory() / "audit.sock"))
        connection.sendall((action + "\n").encode("ascii"))
        with connection.makefile("rb") as response:
            if response.readline(16) != b"ok\n":
                raise SystemExit("audit fixture control failed")


def file_sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def packaged_receipt(test_binary, collector_binary, app, fixture, directory):
    driver_name = "codeyard-database-driver"
    driver = Path(app).with_name(driver_name)
    test_driver = Path(test_binary).with_name(driver_name)
    digest = file_sha256(driver)
    if file_sha256(test_driver) != digest:
        raise SystemExit("the native audit test binary is not paired with the packaged companion")
    capabilities = subprocess.run([driver, "--capabilities"], capture_output=True, env={"LC_ALL": "C"}, timeout=5)
    protocol = json.loads(capabilities.stdout) if capabilities.returncode == 0 and not capabilities.stderr else {}
    if (protocol.get("component") != driver_name or type(protocol.get("native_protocol")) is not int
            or protocol["native_protocol"] <= 0):
        raise SystemExit("the package did not identify a native database companion")

    scope = directory / "enrollment-cli"
    scope.mkdir(mode=0o700)
    state = scope / "state"
    config = scope / "config"
    env = {"LC_ALL": "C", "CODEYARD_STATE_DIR": str(state), "CODEYARD_CONFIG_DIR": str(config)}
    public = {"version": 1, "url": fixture["url"], "installation": fixture["installation"],
              "credential": "disposable-package-audit", "ca_pem": fixture["ca_pem"]}
    command = [app, "--check-database-audit-enrollment", "--validate-stdin"]
    valid = json.dumps(public).encode("utf-8")
    cases = {
        "valid": valid,
        "inline_token": json.dumps(dict(public, token="unexpected-field")).encode("utf-8"),
        "positional_array": json.dumps(list(public.values())).encode("utf-8"),
        "duplicate_version": b'{"version":1,' + valid[1:],
    }
    outcomes = {"scope": "staged_public_document", "state_unchanged": True}
    for case, document in cases.items():
        code, status = (0, "configuration_valid") if case == "valid" else (1, "configuration_invalid")
        result = subprocess.run(command, input=document, capture_output=True, env=env, cwd=scope, timeout=10)
        expected = (json.dumps({"version": 1, "status": status}, separators=(",", ":")) + "\n").encode("ascii")
        if result.returncode != code or result.stdout != expected or result.stderr or any(scope.iterdir()):
            raise SystemExit(f"the packaged staged audit enrollment command failed the {case} check")
        outcomes[case] = status

    revision = os.environ.get("GITHUB_SHA")
    if revision is not None and not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise SystemExit("invalid GITHUB_SHA for packaged audit acceptance")
    (pg_version,) = psql("SHOW server_version;")
    return dict(
        version=1, github_sha=revision, app_sha256=file_sha256(app), driver_sha256=digest,
        collector_sha256=file_sha256(collector_binary), test_binary_sha256=file_sha256(test_binary),
        native_protocol=protocol["native_protocol"], postgres_version=pg_version,
        enrollment_document=outcomes,
    )


def capture_pilot_head(phase, collector, destination, credentials, ca_file):
    result = subprocess.run(
        [sys.executable, "-I", "-B", SCRIPT.with_name("capture-database-pilot-heads.py"),
         "--phase", phase, "--origin", collector.fixture["url"], "--ca-file", ca_file],
        input=credentials, stdout=subprocess.PIPE, check=True, timeout=20,
    )
    with destination.open("xb") as receipt:
        receipt.write(result.stdout)


def verify_retention_cutover(restored, backup, checkpoint, expected_counts, compacted_checkpoint, observe_compacted):
    config = json.loads(Path(restored.command[-1]).read_bytes())
    root = backup.parent
    source = Path(config["database"])
    originals = {path: file_sha256(path) for path in (backup, checkpoint)}
    cutoff = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
    plan = json.loads(subprocess.check_output(
        [*restored.command, "--retention-plan", "--before", cutoff, "--checkpoints", checkpoint],
        timeout=30,
    ))
    if plan["eligible_installations"] != expected_counts["installations"] or plan["eligible_events"] != expected_counts["events"]:
        raise SystemExit("the retention plan did not cover both complete pilot histories")
    approval = checkpoint.with_name("approved-expiry.json")
    replace_private_json(approval, plan["eligible_checkpoint"])
    compact_dir = root / "compacted-receiver"
    compact_dir.mkdir(mode=0o700)
    compact = compact_dir / "ledger.sqlite"
    report = json.loads(subprocess.check_output(
        [*restored.command, "--compact-ledger", compact, "--before", cutoff, "--checkpoints", approval],
        timeout=30,
    ))
    if report["erased_events"] != plan["eligible_events"] or report["events"] != expected_counts["events"]:
        raise SystemExit("the compacted ledger did not erase exactly the approved event bodies")

    compact_config = compact_dir / "receiver.json"
    replace_private_json(compact_config, dict(config, database=str(compact), expiry_checkpoint=str(approval)))
    receiver = Collector(restored.command[0], compact_config, restored.fixture)
    if receiver.verify("--checkpoints", checkpoint, "--export-checkpoints", compacted_checkpoint) != expected_counts:
        raise SystemExit("the compacted ledger did not verify against the complete pilot checkpoint")
    receiver.start()
    try:
        observe_compacted(receiver)
    finally:
        receiver.stop()

    stale_config = source.with_name("pre-expiry.json")
    replace_private_json(stale_config, dict(config, expiry_checkpoint=str(approval)))
    result = subprocess.run([restored.command[0], "--config", stale_config], capture_output=True, text=True, timeout=10)
    if (result.returncode != 1 or result.stdout
            or "requires the independently held version 3 checkpoint for its exact expiry frontiers" not in result.stderr):
        raise SystemExit("the receiver did not refuse to serve a pre-expiry ledger with the approved expiry checkpoint")
    if any(file_sha256(path) != digest for path, digest in originals.items()):
        raise SystemExit("retention rehearsal modified the verified backup or the full checkpoint")
    return {
        "erased_events": report["erased_events"],
        "compacted_checkpoint_verified": True,
        "compacted_active_peer_head_verified": True,
        "compacted_revoked_credentials_rejected": True,
        "pre_expiry_startup_rejected": True,
        "backup_and_checkpoint_preserved": True,
    }


def run_fixture(test_binary, collector_binary, app=None, report=None):
    os.umask(0o077)
    directory = socket_directory()
    state = directory / "state"
    config_path = directory / "config"
    config_path.mkdir()
    policy = directory / "audit-policy.json"
    policy.write_text('{"version":1,"allowed_write_environments":["development","staging"]}')
    psql("""
        ALTER ROLE recovery_writer IN DATABASE recovery_target SET log_statement = 'mod';
        GRANT CONNECT ON DATABASE recovery_target TO recovery_reader;
        CREATE SCHEMA cmp_target AUTHORIZATION recovery_writer;
        SET ROLE recovery_writer;
        CREATE TABLE cmp_target.sql_write_rows (id integer PRIMARY KEY, label text NOT NULL);
        CREATE TABLE cmp_target.sql_write_peer_rows (id integer PRIMARY KEY, label text NOT NULL);
        INSERT INTO cmp_target.sql_write_rows VALUES (1,'first'), (2,'second');
        INSERT INTO cmp_target.sql_write_peer_rows VALUES (1,'peer-initial');
        GRANT USAGE ON SCHEMA cmp_target TO recovery_reader;
        GRANT SELECT ON cmp_target.sql_write_rows, cmp_target.sql_write_peer_rows TO recovery_reader;
    """)
    audit_tls = directory / "audit-tls"
    audit_tls.mkdir(mode=0o700)
    make_authority(audit_tls, "openssl")
    config, client, fixture = make_collector_config(audit_tls)
    receipt = packaged_receipt(test_binary, collector_binary, app, fixture, directory) if app else None
    wrong_ca = unrelated_collector_ca(audit_tls)
    collector = Collector(collector_binary, config, fixture)
    peer = FleetPeer(collector)
    port = os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"]
    env = dict(
        os.environ,
        CODEYARD_CONFIG_DIR=str(config_path),
        CODEYARD_DATABASE_POLICY=str(policy),
        CODEYARD_STATE_DIR=str(state),
        CODEYARD_TEST_AUDIT_RECEIVER_CONFIG=str(client),
        CODEYARD_TEST_AUDIT_WRITE_CONTROL=str(SCRIPT),
        CODEYARD_TEST_NATIVE_DB_POLICY="1",
        CODEYARD_REQUIRE_TOOLS="1",
    )
    sql_fixture = {
        "ENGINE": "postgres",
        "ADDRESS": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET"],
        "PASSWORD": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET_PASSWORD"],
        "READER": f"recovery_reader@127.0.0.1:{port} recovery_target",
        "READER_PASSWORD": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE_PASSWORD"],
        "CA": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_CA"],
        "RELATION": "cmp_target.sql_write_rows",
    }
    env.update({f"CODEYARD_TEST_NATIVE_SQL_WRITE_{field}": value for field, value in sql_fixture.items()})
    peer_state, peer_config, peer_client = (directory / name for name in ("peer-state", "peer-config", "audit-peer-client.json"))
    peer_state.mkdir()
    peer_config.mkdir()
    peer_client.write_text(json.dumps(dict(fixture, installation=peer.installation, token=peer.token)), encoding="utf-8")
    peer_env = dict(env, CODEYARD_STATE_DIR=str(peer_state), CODEYARD_CONFIG_DIR=str(peer_config),
                    CODEYARD_TEST_AUDIT_RECEIVER_CONFIG=str(peer_client),
                    CODEYARD_TEST_NATIVE_SQL_WRITE_RELATION="cmp_target.sql_write_peer_rows")
    # Both installations use the app's opt-in fixture transport. Only the first invokes the controller.
    checkpoint_dir = directory / "independent-checkpoints"
    checkpoint_dir.mkdir()
    previous = checkpoint_dir / "first-write.json"
    latest = checkpoint_dir / "both-writes.json"
    backup_dir = directory / "restore-candidate"
    backup_dir.mkdir(mode=0o700)
    backup_db = backup_dir / "audit.sqlite"
    source_config = json.loads(config.read_text())
    old_entry, = source_config["installations"]
    peer_entry = dict(id=peer.installation, token_sha256=hashlib.sha256(peer.token.encode("ascii")).hexdigest())
    source_config["installations"].append(peer_entry)
    replace_private_json(config, source_config)
    backup_config = backup_dir / "receiver.json"
    backup_config.write_text(json.dumps(dict(source_config, database=str(backup_db))))
    updated_from_backup = checkpoint_dir / "should-not-exist.json"
    restored = Collector(collector_binary, backup_config, fixture)
    first_backup_ledger = dict(version=1, installations=2, events=4, started=2, terminal=2)
    final_ledger = dict(version=1, installations=2, events=12, started=6, terminal=6)

    def verify_installation(installation, state, sequence, *flags):
        rows = [row for row in collector.status(*flags) if row["installation"] == installation]
        if len(rows) != 1 or (rows[0]["state"], rows[0]["sequence"]) != (state, sequence):
            raise RuntimeError("collector status did not match the expected installation state and head")
        return rows[0]

    def verify_peer():
        peer.verify_head()
        verify_installation(peer.installation, "online", peer.head["sequence"])

    def run_peer(phase, sequence):
        before = verify_installation(peer.installation, "never_seen" if phase == "before" else "online", peer.head["sequence"])
        subprocess.run([test_binary, "--exact", PEER_TEST, "--test-threads=1", "--nocapture"],
                       env=dict(peer_env, CODEYARD_TEST_AUDIT_PEER_PHASE=phase), check=True, timeout=120)
        peer.observe_head(sequence)
        # Only the peer subprocess can advance its latest heartbeat here.
        seen = verify_installation(peer.installation, "online", sequence).get("last_seen_ms")
        if type(seen) is not int or seen <= before.get("last_seen_ms", 0):
            raise RuntimeError("the native peer did not advance its last heartbeat")
        if psql("SELECT id, label FROM cmp_target.sql_write_peer_rows ORDER BY id") != [f"1|peer-{phase}"]:
            raise RuntimeError("the native peer did not commit its expected row")

    first_native_head = None

    def backup_first_write():
        nonlocal first_native_head
        verify_installation(fixture["installation"], "online", 2)
        first_native_head = collector.read_head(fixture["token"])
        verify_peer()
        time.sleep(1.1)
        verify_installation(fixture["installation"], "stale", 2, "--stale-after", "1s")
        if collector.backup(backup_db) != first_backup_ledger or collector.head_status(fixture["token"]) != 200:
            raise RuntimeError("the live backup did not include the first write or interrupted the collector")
        if restored.verify("--export-checkpoints", previous) != first_backup_ledger:
            raise RuntimeError("the verified backup did not contain the first reviewed write")
        collector.stop()

    new_token = secrets.token_hex(32)
    old_token = fixture["token"]
    new_digest = hashlib.sha256(new_token.encode("ascii")).hexdigest()
    before_peer_write = checkpoint_dir / "before-peer-write.json"
    probe_receipts = {phase: checkpoint_dir / f"{phase}-probe.json" for phase in ("live", "restored", "compacted")}
    probe_credentials = json.dumps({
        "version": 1,
        "active": {"installation": peer.installation, "token": peer.token},
        "revoked": {"installation": fixture["installation"], "tokens": [old_token, new_token]},
    }).encode("ascii")

    def observe_pilot(phase, receiver):
        capture_pilot_head(phase, receiver, probe_receipts[phase], probe_credentials, audit_tls / "ca.pem")

    def install_credentials(installations, statuses):
        replace_private_json(config, dict(source_config, installations=[*installations, peer_entry]))
        collector.reload(statuses)
        verify_peer()

    def rotate_credentials():
        expected_head = collector.read_head(old_token)
        install_credentials([dict(old_entry, next_token_sha256=new_digest)], [(old_token, 200), (new_token, 200)])
        if any(collector.read_head(token) != expected_head for token in (old_token, new_token)):
            raise RuntimeError("token overlap did not expose the same active chain")
        replace_private_json(client, dict(fixture, url=relay_origin, token=new_token))
        install_credentials([dict(old_entry, token_sha256=new_digest)], [(old_token, 401), (new_token, 200)])
        if collector.read_head(new_token) != expected_head:
            raise RuntimeError("credential promotion changed the active chain")

    def offboard():
        install_credentials([], [(old_token, 401), (new_token, 401)])

    ca_actions = []
    handshake_counts = []

    def change_ca(action, expected, certificate):
        if ca_actions != expected or collector.read_head(old_token)["sequence"] != 0:
            raise RuntimeError("untrusted collector verification must run before the first recorded write")
        handshake_counts.append(handshake_failures())
        if action == "restore-ca" and handshake_counts[1] - handshake_counts[0] < 2:
            raise RuntimeError("the enrollment check and Confirm did not both reach the TLS handshake")
        replace_private_json(client, dict(fixture, url=relay_origin, ca_pem=certificate))
        ca_actions.append(action)

    loss = LostAcknowledgement(collector)
    actions = {
        b"start\n": collector.start,
        b"stop\n": backup_first_write,
        b"rotate\n": rotate_credentials,
        b"offboard\n": offboard,
        b"use-untrusted-ca\n": lambda: change_ca("use-untrusted-ca", [], wrong_ca),
        b"restore-ca\n": lambda: change_ca("restore-ca", ["use-untrusted-ca"], fixture["ca_pem"]),
        b"lose-started-ack\n": lambda: loss.arm("started", 5),
        b"lose-applied-ack\n": lambda: loss.arm("applied", 8),
        b"reopen-delivery\n": loss.reopen,
    }
    with audit_relay(collector, audit_tls / "audit-server.pem", audit_tls / "audit-server.key", loss) as (relay_origin, handshake_failures), \
            controls(directory / "audit.sock", collector, actions):
        replace_private_json(client, dict(fixture, url=relay_origin))
        collector.start()
        if {row["installation"] for row in collector.status()} != {fixture["installation"], peer.installation}:
            raise SystemExit("the disposable fleet did not contain exactly the two installations")
        verify_installation(fixture["installation"], "never_seen", 0)
        verify_installation(peer.installation, "never_seen", 0)
        peer.check(AUDIT_HEARTBEAT, 401, body=b"", token=old_token)
        peer.check(AUDIT_HEARTBEAT, 401, body=b"", installation=fixture["installation"])
        verify_installation(fixture["installation"], "never_seen", 0)
        verify_installation(peer.installation, "never_seen", 0)
        run_peer("before", 2)
        initial_peer_head = dict(peer.head)
        subprocess.run([test_binary, "--exact", TEST, "--test-threads=1", "--nocapture"], env=env, check=True)
        loss.assert_verified()
        if [row["installation"] for row in collector.status()] != [peer.installation]:
            raise SystemExit("current fleet status did not retain only the active peer")
        before_db = backup_dir / "before-peer-write.sqlite"
        before_counts = dict(version=1, installations=2, events=10, started=5, terminal=5)
        if collector.backup(before_db, "--checkpoints", previous) != before_counts:
            raise SystemExit("the pilot baseline did not preserve both installations before the active write")
        before_config = backup_dir / "before-peer-write.json"
        replace_private_json(before_config, dict(source_config, database=str(before_db)))
        before = Collector(collector_binary, before_config, fixture)
        if before.verify("--export-checkpoints", before_peer_write) != before_counts:
            raise SystemExit("the pilot baseline did not verify before the active write")
        run_peer("after", 4)
        observe_pilot("live", collector)
    final_rows = psql("SELECT id, label FROM cmp_target.sql_write_rows ORDER BY id")
    if final_rows != ["1|collector-recovered", "2|second", "3|collector-missing-terminal"]:
        raise SystemExit("the final rows did not match the independently expected committed state")
    dispatched = re.findall(
        r'LOG:\s+(?:statement|execute [^:\n]+):\s+'
        r'(INSERT INTO|UPDATE ONLY) "cmp_target"\."(sql_write_rows|sql_write_peer_rows)" ',
        (directory / "server.log").read_text(),
    )
    dispatches = [operation for operation, table in dispatched if table == "sql_write_rows"]
    if dispatches != ["UPDATE ONLY", "UPDATE ONLY", "INSERT INTO"]:
        raise SystemExit("the first native installation did not dispatch exactly its three authorized writes")
    peer_dispatches = [operation for operation, table in dispatched if table == "sql_write_peer_rows"]
    if peer_dispatches != ["UPDATE ONLY", "UPDATE ONLY"]:
        raise SystemExit("the second native installation did not dispatch exactly its two authorized writes")
    if collector.verify("--checkpoints", previous, "--export-checkpoints", latest) != final_ledger:
        raise SystemExit("the offline audit verification did not find both expected installation histories")
    for checkpoint, native_head, peer_head in ((previous, first_native_head, initial_peer_head), (latest, loss.terminal_head, peer.head)):
        document = json.loads(checkpoint.read_bytes())
        heads = {head["installation"]: head for head in document["heads"]}
        if document["version"] != 3 or heads != {fixture["installation"]: native_head, peer.installation: peer_head}:
            raise SystemExit("the independent checkpoint did not preserve both expected heads")
    current_db = backup_dir / "audit-latest.sqlite"
    if collector.backup(current_db, "--checkpoints", latest) != final_ledger:
        raise SystemExit("the stopped collector backup did not preserve the latest checkpoint")
    restore_dir = directory / "restored-receiver"
    restore_dir.mkdir(mode=0o700)
    restore_db = restore_dir / "audit.sqlite"
    shutil.copy2(current_db, restore_db)
    restore_config = restore_dir / "receiver.json"
    restore_port = loopback_port()
    active_config = json.loads(config.read_bytes())
    replace_private_json(restore_config, dict(active_config, database=str(restore_db), listen=f"127.0.0.1:{restore_port}"))
    current_restore = Collector(collector_binary, restore_config, dict(
        fixture, installation=peer.installation, token=peer.token, url=f"https://localhost:{restore_port}",
    ))
    restore_checkpoint = checkpoint_dir / "restored-final.json"
    if (current_restore.verify("--checkpoints", latest, "--export-checkpoints", restore_checkpoint) != final_ledger
            or json.loads(restore_checkpoint.read_bytes()) != json.loads(latest.read_bytes())):
        raise SystemExit("the independently opened restore did not preserve the latest checkpoint")
    current_restore.start()
    try:
        observe_pilot("restored", current_restore)
    finally:
        current_restore.stop()
    if restored.verify("--checkpoints", previous) != first_backup_ledger:
        raise SystemExit("the restored copy should still match its first checkpoint")
    rollback = subprocess.run(
        [*restored.command, "--verify", "--checkpoints", latest, "--export-checkpoints", updated_from_backup],
        text=True, capture_output=True,
    )
    if (
        rollback.returncode == 0
        or "does not contain the checkpointed history" not in rollback.stderr
        or rollback.stdout
        or updated_from_backup.exists()
    ):
        raise SystemExit("a stale restore succeeded or published an output")
    if ca_actions != ["use-untrusted-ca", "restore-ca"]:
        raise SystemExit("the audit acceptance test did not exercise the untrusted collector CA")
    compacted_checkpoint = checkpoint_dir / "compacted-final.json"
    retention_cutover = verify_retention_cutover(current_restore, current_db, latest, final_ledger, compacted_checkpoint,
                                                lambda receiver: observe_pilot("compacted", receiver))
    verdict = subprocess.check_output(
        [sys.executable, "-I", "-B", SCRIPT.with_name("verify-database-pilot-history.py"),
         "--before", before_peer_write, "--after", latest, "--restored", restore_checkpoint, "--compacted", compacted_checkpoint,
         *(argument for phase, path in probe_receipts.items() for argument in (f"--{phase}-probe", path))],
        timeout=15,
    )
    if json.loads(verdict) != {"version": 2, "status": "verified", "scope": "history_and_revocation"}:
        raise SystemExit("the deployed-pilot history verifier returned an unexpected verdict")
    if receipt is not None:
        for path, key in (
            (app, "app_sha256"),
            (Path(app).with_name("codeyard-database-driver"), "driver_sha256"),
            (Path(test_binary).with_name("codeyard-database-driver"), "driver_sha256"),
            (test_binary, "test_binary_sha256"),
            (collector_binary, "collector_sha256"),
        ):
            if file_sha256(path) != receipt[key]:
                raise SystemExit("a package acceptance executable changed while the test was running")
        receipt["live_fixture"] = {
            "enrollment": "test_process_fixture",
            "database_transport": "postgresql_tls",
            "collector_transport": "https",
            "qualified_relation": "cmp_target.sql_write_rows",
            "verified_rows": len(final_rows),
            "dml_dispatches": dispatches,
            "first_backup_ledger": first_backup_ledger,
            "verified_final_ledger": final_ledger,
            "retention_cutover": retention_cutover,
            "lost_started": "write_not_dispatched",
            "lost_applied": "write_committed_and_receipt_reconciled",
            "stale_backup": "rejected",
            "heartbeat": "verified",
            "token_rotation": "verified",
            "offboarding": "verified",
            "untrusted_collector_ca_blocked": True,
            "untrusted_collector_handshakes_rejected": handshake_counts[1] - handshake_counts[0],
            "fleet": {
                "installations": 2,
                "native_installations": 2,
                "cross_credentials_rejected": True,
                "offboarded_device_sequence": loss.terminal_head["sequence"],
                "active_peer_initial_sequence": initial_peer_head["sequence"],
                "active_peer_final_sequence": peer.head["sequence"],
                "active_peer_verified_writes": len(peer_dispatches),
                "checkpoint_verified": True,
                "restored_checkpoint_verified": True,
                "restored_active_peer_head_verified": True,
                "restored_revoked_credential_rejected": True,
                "history_and_revocation_verified": True,
            },
        }
        with Path(report).open("x", encoding="utf-8") as output:
            output.write(json.dumps(receipt, indent=2) + "\n")
    print("Verified five PostgreSQL writes from two native installations, lost acknowledgements, "
          "continued peer delivery after offboarding, audit restoration, and HTTPS service after retention compaction.")


def main(args):
    control_actions = ("start", "stop", "rotate", "offboard", "use-untrusted-ca", "restore-ca",
                       "lose-started-ack", "lose-applied-ack", "reopen-delivery")
    if len(args) == 1 and args[0] in control_actions:
        control(args[0])
    elif len(args) in (3, 5) and args[0] == "--fixture":
        run_fixture(*args[1:])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("app_test_binary", type=Path)
        parser.add_argument("audit_receiver", type=Path)
        parser.add_argument("--packaged-app", type=Path, help="Packaged Codeyard.app or its Codeyard executable")
        parser.add_argument("--report", type=Path, help="Write a new redacted package acceptance report")
        options = parser.parse_args(args)
        if bool(options.packaged_app) != bool(options.report):
            parser.error("--packaged-app and --report must be supplied together")
        test_binary, collector = (str(binary.resolve(strict=True)) for binary in (options.app_test_binary, options.audit_receiver))
        files = []
        if options.packaged_app:
            app = options.packaged_app.resolve(strict=True)
            if app.is_dir():
                app = app / "Contents" / "MacOS" / "codeyard"
            if not app.is_file() or not os.access(app, os.X_OK):
                parser.error("--packaged-app must contain the packaged Codeyard executable")
            if os.path.lexists(options.report):
                parser.error("--report must be a new file")
            files.extend((str(app), os.path.abspath(options.report)))
        for test in (TEST, PEER_TEST):
            tests = subprocess.check_output([test_binary, "--list", "--exact", test], text=True, timeout=15)
            if test + ": test" not in tests.splitlines():
                raise SystemExit("the app test binary is missing a required native database audit test")
        recovery = SCRIPT.with_name("test-native-postgres-recovery.sh")
        os.execv(str(recovery), [str(recovery), sys.executable, str(SCRIPT), "--fixture", test_binary, collector, *files])


if __name__ == "__main__":
    main(sys.argv[1:])
