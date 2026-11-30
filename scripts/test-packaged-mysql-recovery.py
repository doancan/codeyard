#!/usr/bin/env python3
"""Exercise the shipped companion inside a disposable MySQL-family TLS fixture."""

import argparse
import hashlib
import json
import os
from pathlib import Path
from queue import Empty, SimpleQueue
import re
import runpy
import stat
import struct
import subprocess
import sys
import tempfile
from threading import Thread
import time
from uuid import UUID


PREFIX = 'CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_'
SOURCE = 'recoverysource'
DESTINATION = 'recoverygo'
CORRUPT = 'recoverycorrupt'
OCCUPIED = 'recoveryoccupied'
NEIGHBOR = 'recoveryneighbor'
MAINTENANCE = 'recoverymaintenance'
ENVIRONMENT = 'development'
SCRIPTS = Path(__file__).resolve().parent
read_recovery_tool_identity = runpy.run_path(str(SCRIPTS / 'database-recovery-tool-identity.py'))['read_recovery_tool_identity']
LOGIN_SCOPES = {
    'SOURCE': ('recovery_reader', SOURCE),
    'MAINTENANCE_GO': ('writer_recoverygo', MAINTENANCE),
    'MAINTENANCE_CORRUPT': ('writer_recoverycorrupt', MAINTENANCE),
    'MAINTENANCE_OCCUPIED': ('writer_recoveryoccupied', MAINTENANCE),
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def file_sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def run(command, env, label, data=None):
    result = subprocess.run(command, input=data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            env=env, timeout=45)
    require(result.returncode == 0, f'{label} failed (exit {result.returncode})')
    return result.stdout


def invoke(driver, protocol, route, request, env):
    banner = f'codeyard-database-driver native-protocol={protocol}\n'.encode('ascii')
    with subprocess.Popen([driver, f'--native-protocol={protocol}', route], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, bufsize=0) as process:
        try:
            result = SimpleQueue()

            def check_banner():
                try:
                    result.put(all(process.stdout.read(1) == bytes((expected,)) for expected in banner))
                except OSError:
                    result.put(False)

            # Windows selectors cannot wait on anonymous subprocess pipes.
            Thread(target=check_banner, daemon=True).start()
            try:
                require(result.get(timeout=5), 'Invalid native companion banner')
            except Empty:
                raise RuntimeError('Companion banner timed out') from None
            payload, _ = process.communicate(request, timeout=45)
            require(process.returncode == 0, f'Native recovery operation failed (exit {process.returncode})')
            require(len(payload) <= 1024 * 1024, 'Unexpected recovery fixture response size')
            return payload
        finally:
            if process.poll() is None:
                process.kill()


def read_archive(payload, flavor):
    require(payload.startswith(b'CYDBBKP1'), 'Missing backup stream header')
    offset = 8
    archive = bytearray()
    while offset + 4 <= len(payload):
        size, = struct.unpack_from('>I', payload, offset)
        offset += 4
        if size == 0:
            require(offset + 4 == len(payload) and struct.unpack_from('>I', payload, offset)[0] == len(archive)
                    and archive.startswith(b'CYMYSQL1') and len(archive) >= 12, 'Invalid backup stream trailer')
            break
        require(size <= 65536 and offset + size <= len(payload), 'Invalid backup chunk length')
        archive.extend(payload[offset:offset + size])
        offset += size
    else:
        raise RuntimeError('Missing backup stream trailer')
    header_size, = struct.unpack_from('>I', archive, 8)
    require(0 < header_size <= 4096 and 12 + header_size < len(archive), 'Invalid backup manifest length')
    manifest = json.loads(archive[12:12 + header_size])
    body = archive[12 + header_size:]
    require(manifest == {'version': 1, 'flavor': flavor, 'database': SOURCE, 'character_set': 'utf8mb4',
                         'collation': 'utf8mb4_bin', 'sql_bytes': len(body), 'sha256': hashlib.sha256(body).hexdigest()},
            'Backup manifest did not authenticate the expected fixture archive')
    return bytes(archive)


def source_for(role, expected_user, database, certificate):
    match = re.fullmatch(r'([a-z_]+)@127\.0\.0\.1:([1-9][0-9]{0,4}) ([a-z]+)', os.environ.get(PREFIX + role, ''))
    require(match and match[1] == expected_user and match[3] == database, 'Unexpected fixture connection scope')
    port = int(match[2])
    password = os.environ.get(PREFIX + role + '_PASSWORD', '')
    require(1024 <= port <= 65535 and re.fullmatch(r'[0-9a-f]{48}', password), 'Invalid disposable fixture authentication')
    return dict(engine='mysql', host='127.0.0.1', port=port, database=database, user=expected_user,
                password=password, ca_certificate_pem=certificate, read_only=True)


def snapshot(sql, schema):
    tables = [sql(f'SHOW CREATE TABLE `{schema}`.`{name}`;')
              .replace(b' CHARACTER SET utf8mb4 COLLATE utf8mb4_bin', b' COLLATE utf8mb4_bin')
              for name in ('accounts', 'events')]
    return tables + [
        sql(f"SELECT DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME FROM information_schema.SCHEMATA WHERE BINARY SCHEMA_NAME='{schema}';"),
        sql(f"SELECT TABLE_NAME, ENGINE FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA='{schema}' ORDER BY BINARY TABLE_NAME;"),
        sql(f"""SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, CHARACTER_SET_NAME, COLLATION_NAME
                 FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA='{schema}'
                 ORDER BY BINARY TABLE_NAME, ORDINAL_POSITION;"""),
        sql(f'SELECT tenant_id, account_id, HEX(code) FROM `{schema}`.accounts ORDER BY tenant_id, account_id;'),
        sql(f"""SELECT tenant_id, event_id, account_id, HEX(label), COALESCE(HEX(note), 'NULL'),
                       COALESCE(HEX(payload), 'NULL'), CAST(amount AS CHAR), CAST(huge AS CHAR)
                 FROM `{schema}`.events ORDER BY tenant_id, event_id;"""),
    ]


def temporal_values(sql, schema):
    return sql(f"""SELECT tenant_id, event_id, UNIX_TIMESTAMP(recorded), wall_time
                   FROM `{schema}`.events ORDER BY tenant_id, event_id;""")


def verify_macos(driver):
    flavor = os.environ.get(PREFIX + 'FLAVOR')
    require(sys.platform == 'darwin' and flavor in ('mysql', 'mariadb'), 'Use the disposable macOS MySQL-family recovery fixture')
    tools = Path(os.environ.get(PREFIX + 'BIN', '')).resolve(strict=True)
    formula = 'mysql@8.4' if flavor == 'mysql' else 'mariadb@11.8'
    supported = [Path(prefix) / 'opt' / formula / 'bin' for prefix in ('/opt/homebrew', '/usr/local')]
    require(any(path.is_dir() and path.samefile(tools) for path in supported),
            'Select the production-versioned vendor tools for this fixture')
    socket = Path(os.environ.get(PREFIX + 'SOCKET', '')).resolve(strict=True)
    root = Path(os.environ.get(PREFIX + 'ROOT', '')).resolve(strict=True)
    ca = Path(os.environ.get(PREFIX + 'CA', '')).resolve(strict=True)
    require(socket.is_socket() and socket.name == 'mysql.sock' and socket.parent.name.startswith('cydbrm.')
            and root == socket.parent / 'artifacts' and ca == socket.parent / 'ca.pem'
            and ca.is_file() and ca.stat().st_size <= 16 * 1024 and socket.parent.stat().st_uid == os.getuid()
            and stat.S_IMODE(socket.parent.stat().st_mode) == 0o700, 'Refusing a non-disposable fixture socket')
    env = {'LC_ALL': 'C', 'TMPDIR': str(socket.parent / 'tmp')}
    certificate = fixture_ca(ca)
    sources = {role: source_for(role, *scope, certificate) for role, scope in LOGIN_SCOPES.items()}

    def sql(statement):
        return run([tools / flavor, '--no-defaults', '--protocol=SOCKET', f'--socket={socket}', '-uroot',
                    '--batch', '--skip-column-names', '--default-character-set=utf8mb4'], env,
                   'Query disposable fixture', data=statement.encode('utf-8')).rstrip(b'\n')

    return verify(driver, flavor, tools, env, root, sql, sources, sources['SOURCE']['port'], certificate)


def vendor_tools(flavor):
    names = (flavor, 'mysqldump' if flavor == 'mysql' else 'mariadb-dump')
    return tuple(name + '.exe' for name in names) if sys.platform == 'win32' else names


def windows_vendor_locations(flavor):
    import ctypes
    from ctypes import wintypes

    shell = ctypes.WinDLL('shell32', winmode=0x800)  # LOAD_LIBRARY_SEARCH_SYSTEM32
    ole = ctypes.WinDLL('ole32', winmode=0x800)
    shell.SHGetKnownFolderPath.argtypes = (ctypes.c_void_p, wintypes.DWORD, wintypes.HANDLE,
                                          ctypes.POINTER(ctypes.c_void_p))
    shell.SHGetKnownFolderPath.restype = wintypes.LONG
    ole.CoTaskMemFree.argtypes = (ctypes.c_void_p,)
    ole.CoTaskMemFree.restype = None
    vendor = ('MySQL', 'MySQL Server 8.4', 'bin') if flavor == 'mysql' else ('MariaDB 11.8', 'bin')
    locations = []
    # Match the companion's ProgramFilesX64, ProgramFiles, ProgramFilesX86 lookup.
    for identifier in ('6d809377-6af0-444b-8957-a3773f02200e', '905e63b6-c1bf-494e-b29c-65b732d3d21a',
                       '7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e'):
        guid = (ctypes.c_ubyte * 16).from_buffer_copy(UUID(identifier).bytes_le)
        value = ctypes.c_void_p()
        try:
            if shell.SHGetKnownFolderPath(ctypes.byref(guid), 0, None, ctypes.byref(value)) == 0 and value:
                directory = Path(ctypes.wstring_at(value)).joinpath(*vendor)
                if directory not in locations:
                    locations.append(directory)
        finally:
            ole.CoTaskMemFree(value)
    return locations


def verify_windows(driver, flavor, tools):
    require(sys.platform == 'win32' and os.environ.get('GITHUB_ACTIONS') == 'true'
            and os.environ.get('RUNNER_ENVIRONMENT') == 'github-hosted',
            'Use a GitHub-hosted Windows runner for this fixture')
    require(tools.is_absolute(), 'Supply the absolute Windows production vendor bin directory')
    locations = windows_vendor_locations(flavor)
    installed = [directory for directory in locations if all((directory / name).is_file() for name in vendor_tools(flavor))]
    require(installed == [tools], 'The requested vendor bin must be the only complete pair in the production tool locations')
    shared = runpy.run_path(str(SCRIPTS / 'test-packaged-postgres-recovery.py'))
    fixture = runpy.run_path(str(SCRIPTS / 'test-windows-packaged-mysql-fixture.py'))
    env = shared['fixture_environment'](tools)
    with tempfile.TemporaryDirectory(prefix='cy-mysql-package-') as directory:
        scratch = Path(directory).resolve(strict=True)
        with fixture['cluster'](flavor, tools, scratch) as (port, ca, sql, sources):
            return verify(driver, flavor, tools, env, scratch / 'artifacts', sql, sources, port, fixture_ca(ca))


def fixture_ca(ca):
    require(ca.is_file() and 0 < ca.stat().st_size <= 16 * 1024, 'Invalid disposable fixture CA')
    return ca.read_text(encoding='ascii')


def verify(driver, flavor, tools, env, root, sql, sources, port, certificate):
    require(type(port) is int and 1024 <= port <= 65535 and set(sources) == set(LOGIN_SCOPES),
            'Invalid disposable fixture routes')
    for role, (user, database) in LOGIN_SCOPES.items():
        peer = sources[role]
        password = peer.get('password', '')
        require(re.fullmatch(r'[0-9a-f]{48}', password) and type(peer.get('port')) is int
                and peer == dict(engine='mysql', host='127.0.0.1', port=port, database=database, user=user,
                                 password=password, ca_certificate_pem=certificate, read_only=True),
                'Unexpected fixture connection scope')
    source, maintenance, corrupt, occupied = (sources[role] for role in LOGIN_SCOPES)
    versions = []
    for name in vendor_tools(flavor):
        tool = tools / name
        version = run([tool, '--no-defaults', '--version'], env, 'Read vendor tool version').decode('utf-8').strip()
        versions.append(re.sub(re.escape(str(tool)), tool.name, version, count=1, flags=re.IGNORECASE))
    tool_version = r'8\.4\.[0-9]+' if flavor == 'mysql' else r'11\.8\.[0-9]+'
    numbers = [re.search(r'[0-9]+\.[0-9]+\.[0-9]+', version) for version in versions]
    require(all(re.fullmatch(r'[ -~]{1,240}', version) and ('mariadb' in version.lower()) == (flavor == 'mariadb')
                for version in versions) and all(numbers)
            and numbers[0][0] == numbers[1][0] and re.fullmatch(tool_version, numbers[0][0]),
            'The fixture requires a matching versioned vendor client and dump tool')
    client, dump = (tools / name for name in vendor_tools(flavor))
    identity = read_recovery_tool_identity(driver, flavor, env)
    require(identity == dict(version=1, engine=flavor, tool_version=numbers[0][0],
                             dump_sha256=file_sha256(dump), restore_sha256=file_sha256(client)),
            'The packaged companion selected different recovery tools from the fixture')

    def absent():
        return sql(f"SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME IN ('{DESTINATION}', '{CORRUPT}');") == b'0'

    def adjacent():
        return (sql(f'SELECT * FROM `{OCCUPIED}`.sentinel;'), sql(f'SELECT * FROM `{NEIGHBOR}`.sentinel;'),
                sql(f"SELECT TABLE_SCHEMA, TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA IN ('{OCCUPIED}', '{NEIGHBOR}') "
                    "ORDER BY BINARY TABLE_SCHEMA, BINARY TABLE_NAME;"))

    nearby = adjacent()
    require(absent() and nearby[:2] == (b'1\tkeep occupied', b'1\tkeep neighbor')
            and b'00FF80\t1234567890123456789012345.12345678901234567890\t18446744073709551615'
            in snapshot(sql, SOURCE)[-1],
            'Disposable fixture did not start with expected source and targets')
    server_version = sql('SELECT VERSION();').decode('ascii')
    version = r'(8\.4\.[0-9]+)(?:[-+][-. A-Za-z0-9]+)?' if flavor == 'mysql' else r'(11\.8\.[0-9]+)-MariaDB(?:[-+][-. A-Za-z0-9]+)?'
    server_release = re.fullmatch(version, server_version)
    require(server_release is not None and server_release[1] == identity['tool_version'], 'Fixture server does not match the selected vendor pair')
    protocol_info = json.loads(run([driver, '--capabilities'], env, 'Read companion protocol'))
    protocol = protocol_info.get('native_protocol')
    require(protocol_info.get('component') == 'codeyard-database-driver' and type(protocol) is int and protocol > 0,
            'Invalid companion protocol')

    # These sessions all belong to the private fixture server. An inherited
    # non-UTC default also exercises the external dump and restore tools.
    sql(f"""SET SESSION time_zone='+00:00';
            ALTER TABLE `{SOURCE}`.events ADD COLUMN recorded TIMESTAMP(6) NULL,
                 ADD COLUMN wall_time DATETIME(6) NULL;
            UPDATE `{SOURCE}`.events
                 SET recorded='2024-02-29 23:59:58.654321', wall_time='2024-03-01 00:00:01.123456'
                 WHERE tenant_id=1 AND event_id=10;
            SET GLOBAL time_zone='+05:45';""")
    source = dict(source, mysql_session_time_zone='+03:30')
    maintenance = dict(maintenance, mysql_session_time_zone='-07:00')
    temporal = (b'1\t10\t1709251198.654321\t2024-03-01 00:00:01.123456\n'
                b'1\t11\tNULL\tNULL\n'
                b'2\t1\tNULL\tNULL')
    require(sql('SELECT @@session.time_zone;') == b'+05:45' and temporal_values(sql, SOURCE) == temporal,
            'Disposable fixture did not establish the expected temporal values and non-UTC default')
    before = snapshot(sql, SOURCE)

    def restore(stage, peer, destination, archive, review=None):
        request = dict(operation=f'native-mysql-restore-{stage}', source=dict(peer, read_only=stage == 'review'),
                       destination=destination, environment=ENVIRONMENT)
        if review is not None:
            request['review'] = review
        header = json.dumps(request).encode('utf-8')
        return json.loads(invoke(driver, protocol, '--native-mysql-restore', struct.pack('>I', len(header)) + header + archive, env))

    def refused(code):
        return {'issue': {'code': code, 'outcome': 'before_creation'}}

    started = time.monotonic_ns()
    backup_request = json.dumps(dict(operation='native-mysql-backup', source=source)).encode('utf-8')
    archive = read_archive(invoke(driver, protocol, 'native-mysql-backup', backup_request, env), flavor)
    backed_up = time.monotonic_ns()
    require(restore('review', occupied, OCCUPIED, archive) == refused('occupied'), 'Occupied target was not safely rejected')
    require(restore('review', corrupt, CORRUPT, archive[:len(archive) // 2]) == refused('archive_invalid'),
            'Damaged archive was not safely rejected')
    response = restore('review', maintenance, DESTINATION, archive)
    review = response.get('review')
    require(set(response) == {'review'} and isinstance(review, dict)
            and review.get('destination') == DESTINATION and review.get('environment') == ENVIRONMENT
            and review.get('bytes') == len(archive) and type(review.get('objects')) is int and review['objects'] >= 2
            and re.fullmatch(r'[0-9a-f]{64}', review.get('digest', '')) and absent(),
            'Restore review did not match the archive and leave targets absent')
    with tempfile.TemporaryDirectory(prefix='policy-', dir=root) as policy_dir:
        policy = Path(policy_dir) / 'deny.json'
        policy.write_text('{"version":1,"allowed_write_environments":[]}', encoding='ascii')
        policy.chmod(0o600)
        env['CODEYARD_DATABASE_POLICY'] = str(policy)
        try:
            require(restore('apply', maintenance, DESTINATION, archive, review) == refused('policy_denied') and absent(),
                    'Revoked restore approval was not safely rejected')
        finally:
            del env['CODEYARD_DATABASE_POLICY']
    restore_started = time.monotonic_ns()
    result = restore('apply', maintenance, DESTINATION, archive, review)
    restore_completed = time.monotonic_ns()
    require(result == {'result': {'outcome': 'restored', 'objects': 2}}, 'Packaged recovery did not restore both tables')
    require(snapshot(sql, DESTINATION) == before, 'Independently read schema or data differs after restore')
    require(temporal_values(sql, DESTINATION) == temporal, 'Restored temporal values differ from the fixture')
    restore_verified = time.monotonic_ns()
    require(restore('apply', maintenance, DESTINATION, archive, review) == refused('occupied'), 'Restore replay was not safely rejected')
    require(snapshot(sql, DESTINATION) == before and snapshot(sql, SOURCE) == before and adjacent() == nearby
            and temporal_values(sql, DESTINATION) == temporal and temporal_values(sql, SOURCE) == temporal
            and sql(f"SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE BINARY SCHEMA_NAME='{CORRUPT}';") == b'0',
            'Restore or refused operation changed a protected database')
    require(read_recovery_tool_identity(driver, flavor, env) == identity
            and file_sha256(dump) == identity['dump_sha256'] and file_sha256(client) == identity['restore_sha256'],
            'The selected vendor recovery tools changed during verification')
    return dict(version=1, platform=sys.platform, flavor=flavor, server_version=server_version, protocol=protocol,
                driver_sha256=file_sha256(driver), client_tools=versions, tool_identity=identity, archive_bytes=len(archive),
                backup_ms=(backed_up - started) // 1_000_000,
                verified_backup_age_ms=(restore_started - backed_up) // 1_000_000,
                restore_complete_ms=(restore_completed - restore_started) // 1_000_000,
                restore_verified_ms=(restore_verified - restore_started) // 1_000_000,
                outcome='restored', restored_tables=2,
                verified=['schema', 'rows', 'constraints', 'temporal_values', 'source_preserved', 'adjacent_preserved'],
                rejected=['occupied', 'truncated_archive', 'policy_denied', 'replay'])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--driver', type=Path, required=True)
    parser.add_argument('--output', type=Path, help='Write the JSON receipt to a new file')
    parser.add_argument('--windows-flavor', choices=('mysql', 'mariadb'))
    parser.add_argument('--windows-tools', type=Path, help='Absolute production vendor bin directory on Windows')
    args = parser.parse_args()
    try:
        driver = args.driver.resolve(strict=True)
        name = 'codeyard-database-driver.exe' if sys.platform == 'win32' else 'codeyard-database-driver'
        require(driver.name == name and driver.is_file() and os.access(driver, os.X_OK),
                'Supply the executable companion from the package')
        require(bool(args.windows_flavor) == bool(args.windows_tools), 'Supply both Windows fixture arguments together')
        report = verify_windows(driver, args.windows_flavor, args.windows_tools) if args.windows_flavor else verify_macos(driver)
        report = json.dumps(report) + '\n'
        if args.output is None:
            sys.stdout.write(report)
        else:
            descriptor = os.open(args.output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            with os.fdopen(descriptor, 'w', encoding='utf-8') as stream:
                stream.write(report)
    except RuntimeError as error:
        raise SystemExit(str(error)) from None
    except (OSError, ValueError, TypeError, AttributeError, subprocess.SubprocessError):
        raise SystemExit('Packaged MySQL-family recovery verification failed') from None


if __name__ == '__main__':
    main()
