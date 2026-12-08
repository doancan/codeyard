#!/usr/bin/env python3
"""Exercise packaged PostgreSQL recovery and optional app mTLS against a private cluster."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import shutil
import socket
import struct
import subprocess
import tempfile
import time


FIXTURE_SQL = Path(__file__).resolve().parent.parent / 'extensions/database/driver/testdata/postgres_recovery.sql'
read_recovery_tool_identity = runpy.run_path(str(Path(__file__).resolve().with_name('database-recovery-tool-identity.py')))['read_recovery_tool_identity']
EVENT_VARIABLE = 'CODEYARD_DATABASE_RECOVERY_CANCEL_EVENT'
EVENT_ACKNOWLEDGEMENT = b'codeyard-database-recovery cancellation=event\n'
CLIENT_TLS_LOGIN = 'recovery_client_identity'
CLIENT_TLS_DATABASE = 'recovery_mtls'
SNAPSHOT = """
SELECT json_build_object(
    'accounts', (SELECT json_agg(a ORDER BY tenant_id, account_id) FROM recovery_lab.accounts a),
    'events', (SELECT json_agg(e ORDER BY tenant_id, event_id) FROM recovery_lab.events e),
    'view', pg_get_viewdef('recovery_lab.visible_events'::regclass),
    'index', pg_get_indexdef('recovery_lab.recovery_event_label'::regclass),
    'constraints', (SELECT json_agg(pg_get_constraintdef(oid) ORDER BY conname)
        FROM pg_constraint WHERE connamespace = 'recovery_lab'::regnamespace),
    'sequence', (SELECT json_build_array(increment_by, last_value) FROM pg_sequences
        WHERE schemaname = 'recovery_lab' AND sequencename = 'events_sequence_id_seq')
)::text;
"""


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(command, label, **options):
    result = subprocess.run(command, capture_output=True, timeout=45, **options)
    # The tool's own explanation is what the log needs; it carries no secret (passwords go through files).
    detail = result.stderr.decode('utf-8', errors='replace').strip()[-2000:]
    require(result.returncode == 0, f'{label} failed (exit {result.returncode})' + (f': {detail}' if detail else ''))
    return result.stdout


def executable(directory, name):
    return directory / (name + ('.exe' if os.name == 'nt' else ''))


def file_sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as contents:
        for chunk in iter(lambda: contents.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def fixture_environment(directory):
    env = {'LC_ALL': 'C', 'PGCLIENTENCODING': 'UTF8', 'PATH': os.defpath}
    if os.name == 'nt':
        windows = Path(os.environ['SystemRoot'])
        system = windows / 'System32'
        env.update(SystemRoot=str(windows), WINDIR=str(windows), ComSpec=str(system / 'cmd.exe'),
                   PATH=os.pathsep.join(map(str, (directory, system, windows))))
    return env


def allow_restricted_postgres_process(scratch, env):
    if os.name != 'nt':
        return
    system = Path(env['SystemRoot']) / 'System32'
    identity = run([system / 'whoami.exe', '/user', '/fo', 'csv', '/nh'], 'Read runner identity', env=env)
    rows = list(csv.reader(identity.decode('ascii', errors='replace').splitlines()))
    require(len(rows) == 1 and len(rows[0]) == 2 and re.fullmatch(r'S-1-(?:\d+-)*\d+', rows[0][1]), 'Invalid runner SID')
    # pg_ctl drops Administrators from the server token. Grant this disposable
    # directory to the runner's own SID so it can still initialize and write.
    run([system / 'icacls.exe', scratch, '/inheritance:r', '/grant:r', f'*{rows[0][1]}:(OI)(CI)F',
         '*S-1-5-18:(OI)(CI)F', '*S-1-5-32-544:(OI)(CI)F', '/Q'], 'Configure fixture ACL', env=env)


def make_certificate(openssl, scratch, data, env):
    ca = scratch / 'ca.cnf'
    ca.write_text('[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=ca\n'
                  '[dn]\nCN=Codeyard disposable recovery CA\n[ca]\n'
                  'basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\n', encoding='ascii')
    cfg = scratch / 'server.cnf'
    cfg.write_text('[req]\nprompt=no\ndistinguished_name=dn\n[dn]\nCN=127.0.0.1\n[server]\n'
                   'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n', encoding='ascii')
    ca_key, ca_pem, csr = (scratch / name for name in ('issuer.key', 'issuer.pem', 'server.csr'))
    server_key, server_pem = (data / name for name in ('server.key', 'server.pem'))
    run([openssl, 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-sha256', '-config', ca,
         '-keyout', ca_key, '-out', ca_pem], 'Generate fixture CA', env=env)
    run([openssl, 'req', '-new', '-newkey', 'rsa:2048', '-nodes', '-sha256', '-config', cfg,
         '-keyout', server_key, '-out', csr], 'Generate fixture server key', env=env)
    run([openssl, 'x509', '-req', '-days', '1', '-sha256', '-extfile', cfg, '-extensions', 'server', '-in', csr,
         '-CA', ca_pem, '-CAkey', ca_key, '-CAcreateserial', '-out', server_pem], 'Sign fixture certificate', env=env)
    server_key.chmod(0o600)
    return ca_pem


def verify_app_client_tls(app, directory, openssl, scratch, port, ca, sql):
    env = fixture_environment(directory)
    client_key, wrong_key, wrong_ca, csr, certificate, extensions = (scratch / name for name in (
        'client.key', 'other-client.key', 'other-issuer.pem', 'client.csr', 'client.pem', 'client.ext',
    ))
    extensions.write_text('extendedKeyUsage=clientAuth\nkeyUsage=digitalSignature\n', encoding='ascii')
    run([openssl, 'req', '-new', '-newkey', 'rsa:2048', '-nodes', '-sha256', '-subj', f'/CN={CLIENT_TLS_LOGIN}',
         '-keyout', client_key, '-out', csr], 'Generate fixture client key', env=env)
    run([openssl, 'x509', '-req', '-days', '1', '-sha256', '-extfile', extensions, '-in', csr,
         '-CA', ca, '-CAkey', scratch / 'issuer.key', '-set_serial', '2', '-out', certificate],
        'Sign fixture client certificate', env=env)
    run([openssl, 'genpkey', '-algorithm', 'RSA', '-pkeyopt', 'rsa_keygen_bits:2048', '-out', wrong_key],
        'Generate unrelated fixture client key', env=env)
    run([openssl, 'req', '-x509', '-new', '-key', wrong_key, '-days', '1', '-sha256',
         '-config', scratch / 'ca.cnf', '-out', wrong_ca], 'Generate unrelated fixture CA with the same subject', env=env)

    password = secrets.token_hex(24)
    sql('postgres', f"""
        CREATE ROLE {CLIENT_TLS_LOGIN} LOGIN PASSWORD '{password}' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
        CREATE DATABASE {CLIENT_TLS_DATABASE};
        REVOKE CONNECT, TEMPORARY ON DATABASE {CLIENT_TLS_DATABASE} FROM PUBLIC;
        GRANT CONNECT ON DATABASE {CLIENT_TLS_DATABASE} TO {CLIENT_TLS_LOGIN};
    """)
    data = scratch / 'data'
    shutil.copyfile(ca, data / 'client-ca.pem')
    hba = data / 'pg_hba.conf'
    existing = hba.read_text(encoding='ascii')
    hba.write_text(f'hostssl {CLIENT_TLS_DATABASE} {CLIENT_TLS_LOGIN} 127.0.0.1/32 '
                   'scram-sha-256 clientcert=verify-full\n' + existing, encoding='ascii')
    sql('postgres', "ALTER SYSTEM SET ssl_ca_file = 'client-ca.pem'; SELECT pg_reload_conf();")
    poll(lambda: sql('postgres', 'SHOW ssl_ca_file;') == 'client-ca.pem', 8, 'Fixture server did not load the client CA')

    # Independently prove the selected role cannot connect with its correct password alone.
    without_certificate = subprocess.run(
        [executable(directory, 'psql'), '-XqAtw', '-h', '127.0.0.1', '-p', str(port), '-d', CLIENT_TLS_DATABASE,
         '-U', CLIENT_TLS_LOGIN, '-c', 'SELECT 1;'],
        env=dict(env, PGPASSWORD=password, PGSSLMODE='verify-full', PGSSLROOTCERT=str(ca),
                 PGSSLCERTMODE='disable', PGSSLCERT=str(scratch / 'no-client.pem'), PGSSLKEY=str(scratch / 'no-client.key')),
        capture_output=True, timeout=20,
    )
    require(without_certificate.returncode != 0 and not without_certificate.stdout
            and b'valid client certificate' in without_certificate.stderr,
            'Fixture did not independently reject a password-only connection')

    for variable, name in (('CODEYARD_STATE_DIR', 'app-state'), ('CODEYARD_CONFIG_DIR', 'app-config')):
        path = scratch / name
        path.mkdir()
        env[variable] = str(path)
    request = dict(version=1, engine='postgres', address=f'{CLIENT_TLS_LOGIN}@127.0.0.1:{port} {CLIENT_TLS_DATABASE}',
                   password=password, ca_certificate_pem=ca.read_text(encoding='ascii'),
                   client_certificate_pem=certificate.read_text(encoding='ascii'), client_private_key_pem=client_key.read_text(encoding='ascii'))

    def check(label, document, status, code):
        result = subprocess.run([app, '--check-database-client-connection', '--validate-stdin'],
                                input=json.dumps(document).encode('utf-8'), env=env, capture_output=True, timeout=30)
        expected = f'{{"version":1,"status":"{status}"}}\n'.encode('ascii')
        require(result.returncode == code and result.stdout == expected and not result.stderr,
                f'Packaged app client TLS {label} did not return the exact redacted {status} receipt')

    check('success', request, 'verified', 0)
    check('missing key', {k: v for k, v in request.items() if k != 'client_private_key_pem'}, 'invalid_request', 1)
    check('wrong key', dict(request, client_private_key_pem=wrong_key.read_text(encoding='ascii')), 'tls_failed', 1)
    check('wrong password', dict(request, password=secrets.token_hex(24)), 'authentication_failed', 1)
    check('wrong CA', dict(request, ca_certificate_pem=wrong_ca.read_text(encoding='ascii')), 'tls_failed', 1)
    check('wrong server name', dict(request, address=f'{CLIENT_TLS_LOGIN}@localhost:{port} {CLIENT_TLS_DATABASE}'),
          'tls_failed', 1)
    check('retry', request, 'verified', 0)
    require(all(not any(Path(env[key]).iterdir()) for key in ('CODEYARD_STATE_DIR', 'CODEYARD_CONFIG_DIR')),
            'Packaged app client TLS check persisted files in disposable app state or settings')
    return {'verified': True,
            'rejected': ['missing_private_key', 'wrong_private_key', 'wrong_password', 'wrong_ca', 'wrong_server_name'],
            'app_sha256': file_sha256(app)}


@contextmanager
def cluster(directory, openssl, scratch):
    env = fixture_environment(directory)
    allow_restricted_postgres_process(scratch, env)
    data = scratch / 'data'
    password = secrets.token_hex(24)
    password_file = scratch / 'init-password'
    password_file.write_text(password + '\n', encoding='ascii')
    password_file.chmod(0o600)
    run([executable(directory, 'initdb'), '-D', data, '-U', 'fixture_admin', '--locale=C', '--encoding=UTF8',
         '--auth=scram-sha-256', '--pwfile', password_file], 'Initialize fixture PostgreSQL', env=env)
    password_file.unlink()
    ca = make_certificate(openssl, scratch, data, env)
    with socket.socket() as reservation:
        reservation.bind(('127.0.0.1', 0))
        port = reservation.getsockname()[1]
    (data / 'pg_hba.conf').write_text('hostssl all all 127.0.0.1/32 scram-sha-256\n', encoding='ascii')
    with (data / 'postgresql.conf').open('a', encoding='ascii') as config:
        config.write(f"\nlisten_addresses = '127.0.0.1'\nport = {port}\nunix_socket_directories = ''\n"
                     "ssl = on\nssl_cert_file = 'server.pem'\nssl_key_file = 'server.key'\n")
    pg_ctl = executable(directory, 'pg_ctl')
    try:
        (scratch / 'server.log').touch()
        run([pg_ctl, '-D', data, '-l', scratch / 'server.log', '-w', '-t', '30', 'start'], 'Start fixture PostgreSQL', env=env)
        def sql(database, statement):
            client_env = dict(env, PGPASSWORD=password, PGSSLMODE='verify-full', PGSSLROOTCERT=str(ca))
            return run([executable(directory, 'psql'), '-h', '127.0.0.1', '-p', str(port), '-U', 'fixture_admin',
                        '-XAtq', '-d', database, '-v', 'ON_ERROR_STOP=1'], 'Query fixture PostgreSQL',
                       input=statement.encode('utf-8'), env=client_env).decode('utf-8').strip()

        yield port, ca, sql
    finally:
        if (data / 'postmaster.pid').exists():
            run([pg_ctl, '-D', data, '-m', 'fast', '-w', '-t', '30', 'stop'], 'Stop fixture PostgreSQL', env=env)


def read_archive(payload):
    require(payload.startswith(b'CYDBBKP1'), 'Missing backup format header')
    offset = 8
    archive = bytearray()
    while offset + 4 <= len(payload):
        count, = struct.unpack_from('>I', payload, offset)
        offset += 4
        if not count:
            require(offset + 4 == len(payload) and struct.unpack_from('>I', payload, offset)[0] == len(archive)
                    and archive.startswith(b'PGDMP'), 'Invalid backup archive trailer')
            return bytes(archive)
        require(count <= 65536 and offset + count <= len(payload), 'Invalid backup archive chunk')
        archive.extend(payload[offset:offset + count])
        offset += count
    raise RuntimeError('Incomplete backup archive')


@contextmanager
def cancellation_signal():
    if os.name != 'nt':
        yield {}, lambda process: process.terminate()
        return
    import ctypes
    from ctypes import wintypes

    windows = ctypes.WinDLL('kernel32', use_last_error=True)
    windows.CreateEventW.argtypes = [wintypes.LPVOID, wintypes.BOOL, wintypes.BOOL, wintypes.LPCWSTR]
    windows.CreateEventW.restype = wintypes.HANDLE
    windows.SetEvent.argtypes = [wintypes.HANDLE]
    windows.SetEvent.restype = wintypes.BOOL
    windows.CloseHandle.argtypes = [wintypes.HANDLE]
    windows.CloseHandle.restype = wintypes.BOOL
    name = 'Local\\Codeyard.DatabaseRecovery.' + secrets.token_hex(16)
    ctypes.set_last_error(0)
    handle = windows.CreateEventW(None, True, False, name)
    require(handle, 'Could not create the fixture cancellation event')
    try:
        require(ctypes.get_last_error() != 183, 'Fixture cancellation event already exists')
        def signal(_process):
            require(windows.SetEvent(handle), 'Could not signal the fixture cancellation event')

        yield {EVENT_VARIABLE: name}, signal
    finally:
        windows.CloseHandle(handle)


def poll(query, timeout, message):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := query():
            return value
        time.sleep(0.05)
    raise RuntimeError(message)


def verify_cancellation(driver, protocol, banner, env, sql, backup, restore, restore_request):
    sql('postgres', """
        CREATE DATABASE recovery_cancel_source OWNER recovery_source_owner;
        REVOKE CONNECT ON DATABASE recovery_cancel_source FROM PUBLIC;
        GRANT CONNECT ON DATABASE recovery_cancel_source TO recovery_reader;
    """)
    sql('recovery_cancel_source', """
        CREATE SCHEMA restore_cancel_lab AUTHORIZATION recovery_source_owner;
        GRANT CREATE ON SCHEMA public TO recovery_source_owner;
        SET ROLE recovery_source_owner;
        CREATE TABLE public.a_marker (id integer PRIMARY KEY);
        INSERT INTO public.a_marker VALUES (7);
        CREATE FUNCTION restore_cancel_lab.pause_restore() RETURNS boolean LANGUAGE plpgsql AS $guard$
        BEGIN
            IF pg_catalog.current_database() = 'recovery_cancel_target' THEN
                IF NOT EXISTS (SELECT FROM public.a_marker WHERE id = 7) THEN
                    RAISE EXCEPTION 'fixture requires an earlier row in the restore transaction';
                END IF;
                PERFORM pg_catalog.pg_sleep(5);
            END IF;
            RETURN true;
        END;
        $guard$;
        CREATE TABLE restore_cancel_lab.z_paused(id integer PRIMARY KEY, CHECK (restore_cancel_lab.pause_restore()));
        INSERT INTO restore_cancel_lab.z_paused VALUES (11);
        RESET ROLE;
        GRANT USAGE ON SCHEMA restore_cancel_lab TO recovery_reader;
        GRANT SELECT ON public.a_marker, restore_cancel_lab.z_paused TO recovery_reader;
    """)
    destination = 'recovery_cancel_target'
    archive = backup('recovery_cancel_source')
    review = restore('review', destination, archive).get('review')
    require(review, 'Cancellation fixture could not review restore')
    with cancellation_signal() as (extra_env, signal):
        command = [driver, f'--native-protocol={protocol}', '--native-postgres-restore']
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              env=dict(env, **extra_env)) as process, ThreadPoolExecutor(max_workers=1) as workers:
            try:
                expected = [banner, EVENT_ACKNOWLEDGEMENT] if extra_env else [banner]
                for greeting in expected:
                    require(workers.submit(process.stdout.readline, len(greeting) + 1).result(timeout=8) == greeting,
                            'Cancellation fixture did not negotiate the recovery channel')
                completed = workers.submit(process.communicate, restore_request('apply', destination, archive, review), 30)
                def active_copy():
                    require(not completed.done(), 'Restore ended before the fixture COPY became active')
                    return sql('postgres', """
                        SELECT pid FROM pg_stat_activity WHERE datname='recovery_cancel_target'
                        AND application_name='CodeyardRestore' AND wait_event='PgSleep'
                        AND query LIKE 'COPY restore_cancel_lab.z_paused%';
                    """)

                backend = int(poll(active_copy, 10, 'The fixture did not observe an active restore COPY'))
                started = time.monotonic_ns()
                signal(process)
                response, _ = completed.result(timeout=8)
                require(process.returncode == 0 and json.loads(response) == {'issue': {'code': 'cancelled', 'outcome': 'unknown'}},
                        'The interrupted restore did not acknowledge cancellation with an unknown outcome')
                elapsed = round((time.monotonic_ns() - started) / 1_000_000)
            finally:
                if process.poll() is None:
                    process.kill()
    poll(lambda: sql('postgres', f'SELECT count(*)=0 FROM pg_stat_activity WHERE pid={backend};') == 't',
         10, 'The canceled restore backend did not exit')
    require(sql(destination, """
        SELECT to_regclass('public.a_marker') IS NULL AND to_regnamespace('restore_cancel_lab') IS NULL
        AND NOT has_database_privilege('recovery_reader', current_database(), 'CONNECT');
    """) == 't', 'The canceled destination contains partial objects or exposes public access')
    require(sql('recovery_cancel_source', 'SELECT id FROM public.a_marker;') == '7', 'Cancellation changed the source')
    return {'signal': 'Win32 event' if os.name == 'nt' else 'SIGTERM', 'acknowledged_ms': elapsed,
            'outcome': 'unknown', 'private_empty_destination': True}


def verify(driver, directory, scratch, port, ca, sql, exercise_cancellation):
    reader_password, creator_password = (secrets.token_hex(24) for _ in range(2))
    sql('postgres', f"""
        CREATE ROLE recovery_source_owner NOLOGIN;
        CREATE ROLE recovery_reader LOGIN PASSWORD '{reader_password}' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
        CREATE ROLE recovery_creator LOGIN PASSWORD '{creator_password}' NOSUPERUSER CREATEDB NOCREATEROLE NOINHERIT;
        CREATE DATABASE recovery_source OWNER recovery_source_owner;
        CREATE DATABASE recovery_maintenance;
        CREATE DATABASE recovery_occupied;
        REVOKE CONNECT ON DATABASE recovery_source, recovery_maintenance, recovery_occupied FROM PUBLIC;
        GRANT CONNECT ON DATABASE recovery_source TO recovery_reader;
        GRANT CONNECT ON DATABASE recovery_maintenance TO recovery_creator;
    """)
    sql('recovery_source', FIXTURE_SQL.read_text(encoding='utf-8'))
    sql('recovery_occupied', "CREATE TABLE sentinel(note text); INSERT INTO sentinel VALUES ('preserve existing data');")
    require(sql('postgres', 'SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid();') == 't', 'Fixture SQL connection is not TLS')
    policy = scratch / 'policy.json'
    policy.write_text('{"version":1,"allowed_write_environments":["development"]}', encoding='ascii')
    env = fixture_environment(directory)
    env['CODEYARD_DATABASE_POLICY'] = str(policy)
    identity = read_recovery_tool_identity(driver, 'postgres', env)
    capabilities = json.loads(run([driver, '--capabilities'], 'Verify companion protocol', env=env))
    protocol = capabilities.get('native_protocol')
    require(capabilities.get('component') == 'codeyard-database-driver' and type(protocol) is int and protocol > 0, 'Invalid companion protocol')
    banner = f'codeyard-database-driver native-protocol={protocol}\n'.encode('ascii')
    certificate = ca.read_text(encoding='ascii')

    def invoke(route, request):
        response = run([driver, f'--native-protocol={protocol}', route], route, input=request, env=env)
        require(response.startswith(banner), 'Invalid native protocol banner')
        return response[len(banner):]

    def source(role, password, database, read_only):
        return dict(engine='postgres', host='127.0.0.1', port=port, database=database, user=role,
                    password=password, ca_certificate_pem=certificate, read_only=read_only)

    def restore_request(stage, destination, archive, review=None, *, as_reader=False):
        login = source('recovery_reader', reader_password, 'recovery_source', True) if as_reader else source(
            'recovery_creator', creator_password, 'recovery_maintenance', stage == 'review')
        request = dict(operation='native-postgres-restore-' + stage, destination=destination, environment='development',
                       source=login)
        if review is not None:
            request['review'] = review
        header = json.dumps(request).encode('utf-8')
        return struct.pack('>I', len(header)) + header + archive

    def restore(stage, destination, archive, review=None, *, as_reader=False):
        return json.loads(invoke('--native-postgres-restore', restore_request(stage, destination, archive, review, as_reader=as_reader)))

    def backup(database):
        request = dict(operation='native-postgres-backup', source=source('recovery_reader', reader_password, database, True))
        return read_archive(invoke('native-postgres-backup', json.dumps(request).encode('utf-8')))

    backed_up_at = time.monotonic_ns()
    archive = backup('recovery_source')
    backed_up = time.monotonic_ns()
    destination = 'recovery_created'
    occupied = {'issue': {'code': 'occupied', 'outcome': 'before_creation'}}
    require(restore('review', 'recovery_occupied', archive) == occupied, 'Occupied target should be refused')
    require(restore('review', 'recovery_corrupt', archive[:len(archive) // 2]) ==
            {'issue': {'code': 'archive_invalid', 'outcome': 'before_creation'}}, 'Truncated archive should be refused')
    require(restore('review', 'recovery_denied', archive, as_reader=True) ==
            {'issue': {'code': 'permissions', 'outcome': 'before_creation'}}, 'Read-only login should be refused')
    review = restore('review', destination, archive).get('review')
    require(review and review['destination'] == destination and review['bytes'] == len(archive), 'Invalid restore review')
    require(sql('postgres', "SELECT count(*) FROM pg_database WHERE datname IN ('recovery_created','recovery_corrupt','recovery_denied');") == '0',
            'Review created a database')
    expected = sql('recovery_source', SNAPSHOT)
    started = time.monotonic_ns()
    restored = restore('apply', destination, archive, review).get('result', {})
    completed = time.monotonic_ns()
    catalog_count = sql(destination, """SELECT count(*) FROM pg_class WHERE relnamespace='recovery_lab'::regnamespace
                         AND relkind IN ('r','p','v','m','f','S','i','I');""")
    require(int(catalog_count) > 0 and restored == {'outcome': 'restored', 'objects': int(catalog_count)}, 'Restore result does not match catalog')
    require(sql(destination, SNAPSHOT) == expected, 'Restored database differs from source')
    require(sql(destination, "SELECT has_database_privilege('recovery_reader', current_database(), 'CONNECT');") == 'f', 'Restored database became public')
    verified = time.monotonic_ns()
    require(sql('recovery_source', SNAPSHOT) == expected, 'Restore modified the source database')
    require(sql('recovery_occupied', 'SELECT note FROM sentinel;') == 'preserve existing data', 'Occupied target was modified')
    require(restore('apply', destination, archive, review) == occupied, 'Replay should be refused')
    report = {'platform': os.name, 'server_version': sql('postgres', 'SHOW server_version;'), 'protocol': protocol, 'tool_identity': identity,
                      'driver_sha256': file_sha256(driver), 'archive_bytes': len(archive),
                      'backup_ms': (backed_up - backed_up_at) // 1_000_000,
                      'verified_backup_age_ms': (started - backed_up) // 1_000_000,
                      'restore_complete_ms': (completed - started) // 1_000_000,
                      'restore_verified_ms': (verified - started) // 1_000_000,
                      'verified': ['schema', 'data', 'constraints', 'index', 'view', 'sequence', 'private_destination'],
                      'rejected': ['occupied', 'truncated_archive', 'insufficient_privileges', 'replay']}
    if exercise_cancellation:
        report['cancellation'] = verify_cancellation(driver, protocol, banner, env, sql, backup, restore, restore_request)
    require(read_recovery_tool_identity(driver, 'postgres', env) == identity,
            'The selected PostgreSQL recovery tools changed during verification')
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--driver', type=Path, required=True)
    parser.add_argument('--app', type=Path, help='Installed Codeyard executable to verify with a client certificate')
    parser.add_argument('--postgres-bin', type=Path, required=True)
    parser.add_argument('--exercise-cancellation', action='store_true')
    args = parser.parse_args()
    openssl = shutil.which('openssl')
    require(openssl, 'The fixture requires OpenSSL')
    driver = args.driver.resolve(strict=True)
    app = args.app.resolve(strict=True) if args.app else None
    if app:
        require(app.is_file() and os.access(app, os.X_OK), 'The packaged app must be an executable file')
    directory = args.postgres_bin.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='codeyard-pg-package-') as temp:
        scratch = Path(temp).resolve()
        with cluster(directory, openssl, scratch) as (port, ca, sql):
            report = verify(driver, directory, scratch, port, ca, sql, args.exercise_cancellation)
            if app:
                report['client_tls'] = verify_app_client_tls(app, directory, openssl, scratch, port, ca, sql)
    print(json.dumps(report))


if __name__ == '__main__':
    main()
