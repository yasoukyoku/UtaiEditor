"""Standard-library infrastructure shared by local and CI checks."""
from __future__ import annotations

import argparse
import fnmatch
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
# Repository-relative roots. Fixtures deliberately have their own isolated workspaces.
WORKSPACES = (Path('.'), Path('tools/drill-kit'))


def workspaces(root):
    return [(directory, root / directory) for directory in WORKSPACES]


def print_output(text):
    """External tools may use glyphs absent from the Windows console encoding."""
    encoding = sys.stdout.encoding or 'utf-8'
    sys.stdout.write(text.encode(encoding, errors='backslashreplace').decode(encoding))


class CouldNotRun(Exception):
    """An operational failure, distinct from a policy finding."""


class Report:
    def __init__(self, name):
        self.name = name
        self.findings = []
        self.errors = []

    def add(self, path, line, code, message):
        self.findings.append((str(path).replace('\\', '/'), line, code, message))

    def error(self, message):
        self.errors.append(' | '.join(str(message).splitlines()))

    def finish(self):
        for path, line, code, message in self.findings:
            print(f'{path}:{line}: {code} {message}')
        for message in self.errors:
            print(f'{self.name}:0: NOT_RUN {message}')
        status = 2 if self.errors else 1 if self.findings else 0
        print(f'{self.name}: {len(self.findings)} findings, {len(self.errors)} operational errors; '
              f'{["PASS", "FAIL", "NOT RUN"][status]}')
        return status


def parser(description):
    result = argparse.ArgumentParser(description=description)
    result.add_argument('--root', type=Path, default=ROOT)
    return result


def read(path):
    try:
        return Path(path).read_text(encoding='utf-8-sig')
    except (OSError, UnicodeError) as exc:
        raise CouldNotRun(f'cannot read {Path(path).name}: {exc.strerror if isinstance(exc, OSError) else "invalid UTF-8"}') from exc


def toml(path):
    try:
        return tomllib.loads(read(path))
    except tomllib.TOMLDecodeError as exc:
        raise CouldNotRun(f'invalid TOML in {Path(path).name}: {exc}') from exc


def json_file(path):
    try:
        return json.loads(read(path))
    except ValueError as exc:
        raise CouldNotRun(f'invalid JSON in {Path(path).name}: {exc}') from exc


def command(args, root, *, ok=(0,), env=None):
    try:
        result = subprocess.run(args, cwd=root, text=True, encoding='utf-8', errors='replace',
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    except OSError as exc:
        raise CouldNotRun(f'cannot start {args[0]}: {exc.strerror}') from exc
    if result.returncode not in ok:
        raise CouldNotRun(f'{" ".join(args)} exited {result.returncode}: {result.stderr.strip()}')
    return result


def entries(path, optional=False):
    if optional and not path.exists():
        return []
    return [(n, line.split('\t')) for n, line in enumerate(read(path).splitlines(), 1)
            if line.strip() and not line.startswith('#')]


def exempt_test(path):
    return bool({'tests', 'fixtures'} & set(path.parts))


def files(root):
    root = root.resolve()
    # The top folder of a repository has .git. A tree without it, like most trees of the tests, needs no program.
    probe = command(['git', 'rev-parse', '--show-toplevel'], root, ok=tuple(range(256))) if (root / '.git').exists() else None
    if probe and probe.returncode == 0 and Path(probe.stdout.strip()).resolve() == root:
        result = subprocess.run(['git', 'ls-files', '-z'], cwd=root, capture_output=True)
        if result.returncode:
            raise CouldNotRun('git ls-files failed')
        return [Path(os.fsdecode(name)) for name in result.stdout.split(b'\0') if name]
    ignored = {'.git', 'target', 'node_modules', '__pycache__'}
    patterns = []
    if (root / '.gitignore').exists():
        for line in read(root / '.gitignore').splitlines():
            line = line.strip()
            if line and not line.startswith(('#', '!')) and line.endswith('/'):
                patterns.append(line.strip('/'))
    output = []
    def fail(exc):
        raise CouldNotRun(f'cannot list tree: {exc.strerror}')
    for directory, dirs, names in os.walk(root, onerror=fail):
        base = Path(directory).relative_to(root)
        dirs[:] = sorted(d for d in dirs if d not in ignored and not any(
            fnmatch.fnmatch((base / d).as_posix(), p) or ('/' not in p and fnmatch.fnmatch(d, p))
            for p in patterns))
        output.extend(base / name for name in sorted(names))
    return sorted(output)


def run(check):
    try:
        return check()
    except CouldNotRun as exc:
        report = Report(Path(sys.argv[0]).stem)
        report.error(str(exc))
        return report.finish()
    except OSError as exc:
        report = Report(Path(sys.argv[0]).stem)
        report.error(f'file operation failed: {exc.strerror}')
        return report.finish()


def metadata(root):
    return json.loads(command(['cargo', 'metadata', '--format-version', '1', '--locked', '--offline'], root).stdout)
