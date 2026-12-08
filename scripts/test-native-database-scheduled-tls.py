#!/usr/bin/env python3
"""Exercise the same scheduled backup before and after a real server CA rollover."""

import argparse
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import subprocess
import sys
import tempfile
import time


TEST = 'workbench::database_glue::postgres::saved_tls_tests::saved_tls_rotation_preserves_live_scheduled_backup'
PREFIX = 'CODEYARD_TEST_NATIVE_SCHEDULED_TLS_'
SCRIPTS = Path(__file__).resolve().parent


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def command(args, label, *, timeout=25, expected=0, **options):
    result = subprocess.run(args, capture_output=True, timeout=timeout, **options)
    require(result.returncode == expected, f'{label} failed (exit {result.returncode})')
    return result.stdout


def test_phase(binary, engine, phase, ca, config, secrets):
    env = dict(os.environ, CODEYARD_CONFIG_DIR=str(config))
    env.update({PREFIX + 'ENGINE': engine, PREFIX + 'PHASE': phase, PREFIX + 'CA': str(ca)})
    result = subprocess.run([binary, '--exact', '--ignored', '--test-threads=1', TEST],
                            capture_output=True, timeout=180, env=env)
    require(all(secret not in stream for secret in secrets for stream in (result.stdout, result.stderr)),
            f'{phase} test attempted to emit fixture credentials')
    stdout = result.stdout.decode('utf-8', errors='replace')
    stderr = result.stderr.decode('utf-8', errors='replace')
    passed = (result.returncode == 0 and stdout.splitlines().count('running 1 test') == 1
              and stdout.splitlines().count(f'test {TEST} ... ok') == 1
              and re.search(r'^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured;', stdout, re.M))
    require(passed, f'{phase} scheduled backup test did not run and pass:\n{stdout[-4000:]}{stderr[-4000:]}')
    print(f'{engine} {phase}: exact scheduled backup test passed', flush=True)


def replacement_ca(engine, fixture, generation):
    openssl = shutil.which('openssl')
    require(openssl, 'OpenSSL is required for the fixture certificates')

    def openssl_command(args, expected=0):
        return command([openssl, *args], 'OpenSSL fixture certificate operation', expected=expected)

    issuer_key, issuer, leaf_key, leaf, csr = (generation / name for name in (
        'ca.key', 'ca.pem', 'server.key', 'server.pem', 'server.csr',
    ))
    if engine == 'postgres':
        ca_config = ['-config', fixture / 'ca.cnf']
    else:
        ca_config = ['-subj', '/CN=Codeyard disposable MySQL fixture CA',
                     '-addext', 'basicConstraints=critical,CA:TRUE',
                     '-addext', 'keyUsage=critical,keyCertSign,cRLSign']
    openssl_command(['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-sha256',
                     *ca_config, '-keyout', issuer_key, '-out', issuer])
    openssl_command(['req', '-new', '-newkey', 'rsa:2048', '-nodes', '-sha256',
                     '-subj', '/CN=127.0.0.1', '-keyout', leaf_key, '-out', csr])
    openssl_command(['x509', '-req', '-days', '2', '-sha256', '-extfile', fixture / 'server.ext',
                     '-in', csr, '-CA', issuer, '-CAkey', issuer_key, '-CAcreateserial', '-out', leaf])
    old_ca = fixture / 'ca.pem'
    subject = ['-subject', '-nameopt', 'RFC2253', '-noout']
    require(openssl_command(['x509', '-in', old_ca, *subject]) ==
            openssl_command(['x509', '-in', issuer, *subject]), 'Fixture roots must have the same subject')
    openssl_command(['verify', '-purpose', 'sslserver', '-CAfile', issuer, leaf])
    openssl_command(['verify', '-purpose', 'sslserver', '-CAfile', old_ca, leaf], expected=2)
    return issuer, leaf, leaf_key


def read_banner(stream, banner):
    deadline = time.monotonic() + 5
    remaining = len(banner)
    chunks = []
    with selectors.DefaultSelector() as watch:
        watch.register(stream, selectors.EVENT_READ)
        while remaining:
            wait = deadline - time.monotonic()
            require(wait > 0 and watch.select(wait), 'Scheduled TLS companion banner timed out')
            chunk = os.read(stream.fileno(), remaining)
            require(chunk, 'Scheduled TLS companion omitted its banner')
            chunks.append(chunk)
            remaining -= len(chunk)
    require(b''.join(chunks) == banner, 'Scheduled TLS companion version mismatch')


