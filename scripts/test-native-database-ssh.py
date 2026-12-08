#!/usr/bin/env python3
"""Run a test command against disposable PostgreSQL TLS and OpenSSH endpoints."""

from contextlib import contextmanager
import os
from pathlib import Path
import pwd
import select
import socket
import socketserver
import subprocess
import sys
import threading
import time


SCRIPT = Path(__file__).resolve()
PREFIX = "CODEYARD_TEST_NATIVE_DB_SSH_"
ALIASES = ("codeyard-db-trusted", "codeyard-db-unknown", "codeyard-db-changed")


def fixture_root():
    root = Path(os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"])
    port = os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"]
    if (
        not root.is_absolute()
        or not root.name.startswith("cydbr.")
        or not port.isdecimal()
        or not (root / f".s.PGSQL.{port}").is_socket()
        or Path(os.environ["CODEYARD_STATE_DIR"]) != root / "state"
    ):
        raise RuntimeError("the disposable PostgreSQL fixture is required")
    return root


def cut():
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(5)
        connection.connect(str(fixture_root() / "ssh-cut.sock"))
        with connection.makefile("rb") as reply:
            if reply.readline(16) != b"cut\n":
                raise RuntimeError("the SSH relay had no tunnel to cut")


@contextmanager
def serve(server):
    with server:
        worker = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


@contextmanager
def relay(upstream, control_path):
    active = set()
    lock = threading.Lock()

    class Forward(socketserver.BaseRequestHandler):
        def handle(self):
            try:
                with socket.create_connection(("127.0.0.1", upstream), timeout=5) as remote:
                    self.request.settimeout(5)
                    pair = self.request, remote
                    with lock:
                        active.add(pair)
                    try:
                        while True:
                            readable, _, _ = select.select(pair, [], [], 1)
                            for source in readable:
                                data = source.recv(32768)
                                if not data:
                                    return
                                destination = remote if source is self.request else self.request
                                destination.sendall(data)
                    finally:
                        with lock:
                            active.remove(pair)
            except OSError:
                return  # Closing the byte stream is the deliberate fixture fault.

    class ForwardServer(socketserver.ThreadingTCPServer):
        daemon_threads = True

    class Control(socketserver.BaseRequestHandler):
        def handle(self):
            self.request.settimeout(5)
            with lock:
                disconnected = bool(active)
                for pair in active:
                    for stream in pair:
                        try:
                            stream.shutdown(socket.SHUT_RDWR)
                        except OSError:
                            pass
            self.request.sendall(b"cut\n" if disconnected else b"empty\n")

    with serve(ForwardServer(("127.0.0.1", 0), Forward)) as forward, \
            serve(socketserver.UnixStreamServer(str(control_path), Control)):
        yield forward.server_address[1]


@contextmanager
def sshd(directory, port, database_port):
    for name in ("host", "changed", "identity"):
        subprocess.run(
            ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(directory / name)],
            check=True,
        )
    (directory / "authorized_keys").write_text((directory / "identity.pub").read_text())
    config = directory / "sshd_config"
    config.write_text(f"""Port {port}
ListenAddress 127.0.0.1
HostKey "{directory / 'host'}"
AuthorizedKeysFile "{directory / 'authorized_keys'}"
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PidFile "{directory / 'sshd.pid'}"
AllowTcpForwarding local
PermitOpen 127.0.0.1:{database_port} localhost:{database_port}
X11Forwarding no
AllowAgentForwarding no
PermitTTY no
ForceCommand /usr/bin/false
LogLevel DEBUG1
""")
    log = directory / "sshd.log"
    with log.open("wb") as output, subprocess.Popen(
        ["/usr/sbin/sshd", "-D", "-e", "-f", str(config)],
        stdin=subprocess.DEVNULL, stderr=output,
    ) as process:
        try:
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline and process.poll() is None:
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                        break
                except OSError:
                    time.sleep(0.05)
            else:
                raise RuntimeError("the disposable SSH server did not listen")
            yield
        except (RuntimeError, subprocess.CalledProcessError):
            print(log.read_text(), file=sys.stderr)
            raise
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()


def run_fixture(command):
    os.umask(0o077)
    root = fixture_root()
    directory = root / "bastion"
    directory.mkdir()
    config_dir = root / "config"
    config_dir.mkdir()
    database_port = os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"]
    psql = Path(os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN"]) / "psql"
    subprocess.run(
        [str(psql), "-h", str(root), "-p", database_port, "-U", "recovery_fixture_admin",
         "-d", "recovery_source", "-Xq", "-v", "ON_ERROR_STOP=1"],
        input="""SET ROLE recovery_source_owner;
CREATE TABLE recovery_lab.ssh_preview (id integer PRIMARY KEY, label text NOT NULL);
INSERT INTO recovery_lab.ssh_preview VALUES (1, 'First sample'), (2, 'Second sample');
GRANT SELECT ON recovery_lab.ssh_preview TO recovery_reader;
""",
        text=True, check=True, env={"LC_ALL": "C"},
    )
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        ssh_port = reservation.getsockname()[1]
    with sshd(directory, ssh_port, database_port), relay(ssh_port, root / "ssh-cut.sock") as relay_port:
        known_hosts = directory / "known_hosts"
        known_hosts.write_text("".join(
            f"{alias} {' '.join((directory / key).read_text().split()[:2])}\n"
            for alias, key in ((ALIASES[0], "host.pub"), (ALIASES[2], "changed.pub"))
        ))
        config = directory / "ssh_config"
        config.write_text(f"""Host {' '.join(ALIASES)}
  HostName 127.0.0.1
  Port {relay_port}
  User {pwd.getpwuid(os.getuid()).pw_name}
  UserKnownHostsFile "{known_hosts}"
  GlobalKnownHostsFile /dev/null
  IdentityFile "{directory / 'identity'}"
  IdentitiesOnly yes
  IdentityAgent none
  StrictHostKeyChecking yes
  CheckHostIP no
""" + "".join(f"Host {alias}\n  HostKeyAlias {alias}\n" for alias in ALIASES))
        fields = {
            "ENGINE": "postgres",
            "ALIAS": ALIASES[0],
            "UNKNOWN": ALIASES[1],
            "CHANGED": ALIASES[2],
            "ADDRESS": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE"],
            "PASSWORD": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE_PASSWORD"],
            "CA": os.environ["CODEYARD_TEST_NATIVE_PG_RECOVERY_CA"],
            "CONTROL": str(SCRIPT),
            "RELATION": "recovery_lab.ssh_preview",
            "LOG": str(directory / "sshd.log"),
        }
        env = dict(os.environ, CODEYARD_SSH_CONFIG=str(config), CODEYARD_CONFIG_DIR=str(config_dir))
        env.update({PREFIX + key: value for key, value in fields.items()})
        subprocess.run(command, env=env, check=True)


def main(args):
    if args == ["cut"]:
        cut()
    elif len(args) >= 2 and args[0] == "--fixture":
        run_fixture(args[1:])
    elif args:
        recovery = SCRIPT.with_name("test-native-postgres-recovery.sh")
        os.execv(str(recovery), [str(recovery), sys.executable, str(SCRIPT), "--fixture", *args])
    else:
        raise SystemExit(f"usage: {SCRIPT.name} COMMAND [ARGS ...]")


if __name__ == "__main__":
    main(sys.argv[1:])
