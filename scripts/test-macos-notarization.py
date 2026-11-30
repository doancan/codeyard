#!/usr/bin/env python3
"""Exercise Apple workflow failures without certificates, credentials or Apple network calls."""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent
SUBMISSION_ID = '12345678-1234-1234-1234-123456789012'
MOCK = r'''#!/usr/bin/env python3
import json, os, pathlib, shutil, sys, zipfile
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
with open(os.environ['MOCK_EVENTS'], 'a') as output:
    output.write(json.dumps([name, *args]) + '\n')
if name == 'xcrun' and args[:2] == ['notarytool', 'submit']:
    portable = args[2].endswith('.zip')
    status = os.environ.get('MOCK_PORTABLE_STATUS' if portable else 'MOCK_DMG_STATUS', 'Accepted')
    if portable and os.environ.get('MOCK_CHANGE_SUBMISSION'):
        pathlib.Path(args[2]).write_bytes(b'replaced after submission')
    print(json.dumps({'id': os.environ.get('MOCK_SUBMISSION_ID', '12345678-1234-1234-1234-123456789012'), 'status': status}))
    sys.exit(int(os.environ.get('MOCK_SUBMIT_EXIT', '0')))
if name == 'xcrun' and args[:2] == ['notarytool', 'store-credentials']:
    sys.exit(int(os.environ.get('MOCK_STORE_EXIT', '0')))
if name == 'xcrun' and args[:2] == ['stapler', 'validate']:
    sys.exit(int(os.environ.get('MOCK_STAPLE_EXIT', '0')))
if name == 'codesign' and args[:2] == ['--display', '--verbose=2']:
    print('TeamIdentifier=' + os.environ.get('MOCK_APPLE_TEAM', 'MOCKTEAM01'), file=sys.stderr)
if name == 'codesign' and args[:2] == ['--verify', '--strict'] and os.environ.get('MOCK_FOREIGN_PREDECESSOR'):
    if 'previous.dmg' in args:
        sys.exit(1)
if name == 'codesign' and os.environ.get('MOCK_REJECT_PACKED_CLI') and any(
        '/archive/' in value and value.endswith('/codeyard') for value in args):
    sys.exit(1)
if name == 'hdiutil' and args[0] == 'attach':
    shutil.copytree(os.environ['MOCK_MOUNTED_IMAGE'], args[args.index('-mountpoint') + 1], dirs_exist_ok=True)
if name == 'ditto':
    portable = pathlib.Path(args[-2])
    with zipfile.ZipFile(args[-1], 'w') as archive:
        for entry in portable.iterdir():
            if entry.is_file():
                archive.write(entry, f'{portable.name}/{entry.name}')
if name == 'security':
    if args[0] == 'list-keychains' and '-s' not in args:
        print('"/original/login.keychain-db"')
    if args[0] == 'create-keychain':
        pathlib.Path(args[-1]).touch()
    if args[0] == 'find-identity':
        print('1) ' + 'A' * 40 + ' "Developer ID Application: Test (MOCKTEAM01)"')
    if args[0] == 'delete-keychain':
        pathlib.Path(args[-1]).unlink()
'''
RECOVERY_MOCK = r'''#!/usr/bin/env python3
import argparse, hashlib, json, os, pathlib, subprocess, sys
name = pathlib.Path(sys.argv[0]).name
with open(os.environ['MOCK_EVENTS'], 'a') as events:
    events.write(json.dumps(sys.argv) + '\n')
if name == 'test-native-mysql-recovery.sh':
    flavor, *command = sys.argv[1:]
    assert flavor in ('mysql', 'mariadb')
    assert pathlib.Path(os.environ['CODEYARD_TEST_MYSQL_BIN']).name == flavor
    sys.exit(subprocess.run(command, env=dict(os.environ, MOCK_FIXTURE_FLAVOR=flavor)).returncode)

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

parser = argparse.ArgumentParser()
if name == 'test-native-database-client-connection.py':
    parser.add_argument('--fixture', required=True)
    parser.add_argument('--output', type=pathlib.Path, required=True)
    parser.add_argument('app', type=pathlib.Path)
    args = parser.parse_args()
    assert args.fixture == os.environ['MOCK_FIXTURE_FLAVOR']
    driver_digest = digest(args.app.with_name('codeyard-database-driver'))
    args.output.write_text(json.dumps(dict(version=1, flavor=args.fixture, protocol=32, app_sha256=digest(args.app),
                                           driver_sha256=os.environ.get('MOCK_TLS_DRIVER_DIGEST', driver_digest),
                                           verified=True, state_untouched=True,
                                           rejected=['wrong_ca', 'wrong_server_name', 'wrong_password', 'wrong_private_key', 'missing_private_key'])))
    sys.exit(0)

if name == 'test-macos-sqlserver-connection-cancellation.py':
    parser.add_argument('--app', type=pathlib.Path, required=True)
    args = parser.parse_args()
    print(json.dumps(dict(version=1, app_sha256=digest(args.app), driver_sha256=digest(args.app.with_name('codeyard-database-driver')), protocol=32,
                          encrypted_prelogin=True, cancelled_without_login=True, retry_reached_server=True)))
    sys.exit(0)

parser.add_argument('--driver', type=pathlib.Path, required=True)
if name == 'test-packaged-postgres-recovery.py':
    parser.add_argument('--app', type=pathlib.Path, required=True)
    parser.add_argument('--postgres-bin', type=pathlib.Path, required=True)
    parser.add_argument('--exercise-cancellation', action='store_true', required=True)
    args = parser.parse_args()
    assert args.postgres_bin.name == 'postgres'
    assert args.app.parent == args.driver.parent
    print(json.dumps(dict(platform='posix', driver_sha256=digest(args.driver), protocol=32,
                          cancellation=dict(signal='SIGTERM', outcome='unknown', private_empty_destination=True),
                          client_tls=dict(verified=True, app_sha256=digest(args.app),
                                          rejected=['missing_private_key', 'wrong_private_key', 'wrong_password',
                                                    'wrong_ca', 'wrong_server_name']))))
else:
    assert name == 'test-packaged-mysql-recovery.py'
    parser.add_argument('--output', type=pathlib.Path, required=True)
    args = parser.parse_args()
    verified = ['schema', 'rows', 'constraints', 'source_preserved', 'adjacent_preserved']
    if not os.environ.get('MOCK_DROP_TEMPORAL'):
        verified.insert(3, 'temporal_values')
    args.output.write_text(json.dumps(dict(version=1, platform='darwin', flavor=os.environ['MOCK_FIXTURE_FLAVOR'],
                                           driver_sha256=digest(args.driver), protocol=32, outcome='restored', restored_tables=2,
                                           verified=verified,
                                           rejected=['occupied', 'policy_denied', 'replay', 'truncated_archive'])))
'''


class NotarizationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='codeyard-notary-test-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        tools = self.root / 'tools'
        tools.mkdir()
        for name in ['xcrun', 'codesign', 'spctl', 'ditto', 'security', 'hdiutil']:
            path = tools / name
            path.write_text(MOCK)
            path.chmod(0o755)
        for folder in ['portable', 'Codeyard.app', 'runner-temp']:
            (self.root / folder).mkdir()
        for name in ['codeyard', 'codeyard-database-driver']:
            executable = self.root / 'portable' / name
            executable.write_text(f'portable/{name}\n')
            executable.chmod(0o755)
        (self.root / 'Codeyard.dmg').touch()
        self.events = self.root / 'events.jsonl'
        self.witness = self.root / 'portable-notarization.json'
        self.env = dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                        MOCK_EVENTS=str(self.events), NOTARY_PROFILE='mock-profile',
                        RUNNER_TEMP=str(self.root / 'runner-temp'), GITHUB_ENV=str(self.root / 'github-env'),
                        CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS=str(self.witness))
        self.env.pop('MACOS_SIGNING_DIRECTORY', None)

    def expected_witness(self):
        def digest(name):
            return hashlib.sha256((self.root / 'portable' / name).read_bytes()).hexdigest()

        return dict(version=1, status='accepted', submission_id=SUBMISSION_ID,
                    app_sha256=digest('codeyard'), driver_sha256=digest('codeyard-database-driver'))

    def calls(self):
        return [json.loads(line) for line in self.events.read_text().splitlines()] if self.events.exists() else []

    def notarize(self, **overrides):
        return subprocess.run(['bash', str(SCRIPTS / 'notarize-macos.sh'),
                               'Codeyard.dmg', 'portable', 'Codeyard.app'],
                              cwd=self.root, env=dict(self.env, **overrides), capture_output=True, text=True)

    def verify_predecessor(self, *, matches_digest=True, **overrides):
        previous = self.root / 'previous.dmg'
        previous.write_bytes(b'previous package')
        digest = hashlib.sha256(previous.read_bytes()).hexdigest() if matches_digest else '0' * 64
        return subprocess.run(['bash', str(SCRIPTS / 'verify-macos-upgrade-predecessor.sh'),
                               previous.name, digest, 'Codeyard.dmg'],
                              cwd=self.root, env=dict(self.env, **overrides), capture_output=True, text=True)

    def test_upgrade_predecessor_rejects_wrong_digest_before_platform_tools_run(self):
        result = self.verify_predecessor(matches_digest=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('does not match the release pin', result.stderr)
        self.assertEqual(self.calls(), [])

    def test_upgrade_predecessor_rejects_foreign_signing_team_before_mount(self):
        self.assertNotEqual(self.verify_predecessor(MOCK_FOREIGN_PREDECESSOR='1').returncode, 0)
        self.assertTrue(any(call[0] == 'codesign' and 'previous.dmg' in call for call in self.calls()))
        self.assertFalse(any(call[0] == 'hdiutil' for call in self.calls()))

    def test_upgrade_predecessor_requires_stapled_ticket_before_mount(self):
        self.assertNotEqual(self.verify_predecessor(MOCK_STAPLE_EXIT='1').returncode, 0)
        self.assertIn(['xcrun', 'stapler', 'validate', 'previous.dmg'], self.calls())
        self.assertFalse(any(call[0] == 'hdiutil' for call in self.calls()))

    def test_both_archives_accepted_before_stapling_and_gatekeeper(self):
        result = self.notarize()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        submissions = [i for i, call in enumerate(calls) if call[:3] == ['xcrun', 'notarytool', 'submit']]
        staple = next(i for i, call in enumerate(calls) if call[:3] == ['xcrun', 'stapler', 'staple'])
        self.assertEqual(len(submissions), 2)
        self.assertGreater(staple, max(submissions))
        self.assertEqual(sum(call[0] == 'spctl' for call in calls), 2)
        self.assertEqual(json.loads(self.witness.read_bytes()), self.expected_witness())

    def test_invalid_dmg_with_zero_exit_code_stops_before_portable_and_staple(self):
        result = self.notarize(MOCK_DMG_STATUS='Invalid')
        self.assertNotEqual(result.returncode, 0)
        calls = self.calls()
        self.assertEqual(sum(call[:3] == ['xcrun', 'notarytool', 'submit'] for call in calls), 1)
        self.assertFalse(any(call[:2] == ['xcrun', 'stapler'] for call in calls))

    def test_invalid_portable_stops_before_staple(self):
        self.assertNotEqual(self.notarize(MOCK_PORTABLE_STATUS='Invalid').returncode, 0)
        self.assertFalse(any(call[:2] == ['xcrun', 'stapler'] for call in self.calls()))
        self.assertFalse(self.witness.exists())

    def test_replaced_zip_cannot_publish_accepted_witness(self):
        result = self.notarize(MOCK_CHANGE_SUBMISSION='1')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('portable notarization submission changed', result.stderr)
        self.assertFalse(self.witness.exists())

    def test_accepted_status_requires_a_submission_id(self):
        result = self.notarize(MOCK_SUBMISSION_ID='')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('no valid accepted notarization receipt', result.stderr)
        self.assertFalse(self.witness.exists())

    def test_fresh_witness_required_when_requested(self):
        self.witness.write_text('old witness')
        result = self.notarize()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('must be a new file', result.stderr)
        self.assertEqual(self.witness.read_text(), 'old witness')
        self.assertEqual(self.calls(), [])

    def test_submit_failure_cannot_be_treated_as_success(self):
        self.assertNotEqual(self.notarize(MOCK_SUBMIT_EXIT='69').returncode, 0)
        self.assertFalse(any(call[:2] == ['xcrun', 'stapler'] for call in self.calls()))

    def verify_distribution(self, *, tamper_portable=None, dmg_version='0.13.3', portable_version='0.13.3', **overrides):
        def fixture_file(path, executable=False, content='fixture\n'):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
            if executable:
                path.chmod(0o755)

        image = self.root / 'mounted-image'
        contents = image / 'Codeyard.app/Contents'
        for path in [image / 'Licenses', contents / 'Resources/licenses', self.root / 'portable/licenses']:
            fixture_file(path / 'database-driver-licenses.txt')
        for directory, version in ((contents / 'MacOS', dmg_version), (self.root / 'portable', portable_version)):
            fixture_file(directory / 'codeyard', executable=True,
                         content=f"#!/bin/sh\n# {directory.name}\nprintf '%s\\n' 'codeyard {version}'\n")
            fixture_file(directory / 'codeyard-database-driver', executable=True,
                         content=f'{directory.name}/codeyard-database-driver\n')
        if not self.witness.exists():
            self.witness.write_text(json.dumps(self.expected_witness()))
        if tamper_portable:
            fixture_file(self.root / 'portable' / tamper_portable, executable=True, content='different signed build\n')
        with tarfile.open(self.root / 'portable.tar.gz', 'w:gz') as archive:
            archive.add(self.root / 'portable', arcname='codeyard-macos-arm64')

        verifier = self.root / 'scripts/verify-macos-database-package.sh'
        verifier.parent.mkdir()
        verifier.write_bytes((SCRIPTS / verifier.name).read_bytes())
        for path in ['extensions/database/scripts/verify-package.py', 'scripts/verify-database-background.py']:
            stub = self.root / path
            stub.parent.mkdir(parents=True, exist_ok=True)
            stub.write_text('import json, os, sys\nwith open(os.environ["MOCK_EVENTS"], "a") as events:\n'
                            '    events.write(json.dumps(sys.argv) + "\\n")\n')
        for name in ['test-packaged-postgres-recovery.py', 'test-native-mysql-recovery.sh',
                     'test-packaged-mysql-recovery.py', 'test-native-database-client-connection.py',
                     'test-macos-sqlserver-connection-cancellation.py']:
            fixture_file(verifier.with_name(name), executable=True, content=RECOVERY_MOCK)
        validator = verifier.with_name('verify-database-release-evidence.py')
        validator.write_bytes((SCRIPTS / validator.name).read_bytes())
        env = dict(self.env, MOCK_MOUNTED_IMAGE=str(image), NOTARIZE_RELEASE='true',
                   CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION='0.13.3',
                   CODEYARD_MACOS_PACKAGE_VERIFICATION_REPORT=str(self.root / 'package-verification.json'))
        for engine, binaries in {
            'postgres': ['initdb', 'pg_ctl'],
            'mysql': ['mysqld', 'mysqldump', 'mysql'],
            'mariadb': ['mariadbd', 'mariadb-dump', 'mariadb', 'mariadb-install-db'],
        }.items():
            directory = self.root / 'fixture-bins' / engine
            for binary in binaries:
                fixture_file(directory / binary, executable=True, content='#!/bin/sh\nexit 99\n')
            env[f'CODEYARD_MACOS_PACKAGE_{engine.upper()}_BIN'] = str(directory)
        env.update(overrides)
        return subprocess.run(['bash', str(verifier), 'Codeyard.dmg', 'portable.tar.gz'], cwd=self.root,
                              env=env, capture_output=True, text=True)

    def test_packaged_dmg_and_both_portable_binaries_must_match_apple_team(self):
        result = self.verify_distribution()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertIn(['xcrun', 'stapler', 'validate', 'Codeyard.dmg'], calls)
        self.assertEqual(sum(call[0] == 'spctl' for call in calls), 2)
        checks = [call for call in calls if call[:3] == ['codesign', '--verify', '--strict'] and call[3].startswith('-R=') and 'subject.OU' in call[3]]
        self.assertEqual(len(checks), 2)
        self.assertTrue(all(call[3].endswith('subject.OU] = "MOCKTEAM01"') for call in checks))
        self.assertEqual(checks[0][4], 'Codeyard.dmg')
        self.assertTrue(checks[0][-1].endswith('Codeyard.app/Contents/MacOS/codeyard-database-driver'))
        self.assertTrue(checks[1][-2].endswith('/codeyard-macos-arm64/codeyard'))
        self.assertTrue(checks[1][-1].endswith('/codeyard-macos-arm64/codeyard-database-driver'))
        recovery_runs = [i for i, call in enumerate(calls) if Path(call[0]).name.startswith('test-packaged-')]
        self.assertEqual(len(recovery_runs), 6)
        self.assertGreater(min(recovery_runs), calls.index(checks[1]))
        client_checks = [call[1:3] for call in calls if Path(call[0]).name == 'test-native-database-client-connection.py']
        self.assertEqual(client_checks, [['--fixture', 'mysql']] * 2 + [['--fixture', 'mariadb']] * 2)
        report = json.loads((self.root / 'package-verification.json').read_bytes())
        self.assertTrue(report['notarization_verified'])
        self.assertEqual(report['portable']['notarization'], self.expected_witness())
        self.assertNotIn('notarization', report['dmg'])
        for archive in ('dmg', 'portable'):
            recovery = report[archive]
            digest = recovery['postgres_recovery']['driver_sha256']
            for flavor in ('mysql', 'mariadb'):
                self.assertEqual(recovery[f'{flavor}_recovery']['driver_sha256'], digest)
                self.assertIn('temporal_values', recovery[f'{flavor}_recovery']['verified'])
                self.assertEqual(recovery[f'{flavor}_client_tls']['driver_sha256'], digest)
                self.assertEqual(recovery[f'{flavor}_client_tls']['app_sha256'],
                                 recovery['postgres_recovery']['client_tls']['app_sha256'])
        self.assertNotEqual(report['dmg']['postgres_recovery']['driver_sha256'], report['portable']['postgres_recovery']['driver_sha256'])

    def test_package_report_rejects_vendor_recovery_without_temporal_values(self):
        result = self.verify_distribution(MOCK_DROP_TEMPORAL='1')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('The live mysql result did not verify this packaged driver.', result.stderr)
        self.assertFalse((self.root / 'package-verification.json').exists())

    def test_package_report_rejects_a_different_vendor_client_tls_driver(self):
        result = self.verify_distribution(MOCK_TLS_DRIVER_DIGEST='0' * 64)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('client TLS result did not verify driver_sha256', result.stderr)
        self.assertFalse((self.root / 'package-verification.json').exists())

    def test_missing_mariadb_binaries_fail_before_mounting_or_signing_checks(self):
        result = self.verify_distribution(CODEYARD_MACOS_PACKAGE_MARIADB_BIN=str(self.root / 'missing-fixture'))
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn('The live MariaDB fixture requires', result.stderr)
        self.assertEqual(self.calls(), [])
        self.assertFalse((self.root / 'package-verification.json').exists())

    def test_missing_dmg_ticket_fails_before_mounting_or_running_bundle(self):
        result = self.verify_distribution(MOCK_STAPLE_EXIT='1')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(any(call[0] == 'hdiutil' or call[0].endswith('.py') for call in self.calls()))

    def test_wrong_portable_cli_signature_stops_before_running_portable_files(self):
        result = self.verify_distribution(MOCK_REJECT_PACKED_CLI='1')
        self.assertNotEqual(result.returncode, 0)
        executed = [call for call in self.calls() if call[0].endswith('.py')]
        self.assertEqual(len(executed), 2)
        self.assertTrue(all(any('/volume/Codeyard.app/' in arg for arg in call[1:]) for call in executed))

    def test_signed_packaging_rejects_another_notarized_driver(self):
        result = self.verify_distribution(tamper_portable='codeyard-database-driver')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('notarization witness does not match', result.stderr)
        self.assertFalse((self.root / 'package-verification.json').exists())
        self.assertTrue(all(any('/volume/Codeyard.app/' in arg for arg in call[1:]) for call in self.calls() if call[0].endswith('.py')))

    def test_signed_packaging_requires_witness_before_mounting(self):
        result = self.verify_distribution(CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS='')
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn('require a portable notarization witness', result.stderr)
        self.assertEqual(self.calls(), [])

    def test_signed_packaging_requires_expected_version_before_mounting(self):
        result = self.verify_distribution(CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION='')
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn('CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION', result.stderr)
        self.assertEqual(self.calls(), [])

    def test_signed_packaging_rejects_stale_dmg_executable(self):
        result = self.verify_distribution(dmg_version='0.13.2')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('DMG executable did not report the expected Codeyard version', result.stderr)
        self.assertFalse((self.root / 'package-verification.json').exists())

    def test_signed_packaging_rejects_stale_portable_executable_with_matching_witness(self):
        result = self.verify_distribution(portable_version='0.13.2')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('portable executable did not report the expected Codeyard version', result.stderr)
        self.assertFalse((self.root / 'package-verification.json').exists())

    def test_unsigned_packaging_needs_no_witness(self):
        result = self.verify_distribution(NOTARIZE_RELEASE='false', CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS='',
                                          CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION='')
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.root / 'package-verification.json').read_bytes())
        self.assertFalse(report['notarization_verified'])
        self.assertNotIn('notarization', report['portable'])

    def test_failed_credential_setup_still_removes_p12_and_can_be_cleaned(self):
        env = dict(self.env, MACOS_CERTIFICATE_P12=base64.b64encode(b'fake-p12').decode(),
                   MACOS_CERTIFICATE_PASSWORD='fake-password', APPLE_ID='test@example.invalid',
                   APPLE_APP_SPECIFIC_PASSWORD='fake-password', APPLE_TEAM_ID='MOCKTEAM01', MOCK_STORE_EXIT='1')
        setup = subprocess.run(['bash', str(SCRIPTS / 'macos-signing-keychain.sh'), 'setup'],
                               env=env, cwd=self.root, capture_output=True, text=True)
        self.assertNotEqual(setup.returncode, 0)
        directory, = (self.root / 'github-env').read_text().splitlines()
        key, value = directory.split('=', 1)
        self.assertEqual(key, 'MACOS_SIGNING_DIRECTORY')
        work = Path(value)
        self.assertFalse((work / 'certificate.p12').exists())
        subprocess.run(['bash', str(SCRIPTS / 'macos-signing-keychain.sh'), 'cleanup'],
                       env=dict(env, MACOS_SIGNING_DIRECTORY=value), cwd=self.root, check=True, capture_output=True)
        self.assertFalse(work.exists())

    def test_cleanup_without_an_owned_directory_leaves_older_work_untouched(self):
        old = self.root / 'runner-temp/codeyard-apple-signing'
        old.mkdir()
        keychain = old / 'signing.keychain-db'
        keychain.touch()
        subprocess.run(['bash', str(SCRIPTS / 'macos-signing-keychain.sh'), 'cleanup'],
                       env=self.env, cwd=self.root, check=True, capture_output=True)
        self.assertTrue(keychain.exists())
        self.assertFalse(self.calls())

    def test_private_material_is_temporary_and_cleanup_only_deletes_its_own_keychain(self):
        env = dict(self.env, MACOS_CERTIFICATE_P12=base64.b64encode(b'fake-p12').decode(),
                   MACOS_CERTIFICATE_PASSWORD='fake-p12-password', APPLE_ID='test@example.invalid',
                   APPLE_APP_SPECIFIC_PASSWORD='fake-apple-password', APPLE_TEAM_ID='MOCKTEAM01')
        setup = subprocess.run(['bash', str(SCRIPTS / 'macos-signing-keychain.sh'), 'setup'],
                               env=env, cwd=self.root, capture_output=True, text=True)
        self.assertEqual(setup.returncode, 0, setup.stderr)
        exports = (self.root / 'github-env').read_text()
        exported = dict(line.split('=', 1) for line in exports.splitlines())
        work = Path(exported['MACOS_SIGNING_DIRECTORY'])
        self.assertEqual(work.parent, self.root / 'runner-temp')
        self.assertRegex(work.name, r'^codeyard-apple-signing\.[A-Za-z0-9]{8}$')
        self.assertFalse((work / 'certificate.p12').exists())
        self.assertIn('SIGN_IDENTITY=' + 'A' * 40, exports)
        for secret in ['fake-p12-password', 'fake-apple-password', env['MACOS_CERTIFICATE_P12']]:
            self.assertNotIn(secret, exports + setup.stdout + setup.stderr)
        calls_before_cleanup = len(self.calls())
        subprocess.run(['bash', str(SCRIPTS / 'macos-signing-keychain.sh'), 'cleanup'],
                       env=dict(env, MACOS_SIGNING_DIRECTORY=str(work)), cwd=self.root, check=True, capture_output=True)
        self.assertFalse(work.exists())
        self.assertEqual(self.calls()[calls_before_cleanup:], [['security', 'delete-keychain', str(work / 'signing.keychain-db')]])


if __name__ == '__main__':
    unittest.main()