def verify_profile(driver, protocol, source, ca):
    payload = {'operation': 'verify-profile', 'source': dict(source)}
    if ca is not None:
        payload['source']['ca_certificate_pem'] = ca
    banner = f'codeyard-database-driver native-protocol={protocol}\n'.encode('ascii')
    with subprocess.Popen([driver, f'--native-protocol={protocol}', 'verify-profile'], bufsize=0,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            read_banner(child.stdout, banner)
            stdout, stderr = child.communicate(json.dumps(payload).encode(), timeout=12)
        finally:
            if child.poll() is None:
                child.kill()
        if child.returncode == 0 and not stderr:
            if stdout == b'{"profile_verified":true}\n':
                return True
            if stdout == b'{"native_read_issue":{"code":"tls_failed"}}\n':
                return False
        raise RuntimeError('Unexpected response from scheduled TLS companion verification')


def rotate_server(engine, fixture, tools, ca, leaf, key):
    cert_dir = fixture / 'data' if engine == 'postgres' else fixture
    require(cert_dir == cert_dir.resolve(strict=True) and cert_dir.is_dir(), 'Fixture TLS directory is invalid')
    active = [(leaf, 'server.pem'), (key, 'server.key')]
    if engine != 'postgres':
        active.append((ca, 'server-ca.pem'))
    for source, name in active:
        target = cert_dir / name
        require(target.is_file() and not target.is_symlink(), 'Fixture certificate destination is invalid')
        pending = target.with_suffix('.next')
        with pending.open('xb') as out:
            out.write(source.read_bytes())
        pending.replace(target)
    if engine == 'postgres':
        command([tools / 'pg_ctl', '-D', cert_dir, 'reload'], 'Reload disposable PostgreSQL TLS')
        return
    command_args = [tools / engine, '--no-defaults']
    if engine == 'mysql':
        command_args.append('--no-login-paths')
    env = {key: os.environ[key] for key in ('PATH', 'CODEYARD_TEST_MYSQL_DYLIB_PATH') if key in os.environ}
    if 'CODEYARD_TEST_MYSQL_DYLIB_PATH' in env:
        env['DYLD_LIBRARY_PATH'] = env.pop('CODEYARD_TEST_MYSQL_DYLIB_PATH')
    operation = b'ALTER INSTANCE RELOAD TLS;\n' if engine == 'mysql' else b'FLUSH SSL;\n'
    command([*command_args, '--protocol=SOCKET', f'--socket={fixture / "mysql.sock"}', '-uroot', '--batch'],
            'Reload disposable MySQL-family TLS', input=operation, env=env)


def in_fixture(engine, binary, scope):
    postgres = engine == 'postgres'
    prefix = 'CODEYARD_TEST_NATIVE_' + ('PG' if postgres else 'MYSQL') + '_RECOVERY_'
    old_ca = Path(os.environ[prefix + 'CA']).resolve(strict=True)
    fixture = old_ca.parent
    stem = 'cydbr.' if postgres else 'cydbrm.'
    require(scope.is_absolute() and scope == scope.resolve(strict=True) and scope.name.startswith('cyst.')
            and scope.stat().st_uid == os.getuid() and scope.stat().st_mode & 0o777 == 0o700
            and fixture.parent == scope and re.fullmatch(re.escape(stem) + r'[a-zA-Z0-9]{8}', fixture.name)
            and old_ca == fixture / 'ca.pem' and Path(os.environ[prefix + 'ROOT']) == fixture / 'artifacts'
            and Path(os.environ['CODEYARD_STATE_DIR']) == fixture / 'state', 'Unexpected recovery fixture paths')
    database = 'recovery_source' if postgres else 'recoverysource'
    login = re.fullmatch(r'recovery_reader@127\.0\.0\.1:([1-9][0-9]{0,4}) ' + database,
                         os.environ[prefix + 'SOURCE'])
    require(login and int(login[1]) <= 65535, 'Recovery fixture requires a loopback login')
    expected_socket = fixture if postgres else fixture / 'mysql.sock'
    socket = fixture / f'.s.PGSQL.{login[1]}' if postgres else expected_socket
    require(Path(os.environ[prefix + 'SOCKET']) == expected_socket and socket.is_socket()
            and (postgres or os.environ[prefix + 'FLAVOR'] == engine), 'Unexpected recovery fixture listener')
    secrets = {value.encode() for name, value in os.environ.items() if name.startswith(prefix)
               and name.endswith('_PASSWORD') and value}
    password = os.environ[prefix + 'SOURCE_PASSWORD']
    require(re.fullmatch('[0-9a-f]{48}', password), 'Unexpected recovery fixture credential format')
    tools = Path(os.environ[prefix + 'BIN'])
    config = fixture / 'config'
    config.mkdir(mode=0o700)
    generation = fixture / 'scheduled-tls'
    generation.mkdir(mode=0o700)
    require(not any((fixture / 'state').iterdir()), 'Expected fresh isolated application state')
    ca, leaf, key = replacement_ca(engine, fixture, generation)
    old_pem = old_ca.read_text(encoding='ascii')
    new_pem = ca.read_text(encoding='ascii')
    overlap = old_pem + '\n' + new_pem
    source = {'engine': 'postgres' if postgres else 'mysql', 'host': '127.0.0.1', 'port': int(login[1]),
              'database': database, 'user': 'recovery_reader', 'password': password, 'read_only': True}
    driver = binary.with_name('codeyard-database-driver')
    identity = json.loads(command([driver, '--capabilities'], 'Read companion capabilities'))
    protocol = identity.get('native_protocol')
    require(identity == {'component': 'codeyard-database-driver', 'native_protocol': protocol}
            and type(protocol) is int and protocol > 0, 'Unexpected native companion capabilities')

    def verified(pem):
        return verify_profile(driver, protocol, source, pem)

    require(verified(old_pem) and not verified(new_pem) and verified(overlap) and not verified(None),
            'The original server did not prove the original, replacement, overlap and system trust matrix')
    test_phase(binary, engine, 'before', ca, config, secrets)
    rotate_server(engine, fixture, tools, ca, leaf, key)
    deadline = time.monotonic() + 15
    while not verified(new_pem):
        require(time.monotonic() < deadline, 'Server did not activate the replacement TLS leaf')
        time.sleep(0.1)
    require(not verified(old_pem) and verified(overlap) and not verified(None)
            and old_ca.read_text(encoding='ascii') == old_pem,
            'The rotated server did not prove the retired, overlap and system trust matrix')
    test_phase(binary, engine, 'after', ca, config, secrets)
    print(f'{engine}: verified same-endpoint CA rollover and scheduled backup continuity', flush=True)


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('engine', choices=('postgres', 'mysql', 'mariadb'))
    parser.add_argument('app_test_binary', type=Path)
    parser.add_argument('--fixture-scope', type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.app_test_binary.resolve(strict=True)
    for executable in (binary, binary.with_name('codeyard-database-driver')):
        require(executable.is_file() and os.access(executable, os.X_OK),
                'The app test binary and its sibling database companion must be executable')
    if args.fixture_scope is not None:
        in_fixture(args.engine, binary, args.fixture_scope)
        return
    listed = command([binary, '--list', '--exact', TEST], 'Find the scheduled TLS test')
    require(listed.splitlines().count(f'{TEST}: test'.encode()) == 1,
            'The app test binary is missing the exact scheduled TLS test')
    wrapper = [SCRIPTS / 'test-native-postgres-recovery.sh'] if args.engine == 'postgres' else [
        SCRIPTS / 'test-native-mysql-recovery.sh', args.engine,
    ]
    with tempfile.TemporaryDirectory(prefix='cyst.') as directory:
        scope = Path(directory).resolve(strict=True)
        process = subprocess.run([*wrapper, sys.executable, '-I', '-B', Path(__file__).resolve(),
                                  args.engine, binary, '--fixture-scope', scope],
                                 env=dict(os.environ, TMPDIR=str(scope)))
        require(process.returncode == 0, 'Disposable scheduled TLS fixture failed')


if __name__ == '__main__':
    try:
        main()
    except (RuntimeError, OSError, KeyError, ValueError, subprocess.TimeoutExpired) as error:
        print(f'Scheduled TLS verification failed: {error}', file=sys.stderr)
        sys.exit(1)
