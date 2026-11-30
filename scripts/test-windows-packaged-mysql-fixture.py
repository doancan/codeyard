#!/usr/bin/env python3
"""Start a private, loopback-only Windows MySQL-family cluster for package verification."""

from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import secrets
import shutil
import socket
import subprocess
import time


SCRIPTS = Path(__file__).resolve().parent
FIXTURE_SQL = SCRIPTS.parent / 'extensions/database/driver/testdata/mysql_recovery.sql'
ADMIN = 'fixture_admin'


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(command, env, label, *, timeout=45):
    result = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, env=env, timeout=timeout)
    require(result.returncode == 0, f'{label} failed (exit {result.returncode})')


@contextmanager
def cluster(flavor, tools, scratch, openssl=None):
    """Yield port, CA path, an independent SQL reader, and scoped recovery logins."""
    require(os.name == 'nt' and flavor in ('mysql', 'mariadb'), 'Expected a Windows MySQL-family fixture')
    require(scratch.is_absolute() and scratch.resolve(strict=True) == scratch and scratch.is_dir() and not any(scratch.iterdir()),
            'The MySQL-family fixture needs an empty, absolute scratch directory')
    require(tools.is_absolute() and tools.is_dir(), 'Supply an absolute Windows vendor bin directory')
    server = tools / ('mysqld.exe' if flavor == 'mysql' else 'mariadbd.exe')
    client = tools / f'{flavor}.exe'
    initializer = next((tools / name for name in ('mariadb-install-db.exe', 'mysql_install_db.exe')
                        if (tools / name).is_file()), None)
    require(server.is_file() and client.is_file() and (flavor != 'mariadb' or initializer is not None),
            'Missing Windows vendor server, client, or initializer')
    openssl = openssl or shutil.which('openssl')
    require(openssl, 'The MySQL-family fixture requires OpenSSL')
    openssl = Path(openssl).resolve(strict=True)
    shared = runpy.run_path(str(SCRIPTS / 'test-packaged-postgres-recovery.py'))
    env = shared['fixture_environment'](tools)
    shared['allow_restricted_postgres_process'](scratch, env)
    data, temp, artifacts, certificates = (scratch / name for name in ('data', 'tmp', 'artifacts', 'certificates'))
    for directory in (data, temp, artifacts, certificates):
        directory.mkdir()
    env.update(TEMP=str(temp), TMP=str(temp), APPDATA=str(temp), USERPROFILE=str(temp), LOCALAPPDATA=str(temp))
    ca = shared['make_certificate'](openssl, scratch, certificates, env)
    if flavor == 'mysql':
        run([server, '--no-defaults', f'--basedir={tools.parent}', f'--datadir={data}', '--initialize-insecure', '--console'],
            env, 'Initialize fixture MySQL', timeout=90)
    else:
        run([initializer, f'--datadir={data}'], env, 'Initialize fixture MariaDB', timeout=90)

    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as reservation:
        reservation.bind(('127.0.0.1', 0))
        port = reservation.getsockname()[1]
    password = secrets.token_hex(24)
    init = scratch / 'bootstrap.sql'
    grants = [f"CREATE USER '{ADMIN}'@'127.0.0.1' IDENTIFIED BY '{password}' REQUIRE SSL;",
              f"GRANT ALL PRIVILEGES ON *.* TO '{ADMIN}'@'127.0.0.1' WITH GRANT OPTION;",
              "ALTER USER IF EXISTS 'root'@'localhost', 'root'@'127.0.0.1', 'root'@'::1' ACCOUNT LOCK;"]
    if flavor == 'mysql':
        grants.append(f"GRANT BACKUP_ADMIN ON *.* TO '{ADMIN}'@'127.0.0.1' WITH GRANT OPTION;")
    init.write_text('\n'.join(grants) + '\n', encoding='ascii')
    options = scratch / 'admin.cnf'
    ca_option = ca.as_posix()
    require('"' not in ca_option and not any(ord(char) < 32 for char in ca_option), 'Invalid fixture certificate path')
    tls = 'ssl-mode=VERIFY_IDENTITY\n' if flavor == 'mysql' else 'ssl\nssl-verify-server-cert\n'
    options.write_text(f'[client]\nprotocol=TCP\nhost=127.0.0.1\nport={port}\nuser={ADMIN}\npassword={password}\n'
                       f'ssl-ca="{ca_option}"\n' + tls, encoding='utf-8')
    arguments = [client, f'--defaults-file={options}']
    if flavor == 'mysql':
        arguments.append('--no-login-paths')
    arguments += ['--batch', '--skip-column-names', '--default-character-set=utf8mb4', '--connect-timeout=2']

    def execute(statement, timeout=12):
        return subprocess.run(arguments, input=statement.encode('utf-8'), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              env=env, timeout=timeout)

    def sql(statement):
        result = execute(statement)
        require(result.returncode == 0, f'Query disposable fixture failed (exit {result.returncode})')
        return result.stdout.replace(b'\r\n', b'\n').rstrip(b'\n')

    command = [server, '--no-defaults', f'--basedir={tools.parent}', f'--datadir={data}', f'--tmpdir={temp}',
               '--console', '--bind-address=127.0.0.1', f'--port={port}', f'--init-file={init}',
               f'--pid-file={scratch / "server.pid"}', '--skip-name-resolve', '--skip-log-bin',
               '--innodb-buffer-pool-size=32M', '--require-secure-transport=ON', f'--ssl-ca={ca}',
               f'--ssl-cert={certificates / "server.pem"}', f'--ssl-key={certificates / "server.key"}']
    if flavor == 'mysql':
        command.append('--mysqlx=OFF')
    with subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env) as server_process:
        ready = False
        try:
            deadline = time.monotonic() + 30
            while server_process.poll() is None and time.monotonic() < deadline:
                try:
                    result = execute('SELECT 1;', timeout=4)
                except subprocess.TimeoutExpired:
                    continue
                if result.returncode == 0 and result.stdout.strip() == b'1':
                    ready = True
                    break
                time.sleep(0.2)
            require(ready and server_process.poll() is None, 'The disposable MySQL-family server did not become ready')
            init.unlink()
            ssl = sql("SHOW SESSION STATUS LIKE 'Ssl_cipher';").split(b'\t')
            require(len(ssl) == 2 and ssl[0] == b'Ssl_cipher' and ssl[1], 'Fixture administration requires verified TLS')
            sources = seed(flavor, port, ca, sql)
            yield port, ca, sql, sources
        finally:
            if server_process.poll() is None:
                try:
                    if ready:
                        execute('SHUTDOWN;', timeout=5)
                        server_process.wait(timeout=8)
                except (OSError, subprocess.TimeoutExpired):
                    pass
                finally:
                    if server_process.poll() is None:
                        server_process.kill()
                        server_process.wait(timeout=10)


