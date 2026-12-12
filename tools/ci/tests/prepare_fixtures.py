"""Recreate deterministic positive-control data without deleting existing files."""
import json
import os
from pathlib import Path
import subprocess
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _common import ROOT, parser, read, toml

FIXTURES = Path(__file__).resolve().parent / 'fixtures'


def put(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(value, encoding='utf-8', newline='\n')


def json_put(path, value):
    put(path, json.dumps(value, indent=2) + '\n')


def npm(name, dependency=None, locked=None, lock_version='1.0.0', version='1.0.0'):
    base = FIXTURES / name
    package = {'name': 'fixture', 'version': version}
    lock_root = {'name': 'fixture', 'version': version}
    if dependency:
        package['dependencies'] = dependency
    if locked:
        lock_root['dependencies'] = locked
    json_put(base / 'package.json', package)
    json_put(base / 'package-lock.json', {'name': 'fixture', 'version': version, 'lockfileVersion': 3,
             'packages': {'': lock_root, 'node_modules/example': {'version': lock_version}}})


def workspace(name, source, target=None, source_license='GPL-3.0-or-later', target_license='MIT', own_version=False):
    base = FIXTURES / name
    members = [source] + ([target] if target else [])
    put(base / 'Cargo.toml', '[workspace]\nresolver = "3"\nmembers = ' + json.dumps(members) +
        '\n[workspace.package]\nversion = "1.0.0"\n')
    for member, license_value in ((source, source_license), (target, target_license)):
        if not member:
            continue
        manifest = '[package]\nname = ' + json.dumps(member) + '\nedition = "2024"\npublish = false\nlicense = ' + json.dumps(license_value)
        manifest += '\nversion = "1.0.0"\n' if own_version and member == source else '\nversion.workspace = true\n'
        if member == source and target:
            manifest += '\n[dependencies]\n' + target + ' = { path = "../' + target + '" }\n'
        put(base / member / 'Cargo.toml', manifest)
        filename = 'main.rs' if member in ('utai-core', 'utai-guardian') else 'lib.rs'
        put(base / member / 'src' / filename, 'fn main() {}\n' if filename == 'main.rs' else '// Fixture crate.\n')
    put(base / 'tools/ci/allow/guardian-deps.txt', '# No dependencies approved in this fixture.\n')
    env = os.environ.copy()
    env['CARGO_TARGET_DIR'] = str(ROOT.parent / 'target-fixtures')
    result = subprocess.run(['cargo', 'generate-lockfile', '--offline'], cwd=base, env=env, capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError('fixture lock generation failed: ' + result.stderr)


def main():
    global ROOT, FIXTURES
    ROOT = parser(__doc__).parse_args().root.resolve()
    FIXTURES = ROOT / 'tools/ci/tests/fixtures'
    npm('npm-range', {'example': '^1.0.0'}, {'example': '^1.0.0'})
    npm('npm-sync', {'example': '1.0.0'})
    npm('npm-prerelease', lock_version='1.0.0-rc.1')
    npm('npm-build-metadata', lock_version='1.0.0+preview1')
    npm('npm-prerelease-metadata', lock_version='1.0.0-preview.1+build.5')
    npm('npm-updater', {'electron-updater': '1.0.0'}, {'electron-updater': '1.0.0'})
    npm('npm-clean', {'example': '1.0.0'}, {'example': '1.0.0'})
    put(FIXTURES / 'kana/source.ts', '// ' + '\u30ab' + '\n')
    put(FIXTURES / 'stale-allow/tools/ci/allow/han-kana.txt', 'missing.ts\tpositive control\n')
    put(FIXTURES / 'fluent-missing/locales/en/ui.ftl', 'one = First\ntwo = Second\n')
    put(FIXTURES / 'fluent-missing/locales/ja/ui.ftl', 'one = First\n')
    put(FIXTURES / 'fluent-missing/locales/zh/ui.ftl', 'one = First\ntwo = Second\n')
    header = 'code\tstatus\tparams\tsummary\n'
    base = FIXTURES / 'missing-error-text'
    put(base / 'protocol/schema/error-codes.tsv', header + 'FIXTURE_ERROR\tcandidate\tvalue\tA test error.\n')
    put(base / 'crates/utai-errors/codes.tsv', header)
    for lang in ('en', 'ja', 'zh'):
        put(base / f'locales/{lang}/errors.ftl', '# Missing on purpose.\n' if lang == 'zh' else
            'error-fixture-error = Problem { $value }\n    .action = Retry\n')
    workspace('graph-audio', 'utai-core', 'cpal')
    workspace('graph-updater', 'fixture-app', 'tauri-plugin-updater')
    workspace('graph-guardian', 'utai-guardian', 'unapproved-fixture')
    workspace('graph-license', 'fixture-protocol', 'fixture-gpl', 'MIT OR Apache-2.0', 'GPL-3.0-or-later')
    workspace('own-version', 'fixture-member', own_version=True)
    workspace('zero-tests', 'fixture-empty')
    put(FIXTURES / 'zero-tests/tools/ci/allow/no-tests.txt', '# No zero-test exception.\n')
    put(FIXTURES / 'zero-tests/tools/ci/tests/test_smoke.py',
        'import unittest\n\nclass ExecutedFixture(unittest.TestCase):\n'
        '    def test_executed(self):\n        self.assertTrue(True)\n')
    base = FIXTURES / 'version-copy'
    put(base / 'Cargo.toml', '[workspace]\nmembers = []\n[workspace.package]\nversion = "1.0.0"\n')
    json_put(base / 'ui/package.json', {'name': 'fixture', 'version': '2.0.0'})
    put(FIXTURES / 'privacy/source.txt', 'DRIVE_PATH_FIXTURE\nprivate-fixture-word\n')
    put(FIXTURES / 'privacy/tools/ci/project-identity.txt', read(ROOT / 'tools/ci/project-identity.txt'))
    # Listed controls are also created in external scratch folders during tests,
    # using extended paths on Windows so they are literal names, not devices.
    put(FIXTURES / 'reserved/paths.txt', 'aux.txt\ncon\n')
    packages = []
    for member in toml(ROOT / 'Cargo.toml')['workspace']['members']:
        package = toml(ROOT / member / 'Cargo.toml')['package']['name']
        if package != 'utai-errors':
            packages.append(package)
    put(ROOT / 'tools/ci/allow/no-tests.txt', '# Empty skeleton packages; remove entries when real tests are added.\n' +
        '\n'.join(sorted(packages)) + '\n')
    print('Fixture trees and offline locks prepared.')


if __name__ == '__main__':
    main()
