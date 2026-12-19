"""Exact dependency versions, synchronized locks, updater bans and audio package bans (ADR-0019; UI lint rules 6, 7)."""
import fnmatch
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, ROOT, Report, command, entries, exempt_test, files, json_file, parser, run, toml, workspaces

MAPS = ('dependencies', 'devDependencies', 'optionalDependencies', 'peerDependencies')
EXACT = re.compile(r'(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?')
PRERELEASE = re.compile(r'(?:(?<![A-Za-z])(?:alpha|beta|rc|experimental|preview|next|pre|canary|nightly)(?:[.\d-]|$)|\.dev\d+)', re.IGNORECASE)
NPM_BANS = {'electron-updater', 'update-electron-app', '@tauri-apps/plugin-updater'}
# UI lint rule 6: the audio library list that the UI's ESLint configuration also uses. It belongs to this
# repository's policy, so it is read from the repository of this script, also when --root names another tree.
AUDIO_PACKAGES = ROOT / 'ui/lint/audio-packages.json'


def audio_bans():
    data = json_file(AUDIO_PACKAGES) if AUDIO_PACKAGES.is_file() else None
    if not isinstance(data, dict) or not data.get('names') or not isinstance(data.get('patterns'), list):
        raise CouldNotRun('ui/lint/audio-packages.json is missing or has no names and patterns')
    return set(data['names']), list(data['patterns'])


def check(root):
    report = Report('locks')
    audio_names, audio_patterns = audio_bans()
    allowed = set()
    for number, fields in entries(root / 'tools/ci/allow/prerelease.txt', optional=True):
        if len(fields) != 4 or not fields[-1].strip() or fields[0] not in ('cargo', 'npm', 'uv'):
            report.add('tools/ci/allow/prerelease.txt', number, 'LOCK_ALLOW_FORMAT', 'expected kind, name, exact version and reason')
        else:
            allowed.add(tuple(fields[:3]))

    def prerelease(path, kind, name, version):
        # What follows a plus sign describes the build and does not make a version a pre-release (semver.org, item 10).
        if PRERELEASE.search(version.partition('+')[0]) and (kind, name, version) not in allowed:
            report.add(path, 1, 'LOCK_PRERELEASE', f'unapproved development version for {name}: {version}')

    reported = set()

    def banned(path, name):
        # A lock names a package both as an entry and as a dependency of another entry; report it once per file.
        if (path, name) in reported:
            return
        if name in NPM_BANS:
            reported.add((path, name))
            report.add(path, 1, 'NPM_UPDATER', f'forbidden self-updater dependency: {name}')
        if name in audio_names or any(fnmatch.fnmatchcase(name, pattern) for pattern in audio_patterns):
            reported.add((path, name))
            report.add(path, 1, 'NPM_AUDIO', f'forbidden audio or media package in a UI or shell package: {name}')

    listed = [p for p in files(root) if not exempt_test(p)]
    for path in listed:
        if path.name == 'package.json':
            package = json_file(root / path)
            for group in MAPS:
                for name, version in package.get(group, {}).items():
                    banned(path, name)
                    if not isinstance(version, str) or not EXACT.fullmatch(version):
                        report.add(path, 1, 'NPM_EXACT', f'{group}.{name} must use an exact version')
            lock_path = path.with_name('package-lock.json')
            if not (root / lock_path).is_file():
                report.add(path, 1, 'LOCK_MISSING', 'package-lock.json is missing')
            else:
                lock = json_file(root / lock_path)
                package_root = lock.get('packages', {}).get('')
                if not isinstance(package_root, dict):
                    report.add(lock_path, 1, 'LOCK_SYNC', 'packages root is missing')
                else:
                    for group in MAPS:
                        if package.get(group, {}) != package_root.get(group, {}):
                            report.add(lock_path, 1, 'LOCK_SYNC', f'{group} differs from package.json')
                    if package_root.get('version') != package.get('version') or lock.get('version') != package.get('version'):
                        report.add(lock_path, 1, 'LOCK_SYNC', 'root versions differ from package.json')
        elif path.name == 'package-lock.json':
            lock = json_file(root / path)
            for location, package in lock.get('packages', {}).items():
                name = package.get('name') or location.rsplit('node_modules/', 1)[-1] or lock.get('name', '')
                banned(path, name)
                prerelease(path, 'npm', name, str(package.get('version', '')))
                for group in MAPS:
                    for dependency in package.get(group, {}):
                        banned(path, dependency)
            # Older locks store transitive dependencies recursively here.
            def legacy(packages):
                for name, package in packages.items():
                    banned(path, name)
                    prerelease(path, 'npm', name, str(package.get('version', '')))
                    legacy(package.get('dependencies', {}))
            legacy(lock.get('dependencies', {}))
            prerelease(path, 'npm', lock.get('name', ''), str(lock.get('version', '')))
        elif path.name in ('Cargo.lock', 'uv.lock'):
            kind = 'cargo' if path.name == 'Cargo.lock' else 'uv'
            for package in toml(root / path).get('package', []):
                prerelease(path, kind, package.get('name', ''), str(package.get('version', '')))
        elif path.name == 'pyproject.toml' and not (root / path.with_name('uv.lock')).is_file():
            report.add(path, 1, 'LOCK_MISSING', 'uv.lock is missing')
    for relative, directory in workspaces(root):
        if not (directory / 'Cargo.toml').is_file():
            # The workspace-list check owns missing listed workspaces. Small
            # isolated policy fixtures need not reproduce the whole repository.
            continue
        if not (directory / 'Cargo.lock').is_file():
            report.add(relative / 'Cargo.toml', 1, 'LOCK_MISSING', 'Cargo.lock is missing')
            print(f'locks[{relative.as_posix()}]: FAIL')
        else:
            try:
                result = command(['cargo', 'metadata', '--format-version', '1', '--locked', '--offline'], directory, ok=(0, 101))
                if result.returncode and ('lock file' in result.stderr.lower() or 'lockfile' in result.stderr.lower()):
                    report.add(relative / 'Cargo.lock', 1, 'LOCK_SYNC', 'cargo metadata rejected the locked dependency resolution')
                    state = 'FAIL'
                elif result.returncode:
                    report.error(f'cargo metadata [{relative.as_posix()}] could not run: ' + result.stderr.strip())
                    state = 'NOT RUN'
                else:
                    state = 'PASS'
            except CouldNotRun as error:
                report.error(f'cargo metadata [{relative.as_posix()}]: {error}')
                state = 'NOT RUN'
            print(f'locks[{relative.as_posix()}]: {state}')
    return report


if __name__ == '__main__':
    def main():
        return check(parser(__doc__).parse_args().root.resolve()).finish()
    raise SystemExit(run(main))