def seed(flavor, port, ca, sql):
    sql('''
        CREATE DATABASE recoverysource CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
        CREATE DATABASE recoverymaintenance CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
        CREATE DATABASE recoveryoccupied CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
        CREATE DATABASE recoveryneighbor CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
        CREATE TABLE recoveryoccupied.sentinel(id INT PRIMARY KEY, note VARCHAR(50));
        INSERT INTO recoveryoccupied.sentinel VALUES (1, 'keep occupied');
        CREATE TABLE recoveryneighbor.sentinel(id INT PRIMARY KEY, note VARCHAR(50));
        INSERT INTO recoveryneighbor.sentinel VALUES (1, 'keep neighbor');
    ''')
    sql(FIXTURE_SQL.read_text(encoding='utf-8'))
    certificate = ca.read_text(encoding='ascii')
    sources = {}

    def login(role, user, database):
        password = secrets.token_hex(24)
        sql(f"CREATE USER '{user}'@'127.0.0.1' IDENTIFIED BY '{password}' REQUIRE SSL;")
        sources[role] = dict(engine='mysql', host='127.0.0.1', port=port, database=database, user=user,
                             password=password, ca_certificate_pem=certificate, read_only=True)
        return f"'{user}'@'127.0.0.1'"

    reader = login('SOURCE', 'recovery_reader', 'recoverysource')
    sql(f'GRANT SELECT, TRIGGER, EVENT, EXECUTE ON recoverysource.* TO {reader};')
    privilege = 'BACKUP_ADMIN' if flavor == 'mysql' else 'RELOAD'
    sql(f'GRANT {privilege} ON *.* TO {reader};')
    for suffix in ('GO', 'CORRUPT', 'OCCUPIED'):
        destination = 'recovery' + suffix.lower()
        writer = login('MAINTENANCE_' + suffix, 'writer_' + destination, 'recoverymaintenance')
        sql(f'GRANT SELECT ON recoverymaintenance.* TO {writer};\n'
            f'GRANT CREATE, INSERT, SELECT, ALTER, REFERENCES ON {destination}.* TO {writer};')
    return sources
